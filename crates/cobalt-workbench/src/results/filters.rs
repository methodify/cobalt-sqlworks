//! Top values and the filter builder for a result grid: the conditions as SQL, WHERE insertion,
//! and the top-values computation (the windows are in each front end).

use crate::state::{FilterBuilder, FilterCond, ResultSetView, TopValuesView};
use cobalt_results::{CellFormatter, ColumnFilter, FilterOp, ViewSpec};

/// The operators the builder offers, in menu order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CondOp {
    #[default]
    Equals,
    NotEquals,
    Contains,
    NotContains,
    StartsWith,
    EndsWith,
    Gt,
    Gte,
    Lt,
    Lte,
    Between,
    In,
    IsNull,
    NotNull,
}

impl CondOp {
    pub const ALL: [CondOp; 14] = [CondOp::Equals, CondOp::NotEquals, CondOp::Contains, CondOp::NotContains, CondOp::StartsWith, CondOp::EndsWith, CondOp::Gt, CondOp::Gte, CondOp::Lt, CondOp::Lte, CondOp::Between, CondOp::In, CondOp::IsNull, CondOp::NotNull];
    pub fn label(self) -> &'static str {
        match self {
            CondOp::Equals => "=",
            CondOp::NotEquals => "≠",
            CondOp::Contains => "contains",
            CondOp::NotContains => "does not contain",
            CondOp::StartsWith => "starts with",
            CondOp::EndsWith => "ends with",
            CondOp::Gt => ">",
            CondOp::Gte => "≥",
            CondOp::Lt => "<",
            CondOp::Lte => "≤",
            CondOp::Between => "between",
            CondOp::In => "is one of",
            CondOp::IsNull => "is NULL",
            CondOp::NotNull => "is not NULL",
        }
    }
    /// For the agent: `=`, `!=`, `contains`, `not_contains`, `starts_with`, `ends_with`, `>`,
    /// `>=`, `<`, `<=`, `between`, `in`, `is_null`, `not_null`.
    pub fn parse(s: &str) -> Option<CondOp> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "=" | "eq" | "equals" => CondOp::Equals,
            "!=" | "<>" | "ne" | "not_equals" => CondOp::NotEquals,
            "contains" => CondOp::Contains,
            "not_contains" => CondOp::NotContains,
            "starts_with" => CondOp::StartsWith,
            "ends_with" => CondOp::EndsWith,
            ">" | "gt" => CondOp::Gt,
            ">=" | "gte" => CondOp::Gte,
            "<" | "lt" => CondOp::Lt,
            "<=" | "lte" => CondOp::Lte,
            "between" => CondOp::Between,
            "in" => CondOp::In,
            "is_null" | "null" => CondOp::IsNull,
            "not_null" => CondOp::NotNull,
            _ => return None,
        })
    }
    pub fn takes_value(self) -> bool {
        !matches!(self, CondOp::IsNull | CondOp::NotNull)
    }
}

/// `a, b, c` → the values of an IN list (empty items dropped).
fn split_list(s: &str) -> Vec<String> {
    s.split(',').map(|v| v.trim().to_string()).filter(|v| !v.is_empty()).collect()
}

impl FilterCond {
    pub fn to_filter(&self) -> Option<ColumnFilter> {
        let v = self.value.trim().to_string();
        let op = match self.op {
            CondOp::Equals => FilterOp::Equals(v),
            CondOp::NotEquals => FilterOp::NotEquals(v),
            CondOp::Contains => FilterOp::Contains(v),
            CondOp::NotContains => FilterOp::NotContains(v),
            CondOp::StartsWith => FilterOp::StartsWith(v),
            CondOp::EndsWith => FilterOp::EndsWith(v),
            CondOp::Gt => FilterOp::Gt(v),
            CondOp::Gte => FilterOp::Gte(v),
            CondOp::Lt => FilterOp::Lt(v),
            CondOp::Lte => FilterOp::Lte(v),
            CondOp::Between => FilterOp::Between(v, self.value2.trim().to_string()),
            CondOp::In => FilterOp::In(split_list(&self.value).into_iter().collect()),
            CondOp::IsNull => FilterOp::IsNull,
            CondOp::NotNull => FilterOp::NotNull,
        };
        // a condition still being typed is left out rather than matching nothing
        if self.op.takes_value() && self.value.trim().is_empty() && !matches!(self.op, CondOp::Equals | CondOp::NotEquals) {
            return None;
        }
        Some(ColumnFilter { column: self.column, op })
    }

    pub fn from_filter(f: &ColumnFilter) -> FilterCond {
        let (op, value, value2) = match &f.op {
            FilterOp::Equals(v) => (CondOp::Equals, v.clone(), String::new()),
            FilterOp::NotEquals(v) => (CondOp::NotEquals, v.clone(), String::new()),
            FilterOp::Contains(v) => (CondOp::Contains, v.clone(), String::new()),
            FilterOp::NotContains(v) => (CondOp::NotContains, v.clone(), String::new()),
            FilterOp::StartsWith(v) => (CondOp::StartsWith, v.clone(), String::new()),
            FilterOp::EndsWith(v) => (CondOp::EndsWith, v.clone(), String::new()),
            FilterOp::Gt(v) => (CondOp::Gt, v.clone(), String::new()),
            FilterOp::Gte(v) => (CondOp::Gte, v.clone(), String::new()),
            FilterOp::Lt(v) => (CondOp::Lt, v.clone(), String::new()),
            FilterOp::Lte(v) => (CondOp::Lte, v.clone(), String::new()),
            FilterOp::Between(a, b) => (CondOp::Between, a.clone(), b.clone()),
            FilterOp::In(set) => {
                let mut v: Vec<&String> = set.iter().collect();
                v.sort();
                (CondOp::In, v.into_iter().cloned().collect::<Vec<_>>().join(", "), String::new())
            }
            FilterOp::IsNull => (CondOp::IsNull, String::new(), String::new()),
            FilterOp::NotNull => (CondOp::NotNull, String::new(), String::new()),
        };
        FilterCond { column: f.column, op, value, value2 }
    }
}

impl FilterBuilder {
    /// The builder over the grid's current filters.
    pub fn from_view(v: &ViewSpec) -> FilterBuilder {
        FilterBuilder { all: v.filters.iter().map(FilterCond::from_filter).collect(), any: v.any_groups.iter().map(|g| g.iter().map(FilterCond::from_filter).collect()).collect(), open: true, error: None }
    }
    /// The view the builder describes, keeping `base`'s sort.
    pub fn to_view(&self, base: &ViewSpec) -> ViewSpec {
        ViewSpec { filters: self.all.iter().filter_map(FilterCond::to_filter).collect(), sort: base.sort.clone(), any_groups: self.any.iter().map(|g| g.iter().filter_map(FilterCond::to_filter).collect::<Vec<_>>()).filter(|g| !g.is_empty()).collect() }
    }
}

// ---------------------------------------------------------------------------------------------
// Apply to Query: the conditions as SQL, written into the query's WHERE clause
// ---------------------------------------------------------------------------------------------

/// How names and text are written for the tab's engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SqlFlavor {
    /// `[name]`, `N'text'`.
    TSql,
    /// `"name"`, `'text'`; booleans as TRUE / FALSE when `pg`.
    Ansi { pg: bool },
    /// `` `name` ``, `'text'` (Spark, the local engine).
    Backtick,
}

impl SqlFlavor {
    pub fn name(self, n: &str) -> String {
        match self {
            SqlFlavor::TSql => format!("[{}]", n.replace(']', "]]")),
            SqlFlavor::Ansi { .. } => format!("\"{}\"", n.replace('"', "\"\"")),
            SqlFlavor::Backtick => format!("`{}`", n.replace('`', "``")),
        }
    }
    fn text(self, s: &str) -> String {
        let q = s.replace('\'', "''");
        if self == SqlFlavor::TSql { format!("N'{q}'") } else { format!("'{q}'") }
    }
    pub fn literal(self, t: &cobalt_core::SqlType, v: &str) -> String {
        crate::editq::literal_for(t, Some(v), matches!(self, SqlFlavor::Ansi { pg: true }), self == SqlFlavor::TSql)
    }
    /// `LIKE` with `%` / `_` in the value escaped (`ESCAPE '\'` everywhere).
    fn like(self, col: &str, pattern_before: &str, v: &str, pattern_after: &str, not: bool) -> String {
        let esc = v.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
        let esc = if self == SqlFlavor::TSql { esc.replace('[', "\\[") } else { esc };
        format!("{col} {}LIKE {} ESCAPE '\\'", if not { "NOT " } else { "" }, self.text(&format!("{pattern_before}{esc}{pattern_after}")))
    }
}

/// One condition as SQL, or None when it has no value yet.
fn cond_sql(c: &FilterCond, columns: &[cobalt_core::ColumnInfo], f: SqlFlavor) -> Option<String> {
    let col = columns.get(c.column)?;
    let n = f.name(&col.name);
    let v = c.value.trim();
    let lit = |s: &str| f.literal(&col.sql_type, s);
    if c.op.takes_value() && v.is_empty() && !matches!(c.op, CondOp::Equals | CondOp::NotEquals) {
        return None;
    }
    Some(match c.op {
        CondOp::Equals => format!("{n} = {}", lit(v)),
        CondOp::NotEquals => format!("({n} <> {} OR {n} IS NULL)", lit(v)),
        CondOp::Contains => f.like(&n, "%", v, "%", false),
        CondOp::NotContains => format!("({} OR {n} IS NULL)", f.like(&n, "%", v, "%", true)),
        CondOp::StartsWith => f.like(&n, "", v, "%", false),
        CondOp::EndsWith => f.like(&n, "%", v, "", false),
        CondOp::Gt => format!("{n} > {}", lit(v)),
        CondOp::Gte => format!("{n} >= {}", lit(v)),
        CondOp::Lt => format!("{n} < {}", lit(v)),
        CondOp::Lte => format!("{n} <= {}", lit(v)),
        CondOp::Between => format!("{n} BETWEEN {} AND {}", lit(v), lit(c.value2.trim())),
        CondOp::In => {
            let items = split_list(v);
            if items.is_empty() {
                return None;
            }
            format!("{n} IN ({})", items.iter().map(|s| lit(s)).collect::<Vec<_>>().join(", "))
        }
        CondOp::IsNull => format!("{n} IS NULL"),
        CondOp::NotNull => format!("{n} IS NOT NULL"),
    })
}

/// The builder's conditions as one SQL condition (None when there are none).
pub fn where_condition(b: &FilterBuilder, columns: &[cobalt_core::ColumnInfo], f: SqlFlavor) -> Option<String> {
    let mut parts: Vec<String> = b.all.iter().filter_map(|c| cond_sql(c, columns, f)).collect();
    for g in &b.any {
        let alts: Vec<String> = g.iter().filter_map(|c| cond_sql(c, columns, f)).collect();
        match alts.len() {
            0 => {}
            1 => parts.push(alts.into_iter().next().unwrap()),
            _ => parts.push(format!("({})", alts.join(" OR "))),
        }
    }
    if parts.is_empty() { None } else { Some(parts.join("\n  AND ")) }
}

/// `script` with `cond` added to its WHERE clause: `WHERE (existing) AND (cond)`, or a new
/// `WHERE cond` before GROUP BY / HAVING / ORDER BY / LIMIT / OFFSET / FETCH / OPTION. Only a
/// single SELECT with a FROM and no UNION / INTERSECT / EXCEPT at its top level qualifies.
pub fn add_where(script: &str, cond: &str) -> Result<String, String> {
    use cobalt_sql::lexer::{tokenize, TokenKind};
    let body = script.trim_end();
    let body = body.strip_suffix(';').unwrap_or(body).trim_end();
    if cobalt_sql::statements::statements(body).len() != 1 {
        return Err("Apply to Query needs a query with a single statement.".into());
    }
    let toks: Vec<_> = tokenize(body).into_iter().filter(|t| !t.kind.is_trivia()).collect();
    let text = |i: usize| &body[toks[i].start..toks[i].end];
    let up = |i: usize| text(i).to_ascii_uppercase();
    if toks.is_empty() || !matches!(up(0).as_str(), "SELECT" | "WITH") {
        return Err("Apply to Query works on a SELECT.".into());
    }
    let mut depth = 0i32;
    let (mut from, mut where_at, mut stop) = (None, None, None);
    for i in 0..toks.len() {
        match text(i) {
            "(" => depth += 1,
            ")" => depth -= 1,
            _ => {}
        }
        if depth != 0 || toks[i].kind == TokenKind::String {
            continue;
        }
        match up(i).as_str() {
            "UNION" | "INTERSECT" | "EXCEPT" => return Err("Apply to Query does not rewrite a UNION, INTERSECT or EXCEPT; filter the grid instead.".into()),
            "FROM" if from.is_none() => from = Some(i),
            "WHERE" if from.is_some() && where_at.is_none() => where_at = Some(i),
            "GROUP" | "HAVING" | "ORDER" | "LIMIT" | "OFFSET" | "FETCH" | "OPTION" | "WINDOW" | "QUALIFY" | "FOR" if from.is_some() && stop.is_none() => stop = Some(i),
            _ => {}
        }
    }
    if from.is_none() {
        return Err("Apply to Query needs a SELECT … FROM.".into());
    }
    let end = stop.map(|i| toks[i].start).unwrap_or(body.len());
    let out = match where_at {
        Some(w) => {
            let existing = body[toks[w].end..end].trim();
            format!("{}WHERE ({existing})\n  AND {}\n{}", &body[..toks[w].start], wrap(cond), body[end..].trim_start())
        }
        None => format!("{}\nWHERE {}\n{}", body[..end].trim_end(), cond, body[end..].trim_start()),
    };
    Ok(out.trim_end().to_string())
}

fn wrap(cond: &str) -> String {
    if cond.contains("\n  AND ") { format!("({cond})") } else { cond.to_string() }
}

/// Open the Top values window for a column (computed now, over the visible rows). The values are the
/// text that a filter compares, without the column's number format.
pub fn open_top_values(view: &mut ResultSetView, column: usize) {
    let values = view.rs.top_values(column, &CellFormatter::default(), 200, 2_000_000);
    view.grid.top_values = Some(TopValuesView { column, values });
}

#[cfg(test)]
mod tests {
    use super::*;
    use cobalt_core::{ColumnInfo, SqlType};

    fn cols() -> Vec<ColumnInfo> {
        vec![ColumnInfo::new("id", SqlType::Int, false, 0), ColumnInfo::new("name", SqlType::NVarChar { len: None }, true, 1), ColumnInfo::new("order", SqlType::Int, true, 2)]
    }

    #[test]
    fn conditions_as_sql() {
        let b = FilterBuilder {
            all: vec![FilterCond { column: 1, op: CondOp::Contains, value: "50%_off".into(), value2: String::new() }, FilterCond { column: 0, op: CondOp::Between, value: "1".into(), value2: "9".into() }],
            any: vec![vec![FilterCond { column: 2, op: CondOp::In, value: "1, 2".into(), value2: String::new() }, FilterCond { column: 2, op: CondOp::IsNull, value: String::new(), value2: String::new() }]],
            open: true,
            error: None,
        };
        let t = where_condition(&b, &cols(), SqlFlavor::TSql).unwrap();
        assert_eq!(t, "[name] LIKE N'%50\\%\\_off%' ESCAPE '\\'\n  AND [id] BETWEEN 1 AND 9\n  AND ([order] IN (1, 2) OR [order] IS NULL)");
        let a = where_condition(&b, &cols(), SqlFlavor::Ansi { pg: true }).unwrap();
        assert!(a.starts_with("\"name\" LIKE '%50"));
    }

    #[test]
    fn where_is_added_or_extended() {
        assert_eq!(add_where("SELECT * FROM t ORDER BY id", "x = 1").unwrap(), "SELECT * FROM t\nWHERE x = 1\nORDER BY id");
        assert_eq!(add_where("SELECT TOP (10) * FROM t WHERE a = 1 OR b = 2;", "x = 1").unwrap(), "SELECT TOP (10) * FROM t WHERE (a = 1 OR b = 2)\n  AND x = 1");
        assert_eq!(add_where("SELECT * FROM (SELECT 1 AS a FROM s WHERE 1=1) q LIMIT 5", "x = 1").unwrap(), "SELECT * FROM (SELECT 1 AS a FROM s WHERE 1=1) q\nWHERE x = 1\nLIMIT 5");
        assert!(add_where("SELECT 1 FROM a UNION SELECT 2 FROM b", "x = 1").is_err());
        assert!(add_where("SELECT 1; SELECT 2", "x = 1").is_err());
        assert!(add_where("UPDATE t SET a = 1", "x = 1").is_err());
    }
}
