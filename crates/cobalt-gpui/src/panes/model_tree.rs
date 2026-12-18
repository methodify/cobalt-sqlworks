//! The model explorer under a semantic model's row in the Fabric pane: tables (columns,
//! measures, hierarchies), relationships, calculation groups. Rows raise `ModelAction`s
//! through `FabricAction::Model`, as the egui `ui/model_tree.rs` does.
// TODO(shared): the Servers tree's Analysis Services root draws the same tree in egui; whoever
// ports it can call `lines` here.

use super::{Eff, Line, Menu, Row};
use crate::kit::ph;
use cobalt_core::tabular::{dax_column_ref, dax_measure_ref, dax_table_ref, Column, Measure, ModelCatalog, Table, TabularDataType, TabularTarget};
use cobalt_workbench::actions::ModelAction;
use cobalt_workbench::state::Loadable;
use cobalt_workbench::tabularq;
use gpui_kit::component::theme::Theme;
use std::collections::HashSet;
use std::sync::Arc;

const MAX_HOVER_EXPR: usize = 600;

/// What a model row does: `ModelAction`s through the caller's wrapper.
pub(crate) type Wrap = std::rc::Rc<dyn Fn(ModelAction) -> Eff>;

/// The rows of the model explorer for `target` at `depth`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn lines(theme: &Theme, target: &TabularTarget, catalog: Option<&Loadable<Arc<ModelCatalog>>>, expanded: &HashSet<String>, show_hidden: bool, depth: usize, wrap: &Wrap, out: &mut Vec<Line>) {
    match catalog {
        Some(Loadable::Loaded(cat)) => tree(theme, target, cat, expanded, show_hidden, depth, wrap, out),
        Some(Loadable::Failed(e)) => {
            let first: String = e.lines().next().unwrap_or("").chars().take(90).collect();
            out.push(Line::Row(Row {
                icon: Some(ph::WARNING),
                icon_color: Some(theme.warning),
                tip: Some(e.clone()),
                click: Some(wrap(ModelAction::Refresh { target: target.clone() })),
                menu: vec![Menu::item("Retry", wrap(ModelAction::Refresh { target: target.clone() }))],
                ..Row::tree(depth, "", first)
            }));
        }
        _ => out.push(Line::loading(depth, "loading the model…")),
    }
}

#[allow(clippy::too_many_arguments)]
fn tree(theme: &Theme, target: &TabularTarget, cat: &ModelCatalog, expanded: &HashSet<String>, show_hidden: bool, depth: usize, wrap: &Wrap, out: &mut Vec<Line>) {
    let key = target.key();
    let toggle = |id: &str| wrap(ModelAction::ToggleNode(id.to_string()));
    let tables: Vec<&Table> = cat.tables.iter().filter(|t| show_hidden || !t.hidden).collect();
    let hidden_tables = cat.tables.len() - tables.len();
    // Tables
    let tid = format!("{key}/tables");
    let open = expanded.contains(&tid);
    let sub = if hidden_tables > 0 && !show_hidden { format!("{} · {hidden_tables} hidden", tables.len()) } else { tables.len().to_string() };
    out.push(Line::Row(Row { chevron: Some(open), icon: Some(ph::FOLDER_SIMPLE), icon_color: Some(theme.warning), detail: Some(sub), click: Some(toggle(&tid)), menu: root_menu(target, cat, show_hidden, wrap), a11y: format!("model tables {}", target.model()), ..Row::tree(depth, "", "Tables") }));
    if open {
        for t in &tables {
            table_node(theme, target, cat, &key, t, expanded, show_hidden, depth + 1, wrap, out);
        }
    }
    // Relationships
    let rid = format!("{key}/rel");
    let open = expanded.contains(&rid);
    let active = cat.relationships.iter().filter(|r| r.active).count();
    let sub = if active == cat.relationships.len() { cat.relationships.len().to_string() } else { format!("{} · {active} active", cat.relationships.len()) };
    out.push(Line::Row(Row { chevron: Some(open), icon: Some(ph::FOLDER_SIMPLE), icon_color: Some(theme.warning), detail: Some(sub), click: Some(toggle(&rid)), a11y: format!("model relationships {}", target.model()), ..Row::tree(depth, "", "Relationships") }));
    if open {
        for rel in &cat.relationships {
            let arrow = if rel.cross_filter.to_ascii_lowercase().contains("both") { "↔" } else { "→" };
            let label = format!("{}[{}] {arrow} {}[{}]", rel.from_table, rel.from_column, rel.to_table, rel.to_column);
            let card = format!("{}:{}", short_card(&rel.from_cardinality), short_card(&rel.to_cardinality));
            let sub = if rel.active { card } else { format!("{card} · inactive") };
            let tip = format!("{} ({}) → {} ({})\ncross filter: {}\n{}", rel.from_table, rel.from_cardinality, rel.to_table, rel.to_cardinality, rel.cross_filter, if rel.active { "active" } else { "inactive (USERELATIONSHIP activates it in a query)" });
            let text = format!("USERELATIONSHIP({}, {})", dax_column_ref(&rel.from_table, &rel.from_column), dax_column_ref(&rel.to_table, &rel.to_column));
            out.push(Line::Row(Row {
                icon: Some(if rel.active { ph::LINK } else { ph::LINK_BREAK }),
                detail: Some(sub),
                tip: Some(tip),
                menu: vec![Menu::item("Insert USERELATIONSHIP(…)", wrap(ModelAction::Insert { target: target.clone(), text }))],
                a11y: format!("relationship {label}"),
                ..Row::tree(depth + 1, "", label)
            }));
        }
        if cat.relationships.is_empty() {
            out.push(Line::faint(depth + 1, "no relationships"));
        }
    }
    if !cat.calculation_groups.is_empty() {
        let cid = format!("{key}/cg");
        let open = expanded.contains(&cid);
        out.push(Line::Row(Row { chevron: Some(open), icon: Some(ph::FOLDER_SIMPLE), icon_color: Some(theme.warning), detail: Some(cat.calculation_groups.len().to_string()), click: Some(toggle(&cid)), a11y: format!("model calculation groups {}", target.model()), ..Row::tree(depth, "", "Calculation groups") }));
        if open {
            for g in &cat.calculation_groups {
                out.push(Line::Row(Row { icon: Some(ph::CALCULATOR), detail: Some(format!("{} items", g.items.len())), tip: Some(g.items.join("\n")), a11y: format!("calculation group {}", g.table), ..Row::tree(depth + 1, "", g.table.clone()) }));
            }
        }
    }
}

fn short_card(c: &str) -> &'static str {
    if c.to_ascii_lowercase().starts_with("many") { "*" } else { "1" }
}

fn query(target: &TabularTarget, text: String, run: bool, wrap: &Wrap) -> Eff {
    wrap(ModelAction::Query { target: target.clone(), text, run })
}

fn root_menu(target: &TabularTarget, cat: &ModelCatalog, show_hidden: bool, wrap: &Wrap) -> Vec<Menu> {
    vec![
        Menu::item("New DAX query", query(target, String::new(), false, wrap)),
        Menu::item("Explore", wrap(ModelAction::Explore { target: target.clone(), spec: None })),
        Menu::item("Model metadata (INFO.VIEW)", query(target, tabularq::q_info(), true, wrap)),
        Menu::item("Define all measures", query(target, tabularq::q_define_all(cat, None), false, wrap)),
        Menu::Sep,
        Menu::item(if show_hidden { "Hide hidden objects" } else { "Show hidden" }, wrap(ModelAction::ToggleHidden)),
        Menu::item("Refresh model", wrap(ModelAction::Refresh { target: target.clone() })),
    ]
}

#[allow(clippy::too_many_arguments)]
fn table_node(theme: &Theme, target: &TabularTarget, cat: &ModelCatalog, key: &str, t: &Table, expanded: &HashSet<String>, show_hidden: bool, depth: usize, wrap: &Wrap, out: &mut Vec<Line>) {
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
    let mut menu = vec![
        Menu::item("Top 100 rows", query(target, tabularq::q_top_rows(&t.name, 100), true, wrap)),
        Menu::item("Count rows", query(target, tabularq::q_count_rows(&t.name), true, wrap)),
    ];
    if meas > 0 {
        menu.push(Menu::item("Define this table's measures", query(target, tabularq::q_define_all(cat, Some(&t.name)), false, wrap)));
    }
    menu.push(Menu::Sep);
    menu.push(Menu::item(format!("Insert {}", dax_table_ref(&t.name)), wrap(ModelAction::Insert { target: target.clone(), text: dax_table_ref(&t.name) })));
    menu.push(Menu::item("Copy name", wrap(ModelAction::Copy(dax_table_ref(&t.name)))));
    out.push(Line::Row(Row {
        chevron: Some(open),
        icon: Some(if t.expression.is_some() { ph::FUNCTION } else { ph::TABLE }),
        detail: Some(sub),
        tip: Some(table_hover(t)),
        click: Some(wrap(ModelAction::ToggleNode(id.clone()))),
        dbl: Some(query(target, tabularq::q_top_rows(&t.name, 100), true, wrap)),
        menu,
        a11y: format!("model table {}", t.name),
        ..Row::tree(depth, "", t.name.clone())
    }));
    if !open {
        return;
    }
    for c in t.columns.iter().filter(|c| show_hidden || !c.hidden) {
        column_row(theme, target, t, c, depth + 1, wrap, out);
    }
    for m in t.measures.iter().filter(|m| show_hidden || !m.hidden) {
        measure_row(target, t, m, depth + 1, wrap, out);
    }
    for h in t.hierarchies.iter().filter(|h| show_hidden || !h.hidden) {
        let hid = format!("{id}/h/{}", h.name);
        let open = expanded.contains(&hid);
        out.push(Line::Row(Row { chevron: Some(open), icon: Some(ph::TREE_STRUCTURE), detail: Some(format!("hierarchy · {} levels", h.levels.len())), click: Some(wrap(ModelAction::ToggleNode(hid.clone()))), a11y: format!("hierarchy {}", h.name), ..Row::tree(depth + 1, "", h.name.clone()) }));
        if open {
            for l in &h.levels {
                let r = dax_column_ref(&t.name, &l.column);
                out.push(Line::Row(Row { icon: Some(ph::DOT_OUTLINE), detail: Some(l.column.clone()), menu: vec![Menu::item(format!("Insert {r}"), wrap(ModelAction::Insert { target: target.clone(), text: r.clone() }))], a11y: format!("level {}", l.name), ..Row::tree(depth + 2, "", l.name.clone()) }));
            }
        }
    }
    if cols + meas == 0 {
        out.push(Line::faint(depth + 1, "nothing visible"));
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

fn column_row(theme: &Theme, target: &TabularTarget, t: &Table, c: &Column, depth: usize, wrap: &Wrap, out: &mut Vec<Line>) {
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
    let r = dax_column_ref(&t.name, &c.name);
    let insert = wrap(ModelAction::Insert { target: target.clone(), text: r.clone() });
    out.push(Line::Row(Row {
        icon: Some(icon),
        icon_color: Some(theme.muted_foreground),
        detail: Some(sub),
        tip: Some(column_hover(t, c)),
        dbl: Some(insert.clone()),
        menu: vec![
            Menu::item("Distinct values", query(target, tabularq::q_distinct(&t.name, &c.name), true, wrap)),
            Menu::item("Summary (rows, distinct, blanks, min, max)", query(target, tabularq::q_column_summary(&t.name, &c.name), true, wrap)),
            Menu::Sep,
            Menu::item(format!("Insert {r}"), insert),
            Menu::item("Copy reference", wrap(ModelAction::Copy(r.clone()))),
        ],
        a11y: format!("column {}[{}]", t.name, c.name),
        ..Row::tree(depth, "", c.name.clone())
    }));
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
    if let Some(d) = c.description.as_deref().filter(|d| !d.trim().is_empty()) {
        s.push_str(&format!("\n\n{d}"));
    }
    if let Some(e) = c.expression.as_deref().filter(|e| !e.trim().is_empty()) {
        s.push_str(&format!("\n\n= {}", clip(e)));
    }
    s
}

fn measure_row(target: &TabularTarget, t: &Table, m: &Measure, depth: usize, wrap: &Wrap, out: &mut Vec<Line>) {
    let mut sub = String::from("measure");
    if let Some(f) = m.format_string.as_deref().filter(|f| !f.is_empty()) {
        sub = format!("measure · {f}");
    }
    if m.hidden {
        sub.push_str(" · hidden");
    }
    let r = dax_measure_ref(&m.name);
    let insert = wrap(ModelAction::Insert { target: target.clone(), text: r.clone() });
    let mut spec = cobalt_core::explore::ExploreSpec::new(cobalt_core::explore::ExploreSource::SemanticModel { target: target.clone() });
    spec.values.push(cobalt_core::explore::ValueRef::measure(&m.name));
    let by: Vec<Menu> = t.columns.iter().filter(|c| !c.hidden).map(|c| Menu::item(format!("{}[{}]", t.name, c.name), query(target, tabularq::q_measure_by(&m.name, &t.name, &c.name), true, wrap))).collect();
    let mut menu = vec![
        Menu::item("Evaluate", query(target, tabularq::q_evaluate_measure(&m.name), true, wrap)),
        Menu::item("Explore with this measure", wrap(ModelAction::Explore { target: target.clone(), spec: Some(Box::new(spec)) })),
    ];
    if !by.is_empty() {
        menu.push(Menu::Sub("Evaluate by…".into(), std::rc::Rc::new(by)));
    }
    menu.push(Menu::item("Define measure", query(target, tabularq::q_define_measure(&t.name, &m.name, m.expression.as_deref()), false, wrap)));
    menu.push(Menu::Sep);
    menu.push(Menu::item(format!("Insert {r}"), insert.clone()));
    if let Some(e) = m.expression.as_deref().filter(|e| !e.trim().is_empty()) {
        menu.push(Menu::item("Copy expression", wrap(ModelAction::Copy(e.to_string()))));
    }
    menu.push(Menu::item("Copy reference", wrap(ModelAction::Copy(r.clone()))));
    let mut tip = format!("{} · {}\n{}", r, t.name, m.data_type.label());
    if let Some(d) = m.description.as_deref().filter(|d| !d.trim().is_empty()) {
        tip.push_str(&format!("\n\n{d}"));
    }
    match m.expression.as_deref().filter(|e| !e.trim().is_empty()) {
        Some(e) => tip.push_str(&format!("\n\n= {}", clip(e))),
        None => tip.push_str("\n\n(expression not visible with this access)"),
    }
    out.push(Line::Row(Row { icon: Some(ph::SIGMA), detail: Some(sub), tip: Some(tip), dbl: Some(insert), menu, a11y: format!("measure {}", m.name), ..Row::tree(depth, "", m.name.clone()) }));
}
