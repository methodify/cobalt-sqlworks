//! `-- cobalt …` view directives (`// cobalt …` in KQL): a result set's chart, pivot and formats, and the results
//! layout, kept in the SQL as comments (docs/design/view_directives.md).
//!
//! [`scan`] finds the directives of a script and binds them to statements; [`ScriptViews::assign`]
//! hands a batch's result sets to the statements that return rows; [`Verb::to_line`] and
//! [`rewrite_block`] / [`set_layout`] write them back; [`complete`] offers words inside one.

use crate::batches::split_batches;
use crate::lexer::{tokenize_dialect, Dialect, TokenKind};
use crate::statements::statements_dialect;
use cobalt_core::chart::{Agg, ChartKind, ChartSpec, Render};
use cobalt_core::condfmt::{CmpOp, CondRule, Rgb};
use cobalt_core::NumberFormat;

/// The marker after `--`.
pub const MARKER: &str = "cobalt";

/// A pivot by column names (the app resolves them against the result).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PivotDirective {
    /// Row fields.
    pub rows: Vec<String>,
    /// Column fields.
    pub cols: Vec<String>,
    /// Value fields.
    pub values: Vec<String>,
    /// How duplicate cells combine.
    pub agg: Agg,
}

impl Default for PivotDirective {
    fn default() -> Self {
        Self { rows: Vec::new(), cols: Vec::new(), values: Vec::new(), agg: Agg::Sum }
    }
}

/// One column's formats: a number format and conditional rules.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ColumnFormat {
    /// The number format.
    pub number: Option<NumberFormat>,
    /// Conditional rules, in order.
    pub rules: Vec<CondRule>,
}

impl ColumnFormat {
    /// True when there is nothing to apply.
    pub fn is_empty(&self) -> bool {
        self.number.is_none() && self.rules.is_empty()
    }
}

/// How several result sets share the results area.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Layout {
    /// Each set an equal share of the height (the default).
    #[default]
    Stacked,
    /// One set at a time, a tab per set.
    Tabs,
    /// The sets in a grid, `columns` across.
    Canvas {
        /// Sets across.
        columns: usize,
    },
}

impl Layout {
    /// The word written after `layout`.
    pub fn key(self) -> &'static str {
        match self {
            Layout::Stacked => "stacked",
            Layout::Tabs => "tabs",
            Layout::Canvas { .. } => "canvas",
        }
    }
}

/// What a directive says.
#[derive(Clone, Debug, PartialEq)]
pub enum Verb {
    /// `chart`: a chart of the set.
    Chart(ChartSpec),
    /// `pivot`: a pivot of the set.
    Pivot(PivotDirective),
    /// By column, in the order written.
    Format(Vec<(String, ColumnFormat)>),
    /// `layout`: the script's results layout.
    Layout(Layout),
    /// KQL's own `render` operator: read, never written.
    Render(Render),
    /// A verb this version doesn't know (kept, never rewritten).
    Other(String),
}

impl Verb {
    /// `chart`, `pivot`, `format`, `layout`, or the unknown verb.
    pub fn key(&self) -> &str {
        match self {
            Verb::Chart(_) => "chart",
            Verb::Pivot(_) => "pivot",
            Verb::Format(_) => "format",
            Verb::Layout(_) => "layout",
            Verb::Render(_) => "render",
            Verb::Other(v) => v,
        }
    }
}

/// One `-- cobalt` line.
#[derive(Clone, Debug, PartialEq)]
pub struct Directive {
    /// The verb and its words.
    pub verb: Verb,
    /// 1-based result set of the statement (`set=N`).
    pub set: usize,
    /// Byte range of the comment in the script (without the line break).
    pub range: (usize, usize),
}

// ------------------------------------------------------------------------------- parsing

/// Split the words of a directive: whitespace-separated, `"…"` quoting with `""` inside.
fn words(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_q = false;
    let mut has = false;
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if in_q {
            if c == '"' {
                if chars.get(i + 1) == Some(&'"') {
                    cur.push('"');
                    i += 1;
                } else {
                    in_q = false;
                }
            } else {
                cur.push(c);
            }
        } else if c == '"' {
            in_q = true;
            has = true;
        } else if c == '\'' {
            // a format value in single quotes keeps its spaces (the quotes stay in the word)
            cur.push(c);
            while i + 1 < chars.len() {
                i += 1;
                cur.push(chars[i]);
                if chars[i] == '\'' {
                    if chars.get(i + 1) == Some(&'\'') {
                        i += 1;
                        cur.push('\'');
                    } else {
                        break;
                    }
                }
            }
        } else if c.is_whitespace() {
            if has || !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
                has = false;
            }
        } else {
            cur.push(c);
        }
        i += 1;
    }
    if has || !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// `key=value` → (key, value) at the first `=` (a column name with `=` in it isn't supported).
fn key_value(w: &str) -> Option<(&str, &str)> {
    w.split_once('=')
}

fn list(v: &str) -> Vec<String> {
    v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

/// What follows the `--` or, in KQL, the `//` of a comment.
fn after_dashes(comment: &str) -> Option<&str> {
    comment.strip_prefix("--").or_else(|| comment.strip_prefix("//"))
}

/// The words after `-- cobalt` in a comment, or `None` when it isn't a directive.
fn body(comment: &str) -> Option<&str> {
    let rest = after_dashes(comment)?.trim_start();
    let rest = rest.strip_prefix(MARKER)?;
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
        return None;
    }
    Some(rest.trim())
}

/// Parse a line comment (`-- cobalt chart bar x=a`): the verb and its `set=`.
pub fn parse_line(comment: &str) -> Option<(Verb, usize)> {
    let b = body(comment)?;
    let ws = words(b);
    let (verb, rest) = ws.split_first()?;
    let mut set = 1usize;
    let mut kv: Vec<(String, String)> = Vec::new();
    let mut flags: Vec<String> = Vec::new();
    for w in rest {
        match key_value(w) {
            Some(("set", v)) => set = v.parse::<usize>().ok().filter(|&n| n >= 1).unwrap_or(1),
            Some((k, v)) => kv.push((k.to_string(), v.to_string())),
            None => flags.push(w.clone()),
        }
    }
    let get = |k: &str| kv.iter().find(|(a, _)| a.eq_ignore_ascii_case(k)).map(|(_, v)| v.as_str());
    let verb = match verb.to_ascii_lowercase().as_str() {
        "chart" => {
            let mut spec = ChartSpec::default();
            for f in &flags {
                match f.to_ascii_lowercase().as_str() {
                    "stacked" => spec.stacked = true,
                    "horizontal" => spec.horizontal = true,
                    other => {
                        if let Some(k) = ChartKind::parse(other) {
                            spec.kind = k;
                        }
                    }
                }
            }
            if let Some(k) = get("kind").and_then(ChartKind::parse) {
                spec.kind = k;
            }
            spec.x = get("x").map(str::to_string).filter(|s| !s.is_empty());
            spec.y = get("y").map(list).unwrap_or_default();
            spec.series = get("series").map(str::to_string).filter(|s| !s.is_empty());
            if let Some(a) = get("agg").and_then(Agg::parse) {
                spec.agg = a;
            }
            spec.top_n = get("top").and_then(|v| v.parse().ok()).filter(|&n| n > 0);
            spec.bins = get("bins").and_then(|v| v.parse().ok()).filter(|&n| n > 0);
            Verb::Chart(spec)
        }
        "pivot" => Verb::Pivot(PivotDirective {
            rows: get("rows").map(list).unwrap_or_default(),
            cols: get("cols").or(get("columns")).map(list).unwrap_or_default(),
            values: get("values").map(list).unwrap_or_default(),
            agg: get("agg").and_then(Agg::parse).unwrap_or(Agg::Sum),
        }),
        "format" => {
            let mut cols: Vec<(String, ColumnFormat)> = Vec::new();
            for (k, v) in &kv {
                let f = parse_column_format(v);
                if !f.is_empty() {
                    match cols.iter_mut().find(|(c, _)| c == k) {
                        Some((_, existing)) => {
                            if f.number.is_some() {
                                existing.number = f.number;
                            }
                            existing.rules.extend(f.rules);
                        }
                        None => cols.push((k.clone(), f)),
                    }
                }
            }
            Verb::Format(cols)
        }
        "layout" => {
            let mode = flags.first().map(|s| s.to_ascii_lowercase()).or(get("mode").map(str::to_ascii_lowercase)).unwrap_or_default();
            Verb::Layout(match mode.as_str() {
                "tabs" => Layout::Tabs,
                "canvas" | "grid" => Layout::Canvas { columns: get("columns").and_then(|v| v.parse().ok()).filter(|&n: &usize| n >= 1).unwrap_or(2).min(6) },
                _ => Layout::Stacked,
            })
        }
        other => Verb::Other(other.to_string()),
    };
    Some((verb, set))
}

/// Split on `sep` outside `'…'` quoting.
fn split_quoted(s: &str, sep: char) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_q = false;
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' {
            cur.push(c);
            if in_q && chars.get(i + 1) == Some(&'\'') {
                cur.push('\'');
                i += 1;
            } else {
                in_q = !in_q;
            }
        } else if c == sep && !in_q {
            out.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
        i += 1;
    }
    out.push(cur);
    out
}

fn unquote_single(s: &str) -> String {
    if s.len() >= 2 && s.starts_with('\'') && s.ends_with('\'') {
        s[1..s.len() - 1].replace("''", "'")
    } else {
        s.to_string()
    }
}

/// `currency0+bars:blue+when:gt:100:fill=red` → a number format and rules.
fn parse_column_format(v: &str) -> ColumnFormat {
    let mut f = ColumnFormat::default();
    for item in split_quoted(v, '+') {
        let parts: Vec<String> = split_quoted(&item, ':');
        let head = parts[0].trim().to_ascii_lowercase();
        match head.as_str() {
            "bars" | "bar" => f.rules.push(CondRule::Bars { color: parts.get(1).and_then(|c| Rgb::parse(c)).unwrap_or(Rgb::BLUE) }),
            "scale" => {
                let low = parts.get(1).and_then(|c| Rgb::parse(c)).unwrap_or(Rgb::RED);
                let high = parts.get(2).and_then(|c| Rgb::parse(c)).unwrap_or(Rgb::GREEN);
                f.rules.push(CondRule::Scale { low, high });
            }
            "when" => {
                let Some(op) = parts.get(1).and_then(|o| CmpOp::parse(o)) else { continue };
                let mut vals: Vec<String> = Vec::new();
                let (mut fill, mut text) = (None, None);
                for p in &parts[2..] {
                    if let Some(c) = p.strip_prefix("fill=") {
                        fill = Rgb::parse(c);
                    } else if let Some(c) = p.strip_prefix("text=") {
                        text = Rgb::parse(c);
                    } else {
                        vals.push(unquote_single(p));
                    }
                }
                if fill.is_none() && text.is_none() {
                    fill = Some(Rgb::YELLOW);
                }
                let value = vals.first().cloned().unwrap_or_default();
                let value2 = vals.get(1).cloned().unwrap_or_default();
                f.rules.push(CondRule::Highlight { op, value, value2, fill, text });
            }
            _ => {
                if let Some(n) = NumberFormat::parse(&head) {
                    f.number = Some(n);
                }
            }
        }
    }
    f
}

// ------------------------------------------------------------------------------- writing

/// A word, double-quoted when it has to be.
fn quote_word(s: &str) -> String {
    if s.is_empty() || s.chars().any(|c| c.is_whitespace() || c == '"' || c == '=' || c == ',') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// `key=value`, quoted as a whole when the value needs it (a list keeps its commas inside).
fn kv_word(key: &str, value: &str, is_list: bool) -> String {
    let needs = value.is_empty() || value.chars().any(|c| c.is_whitespace() || c == '"' || c == '=' || (!is_list && c == ','));
    if needs {
        format!("{key}=\"{}\"", value.replace('"', "\"\""))
    } else {
        format!("{key}={value}")
    }
}

fn color_word(c: Rgb) -> String {
    for (name, v) in [("red", Rgb::RED), ("green", Rgb::GREEN), ("yellow", Rgb::YELLOW), ("blue", Rgb::BLUE), ("orange", Rgb::ORANGE), ("white", Rgb::WHITE)] {
        if v == c {
            return name.into();
        }
    }
    format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2)
}

fn op_word(op: CmpOp) -> &'static str {
    match op {
        CmpOp::Gt => "gt",
        CmpOp::Gte => "gte",
        CmpOp::Lt => "lt",
        CmpOp::Lte => "lte",
        CmpOp::Eq => "eq",
        CmpOp::Ne => "ne",
        CmpOp::Between => "between",
        CmpOp::Contains => "contains",
        CmpOp::IsNull => "null",
    }
}

fn value_word(v: &str) -> String {
    if v.is_empty() || v.chars().any(|c| matches!(c, ':' | '+' | '\'' ) || c.is_whitespace()) {
        format!("'{}'", v.replace('\'', "''"))
    } else {
        v.to_string()
    }
}

/// `currency0+bars:blue`.
pub fn column_format_text(f: &ColumnFormat) -> String {
    let mut items: Vec<String> = Vec::new();
    if let Some(n) = f.number {
        items.push(n.key());
    }
    for r in &f.rules {
        items.push(match r {
            CondRule::Bars { color } => format!("bars:{}", color_word(*color)),
            CondRule::Scale { low, high } => format!("scale:{}:{}", color_word(*low), color_word(*high)),
            CondRule::Highlight { op, value, value2, fill, text } => {
                let mut s = format!("when:{}", op_word(*op));
                if *op != CmpOp::IsNull {
                    s.push(':');
                    s.push_str(&value_word(value));
                }
                if *op == CmpOp::Between {
                    s.push(':');
                    s.push_str(&value_word(value2));
                }
                if let Some(c) = fill {
                    s.push_str(&format!(":fill={}", color_word(*c)));
                }
                if let Some(c) = text {
                    s.push_str(&format!(":text={}", color_word(*c)));
                }
                s
            }
        });
    }
    items.join("+")
}

impl Verb {
    /// The comment line for this verb (`-- cobalt chart bar x=Region y=Sales`).
    pub fn to_line(&self, set: usize) -> String {
        let mut w: Vec<String> = vec![format!("-- {MARKER}"), self.key().to_string()];
        match self {
            Verb::Chart(s) => {
                w.push(s.kind.key().to_string());
                if let Some(x) = &s.x {
                    w.push(kv_word("x", x, false));
                }
                if !s.y.is_empty() {
                    w.push(kv_word("y", &s.y.join(","), true));
                }
                if let Some(c) = &s.series {
                    w.push(kv_word("series", c, false));
                }
                if s.agg != ChartSpec::default().agg {
                    w.push(format!("agg={}", s.agg.key()));
                }
                if let Some(n) = s.top_n {
                    w.push(format!("top={n}"));
                }
                if let Some(n) = s.bins {
                    w.push(format!("bins={n}"));
                }
                if s.stacked {
                    w.push("stacked".into());
                }
                if s.horizontal {
                    w.push("horizontal".into());
                }
            }
            Verb::Pivot(p) => {
                if !p.rows.is_empty() {
                    w.push(kv_word("rows", &p.rows.join(","), true));
                }
                if !p.cols.is_empty() {
                    w.push(kv_word("cols", &p.cols.join(","), true));
                }
                if !p.values.is_empty() {
                    w.push(kv_word("values", &p.values.join(","), true));
                }
                w.push(format!("agg={}", p.agg.key()));
            }
            Verb::Format(cols) => {
                for (c, f) in cols.iter().filter(|(_, f)| !f.is_empty()) {
                    let key = quote_word(c);
                    let val = column_format_text(f);
                    w.push(if val.chars().any(char::is_whitespace) { format!("{key}=\"{}\"", val.replace('"', "\"\"")) } else { format!("{key}={val}") });
                }
            }
            Verb::Layout(l) => {
                w.push(l.key().to_string());
                if let Layout::Canvas { columns } = l {
                    if *columns != 2 {
                        w.push(format!("columns={columns}"));
                    }
                }
            }
            Verb::Render(_) | Verb::Other(_) => {}
        }
        if set > 1 && !matches!(self, Verb::Layout(_)) {
            w.push(format!("set={set}"));
        }
        w.join(" ")
    }
}

// ------------------------------------------------------------------------------- binding

/// Whether a statement returns rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Returns {
    /// No rows (DDL, DML, assignments).
    No,
    /// One result set.
    Rows,
    /// A procedure call: zero or more result sets; counted as one.
    Maybe,
}

/// A statement of the script with its directives.
#[derive(Clone, Debug, PartialEq)]
pub struct StatementViews {
    /// 0-based batch (`GO`) the statement is in.
    pub batch: usize,
    /// Byte range of the statement in the scanned text.
    pub range: (usize, usize),
    /// Whether it returns rows.
    pub returns: Returns,
    /// The `chart` / `pivot` / `format` lines directly above it.
    pub directives: Vec<Directive>,
    /// Byte offset where the comment block directly above the statement starts (the statement's
    /// own line start when there is none).
    pub block_start: usize,
}

/// The directives of a script.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScriptViews {
    /// The script's layout (the last `layout` line).
    pub layout: Option<Layout>,
    /// Byte range of the last `layout` line.
    pub layout_range: Option<(usize, usize)>,
    /// The statements of the script, in order.
    pub statements: Vec<StatementViews>,
    /// The script is KQL, whose comments start with `//`.
    pub kql: bool,
}

impl ScriptViews {
    /// `line` as the script's language writes a comment.
    fn comment(&self, line: &str) -> String {
        if self.kql { line.replacen("--", "//", 1) } else { line.to_string() }
    }

    /// Keep only what the settings let through: the comments, and KQL's `render`.
    pub fn retain(&mut self, comments: bool, render: bool) {
        for s in &mut self.statements {
            s.directives.retain(|d| if matches!(d.verb, Verb::Render(_)) { render } else { comments });
        }
        if !comments {
            (self.layout, self.layout_range) = (None, None);
        }
    }

    /// The statement (index into `statements`) and its 1-based set for the `k`-th (0-based)
    /// result set of `batch`. Each statement that returns rows takes one set, or as many as its
    /// highest `set=`.
    pub fn assign(&self, batch: usize, k: usize) -> Option<(usize, usize)> {
        let mut left = k;
        for (i, s) in self.statements.iter().enumerate().filter(|(_, s)| s.batch == batch && s.returns != Returns::No) {
            let takes = s.directives.iter().map(|d| d.set).max().unwrap_or(1).max(1);
            if left < takes {
                return Some((i, left + 1));
            }
            left -= takes;
        }
        None
    }

    /// The directives for `set` (1-based) of statement `i`.
    pub fn for_set(&self, i: usize, set: usize) -> impl Iterator<Item = &Directive> {
        self.statements.get(i).into_iter().flat_map(move |s| s.directives.iter().filter(move |d| d.set == set))
    }

    /// The statement whose range starts at `start` (after the text moved, by position).
    pub fn statement_at(&self, start: usize) -> Option<usize> {
        self.statements.iter().position(|s| s.range.0 == start)
    }
}

/// The first keyword decides: rows, a procedure call, or nothing.
fn returns(stmt: &str, dialect: Dialect) -> Returns {
    let toks: Vec<String> = tokenize_dialect(stmt, dialect).into_iter().filter(|t| !t.kind.is_trivia()).take(400).map(|t| t.text(stmt).to_ascii_uppercase()).collect();
    let Some(first) = toks.first() else { return Returns::No };
    match first.as_str() {
        "SELECT" => {
            // `SELECT … INTO t` makes a table; `SELECT @x = …` assigns
            let into = toks.iter().any(|t| t == "INTO");
            let assign = toks.get(1).is_some_and(|t| t.starts_with('@')) && toks.get(2).is_some_and(|t| t == "=");
            if into || assign { Returns::No } else { Returns::Rows }
        }
        "WITH" => {
            // the statement after the CTEs: the first top-level DML keyword
            let mut depth = 0i32;
            for t in &toks[1..] {
                match t.as_str() {
                    "(" => depth += 1,
                    ")" => depth -= 1,
                    "SELECT" if depth == 0 => return if toks.iter().any(|t| t == "INTO") { Returns::No } else { Returns::Rows },
                    "INSERT" | "UPDATE" | "DELETE" | "MERGE" if depth == 0 => return Returns::No,
                    _ => {}
                }
            }
            Returns::Rows
        }
        "VALUES" | "TABLE" | "SHOW" | "DESCRIBE" | "DESC" | "PRAGMA" | "FROM" | "SUMMARIZE" | "EXPLAIN" => Returns::Rows,
        "EXEC" | "EXECUTE" | "CALL" | "SP_HELP" | "SP_WHO" | "SP_WHO2" => Returns::Maybe,
        "(" => Returns::Rows,
        _ => Returns::No,
    }
}

/// Find the directives of `script` and bind them to its statements.
pub fn scan(script: &str, dialect: Dialect) -> ScriptViews {
    if dialect == Dialect::Kql {
        return scan_kql(script);
    }
    let mut out = ScriptViews::default();
    for (bi, b) in split_batches(script).iter().enumerate() {
        let base = b.start_offset;
        let toks = tokenize_dialect(&b.sql, dialect);
        // every directive comment of the batch, by position
        let comments: Vec<(usize, usize, Verb, usize)> = toks
            .iter()
            .filter(|t| t.kind == TokenKind::LineComment)
            .filter_map(|t| {
                let text = t.text(&b.sql);
                parse_line(text.trim_end()).map(|(v, set)| (t.start, t.start + text.trim_end().len(), v, set))
            })
            .collect();
        for (s, e, v, _) in &comments {
            if let Verb::Layout(l) = v {
                out.layout = Some(*l);
                out.layout_range = Some((base + s, base + e));
            }
        }
        let spans = statements_dialect(&b.sql, dialect);
        let mut prev_end = 0usize;
        for sp in &spans {
            // the comment block directly above: walk back over whitespace and comments
            let mut block = sp.start;
            for t in toks.iter().rev().filter(|t| t.end <= sp.start && t.start >= prev_end) {
                if t.kind.is_trivia() {
                    if matches!(t.kind, TokenKind::LineComment | TokenKind::BlockComment) {
                        block = t.start;
                    }
                } else {
                    break;
                }
            }
            // start the block at its line start
            let line_start = b.sql[..block].rfind('\n').map(|p| p + 1).unwrap_or(0).max(prev_end);
            let directives: Vec<Directive> = comments
                .iter()
                .filter(|(s, _, v, _)| *s >= block && *s < sp.start && !matches!(v, Verb::Layout(_)))
                .map(|(s, e, v, set)| Directive { verb: v.clone(), set: *set, range: (base + s, base + e) })
                .collect();
            let stmt = &b.sql[sp.start..sp.end];
            out.statements.push(StatementViews { batch: bi, range: (base + sp.start, base + sp.end), returns: returns(stmt, dialect), directives, block_start: base + line_start });
            prev_end = sp.end;
        }
    }
    out
}

/// [`scan`] for KQL: what returns rows is a query's tabular statement, or a command.
fn scan_kql(script: &str) -> ScriptViews {
    let mut out = ScriptViews { kql: true, ..Default::default() };
    let mut comments: Vec<Directive> = Vec::new();
    for t in tokenize_dialect(script, Dialect::Kql).iter().filter(|t| t.kind == TokenKind::LineComment) {
        let text = t.text(script).trim_end();
        let Some((verb, set)) = parse_line(text) else { continue };
        let range = (t.start, t.start + text.len());
        if let Verb::Layout(l) = verb {
            (out.layout, out.layout_range) = (Some(l), Some(range));
        } else {
            comments.push(Directive { verb, set, range });
        }
    }
    let mut prev_end = 0;
    for r in crate::kql::results(script) {
        // directly above it, or between its `let` statements and the query
        let mut directives: Vec<Directive> = comments.iter().filter(|d| d.range.0 >= prev_end && d.range.0 < r.query).cloned().collect();
        let first = directives.first().map_or(r.start, |d| d.range.0.min(r.start));
        let block_start = script[..first].rfind('\n').map_or(0, |p| p + 1).max(prev_end);
        directives.extend(r.render.map(|(render, range)| Directive { verb: Verb::Render(render), set: 1, range }));
        out.statements.push(StatementViews { batch: 0, range: (r.start, r.end), returns: Returns::Rows, directives, block_start });
        prev_end = r.end;
    }
    out
}

/// An edit to the text: replace `range` with `text`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    /// Byte range to replace.
    pub range: (usize, usize),
    /// The new text.
    pub text: String,
}

/// The edit that makes statement `stmt`'s `-- cobalt <verb>` line(s) for `set` say `line`
/// (`None` removes them). Other comments in the block stay; a new line goes right above the
/// statement, indented like it. `None` when nothing changes.
pub fn rewrite_block(text: &str, views: &ScriptViews, stmt: usize, verb: &str, set: usize, line: Option<&str>) -> Option<Edit> {
    let s = views.statements.get(stmt)?;
    let line = line.map(|l| views.comment(l));
    let line = line.as_deref();
    let old: Vec<&Directive> = s.directives.iter().filter(|d| d.verb.key() == verb && d.set == set).collect();
    let stmt_line_start = text[..s.range.0].rfind('\n').map(|p| p + 1).unwrap_or(0);
    let indent: String = text[stmt_line_start..s.range.0].chars().take_while(|c| c.is_whitespace()).collect();
    match (old.first(), line) {
        (None, None) => None,
        // after another statement on the same line: above that line it would be the other one's
        (None, Some(l)) if !text[stmt_line_start..s.range.0].trim().is_empty() => Some(Edit { range: (s.range.0, s.range.0), text: format!("\n{l}\n") }),
        (None, Some(l)) => Some(Edit { range: (stmt_line_start, stmt_line_start), text: format!("{indent}{l}\n") }),
        (Some(_), _) => {
            // replace the first old line, drop the others (each with its line break)
            let mut edits: Vec<Edit> = Vec::new();
            for (i, d) in old.iter().enumerate() {
                let ls = text[..d.range.0].rfind('\n').map(|p| p + 1).unwrap_or(0);
                let le = text[d.range.1..].find('\n').map(|p| d.range.1 + p + 1).unwrap_or(text.len());
                let replacement = match (i, line) {
                    (0, Some(l)) => {
                        let own_indent: String = text[ls..d.range.0].chars().take_while(|c| c.is_whitespace()).collect();
                        format!("{own_indent}{l}\n")
                    }
                    _ => String::new(),
                };
                edits.push(Edit { range: (ls, le), text: replacement });
            }
            // one edit spanning them all (they are in one block, in order)
            let start = edits.first()?.range.0;
            let end = edits.last()?.range.1;
            let mut out = String::new();
            let mut at = start;
            for e in &edits {
                out.push_str(&text[at..e.range.0]);
                out.push_str(&e.text);
                at = e.range.1;
            }
            if text[start..end] == out {
                return None;
            }
            Some(Edit { range: (start, end), text: out })
        }
    }
}

/// The edit that sets the script's layout line (`None` or `Stacked` removes it).
pub fn set_layout(text: &str, views: &ScriptViews, layout: Option<Layout>) -> Option<Edit> {
    let line = layout.filter(|l| *l != Layout::Stacked).map(|l| views.comment(&Verb::Layout(l).to_line(1)));
    match (views.layout_range, line) {
        (None, None) => None,
        (None, Some(l)) => Some(Edit { range: (0, 0), text: format!("{l}\n") }),
        (Some((s, e)), l) => {
            let ls = text[..s].rfind('\n').map(|p| p + 1).unwrap_or(0);
            let le = text[e..].find('\n').map(|p| e + p + 1).unwrap_or(text.len());
            let new = l.map(|l| format!("{l}\n")).unwrap_or_default();
            if text[ls..le] == new {
                None
            } else {
                Some(Edit { range: (ls, le), text: new })
            }
        }
    }
}

// ------------------------------------------------------------------------------- completion

/// A word to offer inside a directive: (label, insert, detail).
pub type Suggestion = (String, String, &'static str);

const VERBS: [(&str, &str); 4] = [("chart", "Chart this result"), ("pivot", "Pivot this result"), ("format", "Number formats and conditional formatting"), ("layout", "How the result sets share the area")];

/// What to offer for the text of a `-- cobalt` comment up to the cursor (`line` starts at `--`),
/// given the statement's column names. `None` when the comment isn't a directive.
pub fn complete(line: &str, columns: &[String]) -> Option<(usize, Vec<Suggestion>)> {
    let rest = after_dashes(line)?.trim_start();
    // still typing the marker
    if MARKER.starts_with(rest) && !rest.is_empty() {
        let at = line.len() - rest.len();
        return Some((at, vec![(MARKER.to_string(), format!("{MARKER} "), "View directive")]));
    }
    let b = rest.strip_prefix(MARKER)?;
    if !b.starts_with(char::is_whitespace) {
        return None;
    }
    // the word under the cursor starts after the last space (or the last `=` / `,` / `+` / `:` in it)
    let word_start = line.rfind(char::is_whitespace).map(|p| p + 1).unwrap_or(0);
    let word = &line[word_start..];
    let before: Vec<String> = words(&line[..word_start]);
    let verb = before.get(2).map(|v| v.to_ascii_lowercase());
    let col_items = |at: usize, prefix: &str, detail: &'static str| -> (usize, Vec<Suggestion>) {
        (at, columns.iter().filter(|c| c.to_lowercase().starts_with(&prefix.to_lowercase())).map(|c| (c.clone(), quote_word(c), detail)).collect())
    };
    let Some(verb) = verb else {
        return Some((word_start, VERBS.iter().map(|(v, d)| (v.to_string(), format!("{v} "), *d)).collect()));
    };
    let simple = |items: &[&str], detail: &'static str| -> Vec<Suggestion> { items.iter().map(|s| (s.to_string(), s.to_string(), detail)).collect() };
    // inside a value: after `key=`
    if let Some(eq) = word.find('=') {
        let key = word[..eq].to_ascii_lowercase();
        let value = &word[eq + 1..];
        // the part being typed: after the last list / item separator
        let sep = value.rfind([',', '+', ':']).map(|p| p + 1).unwrap_or(0);
        let at = word_start + eq + 1 + sep;
        let part = &value[sep..];
        let filter = |v: Vec<Suggestion>| -> Vec<Suggestion> { v.into_iter().filter(|(l, _, _)| l.starts_with(&part.to_ascii_lowercase())).collect() };
        return Some(match (verb.as_str(), key.as_str()) {
            ("chart", "x" | "y" | "series") | ("pivot", "rows" | "cols" | "values") => col_items(at, part, "Column"),
            (_, "agg") => (at, filter(simple(&["sum", "count", "avg", "min", "max", "count_distinct", "none"], "Aggregation"))),
            ("format", _) => {
                let after_colon = value[..sep].ends_with(':');
                let items = if after_colon {
                    simple(&["red", "green", "yellow", "blue", "orange", "white", "gt", "gte", "lt", "lte", "eq", "ne", "between", "contains", "null", "fill=", "text="], "Value")
                } else {
                    simple(&["number0", "number2", "currency0", "currency2", "percent0", "percent1", "compact", "bars", "scale", "when"], "Format")
                };
                (at, filter(items))
            }
            _ => (at, Vec::new()),
        });
    }
    let p = word.to_ascii_lowercase();
    let starts = |v: Vec<Suggestion>| -> Vec<Suggestion> { v.into_iter().filter(|(l, _, _)| l.starts_with(&p)).collect() };
    Some((word_start, match verb.as_str() {
        "chart" => {
            let mut v = simple(&["bar", "line", "area", "scatter", "pie", "donut", "histogram", "stacked", "horizontal"], "Chart");
            v.extend(["x=", "y=", "series=", "agg=", "top=", "bins=", "set="].iter().map(|k| (k.to_string(), k.to_string(), "Key")));
            starts(v)
        }
        "pivot" => starts(["rows=", "cols=", "values=", "agg=", "set="].iter().map(|k| (k.to_string(), k.to_string(), "Key")).collect()),
        "format" => {
            let (_, cols) = col_items(word_start, word, "Column");
            cols.into_iter().map(|(l, i, d)| (l, format!("{i}="), d)).collect()
        }
        "layout" => starts(simple(&["stacked", "tabs", "canvas", "columns="], "Layout")),
        _ => Vec::new(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chart_round_trip() {
        let (v, set) = parse_line("-- cobalt chart bar x=Region y=Sales,Profit agg=sum top=10 stacked").unwrap();
        assert_eq!(set, 1);
        let Verb::Chart(s) = &v else { panic!() };
        assert_eq!(s.kind, ChartKind::Bar);
        assert_eq!(s.x.as_deref(), Some("Region"));
        assert_eq!(s.y, vec!["Sales", "Profit"]);
        assert_eq!(s.agg, Agg::Sum);
        assert_eq!(s.top_n, Some(10));
        assert!(s.stacked);
        let line = v.to_line(1);
        assert_eq!(parse_line(&line).unwrap().0, v, "{line}");
        // every kind
        for kind in ChartKind::ALL {
            let v = Verb::Chart(ChartSpec { kind, x: Some("Region".into()), y: vec!["Sales".into()], ..Default::default() });
            assert_eq!(v.to_line(1), format!("-- cobalt chart {} x=Region y=Sales", kind.key()));
            assert_eq!(parse_line(&v.to_line(1)).unwrap(), (v, 1));
        }
        let Verb::Chart(s) = parse_line("-- cobalt chart doughnut").unwrap().0 else { panic!() };
        assert_eq!(s.kind, ChartKind::Donut);
        // names with spaces are quoted
        let v = Verb::Chart(ChartSpec { kind: ChartKind::Line, x: Some("Order Date".into()), y: vec!["Total Due".into()], ..Default::default() });
        let line = v.to_line(2);
        assert!(line.contains("x=\"Order Date\"") && line.ends_with("set=2"), "{line}");
        assert_eq!(parse_line(&line).unwrap(), (v, 2));
    }

    #[test]
    fn not_directives() {
        assert!(parse_line("-- cobaltish").is_none());
        assert!(parse_line("-- a comment").is_none());
        assert!(parse_line("--cobalt layout tabs").is_some());
        assert_eq!(parse_line("-- cobalt frobnicate x=1").unwrap().0, Verb::Other("frobnicate".into()));
    }

    #[test]
    fn format_round_trip() {
        let (v, _) = parse_line("-- cobalt format Sales=currency0 Profit=currency0+bars Margin=percent1+scale:red:green Status=when:eq:late:fill=red \"Order Date\"=when:contains:'a b':text=#112233").unwrap();
        let Verb::Format(cols) = &v else { panic!() };
        assert_eq!(cols.len(), 5);
        assert_eq!(cols[0], ("Sales".to_string(), ColumnFormat { number: Some(NumberFormat::Currency { decimals: 0 }), rules: vec![] }));
        assert_eq!(cols[1].1.rules, vec![CondRule::Bars { color: Rgb::BLUE }]);
        assert_eq!(cols[3].1.rules, vec![CondRule::Highlight { op: CmpOp::Eq, value: "late".into(), value2: String::new(), fill: Some(Rgb::RED), text: None }]);
        assert_eq!(cols[4].0, "Order Date");
        assert_eq!(cols[4].1.rules, vec![CondRule::Highlight { op: CmpOp::Contains, value: "a b".into(), value2: String::new(), fill: None, text: Some(Rgb(0x11, 0x22, 0x33)) }]);
        let line = v.to_line(1);
        assert_eq!(parse_line(&line).unwrap().0, v, "{line}");
    }

    #[test]
    fn pivot_and_layout() {
        let (v, _) = parse_line("-- cobalt pivot rows=Region cols=Year values=Sales,Qty agg=avg").unwrap();
        assert_eq!(v, Verb::Pivot(PivotDirective { rows: vec!["Region".into()], cols: vec!["Year".into()], values: vec!["Sales".into(), "Qty".into()], agg: Agg::Avg }));
        assert_eq!(parse_line(&v.to_line(1)).unwrap().0, v);
        assert_eq!(parse_line("-- cobalt layout canvas columns=3").unwrap().0, Verb::Layout(Layout::Canvas { columns: 3 }));
        assert_eq!(Verb::Layout(Layout::Canvas { columns: 2 }).to_line(1), "-- cobalt layout canvas");
        assert_eq!(parse_line("-- cobalt layout").unwrap().0, Verb::Layout(Layout::Stacked));
    }

    const SCRIPT: &str = "-- cobalt layout tabs\n\n-- cobalt chart bar x=Region y=Sales\n-- ordinary note\n-- cobalt format Sales=currency0\nSELECT Region, Sales FROM t;\n\nUPDATE t SET a = 1;\nSELECT 1 AS one;\nGO\n-- cobalt chart line set=2\nEXEC dbo.two_sets;\nSELECT x INTO #t FROM t;\nSELECT * FROM #t\n";

    #[test]
    fn scan_binds_directives_and_assigns_sets() {
        let v = scan(SCRIPT, Dialect::TSql);
        assert_eq!(v.layout, Some(Layout::Tabs));
        assert_eq!(v.statements.len(), 6);
        let s0 = &v.statements[0];
        assert_eq!(s0.returns, Returns::Rows);
        assert_eq!(s0.directives.iter().map(|d| d.verb.key()).collect::<Vec<_>>(), vec!["chart", "format"]);
        assert_eq!(&SCRIPT[s0.block_start..s0.block_start + 9], "-- cobalt");
        assert_eq!(v.statements[1].returns, Returns::No);
        assert!(v.statements[2].directives.is_empty());
        // batch 0: SELECT, (UPDATE), SELECT → sets 0 and 1
        assert_eq!(v.assign(0, 0), Some((0, 1)));
        assert_eq!(v.assign(0, 1), Some((2, 1)));
        assert_eq!(v.assign(0, 2), None);
        // batch 1: EXEC takes two (set=2), SELECT INTO none, then SELECT
        assert_eq!(v.statements[3].batch, 1);
        assert_eq!(v.assign(1, 0), Some((3, 1)));
        assert_eq!(v.assign(1, 1), Some((3, 2)));
        assert_eq!(v.assign(1, 2), Some((5, 1)));
        assert_eq!(v.for_set(3, 2).count(), 1);
        assert_eq!(v.statements[4].returns, Returns::No);
    }

    #[test]
    fn returns_rows() {
        assert_eq!(returns("WITH c AS (SELECT 1 a) SELECT * FROM c", Dialect::TSql), Returns::Rows);
        assert_eq!(returns("WITH c AS (SELECT 1 a) DELETE FROM t", Dialect::TSql), Returns::No);
        assert_eq!(returns("SELECT @x = 1", Dialect::TSql), Returns::No);
        assert_eq!(returns("FROM t", Dialect::DuckDb), Returns::Rows);
        assert_eq!(returns("CREATE TABLE t (a int)", Dialect::TSql), Returns::No);
    }

    fn apply(text: &str, e: &Edit) -> String {
        let mut t = text.to_string();
        t.replace_range(e.range.0..e.range.1, &e.text);
        t
    }

    #[test]
    fn rewrite_replaces_inserts_and_removes() {
        let v = scan(SCRIPT, Dialect::TSql);
        // replace the chart, keep the note and the format
        let e = rewrite_block(SCRIPT, &v, 0, "chart", 1, Some("-- cobalt chart pie x=Region y=Sales")).unwrap();
        let t = apply(SCRIPT, &e);
        assert!(t.contains("-- cobalt chart pie x=Region y=Sales\n-- ordinary note\n-- cobalt format Sales=currency0\nSELECT Region"), "{t}");
        // remove the format
        let e = rewrite_block(SCRIPT, &v, 0, "format", 1, None).unwrap();
        let t = apply(SCRIPT, &e);
        assert!(t.contains("-- ordinary note\nSELECT Region") && !t.contains("currency0"), "{t}");
        // a statement with none gets a new line right above it
        let e = rewrite_block(SCRIPT, &v, 2, "chart", 1, Some("-- cobalt chart bar")).unwrap();
        let t = apply(SCRIPT, &e);
        assert!(t.contains("UPDATE t SET a = 1;\n-- cobalt chart bar\nSELECT 1 AS one;"), "{t}");
        // two statements on a line: the comment is the second one's
        let two = "SELECT 1; SELECT 2;";
        let e = rewrite_block(two, &scan(two, Dialect::TSql), 1, "chart", 1, Some("-- cobalt chart bar")).unwrap();
        let t = apply(two, &e);
        assert_eq!(t, "SELECT 1; \n-- cobalt chart bar\nSELECT 2;");
        let again = scan(&t, Dialect::TSql);
        assert!(again.statements[0].directives.is_empty() && again.statements[1].directives.len() == 1);
        // same line: no edit
        assert!(rewrite_block(SCRIPT, &v, 0, "chart", 1, Some("-- cobalt chart bar x=Region y=Sales")).is_none());
        // layout
        let e = set_layout(SCRIPT, &v, Some(Layout::Canvas { columns: 3 })).unwrap();
        assert!(apply(SCRIPT, &e).starts_with("-- cobalt layout canvas columns=3\n\n-- cobalt chart"));
        let e = set_layout(SCRIPT, &v, None).unwrap();
        assert!(apply(SCRIPT, &e).starts_with("\n-- cobalt chart"));
        let plain = "SELECT 1;";
        let e = set_layout(plain, &scan(plain, Dialect::TSql), Some(Layout::Tabs)).unwrap();
        assert_eq!(apply(plain, &e), "-- cobalt layout tabs\nSELECT 1;");
    }

    #[test]
    fn kql_reads_its_comments_and_render() {
        let kql = "// cobalt layout tabs\n// cobalt format n=number0\nlet d = 1h;\nEvents | summarize n = count() by bin(T, d), Level\n| render timechart with (title='a, b', ycolumns=n, ['other one'], series='Level')\n\n.show tables\n\nEvents | take 5; Events | render barchart kind=stacked\n";
        let v = scan(kql, Dialect::Kql);
        assert_eq!((v.layout, v.statements.len()), (Some(Layout::Tabs), 4));
        assert_eq!(v.statements[0].directives.iter().map(|d| d.verb.key()).collect::<Vec<_>>(), ["format", "render"]);
        let Verb::Render(r) = &v.statements[0].directives[1].verb else { panic!() };
        assert_eq!(r, &Render { kind: ChartKind::Line, over_time: true, y: vec!["n".into(), "other one".into()], series: Some("Level".into()), ..Default::default() });
        assert!(v.statements[1].directives.is_empty() && v.statements[2].directives.is_empty());
        let Verb::Render(r) = &v.statements[3].directives[0].verb else { panic!() };
        assert_eq!((r.kind, r.stacked, r.horizontal), (ChartKind::Bar, true, true));
        assert_eq!(v.assign(0, 3), Some((3, 1)));
        // a change is written as a KQL comment, above the query's `let`
        let e = rewrite_block(kql, &v, 0, "chart", 1, Some("-- cobalt chart bar x=T")).unwrap();
        let t = apply(kql, &e);
        assert!(t.contains("n=number0\n// cobalt chart bar x=T\nlet d"), "{t}");
        let e = set_layout(kql, &v, Some(Layout::Canvas { columns: 3 })).unwrap();
        assert!(apply(kql, &e).starts_with("// cobalt layout canvas columns=3\n// cobalt format"));
        // a table is a grid
        assert!(scan("T | render table", Dialect::Kql).statements[0].directives.is_empty());
        let mut v = v;
        v.retain(false, true);
        assert_eq!((v.layout, v.statements[0].directives.len()), (None, 1));
    }

    #[test]
    fn completion_words() {
        let cols = vec!["Region".to_string(), "Sales".to_string(), "Order Date".to_string()];
        let (at, v) = complete("-- cob", &cols).unwrap();
        assert_eq!((at, v[0].1.as_str()), (3, "cobalt "));
        let (_, v) = complete("-- cobalt ", &cols).unwrap();
        assert_eq!(v.iter().map(|s| s.0.as_str()).collect::<Vec<_>>(), vec!["chart", "pivot", "format", "layout"]);
        let (_, v) = complete("-- cobalt chart b", &cols).unwrap();
        assert!(v.iter().any(|s| s.0 == "bar") && v.iter().any(|s| s.0 == "bins="));
        let (at, v) = complete("-- cobalt chart bar y=Sales,Or", &cols).unwrap();
        assert_eq!(at, "-- cobalt chart bar y=Sales,".len());
        assert_eq!(v[0].1, "\"Order Date\"");
        let (_, v) = complete("-- cobalt format S", &cols).unwrap();
        assert_eq!(v[0].1, "Sales=");
        let (_, v) = complete("-- cobalt format Sales=currency0+b", &cols).unwrap();
        assert_eq!(v[0].0, "bars");
        let (_, v) = complete("-- cobalt layout ", &cols).unwrap();
        assert!(v.iter().any(|s| s.0 == "tabs"));
        assert!(complete("-- just a note", &cols).is_none());
    }
}
