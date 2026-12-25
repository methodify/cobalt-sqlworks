//! Context-aware completion for the query editor.
//!
//! The engine looks at the tokens before the cursor to decide *what kind* of thing is
//! being typed (an object after `FROM`, a column after `alias.`, a type after
//! `DECLARE @x`, …), gathers candidates from the [`DatabaseCatalog`] and the text
//! itself (aliases, declared variables, temp tables), filters them by the word under
//! the cursor and ranks them.
//!
//! Alias resolution is a light token scan over the current statement: it understands
//! `FROM x AS a`, `FROM x a`, `JOIN y b`, comma-separated sources, bracketed and
//! qualified names, table-valued function calls, derived tables and CTE names. It never
//! fails on broken SQL — unknown things simply yield fewer candidates.

use crate::batches::split_batches;
use crate::lexer::{tokenize_dialect, Dialect, Token, TokenKind, FUNCTIONS, KEYWORDS, SPARK_FUNCTIONS, SPARK_KEYWORDS, SYSTEM_VARIABLES, TYPES};
use crate::snippets::SNIPPETS;
use crate::statements::statement_at;
use cobalt_core::{quote_ident, CatalogForeignKey, ColumnInfo, DatabaseCatalog, NameLookup, NamedValue, ObjectKind, ObjectRef};

/// What a completion item represents.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CompletionKind {
    /// T-SQL keyword.
    Keyword,
    /// Built-in function.
    Function,
    /// Data type.
    Type,
    /// Schema.
    Schema,
    /// Table (also synonyms and temp tables).
    Table,
    /// View.
    View,
    /// Stored procedure.
    Procedure,
    /// Table-valued function.
    TableFunction,
    /// Scalar or aggregate function defined in the database.
    ScalarFunction,
    /// Column of a table in the current statement.
    Column,
    /// Table alias in the current statement.
    Alias,
    /// Declared `@variable` or `@@system` value.
    Variable,
    /// Editor snippet; `insert` is the raw body with tab stops (see [`crate::snippets::expand`]).
    Snippet,
    /// Database name.
    Database,
    /// A semantic model's measure (DAX): `insert` is `[Measure]`.
    Measure,
    /// A whole join from a foreign key: `Customers c ON c.Id = o.CustomerId` after `JOIN`, or
    /// the condition alone after `ON`.
    Join,
    /// A value of the column being compared (`col = |`, `col IN (|`), as a literal.
    Value,
    /// A word of a `-- cobalt` view directive (see [`crate::directives`]).
    Directive,
}

impl CompletionKind {
    /// Human-readable label for the kind.
    pub fn label(&self) -> &'static str {
        match self {
            CompletionKind::Keyword => "Keyword",
            CompletionKind::Function => "Function",
            CompletionKind::Type => "Type",
            CompletionKind::Schema => "Schema",
            CompletionKind::Table => "Table",
            CompletionKind::View => "View",
            CompletionKind::Procedure => "Stored Procedure",
            CompletionKind::TableFunction => "Table-valued Function",
            CompletionKind::ScalarFunction => "Scalar-valued Function",
            CompletionKind::Column => "Column",
            CompletionKind::Alias => "Alias",
            CompletionKind::Variable => "Variable",
            CompletionKind::Snippet => "Snippet",
            CompletionKind::Database => "Database",
            CompletionKind::Measure => "Measure",
            CompletionKind::Join => "Join",
            CompletionKind::Value => "Value",
            CompletionKind::Directive => "Directive",
        }
    }

    fn base_score(&self) -> i32 {
        match self {
            CompletionKind::Value | CompletionKind::Directive => 104,
            CompletionKind::Join => 102,
            CompletionKind::Column => 100,
            CompletionKind::Alias => 95,
            CompletionKind::Variable => 92,
            CompletionKind::Table | CompletionKind::View | CompletionKind::Procedure | CompletionKind::Database => 90,
            CompletionKind::Measure => 88,
            CompletionKind::TableFunction => 86,
            CompletionKind::ScalarFunction => 84,
            CompletionKind::Schema => 80,
            CompletionKind::Type => 70,
            CompletionKind::Function => 60,
            CompletionKind::Keyword => 50,
            CompletionKind::Snippet => 45,
        }
    }
}

/// One completion candidate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletionItem {
    /// Text shown in the list (and matched against the typed prefix).
    pub label: String,
    /// Text to insert in place of the replace range (bracket-quoted when needed).
    pub insert: String,
    /// What the item is.
    pub kind: CompletionKind,
    /// Secondary text: a type label for columns, a kind label for objects, etc.
    pub detail: Option<String>,
    /// Ranking score; higher sorts first.
    pub score: i32,
}

/// Input to [`complete`].
#[derive(Clone, Copy, Debug)]
pub struct CompletionRequest<'a> {
    /// The full editor text.
    pub text: &'a str,
    /// Cursor position as a byte offset into `text`.
    pub cursor: usize,
    /// The connected database's catalog, if any.
    pub catalog: Option<&'a DatabaseCatalog>,
    /// Database names on the server (for `USE …`).
    pub databases: &'a [String],
    /// Maximum items to return (0 = unlimited).
    pub max_items: usize,
    /// The user's own snippets (`snippets.toml`), offered next to the built-ins.
    pub user_snippets: &'a [crate::snippets::UserSnippet],
    /// T-SQL (bracket quoting, T-SQL keywords) or Spark SQL (backticks, Spark keywords and
    /// functions, no `dbo` default).
    pub dialect: Dialect,
    /// The local engine's function names (`Dialect::Local`), offered as functions.
    pub extra_functions: &'a [String],
    /// Switches for the data-aware suggestions.
    pub options: CompletionOptions,
    /// Distinct values loaded so far, by [`value_key`].
    pub column_values: Option<&'a ColumnValues>,
}

/// How a suggested join names the table it adds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AliasStyle {
    /// The initials of the name's words: `OrderLines` → `ol`.
    #[default]
    Initials,
    /// The first letter: `OrderLines` → `o`.
    FirstLetter,
    /// No alias; columns are qualified by the table name.
    None,
}

impl AliasStyle {
    /// `initials`, `first_letter` or `none` (anything else is initials).
    pub fn parse(s: &str) -> Self {
        match s {
            "first_letter" => AliasStyle::FirstLetter,
            "none" => AliasStyle::None,
            _ => AliasStyle::Initials,
        }
    }
}

/// Switches for the suggestions that go beyond names (each can be turned off in Settings).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CompletionOptions {
    /// Offer whole joins and ON conditions from foreign keys.
    pub joins: bool,
    /// Offer a column's values after `col =` / `col IN (`.
    pub values: bool,
    /// Name the row that each value of a foreign-key column refers to.
    pub fk_names: bool,
    /// How suggested joins alias the table they add.
    pub alias_style: AliasStyle,
    /// A table picked after FROM / JOIN gets an alias too.
    pub alias_on_table: bool,
    /// Keywords, functions and types as the lists have them (upper case); off = lower case.
    pub uppercase_keywords: bool,
}

impl Default for CompletionOptions {
    fn default() -> Self {
        Self { joins: true, values: true, fk_names: true, alias_style: AliasStyle::Initials, alias_on_table: false, uppercase_keywords: true }
    }
}

/// Distinct values of columns, by [`value_key`].
pub type ColumnValues = std::collections::HashMap<String, Vec<NamedValue>>;

/// The key of a column in [`ColumnValues`]: `schema.table.column`, lower case.
pub fn value_key(schema: &str, table: &str, column: &str) -> String {
    format!("{schema}.{table}.{column}").to_lowercase()
}

/// The column whose values the cursor wants and that aren't loaded yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValueColumn {
    /// [`value_key`] of the column.
    pub key: String,
    /// The table or view.
    pub object: ObjectRef,
    /// The column name.
    pub column: String,
    /// For a foreign key: where the names of its values are.
    pub names: Option<NameLookup>,
}

/// Where the names of the values of `column` of `obj` are: the table its foreign key refers to, when
/// that has a column that looks like a name.
pub fn name_lookup(cat: &DatabaseCatalog, obj: &ObjectRef, column: &str) -> Option<NameLookup> {
    cat.foreign_keys
        .iter()
        .filter(|f| same_table(obj, &f.schema, &f.table) && f.columns.len() == 1 && f.columns[0].eq_ignore_ascii_case(column))
        .find_map(|f| {
            let object = cat.objects.iter().find(|o| same_table(o, &f.ref_schema, &f.ref_table))?;
            let name = name_column(&object.name, cat.columns.get(&object.object_id?)?)?;
            Some(NameLookup { object: object.clone(), id_column: f.ref_columns.first()?.clone(), name_column: name.name.clone() })
        })
}

/// The text column that names a row of `table`: `name`, `customer_name`, `FullName`, `title`, …
fn name_column<'c>(table: &str, columns: &'c [ColumnInfo]) -> Option<&'c ColumnInfo> {
    let plain = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    let table = plain(table);
    let rank = |c: &ColumnInfo| {
        let n = plain(&c.name);
        Some(match n.as_str() {
            "name" => 0,
            "fullname" | "displayname" => 2,
            "title" | "label" | "caption" => 3,
            "description" => 5,
            "code" => 6,
            // customer_name of customers
            _ if n.strip_suffix("name").is_some_and(|p| !p.is_empty() && table.starts_with(p)) => 1,
            _ if n.ends_with("name") => 4,
            _ => return None,
        })
    };
    columns.iter().filter(|c| c.sql_type.is_string()).filter_map(|c| Some((rank(c)?, c))).min_by_key(|(r, _)| *r).map(|(_, c)| c)
}

/// The alias a suggested join gives `name` in `style`, avoiding `taken` (lower case) and keywords;
/// `None` for [`AliasStyle::None`].
pub fn make_alias(name: &str, style: AliasStyle, taken: &[String]) -> Option<String> {
    let base: String = match style {
        AliasStyle::None => return None,
        AliasStyle::FirstLetter => name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_lowercase().collect()).unwrap_or_else(|| "t".into()),
        AliasStyle::Initials => {
            let mut out = String::new();
            let mut prev: Option<char> = None;
            let chars: Vec<char> = name.chars().collect();
            for (i, &c) in chars.iter().enumerate() {
                let starts = match prev {
                    None => c.is_alphanumeric(),
                    Some(p) => {
                        c.is_alphanumeric()
                            && (!p.is_alphanumeric()
                                || (c.is_uppercase() && p.is_lowercase())
                                || (c.is_uppercase() && p.is_uppercase() && chars.get(i + 1).is_some_and(|n| n.is_lowercase()))
                                || (c.is_ascii_digit() && !p.is_ascii_digit()))
                    }
                };
                if starts {
                    out.extend(c.to_lowercase());
                }
                prev = Some(c);
            }
            if out.is_empty() { "t".into() } else { out }
        }
    };
    let ok = |a: &str| !taken.iter().any(|t| t.eq_ignore_ascii_case(a)) && !crate::lexer::is_keyword(a);
    if ok(&base) {
        return Some(base);
    }
    (2..100).map(|n| format!("{base}{n}")).find(|a| ok(a))
}

/// Result of [`complete`]: the items plus the byte range of `text` they replace.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Completions {
    /// Ranked items.
    pub items: Vec<CompletionItem>,
    /// Start of the word being completed.
    pub replace_start: usize,
    /// End of the word being completed (may extend past the cursor).
    pub replace_end: usize,
    /// Set when the cursor is at a value of a column whose values aren't in
    /// [`CompletionRequest::column_values`]: load them and ask again.
    pub value_column: Option<ValueColumn>,
}

/// Compute completions for the cursor position in `req`.
pub fn complete(req: &CompletionRequest) -> Completions {
    let text = req.text;
    let mut cursor = req.cursor.min(text.len());
    while !text.is_char_boundary(cursor) {
        cursor -= 1;
    }

    // --- word under the cursor -------------------------------------------------
    let bytes = text.as_bytes();
    let mut start = cursor;
    while start > 0 && is_word_byte(bytes[start - 1]) {
        start -= 1;
    }
    while !text.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = cursor;
    while end < bytes.len() && is_word_byte(bytes[end]) {
        end += 1;
    }
    while !text.is_char_boundary(end) {
        end += 1;
    }
    let mut prefix = text[start..cursor].to_string();
    // the user opened a bracket: it belongs to the word, and the completion keeps it
    let bracketed = start > 0 && bytes[start - 1] == b'[';
    if bracketed {
        start -= 1;
        if end < bytes.len() && bytes[end] == b']' {
            end += 1;
        }
    }
    let prefix_lower = prefix.to_lowercase();
    prefix = prefix_lower;

    // inside a comment: a `-- cobalt` directive's words, otherwise nothing
    let toks = tokenize_dialect(text, req.dialect);
    if let Some(c) = toks.iter().find(|t| matches!(t.kind, TokenKind::LineComment | TokenKind::BlockComment) && t.start < cursor && cursor <= t.end) {
        let line = &text[c.start..cursor];
        let found = if c.kind == TokenKind::LineComment { crate::directives::complete(line, &directive_columns(text, c.end, req)) } else { None };
        let Some((at, words)) = found else {
            return Completions { items: Vec::new(), replace_start: cursor, replace_end: cursor, value_column: None };
        };
        let start = c.start + at;
        let mut end = cursor;
        while end < bytes.len() && !bytes[end].is_ascii_whitespace() {
            end += 1;
        }
        let items = words.into_iter().enumerate().map(|(i, (label, insert, detail))| {
            let mut it = item(label, insert, CompletionKind::Directive, Some(detail.to_string()));
            it.score = 1000 - i as i32;
            it
        }).collect();
        return Completions { items, replace_start: start, replace_end: end, value_column: None };
    }

    // inside a string literal the "word" runs from the quote to the cursor
    let in_string = tokenize_dialect(text, req.dialect).into_iter().find(|t| t.kind == TokenKind::String && t.start < cursor && (cursor < t.end || !string_closed(t.text(text))));
    let ctx = Ctx::new(text, in_string.as_ref().map(|t| t.start).unwrap_or(start), req);

    // --- a value of a column: `col = |`, `col IN ('a', |`, inside `'…|'` ------------------
    let mut value_column = None;
    let target = if req.options.values { ctx.value_target() } else { None };
    if in_string.is_some() && target.is_none() {
        // nothing to offer inside a string that isn't a value
        return Completions { items: Vec::new(), replace_start: cursor, replace_end: cursor, value_column: None };
    }
    let mut values: Vec<CompletionItem> = Vec::new();
    // the names of a foreign key's values, by value: typing a name finds its id
    let mut named: std::collections::HashMap<String, String> = Default::default();
    if let Some((obj, col)) = &target {
        let names = req.catalog.filter(|_| req.options.fk_names).and_then(|cat| name_lookup(cat, obj, &col.name));
        let mut key = value_key(&obj.schema, &obj.name, &col.name);
        if names.is_some() {
            // values loaded with the names switched off have none
            key.push_str(" +names");
        }
        match req.column_values.and_then(|m| m.get(&key)) {
            Some(vals) => {
                named = vals.iter().filter_map(|(v, n)| Some((v.clone(), n.clone()?))).collect();
                values = vals.iter().map(|(v, name)| {
                    let mut it = item(v.clone(), literal(v, &col.sql_type, req.dialect), CompletionKind::Value, Some(name.clone().unwrap_or_else(|| format!("{} value", col.name))));
                    it.score = 0;
                    it
                }).collect();
            }
            None => value_column = Some(ValueColumn { key, object: obj.clone(), column: col.name.clone(), names }),
        }
        if let Some(t) = &in_string {
            // typed text after the quote filters; the whole literal is replaced
            let open = t.text(text).find('\'').map(|q| t.start + q + 1).unwrap_or(t.start);
            let typed = text[open.min(cursor)..cursor].to_lowercase();
            values.retain(|it| it.label.to_lowercase().starts_with(&typed) || named.get(&it.label).is_some_and(|n| name_matches(n, &typed)));
            for it in &mut values {
                it.score += it.kind.base_score();
            }
            let end = if string_closed(t.text(text)) { t.end } else { cursor.max(end) };
            values.truncate(if req.max_items > 0 { req.max_items } else { usize::MAX });
            return Completions { items: values, replace_start: t.start, replace_end: end, value_column };
        }
    }

    let mut items = ctx.gather(&prefix);
    if !req.options.uppercase_keywords {
        for it in items.iter_mut().filter(|i| matches!(i.kind, CompletionKind::Keyword | CompletionKind::Function | CompletionKind::Type)) {
            it.label = it.label.to_lowercase();
            it.insert = it.insert.to_lowercase();
        }
    }
    // --- filter, score, rank ------------------------------------------------------
    items.retain(|it| matches_prefix(&it.label, &prefix));
    for mut it in values {
        if !matches_prefix(&it.label, &prefix) {
            if !named.get(&it.label).is_some_and(|n| name_matches(n, &prefix)) {
                continue;
            }
            // what was typed may as well be the start of a column: those come first
            it.score -= 1000;
        }
        items.push(it);
    }
    for it in &mut items {
        it.score += it.kind.base_score();
        if !prefix.is_empty() {
            if it.label.starts_with(text[start..cursor].trim_start_matches('[')) {
                it.score += 5;
            }
            if it.label.eq_ignore_ascii_case(&prefix) {
                it.score += 10;
            }
        }
    }
    items.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase()))
            .then_with(|| a.label.cmp(&b.label))
    });
    items.dedup_by(|a, b| a.label == b.label && a.kind == b.kind && a.detail == b.detail);
    if req.max_items > 0 && items.len() > req.max_items {
        items.truncate(req.max_items);
    }
    if bracketed {
        // `[ord` + Orders → `[Orders]`, not `Orders` with the bracket eaten; names that are
        // already quoted, dotted or snippets are left as they are
        for it in &mut items {
            let plain = !it.insert.starts_with('[') && !it.insert.contains('.') && !it.insert.contains('$') && it.kind != CompletionKind::Snippet;
            if plain {
                it.insert = format!("[{}]", cobalt_core::bracket(&it.insert));
            }
        }
    }
    Completions { items, replace_start: start, replace_end: end, value_column }
}

/// True when a string token has its closing quote.
fn string_closed(tok: &str) -> bool {
    let body = tok.trim_start_matches(['N', 'n', 'E', 'e']);
    if body.len() < 2 || !body.starts_with('\'') || !body.ends_with('\'') {
        return false;
    }
    // an even number of quotes after the opener: `'it''s'` is closed, `'it''` isn't
    body[1..].matches('\'').count() % 2 == 1
}

/// `value` written as a literal for a column of `ty`: numbers and booleans bare, text quoted
/// (`N'…'` for Unicode columns in T-SQL).
pub fn literal(value: &str, ty: &cobalt_core::SqlType, dialect: Dialect) -> String {
    use cobalt_core::SqlType as T;
    let bare_number = (ty.is_numeric() || matches!(ty, T::Bit)) && value.parse::<f64>().is_ok();
    let bare_bool = matches!(ty, T::Bit) && matches!(value.to_ascii_lowercase().as_str(), "true" | "false") && dialect != Dialect::TSql;
    if bare_number || bare_bool {
        return value.to_string();
    }
    let quoted = format!("'{}'", value.replace('\'', "''"));
    let unicode = matches!(ty, T::NChar { .. } | T::NVarChar { .. } | T::NText);
    if dialect == Dialect::TSql && unicode {
        format!("N{quoted}")
    } else {
        quoted
    }
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'@' || b == b'#' || b == b'$' || b >= 0x80
}

/// True when `name`, or a word in it, starts with `typed` (lower case).
fn name_matches(name: &str, typed: &str) -> bool {
    let name = name.to_lowercase();
    name.match_indices(typed).any(|(i, _)| !name[..i].chars().next_back().is_some_and(char::is_alphanumeric))
}

fn matches_prefix(label: &str, prefix_lower: &str) -> bool {
    prefix_lower.is_empty() || label.to_lowercase().starts_with(prefix_lower)
}

/// Strip `[...]` / `"..."` and un-double the escaped closer.
fn unquote(s: &str) -> String {
    if s.len() >= 2 && s.starts_with('[') && s.ends_with(']') {
        s[1..s.len() - 1].replace("]]", "]")
    } else if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s[1..s.len() - 1].replace("\"\"", "\"")
    } else if let Some(rest) = s.strip_prefix('[') {
        rest.replace("]]", "]")
    } else {
        s.to_string()
    }
}

fn kind_for(obj: &ObjectRef) -> Option<CompletionKind> {
    Some(match obj.kind {
        ObjectKind::Table | ObjectKind::Synonym => CompletionKind::Table,
        ObjectKind::View => CompletionKind::View,
        ObjectKind::Procedure => CompletionKind::Procedure,
        ObjectKind::TableFunction => CompletionKind::TableFunction,
        ObjectKind::ScalarFunction | ObjectKind::AggregateFunction => CompletionKind::ScalarFunction,
        _ => return None,
    })
}

fn item(label: impl Into<String>, insert: impl Into<String>, kind: CompletionKind, detail: Option<String>) -> CompletionItem {
    CompletionItem { label: label.into(), insert: insert.into(), kind, detail, score: 0 }
}

/// Which object kinds an object-position context wants.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ObjectFilter {
    /// Tables, views, synonyms, table functions.
    TableSources,
    /// Tables and views only.
    TablesViews,
    /// Tables only.
    Tables,
    /// Views only.
    Views,
    /// Procedures.
    Procedures,
    /// Functions (scalar + table).
    Functions,
    /// Everything.
    Any,
}

impl ObjectFilter {
    fn accepts(self, kind: ObjectKind) -> bool {
        use ObjectKind::*;
        match self {
            ObjectFilter::TableSources => matches!(kind, Table | View | Synonym | TableFunction),
            ObjectFilter::TablesViews => matches!(kind, Table | View | Synonym),
            ObjectFilter::Tables => matches!(kind, Table | Synonym),
            ObjectFilter::Views => matches!(kind, View),
            ObjectFilter::Procedures => matches!(kind, Procedure),
            ObjectFilter::Functions => matches!(kind, ScalarFunction | TableFunction | AggregateFunction),
            ObjectFilter::Any => matches!(kind, Table | View | Synonym | TableFunction | ScalarFunction | AggregateFunction | Procedure),
        }
    }
}

/// A table source found in the current statement.
#[derive(Clone, Debug)]
struct TableRef {
    /// Name parts as written (unquoted); empty for derived tables.
    parts: Vec<String>,
    alias: Option<String>,
    /// Index into `catalog.objects` when resolved.
    object: Option<usize>,
    /// Column names known from the text (CTE / derived table select list).
    text_columns: Vec<String>,
}

impl TableRef {
    fn display(&self) -> String {
        if let Some(a) = &self.alias {
            a.clone()
        } else {
            self.parts.last().cloned().unwrap_or_else(|| "(derived)".into())
        }
    }
    fn matches_name(&self, q: &str) -> bool {
        self.alias.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(q))
            || (self.alias.is_none() && self.parts.last().is_some_and(|n| n.eq_ignore_ascii_case(q)))
    }
}

struct Ctx<'a> {
    text: &'a str,
    dialect: Dialect,
    tokens: Vec<Token>,
    /// Indices (into `tokens`) of significant tokens ending at or before the word.
    before: Vec<usize>,
    catalog: Option<&'a DatabaseCatalog>,
    databases: &'a [String],
    user_snippets: &'a [crate::snippets::UserSnippet],
    /// Absolute byte range of the current statement.
    stmt: (usize, usize),
    /// Absolute byte range of the current batch.
    batch: (usize, usize),
    cursor_paren_depth: usize,
    extra_functions: &'a [String],
    options: CompletionOptions,
}

impl<'a> Ctx<'a> {
    fn new(text: &'a str, word_start: usize, req: &CompletionRequest<'a>) -> Self {
        let tokens = tokenize_dialect(text, req.dialect);
        let before: Vec<usize> =
            (0..tokens.len()).filter(|&i| !tokens[i].kind.is_trivia() && tokens[i].end <= word_start).collect();

        let mut batch = (0, text.len());
        let mut stmt = (0, text.len());
        let batches = split_batches(text);
        if let Some(b) = batches.iter().rev().find(|b| b.start_offset <= word_start) {
            batch = (b.start_offset, b.start_offset + b.sql.len());
            let local = word_start.saturating_sub(b.start_offset).min(b.sql.len());
            match statement_at(&b.sql, local) {
                Some(s) => stmt = (b.start_offset + s.start, b.start_offset + s.end.max(local)),
                None => stmt = batch,
            }
        }
        // Cursor beyond the statement's last token still belongs to it.
        if stmt.1 < word_start {
            stmt.1 = word_start;
        }

        let mut depth = 0usize;
        for &i in &before {
            if tokens[i].start < stmt.0 {
                continue;
            }
            match tokens[i].text(text) {
                "(" => depth += 1,
                ")" => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
        Ctx { text,
            dialect: req.dialect, extra_functions: req.extra_functions, options: req.options, tokens, before, catalog: req.catalog, databases: req.databases, user_snippets: req.user_snippets, stmt, batch, cursor_paren_depth: depth }
    }

    fn tok(&self, i: usize) -> &Token {
        &self.tokens[i]
    }
    fn txt(&self, i: usize) -> &'a str {
        self.tokens[i].text(self.text)
    }
    fn up(&self, i: usize) -> String {
        self.txt(i).to_ascii_uppercase()
    }
    /// The n-th significant token before the word (0 = immediately before).
    fn prev(&self, n: usize) -> Option<usize> {
        self.before.len().checked_sub(n + 1).map(|k| self.before[k])
    }
    fn prev_is(&self, n: usize, word: &str) -> bool {
        self.prev(n).is_some_and(|i| self.up(i) == word)
    }
    fn prev_kind(&self, n: usize) -> Option<TokenKind> {
        self.prev(n).map(|i| self.tok(i).kind)
    }

    /// First keyword of the current statement, uppercased.
    fn stmt_kind(&self) -> String {
        self.tokens
            .iter()
            .find(|t| t.start >= self.stmt.0 && !t.kind.is_trivia())
            .map(|t| t.text(self.text).to_ascii_uppercase())
            .unwrap_or_default()
    }

    /// Second keyword of the current statement (e.g. `TABLE` in `CREATE TABLE`).
    fn stmt_second(&self) -> String {
        self.tokens
            .iter()
            .filter(|t| t.start >= self.stmt.0 && !t.kind.is_trivia())
            .nth(1)
            .map(|t| t.text(self.text).to_ascii_uppercase())
            .unwrap_or_default()
    }

    // ------------------------------------------------------------------ gather

    fn gather(&self, prefix: &str) -> Vec<CompletionItem> {
        if prefix.starts_with('@') {
            return self.variables();
        }
        if prefix.starts_with('#') {
            return self.temp_tables();
        }
        if self.prev_kind(0) == Some(TokenKind::Punct) && self.prev(0).is_some_and(|i| self.txt(i) == ".") {
            return self.qualified();
        }

        let p0 = self.prev(0);
        let Some(p0) = p0 else {
            return self.statement_start();
        };
        let t0 = self.up(p0);
        match self.tok(p0).kind {
            TokenKind::Keyword => match t0.as_str() {
                "FROM" | "JOIN" => {
                    let mut v = self.objects(ObjectFilter::TableSources);
                    if self.options.alias_on_table {
                        self.add_aliases(&mut v);
                    }
                    if t0 == "JOIN" {
                        v.extend(self.join_items());
                    }
                    v
                }
                "APPLY" | "USING" | "MERGE" => self.objects(ObjectFilter::TableSources),
                "ON" => {
                    let mut v = self.on_items();
                    v.extend(self.column_context());
                    v
                }
                "INTO" | "UPDATE" | "DELETE" => self.objects(ObjectFilter::TablesViews),
                "TABLE" if self.prev_is(1, "TRUNCATE") || self.prev_is(1, "ALTER") || self.prev_is(1, "DROP") => {
                    self.objects(ObjectFilter::Tables)
                }
                "VIEW" if self.prev_is(1, "ALTER") || self.prev_is(1, "DROP") => self.objects(ObjectFilter::Views),
                "PROCEDURE" | "PROC" if self.prev_is(1, "ALTER") || self.prev_is(1, "DROP") => {
                    self.objects(ObjectFilter::Procedures)
                }
                "FUNCTION" if self.prev_is(1, "ALTER") || self.prev_is(1, "DROP") => self.objects(ObjectFilter::Functions),
                "EXEC" | "EXECUTE" => self.objects(ObjectFilter::Procedures),
                "USE" => self.databases(),
                "AS" if self.in_cast_paren() => self.types(),
                "AS" if self.prev_kind(1).is_some_and(|k| k.is_name() || k == TokenKind::Punct) => {
                    // alias position or `CREATE VIEW v AS` — keywords are all we can offer.
                    self.keywords(false)
                }
                "GO" => self.statement_start(),
                "SELECT" | "WHERE" | "AND" | "OR" | "BY" | "HAVING" | "WHEN" | "THEN" | "ELSE" | "CASE"
                | "DISTINCT" | "TOP" | "NOT" | "IN" | "LIKE" | "BETWEEN" | "RETURN" | "PRINT" | "VALUES" | "IS"
                | "ALL" | "ANY" | "SOME" | "EXISTS" | "OVER" | "PARTITION" | "ORDER" | "GROUP" | "OUTPUT"
                | "MATCHED" | "COALESCE" | "IIF" => {
                    if matches!(t0.as_str(), "ORDER" | "GROUP" | "PARTITION" | "OUTPUT" | "MATCHED" | "EXISTS" | "IS" | "NOT" | "OVER") {
                        // Mostly keywords follow (`BY`, `NULL`, `(`), but columns are still plausible.
                        let mut v = self.keywords(false);
                        v.extend(self.columns());
                        v
                    } else {
                        self.column_context()
                    }
                }
                "SET" => {
                    if self.stmt_kind() == "UPDATE" || !self.table_refs().is_empty() {
                        self.column_context()
                    } else {
                        let mut v = self.keywords(false);
                        v.extend(self.variables());
                        v
                    }
                }
                "DECLARE" => self.variables(),
                _ => self.keywords(false),
            },
            TokenKind::Function => self.keywords(false),
            TokenKind::Punct => match self.txt(p0) {
                "(" => {
                    if self.prev(1).is_some_and(|i| {
                        self.tok(i).kind == TokenKind::Function && matches!(self.up(i).as_str(), "CONVERT" | "TRY_CONVERT")
                    }) {
                        self.types()
                    } else if self.stmt_kind() == "DECLARE" || (self.prev_kind(1) == Some(TokenKind::Type)) {
                        // `DECLARE @x varchar(` — nothing useful.
                        Vec::new()
                    } else {
                        self.column_context()
                    }
                }
                "," => {
                    if self.in_column_definition_list() {
                        // `CREATE TABLE t (a int, |` — next is a column name.
                        Vec::new()
                    } else if self.stmt_kind() == "DECLARE" {
                        self.variables()
                    } else {
                        self.column_context()
                    }
                }
                ";" => self.statement_start(),
                _ => self.keywords(false),
            },
            TokenKind::Operator => self.column_context(),
            TokenKind::Variable => {
                if self.prev_is(1, "DECLARE")
                    || (matches!(self.stmt_kind().as_str(), "DECLARE" | "CREATE" | "ALTER")
                        && self.prev(1).is_some_and(|i| matches!(self.txt(i), "," | "(") || self.up(i) == "DECLARE"))
                    || self.prev(1).is_none()
                {
                    self.types()
                } else {
                    // `WHERE x = @p |`, `OPEN @cur |` … — keywords follow.
                    self.keywords(false)
                }
            }
            TokenKind::Type => {
                // `DECLARE @x int |` / `CAST(x AS int |` → keywords such as `=`, `NULL`, `)`.
                self.keywords(false)
            }
            TokenKind::Identifier | TokenKind::BracketedIdentifier | TokenKind::QuotedIdentifier | TokenKind::TempTable => {
                if self.in_column_definition_list()
                    || self.prev_is(1, "ADD")
                    || self.prev_is(1, "COLUMN")
                    || (self.stmt_kind() == "CREATE" && self.stmt_second() == "TYPE")
                {
                    self.types()
                } else {
                    self.keywords(false)
                }
            }
            _ => self.keywords(false),
        }
    }

    /// True inside the parenthesised column list of `CREATE TABLE … (` / `DECLARE @t TABLE (`.
    fn in_column_definition_list(&self) -> bool {
        if self.cursor_paren_depth == 0 {
            return false;
        }
        let kind = self.stmt_kind();
        let second = self.stmt_second();
        (kind == "CREATE" && second == "TABLE")
            || (kind == "DECLARE" && self.stmt_tokens().any(|i| self.up(i) == "TABLE"))
            || (kind == "ALTER" && second == "TABLE" && self.stmt_tokens().any(|i| self.up(i) == "ADD"))
    }

    /// Significant token indices inside the current statement, before the word.
    fn stmt_tokens(&self) -> impl Iterator<Item = usize> + '_ {
        self.before.iter().copied().filter(move |&i| self.tok(i).start >= self.stmt.0)
    }

    /// `CAST(expr AS |` / `TRY_CAST(expr AS |`.
    fn in_cast_paren(&self) -> bool {
        let mut depth = 0usize;
        for &i in self.before.iter().rev() {
            match self.txt(i) {
                ")" => depth += 1,
                "(" => {
                    if depth == 0 {
                        // token before this paren
                        let pos = self.before.iter().position(|&k| k == i).unwrap_or(0);
                        return pos > 0 && {
                            let f = self.before[pos - 1];
                            self.tok(f).kind == TokenKind::Function && matches!(self.up(f).as_str(), "CAST" | "TRY_CAST")
                        };
                    }
                    depth -= 1;
                }
                _ => {}
            }
        }
        false
    }

    // ---------------------------------------------------------------- sources

    // ------------------------------------------------------------ values

    /// The column whose value goes at the cursor: `col = |` (any comparison), `col LIKE |`,
    /// `col [NOT] IN (… |`. Only catalog tables, and only types whose values read as text.
    fn value_target(&self) -> Option<(ObjectRef, ColumnInfo)> {
        let cat = self.catalog?;
        let p0 = self.prev(0)?;
        let t0 = self.txt(p0);
        let mut n = match (self.tok(p0).kind, t0) {
            (TokenKind::Operator, "=" | "<>" | "!=" | "<" | ">" | "<=" | ">=") => 1,
            (TokenKind::Keyword, _) if self.up(p0) == "LIKE" => 1,
            (TokenKind::Punct, "(") => 1,
            (TokenKind::Punct, ",") => {
                // back over the literals already in the list to its `(`
                let mut m = 1;
                loop {
                    let i = self.prev(m)?;
                    match (self.tok(i).kind, self.txt(i)) {
                        (TokenKind::String | TokenKind::Number, _) | (TokenKind::Punct, ",") => m += 1,
                        (TokenKind::Keyword, _) if self.up(i) == "NULL" => m += 1,
                        (TokenKind::Punct, "(") => break m + 1,
                        _ => return None,
                    }
                }
            }
            _ => return None,
        };
        if t0 == "(" || t0 == "," {
            // the list must follow IN
            if !self.prev_is(n, "IN") {
                return None;
            }
            n += 1;
        }
        if self.prev_is(n, "NOT") {
            n += 1;
        }
        let ci = self.prev(n)?;
        if !(self.tok(ci).kind.is_name() || self.tok(ci).kind == TokenKind::Keyword) {
            return None;
        }
        let col = unquote(self.txt(ci));
        let qual = if self.prev(n + 1).is_some_and(|d| self.txt(d) == ".") { self.prev(n + 2).map(|q| unquote(self.txt(q))) } else { None };
        let refs = self.table_refs();
        let find_col = |r: &TableRef| -> Option<(ObjectRef, ColumnInfo)> {
            let o = &cat.objects[r.object?];
            let c = cat.columns.get(&o.object_id?)?.iter().find(|c| c.name.eq_ignore_ascii_case(&col))?;
            Some((o.clone(), c.clone()))
        };
        let found = match &qual {
            Some(q) => refs.iter().filter(|r| r.matches_name(q) || r.parts.last().is_some_and(|p| p.eq_ignore_ascii_case(q))).find_map(find_col),
            None => refs.iter().find_map(find_col),
        }?;
        let t = &found.1.sql_type;
        if t.is_binary() || matches!(t, cobalt_core::SqlType::Xml | cobalt_core::SqlType::Geography | cobalt_core::SqlType::Geometry | cobalt_core::SqlType::HierarchyId | cobalt_core::SqlType::Vector { .. } | cobalt_core::SqlType::SqlVariant | cobalt_core::SqlType::Image) {
            return None;
        }
        Some(found)
    }

    // ------------------------------------------------------------ joins

    /// The significant tokens of the current statement.
    fn stmt_sig(&self) -> Vec<usize> {
        (0..self.tokens.len())
            .filter(|&i| {
                let t = self.tok(i);
                !t.kind.is_trivia() && t.start >= self.stmt.0 && t.end <= self.stmt.1
            })
            .collect()
    }

    /// How columns of `r` are written: its alias, else its name.
    fn qualifier(&self, r: &TableRef) -> String {
        match &r.alias {
            Some(a) => self.q(a),
            None => self.q(r.parts.last().map(String::as_str).unwrap_or("")),
        }
    }

    /// Aliases and bare names already used in the statement (a new alias avoids them).
    fn taken_names(&self, refs: &[TableRef]) -> Vec<String> {
        refs.iter().flat_map(|r| r.alias.iter().chain(r.parts.last())).cloned().collect()
    }

    /// Table and view items picked after FROM / JOIN get an alias (`alias_on_table`).
    fn add_aliases(&self, items: &mut [CompletionItem]) {
        let refs = self.table_refs();
        let taken = self.taken_names(&refs);
        for it in items.iter_mut().filter(|it| matches!(it.kind, CompletionKind::Table | CompletionKind::View) && !it.label.starts_with('#')) {
            if let Some(a) = make_alias(&it.label, self.options.alias_style, &taken) {
                it.insert = format!("{} {}", it.insert, self.q(&a));
            }
        }
    }

    /// After `JOIN`: every table a foreign key links to a table already in the statement, as a
    /// whole join (`Customers c ON c.CustomerId = o.CustomerId`), both directions.
    fn join_items(&self) -> Vec<CompletionItem> {
        let Some(cat) = self.catalog else { return Vec::new() };
        if !self.options.joins || cat.foreign_keys.is_empty() {
            return Vec::new();
        }
        let refs = self.table_refs();
        let taken = self.taken_names(&refs);
        let mut v = Vec::new();
        for r in &refs {
            let Some(idx) = r.object else { continue };
            let here = &cat.objects[idx];
            let old_q = self.qualifier(r);
            for fk in &cat.foreign_keys {
                for (t_schema, t_name, here_cols, t_cols) in fk_ends(fk, here) {
                    let Some(t) = cat.objects.iter().find(|o| matches!(o.kind, ObjectKind::Table | ObjectKind::View | ObjectKind::Synonym) && same_table(o, t_schema, t_name)) else { continue };
                    let alias = make_alias(&t.name, self.options.alias_style, &taken);
                    let new_q = alias.as_deref().map(|a| self.q(a)).unwrap_or_else(|| self.q(&t.name));
                    let cond = self.condition(&new_q, t_cols, &old_q, here_cols);
                    let on = if self.options.uppercase_keywords { "ON" } else { "on" };
                    let head = match &alias {
                        Some(a) => format!("{} {}", qualified_insert(t, self.dialect), self.q(a)),
                        None => qualified_insert(t, self.dialect),
                    };
                    let label = match &alias {
                        Some(a) => format!("{} {} {on} {cond}", t.name, self.q(a)),
                        None => format!("{} {on} {cond}", t.name),
                    };
                    v.push(item(label, format!("{head} {on} {cond}"), CompletionKind::Join, Some(format!("Join · {}", fk.name))));
                }
            }
        }
        v
    }

    /// After `JOIN t a ON`: the conditions of the foreign keys between `t` and the tables
    /// already in the statement.
    fn on_items(&self) -> Vec<CompletionItem> {
        let Some(cat) = self.catalog else { return Vec::new() };
        if !self.options.joins || cat.foreign_keys.is_empty() {
            return Vec::new();
        }
        // the JOIN this ON belongs to: a few tokens back, before any other clause
        let mut join_at = None;
        for n in 1..12 {
            let Some(i) = self.prev(n) else { break };
            match self.up(i).as_str() {
                "JOIN" => {
                    join_at = Some(i);
                    break;
                }
                "ON" | "WHERE" | "FROM" | "SELECT" | "SET" | "USING" => break,
                _ => {}
            }
        }
        let Some(j) = join_at else { return Vec::new() };
        let sig = self.stmt_sig();
        let Some(pos) = sig.iter().position(|&x| x == j) else { return Vec::new() };
        let mut k = pos + 1;
        let Some(new) = self.parse_source(&sig, &mut k, &[]) else { return Vec::new() };
        let Some(nidx) = new.object else { return Vec::new() };
        let here = &cat.objects[nidx];
        let new_q = self.qualifier(&new);
        let mut v = Vec::new();
        for r in self.table_refs().iter().filter(|r| r.object.is_some() && !(r.alias == new.alias && r.parts == new.parts)) {
            let other = &cat.objects[r.object.unwrap_or_default()];
            let old_q = self.qualifier(r);
            for fk in &cat.foreign_keys {
                for (t_schema, t_name, here_cols, t_cols) in fk_ends(fk, here) {
                    if same_table(other, t_schema, t_name) {
                        let cond = self.condition(&new_q, here_cols, &old_q, t_cols);
                        v.push(item(cond.clone(), cond, CompletionKind::Join, Some(format!("Foreign key {}", fk.name))));
                    }
                }
            }
        }
        v
    }

    /// `a.x = b.y AND a.z = b.w`.
    fn condition(&self, a: &str, a_cols: &[String], b: &str, b_cols: &[String]) -> String {
        a_cols.iter().zip(b_cols).map(|(x, y)| format!("{a}.{} = {b}.{}", self.q(x), self.q(y))).collect::<Vec<_>>().join(if self.options.uppercase_keywords { " AND " } else { " and " })
    }

    fn statement_start(&self) -> Vec<CompletionItem> {
        self.keywords(true)
    }

    /// Quote a name the way the dialect wants it, only when it needs quoting.
    fn q(&self, name: &str) -> String {
        quote_for(name, self.dialect)
    }

    fn keywords(&self, with_snippets: bool) -> Vec<CompletionItem> {
        let mut v: Vec<CompletionItem> = KEYWORDS.iter().map(|k| item(*k, *k, CompletionKind::Keyword, None)).collect();
        if self.dialect.is_sparkish() {
            v.extend(SPARK_KEYWORDS.iter().map(|k| item(*k, *k, CompletionKind::Keyword, None)));
        }
        if self.dialect == Dialect::Sqlite {
            v.extend(crate::lexer::SQLITE_KEYWORDS.iter().map(|k| item(*k, *k, CompletionKind::Keyword, None)));
        }
        if self.dialect == Dialect::DuckDb {
            v.extend(crate::lexer::SQLITE_KEYWORDS.iter().chain(crate::lexer::DUCKDB_KEYWORDS.iter()).map(|k| item(*k, *k, CompletionKind::Keyword, None)));
        }
        if self.dialect == Dialect::Postgres {
            v.extend(crate::lexer::POSTGRES_KEYWORDS.iter().map(|k| item(*k, *k, CompletionKind::Keyword, None)));
        }
        v.extend(self.functions());
        if with_snippets {
            v.extend(SNIPPETS.iter().map(|s| item(s.prefix, s.body, CompletionKind::Snippet, Some(s.label.to_string()))));
            v.extend(self.user_snippets.iter().map(|s| item(s.prefix.clone(), s.body.clone(), CompletionKind::Snippet, Some(if s.label.is_empty() { "Snippet".to_string() } else { s.label.clone() }))));
        }
        v
    }

    fn functions(&self) -> Vec<CompletionItem> {
        // SQLite has its own function list; the shared one is T-SQL's
        let mut v: Vec<CompletionItem> = if matches!(self.dialect, Dialect::Sqlite | Dialect::DuckDb | Dialect::Postgres) { Vec::new() } else { FUNCTIONS.iter().filter(|f| !f.starts_with('@')).map(|f| item(*f, *f, CompletionKind::Function, Some("Function".into()))).collect() };
        if self.dialect == Dialect::DuckDb {
            v.extend(crate::lexer::DUCKDB_FUNCTIONS.iter().map(|f| item(*f, *f, CompletionKind::Function, Some("Function".into()))));
        }
        if self.dialect == Dialect::Postgres {
            v.extend(crate::lexer::POSTGRES_FUNCTIONS.iter().map(|f| item(*f, *f, CompletionKind::Function, Some("Function".into()))));
        }
        if self.dialect == Dialect::Spark {
            v.extend(SPARK_FUNCTIONS.iter().map(|f| item(*f, *f, CompletionKind::Function, Some("Function".into()))));
        }
        if self.dialect == Dialect::Sqlite {
            v.extend(crate::lexer::SQLITE_FUNCTIONS.iter().map(|f| item(*f, *f, CompletionKind::Function, Some("Function".into()))));
        }
        if self.dialect == Dialect::Local {
            v.extend(self.extra_functions.iter().map(|f| item(f.clone(), f.clone(), CompletionKind::Function, Some("Function".into()))));
        }
        v
    }

    fn types(&self) -> Vec<CompletionItem> {
        let mut v: Vec<CompletionItem> = TYPES.iter().map(|t| item(*t, *t, CompletionKind::Type, Some("Type".into()))).collect();
        if let Some(cat) = self.catalog {
            for o in cat.objects.iter().filter(|o| o.kind == ObjectKind::TableType) {
                v.push(item(o.name.clone(), qualified_insert(o, self.dialect), CompletionKind::Type, Some(o.kind.label().to_string())));
            }
        }
        v
    }

    fn databases(&self) -> Vec<CompletionItem> {
        self.databases
            .iter()
            .map(|d| item(d.clone(), self.q(d), CompletionKind::Database, Some("Database".into())))
            .collect()
    }

    fn objects(&self, filter: ObjectFilter) -> Vec<CompletionItem> {
        let mut v = Vec::new();
        if let Some(cat) = self.catalog {
            for s in &cat.schemas {
                v.push(item(s.clone(), self.q(s), CompletionKind::Schema, Some("Schema".into())));
            }
            for o in cat.objects.iter().filter(|o| filter.accepts(o.kind)) {
                if let Some(kind) = kind_for(o) {
                    v.push(item(o.name.clone(), qualified_insert(o, self.dialect), kind, Some(object_detail(o))));
                }
            }
        }
        if matches!(filter, ObjectFilter::TableSources | ObjectFilter::TablesViews | ObjectFilter::Tables) {
            v.extend(self.temp_tables());
            // CTE names declared in this statement.
            for r in self.table_refs().iter().filter(|r| r.object.is_none() && r.parts.len() == 1 && !r.text_columns.is_empty()) {
                v.push(item(r.parts[0].clone(), self.q(&r.parts[0]), CompletionKind::Table, Some("Common Table Expression".into())));
            }
        }
        v
    }

    fn temp_tables(&self) -> Vec<CompletionItem> {
        let mut names: Vec<&str> = self
            .tokens
            .iter()
            .filter(|t| t.kind == TokenKind::TempTable && t.len() > 1)
            .map(|t| t.text(self.text))
            .collect();
        names.sort_unstable_by_key(|n| n.to_ascii_lowercase());
        names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        names.into_iter().map(|n| item(n, n, CompletionKind::Table, Some("Temporary table".into()))).collect()
    }

    /// Variables declared in the current batch (plus `@@` system values).
    fn variables(&self) -> Vec<CompletionItem> {
        let sig: Vec<usize> = (0..self.tokens.len())
            .filter(|&i| !self.tokens[i].kind.is_trivia() && self.tok(i).start >= self.batch.0 && self.tok(i).end <= self.batch.1)
            .collect();
        let mut v: Vec<CompletionItem> = Vec::new();
        for (k, &i) in sig.iter().enumerate() {
            let t = self.tok(i);
            if t.kind != TokenKind::Variable || t.len() < 2 || self.txt(i).starts_with("@@") {
                continue;
            }
            let next = sig.get(k + 1).copied();
            let prev = k.checked_sub(1).map(|p| sig[p]);
            let declared = next.is_some_and(|n| {
                self.tok(n).kind == TokenKind::Type || matches!(self.up(n).as_str(), "TABLE" | "CURSOR" | "AS")
            }) || prev.is_some_and(|p| self.up(p) == "DECLARE" || (self.txt(p) == "," && next.is_some_and(|n| self.tok(n).kind.is_name())));
            if !declared {
                continue;
            }
            let name = self.txt(i);
            if v.iter().any(|it| it.label.eq_ignore_ascii_case(name)) {
                continue;
            }
            let mut detail = next.map(|n| self.txt(n).to_string()).unwrap_or_default();
            if let Some(n) = next {
                if sig.get(k + 2).is_some_and(|&p| self.txt(p) == "(") && self.tok(n).kind == TokenKind::Type {
                    // include `(len)` / `(p, s)`
                    let close = sig[k + 2..].iter().position(|&q| self.txt(q) == ")").map(|off| sig[k + 2 + off]);
                    if let Some(c) = close {
                        detail = self.text[self.tok(n).start..self.tok(c).end].to_string();
                    }
                }
            }
            let mut it = item(name, name, CompletionKind::Variable, Some(detail));
            it.score = 5; // declared variables rank above `@@` system values
            v.push(it);
        }
        v.extend(SYSTEM_VARIABLES.iter().map(|s| item(*s, *s, CompletionKind::Variable, Some("System".into()))));
        v
    }

    fn column_context(&self) -> Vec<CompletionItem> {
        let mut v = self.columns();
        for r in self.table_refs() {
            if let Some(a) = &r.alias {
                v.push(item(a.clone(), self.q(a), CompletionKind::Alias, Some(format!("Alias for {}", r.parts.join(".")))));
            } else if let Some(n) = r.parts.last() {
                v.push(item(n.clone(), self.q(n), CompletionKind::Alias, Some("Table".into())));
            }
        }
        v.extend(self.variables().into_iter().filter(|it| !it.label.starts_with("@@")));
        v.extend(self.keywords(false));
        v
    }

    /// Columns of every table in the current statement, labelled with their source.
    fn columns(&self) -> Vec<CompletionItem> {
        let refs = self.table_refs();
        let multi = refs.len() > 1;
        let mut v = Vec::new();
        for r in &refs {
            let src = r.display();
            for (name, detail) in self.columns_of(r) {
                let d = if multi { format!("{detail} · {src}") } else { detail };
                v.push(item(name.clone(), self.q(&name), CompletionKind::Column, Some(d)));
            }
        }
        v
    }

    fn columns_of(&self, r: &TableRef) -> Vec<(String, String)> {
        if let (Some(cat), Some(idx)) = (self.catalog, r.object) {
            let obj = &cat.objects[idx];
            if let Some(cols) = obj.object_id.and_then(|id| cat.columns.get(&id)) {
                return cols.iter().map(|c: &ColumnInfo| (c.name.clone(), c.type_label())).collect();
            }
            return Vec::new();
        }
        r.text_columns.iter().map(|c| (c.clone(), "Column".to_string())).collect()
    }

    /// `something.` — columns of an alias/table, or objects of a schema.
    fn qualified(&self) -> Vec<CompletionItem> {
        // Collect the qualifier chain: name (. name)* ending with the `.` before the word.
        let mut parts: Vec<String> = Vec::new();
        let mut n = 1; // prev(0) is the '.'
        while let Some(i) = self.prev(n) {
            let k = self.tok(i).kind;
            if k.is_name() || k == TokenKind::TempTable || k == TokenKind::Variable || k == TokenKind::Keyword || k == TokenKind::Type {
                parts.push(unquote(self.txt(i)));
            } else {
                break;
            }
            if self.prev(n + 1).is_some_and(|d| self.txt(d) == ".") {
                n += 2;
            } else {
                break;
            }
        }
        parts.reverse();
        if parts.is_empty() {
            return Vec::new();
        }
        // The keyword that opened this object position (if any), to pick a filter.
        let keyword_before = self.prev(parts.len() * 2).map(|i| self.up(i)).unwrap_or_default();
        let filter = match keyword_before.as_str() {
            "FROM" | "JOIN" | "APPLY" | "USING" | "MERGE" => ObjectFilter::TableSources,
            "INTO" | "UPDATE" | "DELETE" | "TABLE" => ObjectFilter::TablesViews,
            "EXEC" | "EXECUTE" => ObjectFilter::Procedures,
            _ => ObjectFilter::Any,
        };
        let refs = self.table_refs();

        match parts.len() {
            1 => {
                let q = &parts[0];
                // An alias always wins; an unaliased table name only if we know its columns
                // (otherwise `sales.` in `FROM sales.` must still list the schema's objects).
                if let Some(r) = refs
                    .iter()
                    .find(|r| r.matches_name(q) && (r.alias.is_some() || r.object.is_some() || !r.text_columns.is_empty()))
                {
                    return self.columns_of_ref(r);
                }
                let mut v = Vec::new();
                if let Some(cat) = self.catalog {
                    if cat.schemas.iter().any(|s| s.eq_ignore_ascii_case(q)) {
                        v.extend(self.schema_objects(q, filter));
                    }
                    if v.is_empty() {
                        if let Some(idx) = cat.objects.iter().position(|o| o.name.eq_ignore_ascii_case(q)) {
                            let r = TableRef { parts: vec![q.clone()], alias: None, object: Some(idx), text_columns: vec![] };
                            v.extend(self.columns_of_ref(&r));
                        }
                    }
                    if v.is_empty() && (cat.database.eq_ignore_ascii_case(q) || self.databases.iter().any(|d| d.eq_ignore_ascii_case(q))) {
                        v.extend(cat.schemas.iter().map(|s| item(s.clone(), self.q(s), CompletionKind::Schema, Some("Schema".into()))));
                    }
                }
                v
            }
            2 => {
                let mut v = Vec::new();
                if let Some(cat) = self.catalog {
                    if let Some(idx) = cat.objects.iter().position(|o| o.schema.eq_ignore_ascii_case(&parts[0]) && o.name.eq_ignore_ascii_case(&parts[1])) {
                        let r = TableRef { parts: parts.clone(), alias: None, object: Some(idx), text_columns: vec![] };
                        v.extend(self.columns_of_ref(&r));
                    } else if cat.schemas.iter().any(|s| s.eq_ignore_ascii_case(&parts[1])) {
                        v.extend(self.schema_objects(&parts[1], filter));
                    }
                }
                v
            }
            _ => {
                let mut v = Vec::new();
                if let Some(cat) = self.catalog {
                    let (s, t) = (&parts[parts.len() - 2], &parts[parts.len() - 1]);
                    if let Some(idx) = cat.objects.iter().position(|o| o.schema.eq_ignore_ascii_case(s) && o.name.eq_ignore_ascii_case(t)) {
                        let r = TableRef { parts: parts.clone(), alias: None, object: Some(idx), text_columns: vec![] };
                        v.extend(self.columns_of_ref(&r));
                    }
                }
                v
            }
        }
    }

    fn columns_of_ref(&self, r: &TableRef) -> Vec<CompletionItem> {
        self.columns_of(r)
            .into_iter()
            .map(|(name, detail)| item(name.clone(), self.q(&name), CompletionKind::Column, Some(detail)))
            .collect()
    }

    fn schema_objects(&self, schema: &str, filter: ObjectFilter) -> Vec<CompletionItem> {
        let Some(cat) = self.catalog else { return Vec::new() };
        cat.objects
            .iter()
            .filter(|o| o.schema.eq_ignore_ascii_case(schema) && filter.accepts(o.kind))
            .filter_map(|o| kind_for(o).map(|k| item(o.name.clone(), self.q(&o.name), k, Some(object_detail(o)))))
            .collect()
    }

    // ------------------------------------------------------------ table refs

    /// Scan the current statement for table sources and CTEs.
    fn table_refs(&self) -> Vec<TableRef> {
        let sig: Vec<usize> = (0..self.tokens.len())
            .filter(|&i| {
                let t = self.tok(i);
                !t.kind.is_trivia() && t.start >= self.stmt.0 && t.end <= self.stmt.1
            })
            .collect();
        let mut refs: Vec<TableRef> = Vec::new();
        let mut k = 0;
        // CTE chain at the start of the statement.
        if sig.first().is_some_and(|&i| self.up(i) == "WITH") {
            k = 1;
            while let Some(&name_i) = sig.get(k) {
                if !(self.tok(name_i).kind.is_name() || self.tok(name_i).kind == TokenKind::Keyword) {
                    break;
                }
                let name = unquote(self.txt(name_i));
                k += 1;
                let mut cols: Vec<String> = Vec::new();
                if sig.get(k).is_some_and(|&i| self.txt(i) == "(") {
                    let close = self.matching_paren(&sig, k);
                    cols = sig[k + 1..close.min(sig.len())]
                        .iter()
                        .filter(|&&i| self.tok(i).kind.is_name())
                        .map(|&i| unquote(self.txt(i)))
                        .collect();
                    k = close + 1;
                }
                if sig.get(k).is_some_and(|&i| self.up(i) == "AS") {
                    k += 1;
                }
                if sig.get(k).is_some_and(|&i| self.txt(i) == "(") {
                    let close = self.matching_paren(&sig, k);
                    if cols.is_empty() {
                        cols = self.select_list_columns(&sig[k + 1..close.min(sig.len())]);
                    }
                    k = close + 1;
                }
                refs.push(TableRef { parts: vec![name], alias: None, object: None, text_columns: cols });
                if sig.get(k).is_some_and(|&i| self.txt(i) == ",") {
                    k += 1;
                } else {
                    break;
                }
            }
        }

        let ctes: Vec<TableRef> = refs.clone();
        while k < sig.len() {
            let i = sig[k];
            if self.tok(i).kind == TokenKind::Keyword && matches!(self.up(i).as_str(), "FROM" | "JOIN" | "INTO" | "UPDATE" | "APPLY" | "USING" | "MERGE") {
                let allow_comma = matches!(self.up(i).as_str(), "FROM" | "UPDATE");
                k += 1;
                while let Some(r) = self.parse_source(&sig, &mut k, &ctes) {
                    refs.push(r);
                    if allow_comma && sig.get(k).is_some_and(|&c| self.txt(c) == ",") {
                        k += 1;
                    } else {
                        break;
                    }
                }
            } else {
                k += 1;
            }
        }
        refs
    }

    /// Index (into `sig`) of the `)` matching the `(` at `sig[open]`; `sig.len()` if unbalanced.
    fn matching_paren(&self, sig: &[usize], open: usize) -> usize {
        let mut depth = 0usize;
        for (off, &i) in sig[open..].iter().enumerate() {
            match self.txt(i) {
                "(" => depth += 1,
                ")" => {
                    depth -= 1;
                    if depth == 0 {
                        return open + off;
                    }
                }
                _ => {}
            }
        }
        sig.len()
    }

    /// Parse one table source at `sig[*k]`; advances `*k`.
    fn parse_source(&self, sig: &[usize], k: &mut usize, ctes: &[TableRef]) -> Option<TableRef> {
        let &i = sig.get(*k)?;
        let mut parts: Vec<String> = Vec::new();
        let mut text_columns = Vec::new();
        if self.txt(i) == "(" {
            let close = self.matching_paren(sig, *k);
            text_columns = self.select_list_columns(&sig[*k + 1..close.min(sig.len())]);
            *k = close + 1;
        } else {
            // name (. name)*, allowing empty middle parts (`db..t`).
            while let Some(&j) = sig.get(*k) {
                let kind = self.tok(j).kind;
                if kind.is_name() || kind == TokenKind::TempTable || kind == TokenKind::Variable || kind == TokenKind::Type {
                    parts.push(unquote(self.txt(j)));
                    *k += 1;
                } else if self.txt(j) == "." && !parts.is_empty() {
                    // `a..b`
                    parts.push(String::new());
                } else {
                    break;
                }
                if sig.get(*k).is_some_and(|&d| self.txt(d) == ".") {
                    *k += 1;
                    continue;
                }
                break;
            }
            if parts.is_empty() {
                return None;
            }
            // table-valued function call
            if sig.get(*k).is_some_and(|&p| self.txt(p) == "(") {
                let close = self.matching_paren(sig, *k);
                *k = close + 1;
            }
        }
        // optional AS alias
        if sig.get(*k).is_some_and(|&a| self.up(a) == "AS") {
            *k += 1;
        }
        let mut alias = None;
        if let Some(&a) = sig.get(*k) {
            if self.tok(a).kind.is_name() {
                alias = Some(unquote(self.txt(a)));
                *k += 1;
            }
        }
        // table hints
        if sig.get(*k).is_some_and(|&w| self.up(w) == "WITH") && sig.get(*k + 1).is_some_and(|&p| self.txt(p) == "(") {
            let close = self.matching_paren(sig, *k + 1);
            *k = close + 1;
        }
        let object = self.resolve(&parts);
        if object.is_none() && parts.len() == 1 {
            if let Some(c) = ctes.iter().find(|c| c.parts[0].eq_ignore_ascii_case(&parts[0])) {
                text_columns = c.text_columns.clone();
            }
        }
        Some(TableRef { parts, alias, object, text_columns })
    }

    fn resolve(&self, parts: &[String]) -> Option<usize> {
        let cat = self.catalog?;
        let (schema, name) = match parts {
            [n] => (None, n.as_str()),
            [s, n] => (Some(s.as_str()).filter(|s| !s.is_empty()), n.as_str()),
            [.., s, n] => (Some(s.as_str()).filter(|s| !s.is_empty()), n.as_str()),
            [] => return None,
        };
        let found = cat.find(schema, name)?;
        cat.objects.iter().position(|o| std::ptr::eq(o, found))
    }

    /// Column names produced by a `SELECT` list (used for CTEs and derived tables).
    fn select_list_columns(&self, body: &[usize]) -> Vec<String> {
        let mut out = Vec::new();
        let Some(sel) = body.iter().position(|&i| self.up(i) == "SELECT") else { return out };
        let mut k = sel + 1;
        // skip DISTINCT / TOP (n) / TOP n
        while let Some(&i) = body.get(k) {
            match self.up(i).as_str() {
                "DISTINCT" | "ALL" => k += 1,
                "TOP" => {
                    k += 1;
                    if body.get(k).is_some_and(|&p| self.txt(p) == "(") {
                        k = self.matching_paren(body, k) + 1;
                    } else {
                        k += 1;
                    }
                }
                _ => break,
            }
        }
        let mut depth = 0usize;
        let mut item_tokens: Vec<usize> = Vec::new();
        let finish = |item_tokens: &mut Vec<usize>, out: &mut Vec<String>| {
            if let Some(&last) = item_tokens.last() {
                let t = self.tok(last);
                if t.kind.is_name() {
                    out.push(unquote(self.txt(last)));
                } else if self.txt(last) == "*" {
                    // `t.*` / `*` — unknown columns
                }
            }
            item_tokens.clear();
        };
        while let Some(&i) = body.get(k) {
            let text = self.txt(i);
            if depth == 0 && (text == "," ) {
                finish(&mut item_tokens, &mut out);
            } else if depth == 0 && matches!(self.up(i).as_str(), "FROM" | "INTO") {
                break;
            } else {
                match text {
                    "(" => depth += 1,
                    ")" => depth = depth.saturating_sub(1),
                    _ => {}
                }
                item_tokens.push(i);
            }
            k += 1;
        }
        finish(&mut item_tokens, &mut out);
        out
    }
}

/// The result columns of the statement after a directive comment ending at `after`: the named
/// items of its select list, or every column of its tables when it has `*` or names none.
fn directive_columns(text: &str, after: usize, req: &CompletionRequest) -> Vec<String> {
    let toks = tokenize_dialect(text, req.dialect);
    let Some(first) = toks.iter().find(|t| t.start >= after && !t.kind.is_trivia()) else { return Vec::new() };
    // the end of that statement: its last token before the next statement starts
    let spans = crate::statements::statements_dialect(text, req.dialect);
    let end = spans.iter().find(|s| s.start <= first.start && first.start < s.end.max(s.start + 1)).map(|s| s.end).unwrap_or(text.len());
    let ctx = Ctx::new(text, end, req);
    let body: Vec<usize> = ctx.stmt_tokens().collect();
    let mut out = ctx.select_list_columns(&body);
    let star = body.iter().any(|&i| ctx.txt(i) == "*");
    if out.is_empty() || star {
        for c in ctx.columns() {
            if !out.iter().any(|o| o.eq_ignore_ascii_case(&c.label)) {
                out.push(c.label);
            }
        }
    }
    out
}

/// True when `o` is `schema.name` (an empty schema on either side matches any).
fn same_table(o: &ObjectRef, schema: &str, name: &str) -> bool {
    o.name.eq_ignore_ascii_case(name) && (schema.is_empty() || o.schema.is_empty() || o.schema.eq_ignore_ascii_case(schema))
}

/// The ends of `fk` seen from table `o`: (other schema, other name, `o`'s columns, the other's
/// columns). Two entries for a key from a table to itself.
fn fk_ends<'f>(fk: &'f CatalogForeignKey, o: &ObjectRef) -> Vec<(&'f str, &'f str, &'f [String], &'f [String])> {
    let mut v = Vec::new();
    if same_table(o, &fk.schema, &fk.table) {
        v.push((fk.ref_schema.as_str(), fk.ref_table.as_str(), fk.columns.as_slice(), fk.ref_columns.as_slice()));
    }
    if same_table(o, &fk.ref_schema, &fk.ref_table) {
        v.push((fk.schema.as_str(), fk.table.as_str(), fk.ref_columns.as_slice(), fk.columns.as_slice()));
    }
    v
}

fn object_detail(o: &ObjectRef) -> String {
    if o.schema.eq_ignore_ascii_case("dbo") {
        o.kind.label().to_string()
    } else {
        format!("{} · {}", o.kind.label(), o.schema)
    }
}

/// `name` or `schema.name`: the default schema (`dbo` on both engines; a lakehouse without
/// schemas has none) is left out.
fn qualified_insert(o: &ObjectRef, dialect: Dialect) -> String {
    if o.schema.eq_ignore_ascii_case("dbo") || o.schema.is_empty() {
        quote_for(&o.name, dialect)
    } else {
        format!("{}.{}", quote_for(&o.schema, dialect), quote_for(&o.name, dialect))
    }
}

/// Quote `name` for `dialect` only when it needs quoting: `[name]` in T-SQL, `` `name` `` in
/// Spark SQL, `'name'` (a table) in DAX.
pub fn quote_for(name: &str, dialect: Dialect) -> String {
    match dialect {
        // a column or table named like a keyword (`order`, `user`, `key`) needs its brackets
        Dialect::TSql => if crate::lexer::is_keyword(name) { format!("[{}]", cobalt_core::bracket(name)) } else { quote_ident(name) },
        Dialect::Dax => cobalt_core::tabular::dax_table_ref(name),
        Dialect::Kql => crate::kql::quote_name(name),
        Dialect::Spark => {
            let simple = !name.is_empty() && name.chars().next().map(|c| c.is_ascii_alphabetic() || c == '_').unwrap_or(false) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            if simple {
                name.to_string()
            } else {
                format!("`{}`", name.replace('`', "``"))
            }
        }
        Dialect::Sqlite | Dialect::DuckDb => {
            let simple = !name.is_empty() && name.chars().next().map(|c| c.is_ascii_alphabetic() || c == '_').unwrap_or(false) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            if simple {
                name.to_string()
            } else {
                format!("\"{}\"", name.replace('"', "\"\""))
            }
        }
        Dialect::Local | Dialect::Postgres => {
            // the local engine (and PostgreSQL) folds bare names to lower case, so a name with capitals is quoted
            let simple = !name.is_empty() && name.chars().next().map(|c| c.is_ascii_lowercase() || c == '_').unwrap_or(false) && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
            if simple {
                name.to_string()
            } else {
                format!("\"{}\"", name.replace('"', "\"\""))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cobalt_core::SqlType;

    fn catalog() -> DatabaseCatalog {
        let mut cat = DatabaseCatalog { database: "Shop".into(), schemas: vec!["dbo".into(), "sales".into()], ..Default::default() };
        let mut add = |schema: &str, name: &str, kind: ObjectKind, id: i32, cols: &[(&str, SqlType)]| {
            cat.objects.push(ObjectRef { database: "Shop".into(), schema: schema.into(), name: name.into(), kind, object_id: Some(id) });
            if !cols.is_empty() {
                cat.columns.insert(
                    id,
                    cols.iter().enumerate().map(|(i, (n, t))| ColumnInfo::new(*n, t.clone(), i > 0, i)).collect(),
                );
            }
        };
        add("dbo", "Customers", ObjectKind::Table, 1, &[("CustomerId", SqlType::Int), ("Name", SqlType::NVarChar { len: Some(100) }), ("Email", SqlType::NVarChar { len: None })]);
        add("sales", "Orders", ObjectKind::Table, 2, &[("OrderId", SqlType::Int), ("CustomerId", SqlType::Int), ("Order Date", SqlType::Date), ("Total", SqlType::Money)]);
        add("sales", "Order Lines", ObjectKind::Table, 3, &[("OrderId", SqlType::Int), ("LineNo", SqlType::SmallInt), ("Qty", SqlType::Int)]);
        add("dbo", "vActiveCustomers", ObjectKind::View, 4, &[("CustomerId", SqlType::Int), ("Name", SqlType::NVarChar { len: Some(100) })]);
        add("dbo", "usp_GetOrders", ObjectKind::Procedure, 5, &[]);
        add("sales", "fn_OrdersFor", ObjectKind::TableFunction, 6, &[("OrderId", SqlType::Int)]);
        add("dbo", "fn_Tax", ObjectKind::ScalarFunction, 7, &[]);
        add("dbo", "OrderLineType", ObjectKind::TableType, 8, &[]);
        let fk = |name: &str, s: &str, t: &str, c: &[&str], rs: &str, rt: &str, rc: &[&str]| CatalogForeignKey {
            name: name.into(), schema: s.into(), table: t.into(), columns: c.iter().map(|x| x.to_string()).collect(),
            ref_schema: rs.into(), ref_table: rt.into(), ref_columns: rc.iter().map(|x| x.to_string()).collect(),
        };
        cat.foreign_keys.push(fk("FK_Orders_Customers", "sales", "Orders", &["CustomerId"], "dbo", "Customers", &["CustomerId"]));
        cat.foreign_keys.push(fk("FK_Lines_Orders", "sales", "Order Lines", &["OrderId"], "sales", "Orders", &["OrderId"]));
        cat
    }

    fn with_options(text_with_marker: &str, options: CompletionOptions) -> Completions {
        let cursor = text_with_marker.find('|').expect("marker");
        let text = text_with_marker.replacen('|', "", 1);
        let cat = catalog();
        complete(&CompletionRequest { text: &text, cursor, catalog: Some(&cat), databases: &[], max_items: 0, user_snippets: &[], dialect: Dialect::TSql, extra_functions: &[], options, column_values: None })
    }

    #[test]
    fn lower_case_keywords_when_asked() {
        let lower = CompletionOptions { uppercase_keywords: false, ..Default::default() };
        let c = with_options("sel|", lower);
        assert!(c.items.iter().any(|i| i.kind == CompletionKind::Keyword && i.insert == "select" && i.label == "select"), "{:?}", labels(&c));
        let c = with_options("SELECT cou|", lower);
        assert!(c.items.iter().any(|i| i.kind == CompletionKind::Function && i.insert.starts_with("count")), "{:?}", labels(&c));
        // names keep their case
        let c = with_options("SELECT * FROM sales.Orders o JOIN cu|", lower);
        assert_eq!(c.items[0].insert, "Customers c on c.CustomerId = o.CustomerId");
        let c = at("sel|");
        assert!(c.items.iter().any(|i| i.kind == CompletionKind::Keyword && i.insert == "SELECT"));
    }

    #[test]
    fn aliases_by_style() {
        assert_eq!(make_alias("OrderLines", AliasStyle::Initials, &[]).as_deref(), Some("ol"));
        assert_eq!(make_alias("Order Lines", AliasStyle::Initials, &[]).as_deref(), Some("ol"));
        assert_eq!(make_alias("order_lines", AliasStyle::Initials, &[]).as_deref(), Some("ol"));
        assert_eq!(make_alias("HTTPLog", AliasStyle::Initials, &[]).as_deref(), Some("hl"));
        assert_eq!(make_alias("Customers", AliasStyle::Initials, &["c".into()]).as_deref(), Some("c2"));
        assert_eq!(make_alias("OrderLines", AliasStyle::FirstLetter, &[]).as_deref(), Some("o"));
        assert_eq!(make_alias("OrderNotes", AliasStyle::Initials, &[]).as_deref(), Some("on2"), "a keyword alias gets a number");
        assert_eq!(make_alias("Customers", AliasStyle::None, &[]), None);
    }

    #[test]
    fn join_offers_whole_joins_both_directions() {
        let c = at("SELECT * FROM sales.Orders o JOIN |");
        let joins: Vec<_> = c.items.iter().filter(|i| i.kind == CompletionKind::Join).collect();
        let ins: Vec<&str> = joins.iter().map(|i| i.insert.as_str()).collect();
        assert!(ins.contains(&"Customers c ON c.CustomerId = o.CustomerId"), "{ins:?}");
        assert!(ins.contains(&"sales.[Order Lines] ol ON ol.OrderId = o.OrderId"), "{ins:?}");
        // joins rank above plain tables
        assert_eq!(c.items[0].kind, CompletionKind::Join, "{:?}", labels(&c));
        // the label starts with the table name, so typing filters it
        let c = at("SELECT * FROM sales.Orders o JOIN cu|");
        assert_eq!(c.items[0].insert, "Customers c ON c.CustomerId = o.CustomerId");
    }

    #[test]
    fn join_without_alias_qualifies_by_name_and_avoids_taken_aliases() {
        let c = with_options("SELECT * FROM dbo.Customers JOIN |", CompletionOptions { alias_style: AliasStyle::None, ..Default::default() });
        let j: Vec<&str> = c.items.iter().filter(|i| i.kind == CompletionKind::Join).map(|i| i.insert.as_str()).collect();
        assert_eq!(j, vec!["sales.Orders ON Orders.CustomerId = Customers.CustomerId"]);
        let c = at("SELECT * FROM sales.Orders c JOIN |");
        assert!(c.items.iter().any(|i| i.insert == "Customers c2 ON c2.CustomerId = c.CustomerId"), "{:?}", labels(&c));
    }

    #[test]
    fn on_offers_the_condition() {
        let c = at("SELECT * FROM sales.Orders o JOIN dbo.Customers cu ON |");
        assert_eq!(c.items[0].kind, CompletionKind::Join);
        assert_eq!(c.items[0].insert, "cu.CustomerId = o.CustomerId");
        // other columns still follow
        assert!(!of_kind(&c, CompletionKind::Column).is_empty());
    }

    fn with_values(text_with_marker: &str, vals: &ColumnValues) -> Completions {
        let cursor = text_with_marker.find('|').expect("marker");
        let text = text_with_marker.replacen('|', "", 1);
        let cat = catalog();
        complete(&CompletionRequest { text: &text, cursor, catalog: Some(&cat), databases: &[], max_items: 0, user_snippets: &[], dialect: Dialect::TSql, extra_functions: &[], options: CompletionOptions::default(), column_values: Some(vals) })
    }

    #[test]
    fn value_contexts_ask_for_the_column() {
        let empty = ColumnValues::new();
        for t in ["SELECT * FROM Customers WHERE Name = |", "SELECT * FROM Customers c WHERE c.Name <> |", "SELECT * FROM Customers WHERE Name IN (|", "SELECT * FROM Customers WHERE Name NOT IN ('a', |", "SELECT * FROM Customers WHERE Name LIKE |", "SELECT * FROM Customers WHERE Name = '|'", "UPDATE Customers SET Name = |"] {
            let c = with_values(t, &empty);
            let vc = c.value_column.unwrap_or_else(|| panic!("no value column for {t}"));
            assert_eq!(vc.key, "dbo.customers.name", "{t}");
            assert_eq!(vc.column, "Name");
        }
        for t in ["SELECT * FROM Customers WHERE Name = x AND |", "SELECT * FROM Customers WHERE |", "SELECT COUNT(|", "SELECT * FROM Customers WHERE Nope = |"] {
            assert!(with_values(t, &empty).value_column.is_none(), "{t}");
        }
        // switched off
        let cat = catalog();
        let c = complete(&CompletionRequest { text: "SELECT * FROM Customers WHERE Name = ", cursor: 37, catalog: Some(&cat), databases: &[], max_items: 0, user_snippets: &[], dialect: Dialect::TSql, extra_functions: &[], options: CompletionOptions { values: false, ..Default::default() }, column_values: None });
        assert!(c.value_column.is_none());
    }

    #[test]
    fn loaded_values_rank_first_as_literals() {
        let mut vals = ColumnValues::new();
        vals.insert("dbo.customers.name".into(), vec![("Ann".into(), None), ("O'Brien".into(), None)]);
        vals.insert("sales.orders.customerid +names".into(), vec![("1".into(), None), ("2".into(), None)]);
        let c = with_values("SELECT * FROM Customers WHERE Name = |", &vals);
        assert!(c.value_column.is_none());
        assert_eq!(c.items[0].kind, CompletionKind::Value);
        let ins: Vec<&str> = c.items.iter().filter(|i| i.kind == CompletionKind::Value).map(|i| i.insert.as_str()).collect();
        assert_eq!(ins, vec!["N'Ann'", "N'O''Brien'"]);
        let c = with_values("SELECT * FROM sales.Orders o WHERE o.CustomerId IN (1, |", &vals);
        assert_eq!(c.items[0].insert, "1");
        // inside a quote: only values, filtered by what's typed, replacing the whole literal
        // an open quote at the end of the text
        let c = with_values("SELECT * FROM Customers WHERE Name = 'An|", &vals);
        assert_eq!(labels(&c), vec!["Ann"]);
        let text = "SELECT * FROM Customers WHERE Name = 'o|'";
        let c = with_values(text, &vals);
        assert_eq!(labels(&c), vec!["O'Brien"]);
        let t = text.replacen('|', "", 1);
        assert_eq!(&t[c.replace_start..c.replace_end], "'o'");
        // inside an unrelated string: nothing
        assert!(with_values("SELECT 'abc|'", &vals).items.is_empty());
    }

    #[test]
    fn foreign_key_values_have_names() {
        let c = with_values("SELECT * FROM sales.Orders o WHERE o.CustomerId = |", &ColumnValues::new());
        let vc = c.value_column.expect("asks for the values");
        let n = vc.names.expect("a foreign key to a table with a name");
        assert_eq!((n.object.name.as_str(), n.id_column.as_str(), n.name_column.as_str()), ("Customers", "CustomerId", "Name"));
        let mut vals = ColumnValues::new();
        vals.insert(vc.key, vec![("1".into(), Some("Ann Lee".into())), ("2".into(), Some("Bob Todd".into())), ("3".into(), None)]);
        let c = with_values("SELECT * FROM sales.Orders o WHERE o.CustomerId = |", &vals);
        let got: Vec<_> = c.items.iter().filter(|i| i.kind == CompletionKind::Value).map(|i| (i.insert.as_str(), i.detail.as_deref().unwrap())).collect();
        assert_eq!(got, vec![("1", "Ann Lee"), ("2", "Bob Todd"), ("3", "CustomerId value")]);
        // a name, or a word of it, finds the id; columns that match come first
        let c = with_values("SELECT * FROM sales.Orders o WHERE o.CustomerId = to|", &vals);
        assert_eq!(c.items[0].label, "Total");
        assert_eq!(c.items.iter().find(|i| i.kind == CompletionKind::Value).map(|i| i.insert.as_str()), Some("2"));
        let c = with_values("SELECT * FROM sales.Orders o WHERE o.CustomerId = 'ann|", &vals);
        assert_eq!(labels(&c), vec!["1"]);
        assert!(with_values("SELECT * FROM sales.Orders o WHERE o.CustomerId = 'nn|", &vals).items.is_empty());
        // switched off, or no foreign key: the plain values
        let c = with_options("SELECT * FROM sales.Orders o WHERE o.CustomerId = |", CompletionOptions { fk_names: false, ..Default::default() });
        assert_eq!(c.value_column.map(|v| (v.key, v.names)), Some(("sales.orders.customerid".into(), None)));
        assert_eq!(with_values("SELECT * FROM Customers WHERE CustomerId = |", &ColumnValues::new()).value_column.unwrap().names, None);
        // the other table has nothing like a name
        assert_eq!(with_values("SELECT * FROM sales.[Order Lines] WHERE OrderId = |", &ColumnValues::new()).value_column.unwrap().names, None);
    }

    #[test]
    fn columns_that_name_a_row() {
        let pick = |table: &str, cols: &[(&str, SqlType)]| {
            let cols: Vec<ColumnInfo> = cols.iter().enumerate().map(|(i, (n, t))| ColumnInfo::new(*n, t.clone(), true, i)).collect();
            name_column(table, &cols).map(|c| c.name.clone())
        };
        let text = SqlType::NVarChar { len: Some(50) };
        assert_eq!(pick("customers", &[("contact_name", text.clone()), ("customer_name", text.clone())]).as_deref(), Some("customer_name"));
        assert_eq!(pick("Person", &[("Email", text.clone()), ("FirstName", text.clone()), ("LastName", text.clone())]).as_deref(), Some("FirstName"));
        assert_eq!(pick("Product", &[("Description", text.clone()), ("Title", text.clone())]).as_deref(), Some("Title"));
        assert_eq!(pick("t", &[("name", SqlType::Int), ("email", text)]), None, "only text, and nothing that isn't a name");
    }

    #[test]
    fn literals_by_type() {
        use cobalt_core::SqlType as T;
        assert_eq!(literal("42", &T::Int, Dialect::TSql), "42");
        assert_eq!(literal("x", &T::VarChar { len: None }, Dialect::TSql), "'x'");
        assert_eq!(literal("x", &T::NVarChar { len: None }, Dialect::Postgres), "'x'");
        assert_eq!(literal("true", &T::Bit, Dialect::Postgres), "true");
        assert_eq!(literal("2024-01-02", &T::Date, Dialect::TSql), "'2024-01-02'");
        assert!(string_closed("'a''b'") && !string_closed("'a''") && !string_closed("'") && string_closed("N'x'"));
    }

    #[test]
    fn directive_words_inside_cobalt_comments() {
        let c = at("-- cobalt chart bar x=|\nSELECT Name, Total FROM dbo.Orders");
        assert_eq!(c.items.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(), vec!["Name", "Total"]);
        assert!(c.items.iter().all(|i| i.kind == CompletionKind::Directive));
        let c = at("-- cobalt |\nSELECT 1");
        assert_eq!(c.items[0].label, "chart");
        assert!(at("-- a plain note |\nSELECT 1").items.is_empty());
    }

    #[test]
    fn joins_switch_off() {
        let off = CompletionOptions { joins: false, ..Default::default() };
        assert!(with_options("SELECT * FROM sales.Orders o JOIN |", off).items.iter().all(|i| i.kind != CompletionKind::Join));
        assert!(with_options("SELECT * FROM sales.Orders o JOIN Customers c ON |", off).items.iter().all(|i| i.kind != CompletionKind::Join));
    }

    #[test]
    fn alias_on_table_insert() {
        let c = with_options("SELECT * FROM |", CompletionOptions { alias_on_table: true, ..Default::default() });
        assert!(c.items.iter().any(|i| i.label == "Customers" && i.insert == "Customers c"), "{:?}", c.items.iter().map(|i| &i.insert).collect::<Vec<_>>());
        let c = at("SELECT * FROM |");
        assert!(c.items.iter().any(|i| i.label == "Customers" && i.insert == "Customers"));
    }

    fn run(text: &str, cursor: usize) -> Completions {
        let cat = catalog();
        let dbs = vec!["master".to_string(), "Shop".to_string()];
        complete(&CompletionRequest { text, cursor, catalog: Some(&cat), databases: &dbs, max_items: 0, user_snippets: &[], dialect: Dialect::TSql, extra_functions: &[], options: CompletionOptions::default(), column_values: None })
    }

    /// Complete at the `|` marker.
    fn at(text_with_marker: &str) -> Completions {
        let cursor = text_with_marker.find('|').expect("marker");
        let text = text_with_marker.replacen('|', "", 1);
        run(&text, cursor)
    }

    fn labels(c: &Completions) -> Vec<&str> {
        c.items.iter().map(|i| i.label.as_str()).collect()
    }
    fn of_kind(c: &Completions, k: CompletionKind) -> Vec<&str> {
        c.items.iter().filter(|i| i.kind == k).map(|i| i.label.as_str()).collect()
    }

    #[test]
    fn local_dialect_quotes_schema_and_name_apart() {
        let mut cat = DatabaseCatalog { database: "local".into(), schemas: vec!["scratch".into()], ..Default::default() };
        cat.objects.push(ObjectRef { database: "local".into(), schema: String::new(), name: "orders".into(), kind: ObjectKind::Table, object_id: Some(1) });
        cat.objects.push(ObjectRef { database: "local".into(), schema: "scratch".into(), name: "orders_snapshot".into(), kind: ObjectKind::Table, object_id: Some(2) });
        cat.objects.push(ObjectRef { database: "local".into(), schema: "scratch".into(), name: "Mixed Case".into(), kind: ObjectKind::Table, object_id: Some(3) });
        cat.columns.insert(2, vec![ColumnInfo::new("countryOrRegion", SqlType::NVarChar { len: None }, true, 0)]);
        let req = |text: &str, cursor: usize| complete(&CompletionRequest { text, cursor, catalog: Some(&cat), databases: &[], max_items: 0, user_snippets: &[], dialect: Dialect::Local, extra_functions: &[], options: CompletionOptions::default(), column_values: None });
        let c = req("SELECT * FROM scratch.ord", 25);
        // after a typed `scratch.` only the name is inserted (never the whole dotted name, quoted)
        let item = c.items.iter().find(|i| i.label == "orders_snapshot").expect("the scratch table is offered");
        assert_eq!(item.insert, "orders_snapshot");
        let c = req("SELECT * FROM scratch.Mi", 24);
        let item = c.items.iter().find(|i| i.label == "Mixed Case").expect("offered");
        assert_eq!(item.insert, "\"Mixed Case\"");
        // from the top level the scratch table is offered with its schema, each part on its own
        let c = req("SELECT * FROM ord", 17);
        let item = c.items.iter().find(|i| i.label == "orders_snapshot").expect("offered at the top level");
        assert_eq!(item.insert, "scratch.orders_snapshot");
        let c = req("SELECT * FROM scr", 17);
        assert!(c.items.iter().any(|i| i.label == "scratch" && i.insert == "scratch"));
        let c = req("SELECT  FROM scratch.orders_snapshot", 7);
        let item = c.items.iter().find(|i| i.label == "countryOrRegion").expect("the column is offered");
        assert_eq!(item.insert, "\"countryOrRegion\"");
    }

    #[test]
    fn after_from_lists_schemas_tables_views_and_tvfs() {
        let c = at("SELECT * FROM |");
        assert_eq!(of_kind(&c, CompletionKind::Schema), vec!["dbo", "sales"]);
        assert!(of_kind(&c, CompletionKind::Table).contains(&"Customers"));
        assert!(of_kind(&c, CompletionKind::Table).contains(&"Orders"));
        assert!(of_kind(&c, CompletionKind::View).contains(&"vActiveCustomers"));
        assert!(of_kind(&c, CompletionKind::TableFunction).contains(&"fn_OrdersFor"));
        assert!(of_kind(&c, CompletionKind::Procedure).is_empty());
        assert!(of_kind(&c, CompletionKind::Keyword).is_empty());
        assert_eq!((c.replace_start, c.replace_end), (14, 14));
    }

    #[test]
    fn prefix_filter_and_replace_range() {
        let c = at("SELECT * FROM cus|");
        assert_eq!(labels(&c), vec!["Customers"]);
        assert_eq!((c.replace_start, c.replace_end), (14, 17));
        let c = at("SELECT * FROM Cus|tomers WHERE 1=1");
        assert_eq!((c.replace_start, c.replace_end), (14, 23));
    }

    #[test]
    fn non_dbo_objects_insert_qualified_and_quoted() {
        let c = at("SELECT * FROM order|");
        let ol = c.items.iter().find(|i| i.label == "Order Lines").unwrap();
        assert_eq!(ol.insert, "sales.[Order Lines]");
        assert_eq!(ol.detail.as_deref(), Some("Table · sales"));
        let cust = at("SELECT * FROM cust|").items.remove(0);
        assert_eq!(cust.insert, "Customers");
        assert_eq!(cust.detail.as_deref(), Some("Table"));
    }

    #[test]
    fn after_schema_dot_lists_schema_objects() {
        let c = at("SELECT * FROM sales.|");
        assert_eq!(labels(&c), vec!["Order Lines", "Orders", "fn_OrdersFor"]);
        let c = at("SELECT * FROM [sales].or|");
        assert_eq!(labels(&c), vec!["Order Lines", "Orders"]);
        assert_eq!(c.items[0].insert, "[Order Lines]");
    }

    #[test]
    fn exec_lists_procedures() {
        let c = at("EXEC |");
        assert_eq!(of_kind(&c, CompletionKind::Procedure), vec!["usp_GetOrders"]);
        assert!(of_kind(&c, CompletionKind::Table).is_empty());
        let c = at("EXECUTE dbo.|");
        assert_eq!(labels(&c), vec!["usp_GetOrders"]);
    }

    #[test]
    fn alias_dot_gives_columns_with_type_detail() {
        let c = at("SELECT o.| FROM sales.Orders AS o");
        assert_eq!(labels(&c), vec!["CustomerId", "Order Date", "OrderId", "Total"]);
        let od = c.items.iter().find(|i| i.label == "Order Date").unwrap();
        assert_eq!(od.insert, "[Order Date]");
        assert_eq!(od.detail.as_deref(), Some("date, null"));
        assert_eq!(c.items.iter().find(|i| i.label == "OrderId").unwrap().detail.as_deref(), Some("int, not null"));
    }

    #[test]
    fn alias_forms_without_as_and_with_join() {
        let c = at("SELECT c.| FROM dbo.Customers c INNER JOIN sales.Orders o ON o.CustomerId = c.CustomerId");
        assert_eq!(labels(&c), vec!["CustomerId", "Email", "Name"]);
        let c = at("SELECT * FROM dbo.Customers c INNER JOIN [sales].[Orders] o ON o.|");
        assert_eq!(labels(&c), vec!["CustomerId", "Order Date", "OrderId", "Total"]);
        let c = at("SELECT * FROM Customers WHERE Customers.|");
        assert_eq!(labels(&c), vec!["CustomerId", "Email", "Name"]);
    }

    #[test]
    fn schema_table_dot_gives_columns() {
        let c = at("SELECT sales.Orders.| FROM sales.Orders");
        assert_eq!(labels(&c), vec!["CustomerId", "Order Date", "OrderId", "Total"]);
        let c = at("SELECT Shop.sales.Orders.| FROM Shop.sales.Orders");
        assert_eq!(labels(&c), vec!["CustomerId", "Order Date", "OrderId", "Total"]);
    }

    #[test]
    fn after_select_lists_columns_of_all_tables_then_functions_then_keywords() {
        let c = at("SELECT | FROM dbo.Customers c JOIN sales.Orders o ON 1=1");
        let cols = of_kind(&c, CompletionKind::Column);
        assert_eq!(cols, vec!["CustomerId", "CustomerId", "Email", "Name", "Order Date", "OrderId", "Total"]);
        let first = &c.items[0];
        assert!(first.detail.as_deref().unwrap().ends_with("· c") || first.detail.as_deref().unwrap().ends_with("· o"));
        assert_eq!(of_kind(&c, CompletionKind::Alias), vec!["c", "o"]);
        // columns rank above functions which rank above keywords
        let pos = |k: CompletionKind| c.items.iter().position(|i| i.kind == k).unwrap();
        assert!(pos(CompletionKind::Column) < pos(CompletionKind::Function));
        assert!(pos(CompletionKind::Function) < pos(CompletionKind::Keyword));
    }

    #[test]
    fn where_and_on_and_comma_contexts() {
        for src in [
            "SELECT * FROM dbo.Customers WHERE |",
            "SELECT * FROM dbo.Customers WHERE 1=1 AND |",
            "SELECT * FROM dbo.Customers c JOIN sales.Orders o ON |",
            "SELECT Name, | FROM dbo.Customers",
            "SELECT * FROM dbo.Customers ORDER BY |",
            "SELECT COUNT(| FROM dbo.Customers",
            "SELECT * FROM dbo.Customers WHERE Name = |",
        ] {
            let c = at(src);
            assert!(of_kind(&c, CompletionKind::Column).contains(&"Name"), "{src}: {:?}", labels(&c));
        }
    }

    #[test]
    fn prefix_ranks_columns_above_keywords() {
        let c = at("SELECT na| FROM dbo.Customers");
        assert_eq!(c.items[0].label, "Name");
        assert_eq!(c.items[0].kind, CompletionKind::Column);
        assert!(c.items.iter().any(|i| i.kind == CompletionKind::Keyword && i.label == "NATIONAL"));
    }

    #[test]
    fn update_set_gives_target_columns() {
        let c = at("UPDATE sales.Orders SET |");
        assert_eq!(of_kind(&c, CompletionKind::Column), vec!["CustomerId", "Order Date", "OrderId", "Total"]);
        let c = at("UPDATE |");
        assert!(of_kind(&c, CompletionKind::Table).contains(&"Orders"));
    }

    #[test]
    fn use_lists_databases() {
        let c = at("USE |");
        assert_eq!(labels(&c), vec!["master", "Shop"]);
        assert_eq!(c.items[0].kind, CompletionKind::Database);
    }

    #[test]
    fn declare_and_cast_give_types() {
        let c = at("DECLARE @x |");
        assert!(of_kind(&c, CompletionKind::Type).contains(&"int"));
        assert!(of_kind(&c, CompletionKind::Type).contains(&"OrderLineType"));
        assert!(of_kind(&c, CompletionKind::Keyword).is_empty());
        let c = at("SELECT CAST(x AS nv|");
        assert_eq!(labels(&c), vec!["nvarchar"]);
        let c = at("SELECT TRY_CAST(x AS |) FROM t");
        assert!(of_kind(&c, CompletionKind::Type).contains(&"bigint"));
        let c = at("SELECT CONVERT(|");
        assert!(of_kind(&c, CompletionKind::Type).contains(&"date"));
        let c = at("CREATE TABLE t (id |");
        assert!(of_kind(&c, CompletionKind::Type).contains(&"int"));
    }

    #[test]
    fn at_prefix_lists_declared_variables() {
        let c = at("DECLARE @count int = 0, @name nvarchar(50);\nDECLARE @t TABLE (x int)\nSELECT @|");
        let vars = of_kind(&c, CompletionKind::Variable);
        assert!(vars.starts_with(&["@count", "@name", "@t"]), "{vars:?}");
        assert!(vars.contains(&"@@ROWCOUNT"));
        assert_eq!(c.items.iter().find(|i| i.label == "@name").unwrap().detail.as_deref(), Some("nvarchar(50)"));
        let c = at("DECLARE @count int\nSELECT @@ro|");
        assert_eq!(labels(&c), vec!["@@ROWCOUNT"]);
    }

    #[test]
    fn variables_are_scoped_to_batch() {
        let c = at("DECLARE @a int\nGO\nDECLARE @b int\nSELECT @|");
        let vars = of_kind(&c, CompletionKind::Variable);
        assert!(vars.contains(&"@b") && !vars.contains(&"@a"));
    }

    #[test]
    fn statement_start_gives_keywords_and_snippets() {
        let c = at("|");
        assert!(of_kind(&c, CompletionKind::Keyword).contains(&"SELECT"));
        assert!(of_kind(&c, CompletionKind::Snippet).contains(&"sel"));
        let c = at("sel|");
        assert!(labels(&c).contains(&"SELECT") && labels(&c).contains(&"sel") && labels(&c).contains(&"selw"));
        assert_eq!(c.items.iter().find(|i| i.label == "sel").unwrap().kind, CompletionKind::Snippet);
        let c = at("SELECT 1;\n|");
        assert!(of_kind(&c, CompletionKind::Snippet).contains(&"cte"));
    }

    #[test]
    fn temp_tables_and_cte_columns() {
        let c = at("CREATE TABLE #tmp (a int)\nSELECT * FROM #|");
        assert_eq!(labels(&c), vec!["#tmp"]);
        let c = at("WITH c AS (SELECT CustomerId, Name AS N, COUNT(*) AS Cnt FROM dbo.Customers)\nSELECT c.| FROM c");
        assert_eq!(labels(&c), vec!["Cnt", "CustomerId", "N"]);
        let c = at("SELECT d.| FROM (SELECT OrderId, Total FROM sales.Orders) AS d");
        assert_eq!(labels(&c), vec!["OrderId", "Total"]);
    }

    #[test]
    fn works_without_catalog_and_on_garbage() {
        let text = "SELECT o.| FROM sales.Orders o";
        let cursor = text.find('|').unwrap();
        let text = text.replacen('|', "", 1);
        let c = complete(&CompletionRequest { text: &text, cursor, catalog: None, databases: &[], max_items: 5, user_snippets: &[], dialect: Dialect::TSql, extra_functions: &[], options: CompletionOptions::default(), column_values: None });
        assert!(c.items.is_empty());
        let c = complete(&CompletionRequest { text: "((( 'x ;; [[ /* @", cursor: 17, catalog: None, databases: &[], max_items: 5, user_snippets: &[], dialect: Dialect::TSql, extra_functions: &[], options: CompletionOptions::default(), column_values: None });
        assert!(c.items.len() <= 5);
        let c = complete(&CompletionRequest { text: "sel", cursor: 99, catalog: None, databases: &[], max_items: 3, user_snippets: &[], dialect: Dialect::TSql, extra_functions: &[], options: CompletionOptions::default(), column_values: None });
        assert_eq!(c.items.len(), 3);
        assert_eq!((c.replace_start, c.replace_end), (0, 3));
    }

    #[test]
    fn bracket_prefix_is_part_of_replace_range() {
        let c = at("SELECT * FROM sales.[Ord|");
        assert_eq!(labels(&c), vec!["Order Lines", "Orders"]);
        assert_eq!((c.replace_start, c.replace_end), (20, 24));
        let c = at("SELECT * FROM sales.[Ord|]");
        assert_eq!((c.replace_start, c.replace_end), (20, 25));
        // the bracket the user opened stays on the inserted name
        let inserts: Vec<&str> = c.items.iter().map(|i| i.insert.as_str()).collect();
        assert_eq!(inserts, vec!["[Order Lines]", "[Orders]"]);
    }

    #[test]
    fn keyword_named_columns_are_bracketed() {
        assert_eq!(quote_for("order", Dialect::TSql), "[order]");
        assert_eq!(quote_for("Amount", Dialect::TSql), "Amount");
        assert_eq!(quote_for("order", Dialect::Spark), "order");
    }

    #[test]
    fn max_items_and_stable_order() {
        let a = at("SELECT | FROM dbo.Customers");
        let b = at("SELECT | FROM dbo.Customers");
        assert_eq!(a, b);
        let cat = catalog();
        let c = complete(&CompletionRequest { text: "SELECT ", cursor: 7, catalog: Some(&cat), databases: &[], max_items: 4, user_snippets: &[], dialect: Dialect::TSql, extra_functions: &[], options: CompletionOptions::default(), column_values: None });
        assert_eq!(c.items.len(), 4);
    }

    #[test]
    fn current_statement_only() {
        let c = at("SELECT * FROM dbo.Customers c;\nSELECT o.| FROM sales.Orders o");
        assert_eq!(labels(&c), vec!["CustomerId", "Order Date", "OrderId", "Total"]);
        let c = at("SELECT * FROM dbo.Customers c;\nSELECT c.| FROM sales.Orders o");
        assert!(c.items.is_empty());
    }
}
