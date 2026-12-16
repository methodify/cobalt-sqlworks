//! The Edit Row form: one row of a result as a vertical form, with each column's type and
//! nullability, the referenced row behind a foreign key one click away, and the rows of other
//! tables that point at this one ("Related rows"). With Edit Data on, the fields are editable
//! and write into the same staged changes as the grid.

use crate::state::{Loadable, ResultSetView, TableLinks};
use crate::ui::results::ResultsAction;
use crate::ui::theme::Theme;
use cobalt_core::{KeyInfo, SqlType};
use cobalt_results::CellFormatter;
use egui::RichText;
use egui_phosphor::regular as icons;

/// Which link a button follows.
#[derive(Clone, Debug, PartialEq)]
pub enum LinkKind {
    /// The row this row's foreign key points at.
    Referenced(usize),
    /// Rows of another table pointing at this row.
    Related(usize),
}

fn is_time(t: &SqlType) -> bool {
    matches!(t, SqlType::Date | SqlType::Time { .. } | SqlType::DateTime | SqlType::DateTime2 { .. } | SqlType::SmallDateTime | SqlType::DateTimeOffset { .. })
}

/// The outgoing key that column `name` belongs to, by index.
pub fn key_of_column(links: &TableLinks, name: &str) -> Option<usize> {
    links.outgoing.iter().position(|k| k.columns.iter().any(|c| c.eq_ignore_ascii_case(name)))
}

fn key_label(k: &KeyInfo) -> String {
    match &k.references {
        Some((t, _)) if t.schema.is_empty() => t.name.clone(),
        Some((t, _)) => format!("{}.{}", t.schema, t.name),
        None => k.name.clone(),
    }
}

pub fn row_form_window(ctx: &egui::Context, tab_id: cobalt_core::TabId, set: usize, view: &mut ResultSetView, theme: &Theme, fmt: &CellFormatter, actions: &mut Vec<ResultsAction>) {
    let Some(row) = view.grid.row_form else { return };
    let rs = view.rs.clone();
    let total = rs.visible_count();
    if row >= total {
        view.grid.row_form = None;
        return;
    }
    let plain = cobalt_export::export_formatter(fmt);
    let links: Option<TableLinks> = match &view.links {
        Some(Loadable::Loaded(l)) => Some(l.clone()),
        _ => None,
    };
    let title = match &links {
        Some(l) if l.table.schema.is_empty() => format!("Row {} of {} · {}", row + 1, total, l.table.name),
        Some(l) => format!("Row {} of {} · {}.{}", row + 1, total, l.table.schema, l.table.name),
        None => format!("Row {} of {}", row + 1, total),
    };
    let mut open = true;
    let mut goto: Option<usize> = None;
    crate::ui::chrome::Window::new(title)
        .id(egui::Id::unique(("row-form", tab_id, set)))
        .open(&mut open)
        .default_width(560.0)
        .default_height(520.0)
        .resizable(true)
        .show(ctx, theme, |ui| {
            ui.horizontal(|ui| {
                let prev = ui.add_enabled(row > 0, egui::Button::new(format!("{} Previous", icons::CARET_UP)));
                prev.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, row > 0, "row form previous"));
                if prev.clicked() {
                    goto = Some(row - 1);
                }
                let next = ui.add_enabled(row + 1 < total, egui::Button::new(format!("{} Next", icons::CARET_DOWN)));
                next.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, row + 1 < total, "row form next"));
                if next.clicked() {
                    goto = Some(row + 1);
                }
                let editing = view.edits.is_some();
                ui.label(RichText::new(if editing { "Edit Data is on: changes are staged with the grid's; Save in the grid writes them." } else { "Read-only: turn on Edit Data to change values." }).size(11.0).color(theme.text_muted));
            });
            match &view.links {
                Some(Loadable::Loading) => {
                    ui.label(RichText::new("Loading the table's keys…").size(11.0).color(theme.text_faint));
                }
                Some(Loadable::Failed(e)) => {
                    ui.label(RichText::new(format!("Keys unavailable: {}", e.lines().next().unwrap_or(""))).size(11.0).color(theme.text_faint));
                }
                _ => {}
            }
            ui.separator();
            egui::ScrollArea::vertical().auto_shrink([false, false]).max_height(ui.available_height() - 120.0).show(ui, |ui| {
                egui::Grid::new(("row-form-grid", tab_id, set)).num_columns(3).spacing([10.0, 6.0]).min_col_width(160.0).striped(true).show(ui, |ui| {
                    for (c, col) in rs.columns.iter().enumerate() {
                        ui.vertical(|ui| {
                            ui.add(egui::Label::new(RichText::new(&col.name).strong()).wrap_mode(egui::TextWrapMode::Extend));
                            let mut meta = col.sql_type.to_string();
                            if !col.nullable {
                                meta.push_str(" · not null");
                            }
                            if col.in_primary_key {
                                meta.push_str(" · key");
                            }
                            if col.is_identity {
                                meta.push_str(" · identity");
                            }
                            ui.add(egui::Label::new(RichText::new(meta).size(10.5).color(theme.text_faint)).wrap_mode(egui::TextWrapMode::Extend));
                        });
                        let editable = view.edits.as_ref().map(|e| e.editable.contains(&c)).unwrap_or(false);
                        let current: Option<String> = match view.edits.as_ref() {
                            Some(e) => e.current(&rs, &plain, row, c),
                            None => if rs.is_null(row, c) { None } else { Some(rs.cell_text(row, c, &plain).to_string()) },
                        };
                        ui.horizontal(|ui| {
                            if editable {
                                let mut text = current.clone().unwrap_or_default();
                                let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(260.0).hint_text(if current.is_none() { "NULL" } else { "" }));
                                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, format!("row form {}", col.name)));
                                if r.changed() {
                                    if let Some(e) = view.edits.as_mut() {
                                        e.set_cell(&rs, &plain, row, c, Some(text));
                                    }
                                }
                                if col.nullable && ui.small_button("NULL").on_hover_text("Set to NULL").clicked() {
                                    if let Some(e) = view.edits.as_mut() {
                                        e.set_cell(&rs, &plain, row, c, None);
                                    }
                                }
                                if is_time(&col.sql_type) && ui.small_button("Now").on_hover_text("This computer's current date and time").clicked() {
                                    let now = chrono::Local::now();
                                    let v = match col.sql_type {
                                        SqlType::Date => now.format("%Y-%m-%d").to_string(),
                                        SqlType::Time { .. } => now.format("%H:%M:%S").to_string(),
                                        _ => now.format("%Y-%m-%d %H:%M:%S").to_string(),
                                    };
                                    if let Some(e) = view.edits.as_mut() {
                                        e.set_cell(&rs, &plain, row, c, Some(v));
                                    }
                                }
                            } else {
                                let shown = current.clone().unwrap_or_else(|| "NULL".into());
                                let r = ui.add(egui::Label::new(RichText::new(&shown).monospace().color(if current.is_none() { theme.text_faint } else { theme.text })).selectable(true));
                                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("row form {}", col.name)));
                            }
                        });
                        // a foreign-key column opens the row it points at
                        match links.as_ref().and_then(|l| key_of_column(l, &col.name).map(|k| (k, key_label(&l.outgoing[k])))) {
                            Some((k, label)) if current.is_some() => {
                                let b = ui.small_button(format!("{} {label}", icons::ARROW_SQUARE_OUT));
                                b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("row form open {}", col.name)));
                                if b.on_hover_text("Open the referenced row in a new tab").clicked() {
                                    actions.push(ResultsAction::OpenLink { set, row, link: LinkKind::Referenced(k) });
                                }
                            }
                            _ => {
                                ui.label("");
                            }
                        }
                        ui.end_row();
                    }
                });
            });
            if let Some(l) = links.as_ref().filter(|l| !l.incoming.is_empty()) {
                ui.separator();
                ui.label(RichText::new("Related rows").strong());
                ui.horizontal_wrapped(|ui| {
                    for (i, k) in l.incoming.iter().enumerate() {
                        let via = k.columns.join(", ");
                        let b = ui.button(format!("{} {} ({via})", icons::ARROW_SQUARE_OUT, key_label(k)));
                        b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("row form related {}", key_label(k))));
                        if b.on_hover_text("Rows of this table that point at this row, in a new tab").clicked() {
                            actions.push(ResultsAction::OpenLink { set, row, link: LinkKind::Related(i) });
                        }
                    }
                });
            }
        });
    if let Some(r) = goto {
        view.grid.row_form = Some(r);
        view.grid.anchor = Some((r, view.grid.anchor.map(|(_, c)| c).unwrap_or(0)));
        view.grid.scroll_to = view.grid.anchor;
    }
    if !open {
        view.grid.row_form = None;
    }
}

/// The SQL that opens a link: the referenced row, or the related rows, with `values` (column
/// name → display text, None for NULL) taken from this row.
pub fn link_sql(links: &TableLinks, link: &LinkKind, value: &dyn Fn(&str) -> Option<Option<String>>, columns: &[cobalt_core::ColumnInfo], flavor: crate::ui::results::filters::SqlFlavor, engine_tds: bool) -> Result<(cobalt_core::ObjectRef, String), String> {
    let (key, target_is_ref) = match link {
        LinkKind::Referenced(i) => (links.outgoing.get(*i).ok_or("no such key")?, true),
        LinkKind::Related(i) => (links.incoming.get(*i).ok_or("no such key")?, false),
    };
    let (target, other_cols) = key.references.as_ref().ok_or("the key names no table")?;
    // referenced: WHERE <ref col> = <this row's fk col>; related: WHERE <child col> = <this row's pk col>
    let pairs: Vec<(&String, &String)> = if target_is_ref { other_cols.iter().zip(key.columns.iter()).collect() } else { key.columns.iter().zip(other_cols.iter()).collect() };
    let mut conds = Vec::new();
    for (target_col, here_col) in pairs {
        let v = value(here_col).ok_or_else(|| format!("the result has no column {here_col}"))?;
        let ty = columns.iter().find(|c| c.name.eq_ignore_ascii_case(here_col)).map(|c| c.sql_type.clone()).unwrap_or(SqlType::NVarChar { len: None });
        conds.push(match v {
            None => format!("{} IS NULL", flavor.name(target_col)),
            Some(v) => format!("{} = {}", flavor.name(target_col), flavor.literal(&ty, &v)),
        });
    }
    let table = if target.schema.is_empty() { flavor.name(&target.name) } else { format!("{}.{}", flavor.name(&target.schema), flavor.name(&target.name)) };
    let sql = if engine_tds { format!("SELECT TOP (1000) *\nFROM {table}\nWHERE {}", conds.join("\n  AND ")) } else { format!("SELECT *\nFROM {table}\nWHERE {}\nLIMIT 1000", conds.join("\n  AND ")) };
    Ok((target.clone(), sql))
}
