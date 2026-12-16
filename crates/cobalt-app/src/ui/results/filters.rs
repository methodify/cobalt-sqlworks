//! Top values and the filter builder for a result grid.
//!
//! *Top values* counts the most frequent values of one column over the visible rows; a click
//! keeps only that value, the × hides it. The *filter builder* edits the grid's filters as a
//! list of conditions that must all hold plus OR groups (`A AND B AND (C OR D)`), applies them
//! to the grid, or writes them into the query's WHERE clause and runs it again (*Apply to
//! Query*), so the server does the filtering.

use crate::state::{FilterBuilder, FilterCond, ResultSetView, TopValuesView};
use crate::ui::results::ResultsAction;
use crate::ui::theme::Theme;
use cobalt_results::{CellFormatter, ColumnFilter, FilterOp, ViewSpec};
use egui::{RichText, Ui};
use egui_phosphor::regular as icons;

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
    fn takes_value(self) -> bool {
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

// ---------------------------------------------------------------------------------------------
// Windows
// ---------------------------------------------------------------------------------------------

/// The Top values window of a result set.
pub fn top_values_window(ctx: &egui::Context, tab_id: cobalt_core::TabId, set: usize, view: &mut ResultSetView, theme: &Theme, actions: &mut Vec<ResultsAction>) {
    let Some(tv) = view.grid.top_values.as_mut() else { return };
    let mut open = true;
    let name = view.rs.columns.get(tv.column).map(|c| c.name.clone()).unwrap_or_default();
    crate::ui::chrome::Window::new(format!("Top values · {name}"))
        .id(egui::Id::unique(("top-values", tab_id, set)))
        .open(&mut open)
        .default_width(420.0)
        .default_height(440.0)
        .resizable(true)
        .show(ctx, theme, |ui| {
            let t = &tv.values;
            ui.label(RichText::new(format!("{} rows{} · {} distinct · {} NULL · click a value to keep only it, × to hide it", crate::state::fmt_count(t.scanned as u64), if t.capped { " (capped)" } else { "" }, crate::state::fmt_count(t.distinct as u64), crate::state::fmt_count(t.nulls))).size(11.0).color(theme.text_muted));
            ui.add_space(4.0);
            let max = t.values.first().map(|v| v.1).unwrap_or(1).max(1) as f32;
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                for (value, n) in &t.values {
                    ui.horizontal(|ui| {
                        let shown = if value.chars().count() > 40 { format!("{}…", value.chars().take(40).collect::<String>()) } else if value.is_empty() { "(empty)".into() } else { value.clone() };
                        let (rect, _) = ui.allocate_exact_size(egui::vec2(90.0, 14.0), egui::Sense::hover());
                        let w = rect.width() * (*n as f32 / max);
                        ui.painter().rect_filled(egui::Rect::from_min_size(rect.min, egui::vec2(w.max(1.0), rect.height())), 2.0, theme.accent.gamma_multiply(0.6));
                        let pct = if t.scanned > 0 { 100.0 * *n as f64 / t.scanned as f64 } else { 0.0 };
                        ui.label(RichText::new(format!("{:>8}  {pct:>5.1}%", crate::state::fmt_count(*n))).monospace().size(11.0).color(theme.text_muted));
                        let r = ui.add(egui::Label::new(RichText::new(shown)).sense(egui::Sense::click()));
                        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("top value {value}")));
                        if r.on_hover_text("Keep only rows with this value").clicked() {
                            actions.push(ResultsAction::TopValueFilter { set, column: tv.column, value: value.clone(), exclude: false });
                        }
                        let x = ui.add(egui::Button::new(RichText::new(icons::X).size(10.0).color(theme.text_faint)).frame(false));
                        x.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("top value {value} hide")));
                        if x.on_hover_text("Hide rows with this value").clicked() {
                            actions.push(ResultsAction::TopValueFilter { set, column: tv.column, value: value.clone(), exclude: true });
                        }
                    });
                }
            });
        });
    if !open {
        view.grid.top_values = None;
    }
}

/// The filter builder window of a result set.
pub fn builder_window(ctx: &egui::Context, tab_id: cobalt_core::TabId, set: usize, view: &mut ResultSetView, theme: &Theme, can_query: bool, actions: &mut Vec<ResultsAction>) {
    let Some(b) = view.grid.builder.as_mut() else { return };
    let columns: Vec<String> = view.rs.columns.iter().map(|c| c.name.clone()).collect();
    let mut open = b.open;
    crate::ui::chrome::Window::new(format!("Filter · result {}", set + 1))
        .id(egui::Id::unique(("filter-builder", tab_id, set)))
        .open(&mut open)
        .default_width(620.0)
        .default_height(360.0)
        .resizable(true)
        .show(ctx, theme, |ui| {
            ui.label(RichText::new("Rows must match every condition, and at least one condition of each OR group.").size(11.0).color(theme.text_muted));
            ui.add_space(4.0);
            egui::ScrollArea::vertical().auto_shrink([false, true]).max_height(260.0).show(ui, |ui| {
                cond_list(ui, &mut b.all, &columns, ("all", 0));
                if ui.small_button(format!("{} Condition", icons::PLUS)).clicked() {
                    b.all.push(FilterCond::default());
                }
                let mut drop_group = None;
                for (gi, g) in b.any.iter_mut().enumerate() {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("and any of (OR group {})", gi + 1)).strong().size(12.0));
                        if ui.small_button(icons::TRASH).on_hover_text("Remove this group").clicked() {
                            drop_group = Some(gi);
                        }
                    });
                    cond_list(ui, g, &columns, ("any", gi + 1));
                    if ui.small_button(format!("{} Alternative", icons::PLUS)).clicked() {
                        g.push(FilterCond::default());
                    }
                }
                if let Some(gi) = drop_group {
                    b.any.remove(gi);
                }
                ui.add_space(6.0);
                if ui.small_button(format!("{} OR group", icons::PLUS)).on_hover_text("A group of alternatives: rows match when any of them holds").clicked() {
                    b.any.push(vec![FilterCond::default(), FilterCond::default()]);
                }
            });
            if let Some(e) = &b.error {
                ui.colored_label(theme.error, e);
            }
            ui.separator();
            ui.horizontal(|ui| {
                let r = ui.button("Apply");
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "filter builder apply"));
                if r.on_hover_text("Filter the grid (the rows already fetched)").clicked() {
                    actions.push(ResultsAction::ApplyBuilder { set, to_query: false });
                }
                let r = ui.add_enabled(can_query, egui::Button::new("Apply to Query"));
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "filter builder apply to query"));
                if r.on_hover_text("Write the conditions into the query's WHERE clause and run it again, so the server filters").on_disabled_hover_text("Only a query tab on a connection can be rewritten").clicked() {
                    actions.push(ResultsAction::ApplyBuilder { set, to_query: true });
                }
                if ui.button("Clear").clicked() {
                    b.all.clear();
                    b.any.clear();
                    actions.push(ResultsAction::ApplyBuilder { set, to_query: false });
                }
            });
        });
    if let Some(b) = view.grid.builder.as_mut() {
        b.open = open;
    }
}

fn cond_list(ui: &mut Ui, conds: &mut Vec<FilterCond>, columns: &[String], salt: (&str, usize)) {
    let mut remove = None;
    for (i, c) in conds.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt(("fb-col", salt, i)).width(160.0).selected_text(columns.get(c.column).cloned().unwrap_or_default()).show_ui(ui, |ui| {
                for (ci, name) in columns.iter().enumerate() {
                    ui.selectable_value(&mut c.column, ci, name);
                }
            });
            egui::ComboBox::from_id_salt(("fb-op", salt, i)).width(120.0).selected_text(c.op.label()).show_ui(ui, |ui| {
                for op in CondOp::ALL {
                    ui.selectable_value(&mut c.op, op, op.label());
                }
            });
            if c.op.takes_value() {
                ui.add(egui::TextEdit::singleline(&mut c.value).desired_width(if c.op == CondOp::Between { 90.0 } else { 180.0 }).hint_text(if c.op == CondOp::In { "a, b, c" } else { "value" }));
                if c.op == CondOp::Between {
                    ui.label("and");
                    ui.add(egui::TextEdit::singleline(&mut c.value2).desired_width(90.0));
                }
            }
            if ui.small_button(icons::X).on_hover_text("Remove").clicked() {
                remove = Some(i);
            }
        });
    }
    if let Some(i) = remove {
        conds.remove(i);
    }
}

/// Open the Top values window for a column (computed now, over the visible rows).
pub fn open_top_values(view: &mut ResultSetView, column: usize, fmt: &CellFormatter) {
    let values = view.rs.top_values(column, fmt, 200, 2_000_000);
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
