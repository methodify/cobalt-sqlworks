//! The model explorer under an Analysis Services model: tables (columns, measures, hierarchies),
//! relationships and calculation groups, as rows of the Servers tree. Rows insert DAX into the
//! active DAX tab or run quick queries (`ModelAction`). Port of egui's `ui/model_tree.rs`.

use super::menu::{it, Item};
use super::tree::{Row, RowKind, Tint};
use cobalt_core::tabular::{dax_column_ref, dax_measure_ref, dax_table_ref, Column, Measure, ModelCatalog, TabularDataType, TabularTarget, Table};
use cobalt_workbench::actions::{ModelAction, TreeAction};
use cobalt_workbench::state::Loadable;
use cobalt_workbench::tabularq;
use crate::kit::ph;
use std::collections::HashSet;
use std::sync::Arc;

const MAX_HOVER_EXPR: usize = 600;

#[derive(Clone, Debug)]
pub enum ModelRow {
    /// The Tables folder (its menu is the model's: new query, metadata, show hidden…).
    Tables { target: TabularTarget, cat: Arc<ModelCatalog>, id: String },
    /// A folder or hierarchy row that only opens and closes.
    Toggle(String),
    Relationship { target: TabularTarget, insert: String },
    Table { target: TabularTarget, cat: Arc<ModelCatalog>, table: String, id: String, measures: usize },
    Column { target: TabularTarget, table: String, column: String },
    Measure { target: TabularTarget, cat: Arc<ModelCatalog>, table: String, measure: String },
    Level { target: TabularTarget, table: String, column: String },
    /// A model that failed to load: the row carries a Retry button.
    Retry { target: TabularTarget },
    Leaf,
}

fn row(m: ModelRow, depth: usize, icon: &'static str, label: impl Into<String>, sub: impl Into<String>, a11y: String, parent: &str) -> Row {
    let sub: String = sub.into();
    let mut r = Row::new(RowKind::Model(m), depth, icon, label, "", parent).a11y(a11y).tint(Tint::Accent);
    r.key = format!("{parent}/{}", r.a11y);
    if !sub.is_empty() {
        r.detail = Some(sub);
    }
    r
}

fn muted(depth: usize, text: &str, parent: &str) -> Row {
    let mut r = Row::note(depth, "", text, parent);
    r.label_tint = Some(Tint::Faint);
    r
}

fn first_line(s: &str) -> String {
    s.lines().next().unwrap_or("").chars().take(90).collect()
}

/// The explorer's rows for `target` at `depth`. `expanded` holds open node ids.
pub fn rows(out: &mut Vec<Row>, target: &TabularTarget, catalog: Option<&Loadable<Arc<ModelCatalog>>>, expanded: &HashSet<String>, show_hidden: bool, depth: usize, parent: &str) {
    match catalog {
        Some(Loadable::Loaded(cat)) => tree(out, target, cat, expanded, show_hidden, depth, parent),
        Some(Loadable::Failed(e)) => {
            let mut r = row(ModelRow::Retry { target: target.clone() }, depth, ph::WARNING, first_line(e), "", first_line(e), parent).tint(Tint::Warning).tip(e.clone());
            r.label_tint = Some(Tint::Warning);
            out.push(r);
        }
        _ => {
            let mut r = Row::note(depth, ph::CIRCLE_NOTCH, "loading the model…", parent).loading(true);
            r.label_tint = Some(Tint::Muted);
            out.push(r);
        }
    }
}

fn tree(out: &mut Vec<Row>, target: &TabularTarget, cat: &Arc<ModelCatalog>, expanded: &HashSet<String>, show_hidden: bool, depth: usize, parent: &str) {
    let key = target.key();
    let model = target.model().to_string();
    let tables: Vec<&Table> = cat.tables.iter().filter(|t| show_hidden || !t.hidden).collect();
    let hidden_tables = cat.tables.len() - tables.len();
    // Tables
    let tid = format!("{key}/tables");
    let open = expanded.contains(&tid);
    let sub = if hidden_tables > 0 && !show_hidden { format!("{} · {hidden_tables} hidden", tables.len()) } else { tables.len().to_string() };
    out.push(row(ModelRow::Tables { target: target.clone(), cat: cat.clone(), id: tid.clone() }, depth, ph::TABLE, "Tables", sub, format!("model tables {model}"), parent).open(open));
    if open {
        for t in &tables {
            table(out, target, cat, &key, t, expanded, show_hidden, depth + 1, &tid);
        }
    }
    // Relationships
    let rid = format!("{key}/rel");
    let open = expanded.contains(&rid);
    let active = cat.relationships.iter().filter(|r| r.active).count();
    let sub = if active == cat.relationships.len() { cat.relationships.len().to_string() } else { format!("{} · {active} active", cat.relationships.len()) };
    out.push(row(ModelRow::Toggle(rid.clone()), depth, ph::LINK, "Relationships", sub, format!("model relationships {model}"), parent).open(open));
    if open {
        for rel in &cat.relationships {
            let both = rel.cross_filter.to_ascii_lowercase().contains("both");
            // the accessible name keeps egui's glyph; the label shows a plain arrow
            let a11y_label = format!("{}[{}] {} {}[{}]", rel.from_table, rel.from_column, if both { ph::ARROWS_LEFT_RIGHT } else { ph::ARROW_RIGHT }, rel.to_table, rel.to_column);
            let label = format!("{}[{}] {} {}[{}]", rel.from_table, rel.from_column, if both { "↔" } else { "→" }, rel.to_table, rel.to_column);
            let card = format!("{}:{}", short_card(&rel.from_cardinality), short_card(&rel.to_cardinality));
            let sub = if rel.active { card } else { format!("{card} · inactive") };
            let tip = format!("{} ({}) → {} ({})\ncross filter: {}\n{}", rel.from_table, rel.from_cardinality, rel.to_table, rel.to_cardinality, rel.cross_filter, if rel.active { "active" } else { "inactive (USERELATIONSHIP activates it in a query)" });
            let insert = format!("USERELATIONSHIP({}, {})", dax_column_ref(&rel.from_table, &rel.from_column), dax_column_ref(&rel.to_table, &rel.to_column));
            out.push(row(ModelRow::Relationship { target: target.clone(), insert }, depth + 1, if rel.active { ph::LINK } else { ph::LINK_BREAK }, label, sub, format!("relationship {a11y_label}"), &rid).tip(tip));
        }
        if cat.relationships.is_empty() {
            out.push(muted(depth + 1, "no relationships", &rid));
        }
    }
    if !cat.calculation_groups.is_empty() {
        let cid = format!("{key}/cg");
        let open = expanded.contains(&cid);
        out.push(row(ModelRow::Toggle(cid.clone()), depth, ph::CALCULATOR, "Calculation groups", cat.calculation_groups.len().to_string(), format!("model calculation groups {model}"), parent).open(open));
        if open {
            for g in &cat.calculation_groups {
                out.push(row(ModelRow::Leaf, depth + 1, ph::CALCULATOR, g.table.clone(), format!("{} items", g.items.len()), format!("calculation group {}", g.table), &cid).tip(g.items.join("\n")));
            }
        }
    }
}

fn short_card(c: &str) -> &'static str {
    if c.to_ascii_lowercase().starts_with("many") { "*" } else { "1" }
}

#[allow(clippy::too_many_arguments)]
fn table(out: &mut Vec<Row>, target: &TabularTarget, cat: &Arc<ModelCatalog>, key: &str, t: &Table, expanded: &HashSet<String>, show_hidden: bool, depth: usize, parent: &str) {
    let id = format!("{key}/t/{}", t.name);
    let open = expanded.contains(&id);
    let cols = t.columns.iter().filter(|c| show_hidden || !c.hidden).count();
    let meas = t.measures.iter().filter(|m| show_hidden || !m.hidden).count();
    let mut sub = format!("{cols} col");
    if meas > 0 {
        sub.push_str(&format!(" · {meas} meas"));
    }
    if let Some(sm) = &t.storage_mode {
        if !sm.is_empty() && sm != "Import" {
            sub.push_str(&format!(" · {sm}"));
        }
    }
    if t.hidden {
        sub.push_str(" · hidden");
    }
    let icon = if t.expression.is_some() { ph::FUNCTION } else { ph::TABLE };
    out.push(row(ModelRow::Table { target: target.clone(), cat: cat.clone(), table: t.name.clone(), id: id.clone(), measures: meas }, depth, icon, t.name.clone(), sub, format!("model table {}", t.name), parent).open(open).tip(table_hover(t)));
    if !open {
        return;
    }
    for c in t.columns.iter().filter(|c| show_hidden || !c.hidden) {
        column_row(out, target, t, c, depth + 1, &id);
    }
    for m in t.measures.iter().filter(|m| show_hidden || !m.hidden) {
        measure_row(out, target, cat, t, m, depth + 1, &id);
    }
    for h in t.hierarchies.iter().filter(|h| show_hidden || !h.hidden) {
        let hid = format!("{id}/h/{}", h.name);
        let open = expanded.contains(&hid);
        out.push(row(ModelRow::Toggle(hid.clone()), depth + 1, ph::TREE_STRUCTURE, h.name.clone(), format!("hierarchy · {} levels", h.levels.len()), format!("hierarchy {}", h.name), &id).open(open));
        if open {
            for l in &h.levels {
                out.push(row(ModelRow::Level { target: target.clone(), table: t.name.clone(), column: l.column.clone() }, depth + 2, ph::DOT_OUTLINE, l.name.clone(), l.column.clone(), format!("level {}", l.name), &hid));
            }
        }
    }
    if cols + meas == 0 {
        out.push(muted(depth + 1, "nothing visible", &id));
    }
}

fn table_hover(t: &Table) -> String {
    let mut s = format!("{}\n{} columns · {} measures · {} hierarchies", t.name, t.columns.len(), t.measures.len(), t.hierarchies.len());
    if let Some(sm) = &t.storage_mode {
        s.push_str(&format!("\nstorage: {sm}"));
    }
    if let Some(d) = t.description.as_deref().filter(|d| !d.trim().is_empty()) {
        s.push_str(&format!("\n\n{d}"));
    }
    if let Some(e) = t.expression.as_deref().filter(|e| !e.trim().is_empty()) {
        s.push_str(&format!("\n\ncalculated table:\n{}", clip(e)));
    }
    s
}

fn clip(e: &str) -> String {
    if e.chars().count() > MAX_HOVER_EXPR {
        let mut s: String = e.chars().take(MAX_HOVER_EXPR).collect();
        s.push('…');
        s
    } else {
        e.to_string()
    }
}

fn column_row(out: &mut Vec<Row>, target: &TabularTarget, t: &Table, c: &Column, depth: usize, parent: &str) {
    let icon = if c.key {
        ph::KEY
    } else if c.calculated {
        ph::FUNCTION
    } else {
        match c.data_type {
            TabularDataType::String => ph::TEXT_AA,
            TabularDataType::DateTime => ph::CALENDAR_BLANK,
            TabularDataType::Boolean => ph::TOGGLE_LEFT,
            TabularDataType::Int64 | TabularDataType::Double | TabularDataType::Decimal => ph::HASH,
            _ => ph::COLUMNS,
        }
    };
    let mut sub = c.data_type.label().to_string();
    if c.hidden {
        sub.push_str(" · hidden");
    }
    out.push(row(ModelRow::Column { target: target.clone(), table: t.name.clone(), column: c.name.clone() }, depth, icon, c.name.clone(), sub, format!("column {}[{}]", t.name, c.name), parent).tip(column_hover(t, c)));
}

fn column_hover(t: &Table, c: &Column) -> String {
    let mut s = format!("{}\n{}", dax_column_ref(&t.name, &c.name), c.data_type.label());
    if c.key {
        s.push_str(" · key");
    }
    if c.hidden {
        s.push_str(" · hidden");
    }
    if let Some(f) = c.format_string.as_deref().filter(|f| !f.is_empty()) {
        s.push_str(&format!("\nformat: {f}"));
    }
    if let Some(sb) = c.sort_by_column.as_deref().filter(|f| !f.is_empty()) {
        s.push_str(&format!("\nsort by: {sb}"));
    }
    if let Some(sm) = c.summarize_by.as_deref().filter(|f| !f.is_empty() && *f != "Default") {
        s.push_str(&format!("\nsummarize by: {sm}"));
    }
    if let Some(f) = c.display_folder.as_deref().filter(|f| !f.is_empty()) {
        s.push_str(&format!("\nfolder: {f}"));
    }
    if let Some(d) = c.description.as_deref().filter(|d| !d.trim().is_empty()) {
        s.push_str(&format!("\n\n{d}"));
    }
    if let Some(e) = c.expression.as_deref().filter(|e| !e.trim().is_empty()) {
        s.push_str(&format!("\n\n= {}", clip(e)));
    }
    s
}

fn measure_row(out: &mut Vec<Row>, target: &TabularTarget, cat: &Arc<ModelCatalog>, t: &Table, m: &Measure, depth: usize, parent: &str) {
    let mut sub = String::from("measure");
    if let Some(f) = m.format_string.as_deref().filter(|f| !f.is_empty()) {
        sub = format!("measure · {f}");
    }
    if m.hidden {
        sub.push_str(" · hidden");
    }
    out.push(row(ModelRow::Measure { target: target.clone(), cat: cat.clone(), table: t.name.clone(), measure: m.name.clone() }, depth, ph::SIGMA, m.name.clone(), sub, format!("measure {}", m.name), parent).tip(measure_hover(t, m)));
}

fn measure_hover(t: &Table, m: &Measure) -> String {
    let mut s = format!("{} · {}\n{}", dax_measure_ref(&m.name), t.name, m.data_type.label());
    if let Some(f) = m.format_string.as_deref().filter(|f| !f.is_empty()) {
        s.push_str(&format!("\nformat: {f}"));
    }
    if let Some(f) = m.display_folder.as_deref().filter(|f| !f.is_empty()) {
        s.push_str(&format!("\nfolder: {f}"));
    }
    if let Some(d) = m.description.as_deref().filter(|d| !d.trim().is_empty()) {
        s.push_str(&format!("\n\n{d}"));
    }
    match m.expression.as_deref().filter(|e| !e.trim().is_empty()) {
        Some(e) => s.push_str(&format!("\n\n= {}", clip(e))),
        None => s.push_str("\n\n(expression not visible with this access)"),
    }
    s
}

/// A single click.
pub fn click(m: &ModelRow) -> Vec<ModelAction> {
    match m {
        ModelRow::Tables { id, .. } | ModelRow::Toggle(id) | ModelRow::Table { id, .. } => vec![ModelAction::ToggleNode(id.clone())],
        _ => vec![],
    }
}

/// A double click: top rows of a table, a column or measure reference into the DAX tab.
pub fn double_click(m: &ModelRow) -> Option<ModelAction> {
    match m {
        ModelRow::Table { target, table, .. } => Some(ModelAction::Query { target: target.clone(), text: tabularq::q_top_rows(table, 100), run: true }),
        ModelRow::Column { target, table, column } => Some(ModelAction::Insert { target: target.clone(), text: dax_column_ref(table, column) }),
        ModelRow::Measure { target, measure, .. } => Some(ModelAction::Insert { target: target.clone(), text: dax_measure_ref(measure) }),
        _ => None,
    }
}

fn act(label: impl Into<String>, a: ModelAction) -> Item {
    it(label, TreeAction::Model(a))
}

/// The row's context menu.
pub fn menu(m: &ModelRow, show_hidden: bool) -> Vec<Item> {
    let q = |target: &TabularTarget, text: String, run: bool| ModelAction::Query { target: target.clone(), text, run };
    match m {
        ModelRow::Tables { target, cat, .. } => vec![
            act("New DAX query", q(target, String::new(), false)),
            act("Explore", ModelAction::Explore { target: target.clone(), spec: None }),
            act("Model metadata (INFO.VIEW)", q(target, tabularq::q_info(), true)),
            act("Define all measures", q(target, tabularq::q_define_all(cat, None), false)),
            Item::Sep,
            act("Show hidden", ModelAction::ToggleHidden).checked(show_hidden),
            act("Refresh model", ModelAction::Refresh { target: target.clone() }),
        ],
        ModelRow::Relationship { target, insert } => vec![act("Insert USERELATIONSHIP(…)", ModelAction::Insert { target: target.clone(), text: insert.clone() })],
        ModelRow::Table { target, cat, table, measures, .. } => {
            let mut v = vec![act("Top 100 rows", q(target, tabularq::q_top_rows(table, 100), true)), act("Count rows", q(target, tabularq::q_count_rows(table), true))];
            if *measures > 0 {
                v.push(act("Define this table's measures", q(target, tabularq::q_define_all(cat, Some(table)), false)));
            }
            v.push(Item::Sep);
            v.push(act(format!("Insert {}", dax_table_ref(table)), ModelAction::Insert { target: target.clone(), text: dax_table_ref(table) }));
            v.push(act("Copy name", ModelAction::Copy(dax_table_ref(table))));
            v
        }
        ModelRow::Column { target, table, column } => vec![
            act("Distinct values", q(target, tabularq::q_distinct(table, column), true)),
            act("Summary (rows, distinct, blanks, min, max)", q(target, tabularq::q_column_summary(table, column), true)),
            Item::Sep,
            act(format!("Insert {}", dax_column_ref(table, column)), ModelAction::Insert { target: target.clone(), text: dax_column_ref(table, column) }),
            act("Copy reference", ModelAction::Copy(dax_column_ref(table, column))),
        ],
        ModelRow::Measure { target, cat, table, measure } => {
            let expr = cat.table(table).and_then(|t| t.measures.iter().find(|m| &m.name == measure)).and_then(|m| m.expression.clone());
            let mut spec = cobalt_core::explore::ExploreSpec::new(cobalt_core::explore::ExploreSource::SemanticModel { target: target.clone() });
            spec.values.push(cobalt_core::explore::ValueRef::measure(measure));
            // "Evaluate by…" offers the measure's own table's columns
            let by: Vec<Item> = cat
                .table(table)
                .map(|t| t.columns.iter().filter(|c| !c.hidden).map(|c| act(format!("{}[{}]", t.name, c.name), q(target, tabularq::q_measure_by(measure, &t.name, &c.name), true))).collect())
                .unwrap_or_default();
            let mut v = vec![act("Evaluate", q(target, tabularq::q_evaluate_measure(measure), true)), act("Explore with this measure", ModelAction::Explore { target: target.clone(), spec: Some(Box::new(spec)) })];
            if !by.is_empty() {
                v.push(Item::Sub("Evaluate by…".into(), by));
            }
            v.push(act("Define measure", q(target, tabularq::q_define_measure(table, measure, expr.as_deref()), false)));
            v.push(Item::Sep);
            v.push(act(format!("Insert {}", dax_measure_ref(measure)), ModelAction::Insert { target: target.clone(), text: dax_measure_ref(measure) }));
            if let Some(e) = expr.filter(|e| !e.trim().is_empty()) {
                v.push(act("Copy expression", ModelAction::Copy(e)));
            }
            v.push(act("Copy reference", ModelAction::Copy(dax_measure_ref(measure))));
            v
        }
        ModelRow::Level { target, table, column } => vec![act(format!("Insert {}", dax_column_ref(table, column)), ModelAction::Insert { target: target.clone(), text: dax_column_ref(table, column) })],
        _ => vec![],
    }
}

/// The Retry button's action on a failed model.
pub fn retry(m: &ModelRow) -> Option<ModelAction> {
    match m {
        ModelRow::Retry { target } => Some(ModelAction::Refresh { target: target.clone() }),
        _ => None,
    }
}
