//! What the text of a module says, as far as a package and a publish need it: where its body starts,
//! its parameters, and which of the database's objects it names.

use crate::model::*;
use crate::text::{expression, name_parts};
use cobalt_sql::lexer::{tokenize, Token, TokenKind};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Tokens without the blank space and the comments.
pub(crate) struct Code<'a> {
    text: &'a str,
    tokens: Vec<Token>,
}

impl<'a> Code<'a> {
    pub fn new(text: &'a str) -> Self {
        Code { text, tokens: tokenize(text).into_iter().filter(|t| !t.kind.is_trivia()).collect() }
    }

    fn at(&self, i: usize) -> &'a str {
        self.tokens.get(i).map_or("", |t| t.text(self.text))
    }

    fn is(&self, i: usize, word: &str) -> bool {
        self.at(i).eq_ignore_ascii_case(word)
    }

    fn position(&self, from: usize, word: &str) -> Option<usize> {
        (from..self.tokens.len()).find(|i| self.is(*i, word))
    }

    /// Can be a part of a name after a dot, or before one.
    fn word(&self, i: usize) -> bool {
        use TokenKind::*;
        self.tokens.get(i).is_some_and(|t| matches!(t.kind, Keyword | Function | Type | Identifier | BracketedIdentifier | QuotedIdentifier))
    }

    /// The name that starts at `i`, and where it ends.
    fn name(&self, mut i: usize) -> (Vec<String>, usize) {
        let mut parts = Vec::new();
        while self.word(i) {
            parts.push(bare(self.at(i)));
            i += 1;
            if self.at(i) != "." || !self.word(i + 1) {
                break;
            }
            i += 1;
        }
        (parts, i)
    }

    /// The end of the parenthesis that opens at `i`.
    fn closing(&self, i: usize) -> usize {
        let mut depth = 0;
        for j in i..self.tokens.len() {
            match self.at(j) {
                "(" => depth += 1,
                ")" => {
                    depth -= 1;
                    if depth == 0 {
                        return j;
                    }
                }
                _ => {}
            }
        }
        self.tokens.len()
    }

    /// The first token outside parentheses, from `from`, that `test` takes.
    fn outside(&self, from: usize, test: impl Fn(usize) -> bool) -> Option<usize> {
        let mut i = from;
        while i < self.tokens.len() {
            if self.at(i) == "(" {
                i = self.closing(i) + 1;
                continue;
            }
            if test(i) {
                return Some(i);
            }
            i += 1;
        }
        None
    }

    /// `AS` before the body, not the one of `EXECUTE AS` or `@p AS int`.
    fn as_before_body(&self, from: usize) -> Option<usize> {
        self.outside(from, |i| self.is(i, "AS") && i > 0 && !self.is(i - 1, "EXECUTE") && !self.is(i - 1, "EXEC") && self.tokens[i - 1].kind != TokenKind::Variable)
    }

    fn end(&self, i: usize) -> usize {
        self.tokens.get(i).map_or(self.text.len(), |t| t.end)
    }

    fn start(&self, i: usize) -> usize {
        self.tokens.get(i).map_or(self.text.len(), |t| t.start)
    }
}

/// `[a]]b]` and `"a"` without what is around them.
fn bare(word: &str) -> String {
    match word.strip_prefix('"').and_then(|w| w.strip_suffix('"')) {
        Some(w) => w.replace("\"\"", "\""),
        None => name_parts(word).swap_remove(0),
    }
}

/// How a module's text falls apart. `header` is up to and including `AS` (or `RETURN` for an inline
/// function); `footer` starts at the semicolon that ends a view or an inline function.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Parts {
    /// Where `CREATE` is.
    pub create: usize,
    pub header: usize,
    pub footer: usize,
    pub parameters: Vec<Parameter>,
    /// Of a scalar function.
    pub returns: Option<DataType>,
    /// The variable of a function that fills a table, and its columns.
    pub table: Option<(String, Vec<Column>)>,
    pub schema_bound: bool,
    pub native: bool,
    /// `EXECUTE AS`: `OWNER`, `SELF`, a user's name.
    pub runs_as: Option<String>,
    /// `INSERT`, `UPDATE`, `DELETE`, or the events of a trigger on the database.
    pub events: Vec<String>,
    pub instead_of: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Parameter {
    pub name: String,
    pub data_type: DataType,
    pub default: Option<String>,
    pub output: bool,
    pub read_only: bool,
}

/// `None` when the text is not what `kind` says, which the server would not have stored.
pub(crate) fn parts(m: &Module) -> Option<Parts> {
    let c = Code::new(&m.definition);
    let create = c.position(0, "CREATE")?;
    let what = match m.kind {
        ModuleKind::View => "VIEW",
        ModuleKind::Procedure => "PROC",
        ModuleKind::Trigger | ModuleKind::DatabaseTrigger => "TRIGGER",
        _ => "FUNCTION",
    };
    let kind = (create..create + 5).find(|i| c.at(*i).to_ascii_uppercase().starts_with(what))?;
    let (_, after_name) = c.name(kind + 1);
    let mut p = Parts { create: c.start(create), footer: m.definition.len(), ..Default::default() };
    let returns = matches!(m.kind, ModuleKind::ScalarFunction | ModuleKind::InlineFunction | ModuleKind::TableFunction).then(|| c.outside(after_name, |i| c.is(i, "RETURNS"))).flatten();
    let body = match m.kind {
        ModuleKind::InlineFunction => c.outside(returns? + 1, |i| c.is(i, "RETURN"))?,
        ModuleKind::ScalarFunction | ModuleKind::TableFunction => {
            // AS is optional: BEGIN then starts the body
            let begin = c.outside(returns? + 1, |i| c.is(i, "BEGIN") || c.is(i, "RETURN"));
            match c.as_before_body(returns? + 1).filter(|a| begin.is_none_or(|b| *a < b)) {
                Some(a) => a,
                None => begin? - 1,
            }
        }
        _ => c.as_before_body(after_name)?,
    };
    p.header = c.end(body);
    let end = body + 1;
    p.schema_bound = (after_name..end).any(|i| c.is(i, "SCHEMABINDING"));
    p.native = (after_name..end).any(|i| c.is(i, "NATIVE_COMPILATION"));
    if let Some(i) = (after_name..end).find(|i| (c.is(*i, "EXECUTE") || c.is(*i, "EXEC")) && c.is(i + 1, "AS")) {
        p.runs_as = Some(c.at(i + 2).trim_start_matches('N').trim_matches('\'').to_string());
    }
    if p.native {
        // DacFx ends the header of a natively compiled procedure here
        if let Some(i) = (end..c.tokens.len()).find(|i| c.is(*i, "ISOLATION") && c.is(i + 1, "LEVEL") && c.at(i + 2) == "=") {
            p.header = c.end(i + 2);
        }
    }
    if matches!(m.kind, ModuleKind::View | ModuleKind::InlineFunction) {
        // the last token that is not a comment
        if let Some(t) = c.tokens.last().filter(|t| t.text(&m.definition) == ";" && t.start >= p.header) {
            p.footer = t.start;
        }
    }
    match m.kind {
        ModuleKind::Procedure => {
            let inside = c.at(after_name) == "(";
            let from = if inside { after_name + 1 } else { after_name };
            let to = if inside { c.closing(after_name) } else { c.outside(from, |i| i >= body || (c.is(i, "WITH") || c.is(i, "FOR"))).unwrap_or(body) };
            p.parameters = parameters(&c, from, to);
        }
        ModuleKind::ScalarFunction | ModuleKind::InlineFunction | ModuleKind::TableFunction if c.at(after_name) == "(" => p.parameters = parameters(&c, after_name + 1, c.closing(after_name)),
        ModuleKind::Trigger | ModuleKind::DatabaseTrigger => {
            let on = c.position(after_name, "ON")?;
            let when = (on..body).find(|i| c.is(*i, "FOR") || c.is(*i, "AFTER") || c.is(*i, "INSTEAD"))?;
            p.instead_of = c.is(when, "INSTEAD");
            let from = when + 1 + usize::from(p.instead_of);
            p.events = (from..body).take_while(|i| !c.is(*i, "NOT") && !c.is(*i, "WITH")).map(|i| c.at(i).to_ascii_uppercase()).filter(|w| w != ",").collect();
        }
        _ => {}
    }
    if m.kind == ModuleKind::ScalarFunction {
        p.returns = Some(data_type(&c, returns? + 1).0);
    }
    if m.kind == ModuleKind::TableFunction {
        let open = c.outside(returns? + 1, |i| c.is(i, "TABLE"))? + 1;
        p.table = Some((c.at(returns? + 1).to_string(), columns(&c, open + 1, c.closing(open))));
    }
    Some(p)
}

/// Where the items of a list are: `from..to` cut at the commas outside parentheses.
fn items(c: &Code<'_>, from: usize, to: usize) -> Vec<(usize, usize)> {
    let (mut out, mut start) = (Vec::new(), from);
    while start < to {
        let comma = c.outside(start, |i| i >= to || c.at(i) == ",").unwrap_or(to).min(to);
        out.push((start, comma));
        start = comma + 1;
    }
    out
}

fn parameters(c: &Code<'_>, from: usize, to: usize) -> Vec<Parameter> {
    let mut out = Vec::new();
    for (start, end) in items(c, from, to) {
        if !c.at(start).starts_with('@') {
            continue;
        }
        let of = start + 1 + usize::from(c.is(start + 1, "AS"));
        let (data_type, mut i) = data_type(c, of);
        let mut p = Parameter { name: c.at(start).to_string(), data_type, ..Default::default() };
        while i < end {
            if c.at(i) == "=" {
                let last = (i + 1..end).find(|j| ["OUT", "OUTPUT", "READONLY"].iter().any(|w| c.is(*j, w))).unwrap_or(end);
                p.default = Some(c.text[c.start(i + 1)..c.end(last - 1)].to_string());
                i = last;
                continue;
            }
            p.output |= c.is(i, "OUT") || c.is(i, "OUTPUT");
            p.read_only |= c.is(i, "READONLY");
            i += 1;
        }
        out.push(p);
    }
    out
}

fn columns(c: &Code<'_>, from: usize, to: usize) -> Vec<Column> {
    let mut out = Vec::new();
    for (start, end) in items(c, from, to) {
        let constraint = !matches!(c.tokens[start].kind, TokenKind::BracketedIdentifier | TokenKind::QuotedIdentifier) && ["PRIMARY", "UNIQUE", "CHECK", "INDEX", "CONSTRAINT"].iter().any(|w| c.is(start, w));
        if constraint || !c.word(start) {
            continue;
        }
        let not_null = (start..end).any(|i| (c.is(i, "NOT") && c.is(i + 1, "NULL")) || (c.is(i, "PRIMARY") && c.is(i + 1, "KEY")));
        out.push(Column { name: bare(c.at(start)), data_type: data_type(c, start + 1).0, nullable: !not_null, ..Default::default() });
    }
    out
}

/// The type at `i`, and where it ends. One with a schema is the database's own; whether one without
/// is, only the schema can say.
fn data_type(c: &Code<'_>, i: usize) -> (DataType, usize) {
    let (mut name, mut i) = c.name(i);
    let mut last = name.pop().unwrap_or_default();
    let schema = name.pop().filter(|s| !s.eq_ignore_ascii_case("sys"));
    // the names of two words that the standard has
    let mut take = |words: &[&str], as_: &str| {
        if last.eq_ignore_ascii_case(words[0]) && (1..words.len()).all(|k| c.is(i + k - 1, words[k])) {
            last = as_.to_string();
            i += words.len() - 1;
        }
    };
    for (words, as_) in [
        (&["national", "character", "varying"][..], "nvarchar"),
        (&["national", "char", "varying"], "nvarchar"),
        (&["national", "character"], "nchar"),
        (&["national", "text"], "ntext"),
        (&["character", "varying"], "varchar"),
        (&["char", "varying"], "varchar"),
        (&["binary", "varying"], "varbinary"),
        (&["double", "precision"], "float"),
        (&["character"], "char"),
        (&["integer"], "int"),
        (&["dec"], "decimal"),
    ] {
        take(words, as_);
    }
    let (mut max, mut numbers) = (false, Vec::new());
    let mut xml = None;
    if c.at(i) == "(" {
        let close = c.closing(i);
        if last.eq_ignore_ascii_case("xml") {
            let from = i + 1 + usize::from(c.is(i + 1, "DOCUMENT") || c.is(i + 1, "CONTENT"));
            let (parts, _) = c.name(from);
            xml = match parts.as_slice() {
                [s, n] => Some(Name::new(s, n)),
                [n] => Some(Name::new("dbo", n)),
                _ => None,
            };
        } else {
            max = c.is(i + 1, "MAX");
            numbers = (i + 1..close).filter_map(|j| c.at(j).parse::<u16>().ok()).collect();
        }
        i = close + 1;
    }
    if schema.is_some() {
        return (DataType { schema, name: last, ..Default::default() }, i);
    }
    let length = if max { Some(Length::Max) } else { numbers.first().map(|n| Length::Of(*n)) };
    let timed = ["time", "datetime2", "datetimeoffset"].iter().any(|t| last.eq_ignore_ascii_case(t));
    let scale = numbers.get(usize::from(!timed)).map(|n| *n as u8);
    (DataType { xml_schemas: xml, ..DataType::built_in(&last, length, numbers.first().map(|n| *n as u8), scale) }, i)
}

/// The objects of a schema by name, without regard to case: a dependency too many does no harm.
pub(crate) struct Known<'a> {
    names: HashMap<(String, String), &'a Name>,
}

impl<'a> Known<'a> {
    pub fn of(s: &'a Schema) -> Known<'a> {
        let names = s
            .tables
            .iter()
            .map(|t| &t.name)
            .chain(s.table_types.iter().map(|t| &t.name))
            .chain(s.alias_types.iter().map(|t| &t.name))
            .chain(s.sequences.iter().map(|t| &t.name))
            .chain(s.synonyms.iter().map(|t| &t.name))
            .chain(s.modules.iter().filter(|m| !matches!(m.kind, ModuleKind::Trigger | ModuleKind::DatabaseTrigger)).map(|m| &m.name))
            .map(|n| (key(&n.schema, &n.name), n))
            .collect();
        Known { names }
    }

    pub fn get(&self, schema: &str, name: &str) -> Option<&'a Name> {
        self.names.get(&key(schema, name)).copied()
    }

    /// What `text` names; `home` is the schema a name without one is looked for in, before `dbo`.
    pub fn named_in(&self, text: &str, home: &str) -> BTreeSet<Name> {
        let c = Code::new(text);
        let (mut out, mut i) = (BTreeSet::new(), 0);
        while i < c.tokens.len() {
            if !c.word(i) {
                i += 1;
                continue;
            }
            let (parts, next) = c.name(i);
            if parts.len() >= 2 {
                out.extend(self.get(&parts[0], &parts[1]).cloned());
                if parts.len() >= 3 {
                    // with the database's name before it
                    out.extend(self.get(&parts[1], &parts[2]).cloned());
                }
            } else {
                // alone, it can be a column or an alias: only after a word an object follows
                const BEFORE: &[&str] = &["FROM", "JOIN", "APPLY", "UPDATE", "INTO", "EXEC", "EXECUTE", "TABLE", "MERGE", "USING", "FOR", "ON", ",", "AS", "INSERT", "DELETE"];
                let typed = i > 0 && c.tokens[i - 1].kind == TokenKind::Variable;
                if typed || (i > 0 && BEFORE.iter().any(|w| c.is(i - 1, w))) {
                    out.extend(self.get(home, &parts[0]).or_else(|| self.get("dbo", &parts[0])).cloned());
                }
            }
            i = next.max(i + 1);
        }
        out
    }
}

fn key(schema: &str, name: &str) -> (String, String) {
    (schema.to_lowercase(), name.to_lowercase())
}

/// Every word of `text`, in lower case: to see which columns it can mean.
pub(crate) fn words(text: &str) -> BTreeSet<String> {
    let c = Code::new(text);
    (0..c.tokens.len()).filter(|i| c.word(*i)).map(|i| bare(c.at(i)).to_lowercase()).collect()
}

/// The definition as `ALTER`, which keeps what was granted on the module.
pub(crate) fn as_alter(definition: &str) -> String {
    let c = Code::new(definition);
    match c.position(0, "CREATE") {
        Some(i) if !(c.is(i + 1, "OR") && c.is(i + 2, "ALTER")) => format!("{}ALTER{}", &definition[..c.start(i)], &definition[c.end(i)..]),
        _ => definition.to_string(),
    }
}

/// The same definition whether it was written as `CREATE` or as `CREATE OR ALTER`, and whatever the
/// server renamed: only the first word differs.
pub(crate) fn plain(definition: &str) -> String {
    let c = Code::new(definition);
    match c.position(0, "CREATE") {
        Some(i) if c.is(i + 1, "OR") && c.is(i + 2, "ALTER") => format!("{}{}", &definition[..c.end(i)], &definition[c.end(i + 2)..]),
        _ => definition.to_string(),
    }
}

/// An expression without what the server changes when it stores one: the spacing, the brackets around
/// names, the parentheses around one value.
pub(crate) fn bare_expression(s: &str) -> String {
    let e = expression(s);
    let c = Code::new(&e);
    let mut out: Vec<String> = Vec::new();
    for (i, t) in c.tokens.iter().enumerate() {
        out.push(match c.at(i) {
            w if c.word(i) => bare(w).to_lowercase(),
            // text compares as it is
            w => if t.kind == TokenKind::String { w.trim_start_matches('N') } else { w }.to_string(),
        });
        while out.last().is_some_and(|w| w == ")") && out.len() >= 3 && out[out.len() - 3] == "(" {
            out.pop();
            let one = out.pop().unwrap_or_default();
            out.pop();
            out.push(one);
        }
    }
    out.join(" ")
}

/// Objects in the order they can be made: each after what it needs. A circle, which only modules
/// that look names up late can make, is cut where it closes.
pub(crate) fn in_order(nodes: &[Name], needs: &BTreeMap<Name, BTreeSet<Name>>) -> Vec<Name> {
    fn visit<'a>(n: &'a Name, needs: &'a BTreeMap<Name, BTreeSet<Name>>, seen: &mut BTreeSet<&'a Name>, out: &mut Vec<Name>) {
        if !seen.insert(n) {
            return;
        }
        for d in needs.get(n).into_iter().flatten() {
            if needs.contains_key(d) {
                visit(d, needs, seen, out);
            }
        }
        out.push(n.clone());
    }
    let (mut seen, mut out) = (BTreeSet::new(), Vec::new());
    for n in nodes {
        visit(n, needs, &mut seen, &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn module(kind: ModuleKind, definition: &str) -> Module {
        Module { kind, name: Name::new("s", "x"), definition: definition.into(), ..Default::default() }
    }

    fn cut(kind: ModuleKind, definition: &str) -> (Parts, String, String) {
        let p = parts(&module(kind, definition)).unwrap();
        let (h, b) = (definition[..p.header].to_string(), definition[p.header..p.footer].to_string());
        (p, h, b)
    }

    #[test]
    fn a_procedure_falls_apart() {
        let (p, h, b) = cut(
            ModuleKind::Procedure,
            "-- CREATE nothing\nCREATE OR ALTER PROC s.x @a AS int = 1, @b nvarchar(max) = N'a, b' OUTPUT, @c s.Lines READONLY, @d decimal(9, 2) = NULL\nWITH EXECUTE AS OWNER, RECOMPILE\nAS\nSELECT 1 AS n",
        );
        assert!(h.ends_with("RECOMPILE\nAS") && b == "\nSELECT 1 AS n", "{h}|{b}");
        assert_eq!((p.create, p.runs_as.as_deref()), (18, Some("OWNER")));
        let of = |i: usize| (p.parameters[i].name.as_str(), p.parameters[i].default.as_deref(), p.parameters[i].output, p.parameters[i].read_only);
        assert_eq!([of(0), of(1), of(2), of(3)], [("@a", Some("1"), false, false), ("@b", Some("N'a, b'"), true, false), ("@c", None, false, true), ("@d", Some("NULL"), false, false)]);
        assert_eq!(p.parameters[1].data_type, DataType::built_in("nvarchar", Some(Length::Max), None, None));
        assert_eq!(p.parameters[2].data_type.schema.as_deref(), Some("s"));
        assert_eq!(p.parameters[3].data_type, DataType::built_in("decimal", None, Some(9), Some(2)));
        assert_eq!(cut(ModuleKind::Procedure, "CREATE PROCEDURE x (@a int) AS SELECT 1").0.parameters.len(), 1);
        assert_eq!(cut(ModuleKind::Procedure, "CREATE PROCEDURE x AS SELECT 1").2, " SELECT 1");
    }

    #[test]
    fn functions_and_views_fall_apart() {
        let (p, h, b) = cut(ModuleKind::ScalarFunction, "CREATE FUNCTION s.x(@a datetime2(3)) RETURNS dec(5) WITH EXECUTE AS CALLER AS BEGIN RETURN 1 END");
        assert!(h.ends_with("CALLER AS") && b.starts_with(" BEGIN"));
        assert_eq!(p.returns, Some(DataType::built_in("decimal", None, Some(5), None)));
        assert_eq!(p.parameters[0].data_type, DataType::built_in("datetime2", None, None, Some(3)));
        assert!(cut(ModuleKind::ScalarFunction, "CREATE FUNCTION x() RETURNS int BEGIN RETURN 1 END").1.ends_with("RETURNS int"));
        let (_, h, b) = cut(ModuleKind::InlineFunction, "CREATE FUNCTION x() RETURNS TABLE AS RETURN (SELECT 1 AS a);");
        assert!(h.ends_with("AS RETURN") && b == " (SELECT 1 AS a)", "{h}|{b}");
        let (p, h, _) = cut(ModuleKind::TableFunction, "CREATE FUNCTION x() RETURNS @t TABLE (id int NOT NULL, [check] varchar(5), PRIMARY KEY (id)) AS BEGIN RETURN END");
        assert!(h.ends_with(") AS"));
        let (t, columns) = p.table.unwrap();
        assert_eq!((t.as_str(), columns.len(), columns[0].nullable, columns[1].name.as_str()), ("@t", 2, false, "check"));
        let (p, h, b) = cut(ModuleKind::View, "CREATE VIEW x (a) WITH SCHEMABINDING AS SELECT 1; -- done");
        assert!(p.schema_bound && h.ends_with(" AS") && b == " SELECT 1", "{h}|{b}");
    }

    #[test]
    fn triggers_fall_apart() {
        let p = cut(ModuleKind::Trigger, "CREATE TRIGGER s.x ON s.t INSTEAD OF INSERT, UPDATE NOT FOR REPLICATION AS SELECT 1").0;
        assert!(p.instead_of);
        assert_eq!(p.events, ["INSERT", "UPDATE"]);
        assert_eq!(cut(ModuleKind::DatabaseTrigger, "CREATE TRIGGER x ON DATABASE FOR DROP_TABLE, CREATE_TABLE AS PRINT 1").0.events, ["DROP_TABLE", "CREATE_TABLE"]);
    }

    #[test]
    fn what_a_text_names() {
        let mut s = Schema::default();
        for (a, b) in [("dbo", "Orders"), ("s", "Orders"), ("s", "Lines"), ("dbo", "Old")] {
            s.tables.push(Table { name: Name::new(a, b), ..Default::default() });
        }
        let k = Known::of(&s);
        let found = |t: &str| k.named_in(t, "s").iter().map(|n| n.to_string()).collect::<Vec<_>>();
        assert_eq!(found("SELECT lines FROM orders o JOIN DBO.[old] x ON x.a = o.Lines -- s.Lines"), ["[dbo].[Old]", "[s].[Orders]"]);
        assert_eq!(found("SELECT 's.Lines', db.s.Lines.a"), ["[s].[Lines]"]);
    }

    #[test]
    fn create_becomes_alter() {
        assert_eq!(as_alter("/* CREATE */ create VIEW x AS SELECT 'CREATE'"), "/* CREATE */ ALTER VIEW x AS SELECT 'CREATE'");
        assert_eq!(as_alter("CREATE OR ALTER VIEW x AS SELECT 1"), "CREATE OR ALTER VIEW x AS SELECT 1");
        assert_eq!(plain("CREATE OR ALTER VIEW x AS SELECT 1"), "CREATE VIEW x AS SELECT 1");
    }

    #[test]
    fn expressions_the_server_rewrote() {
        assert_eq!(bare_expression("([a]>(0) AND [b]=N'X')"), bare_expression("a > 0 and b = N'X'"));
        assert_ne!(bare_expression("[a]>(0)"), bare_expression("[a]>(1)"));
        assert_ne!(bare_expression("([a]=(1) OR [b]=(2)) AND [c]=(3)"), bare_expression("[a]=(1) OR ([b]=(2) AND [c]=(3))"));
        assert_ne!(bare_expression("[a]='x'"), bare_expression("[a]='X'"));
    }
}
