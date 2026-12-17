//! A result set as a pivot: rows, columns and values picked from its columns, aggregated
//! (`cobalt_results::pivot` with `agg`), drawn as a matrix in place of the grid. The Pivot
//! toggle in the results toolbar, or `-- cobalt pivot` above the statement.

use super::matrix;
use crate::state::{PivotView, ResultSetView};
use crate::ui::theme::Theme;
use cobalt_core::chart::Agg;
use cobalt_results::CellFormatter;
use egui::{RichText, Ui};
use std::sync::Arc;

/// A first pivot for a set: the first text column down, the first numeric one summed.
pub fn default_pivot(view: &ResultSetView) -> PivotView {
    let cols = &view.rs.columns;
    let numeric = |c: &cobalt_core::ColumnInfo| cobalt_results::chart::is_numeric(&c.sql_type);
    let rows: Vec<String> = cols.iter().find(|c| !numeric(c)).map(|c| vec![c.name.clone()]).unwrap_or_default();
    let values: Vec<String> = cols.iter().find(|c| numeric(c) && !rows.contains(&c.name)).map(|c| vec![c.name.clone()]).unwrap_or_default();
    PivotView::new(rows, Vec::new(), values, if values_empty(&view.rs) { Agg::Count } else { Agg::Sum })
}

fn values_empty(rs: &cobalt_results::ResultSet) -> bool {
    !rs.columns.iter().any(|c| cobalt_results::chart::is_numeric(&c.sql_type))
}

/// Rebuild the matrix when the fields or the rows changed.
fn ensure(view: &mut ResultSetView, fmt: &CellFormatter) {
    let gen = view.rs.generation() ^ fmt.generation().rotate_left(32);
    let Some(p) = view.pivot.as_mut() else { return };
    let key = (p.rows.clone(), p.cols.clone(), p.values.clone(), p.agg, gen);
    if p.built_for.as_ref() == Some(&key) {
        return;
    }
    let rows: Vec<&str> = p.rows.iter().map(String::as_str).collect();
    let cols: Vec<&str> = p.cols.iter().map(String::as_str).collect();
    let values: Vec<&str> = p.values.iter().map(String::as_str).collect();
    p.table = cobalt_results::pivot::pivot_spec_by_name(&view.rs, &rows, &cols, &values, &[], &[]).map(|mut spec| {
        spec.agg = Some(p.agg);
        Arc::new(cobalt_results::pivot::pivot(&view.rs, &spec, fmt))
    });
    p.built_for = Some(key);
}

/// What the pivot asks of the results area.
pub enum PivotAction {
    Close,
    CopyTsv(String),
}

/// The field strip and the matrix.
pub fn show(ui: &mut Ui, view: &mut ResultSetView, theme: &Theme, fmt: &CellFormatter, set: usize) -> Vec<PivotAction> {
    let mut actions = Vec::new();
    ensure(view, fmt);
    let columns: Vec<(String, bool)> = view.rs.columns.iter().map(|c| (c.name.clone(), cobalt_results::chart::is_numeric(&c.sql_type))).collect();
    let Some(p) = view.pivot.as_mut() else { return actions };
    let a11y = |what: &str| format!("pivot {what}");
    egui::Frame::new().fill(theme.bg_sidebar).inner_margin(egui::Margin::symmetric(8, 4)).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let well = |ui: &mut Ui, label: &str, key: &str, list: &mut Vec<String>, numeric_only: bool| {
                ui.label(RichText::new(label).size(12.0).color(theme.text_muted));
                let text = if list.is_empty() { "none".to_string() } else { list.join(", ") };
                let r = ui.menu_button(RichText::new(text).size(12.0), |ui| {
                    ui.set_min_width(180.0);
                    for (name, numeric) in &columns {
                        if numeric_only && !numeric {
                            continue;
                        }
                        let mut on = list.iter().any(|x| x == name);
                        let r = ui.checkbox(&mut on, name.as_str());
                        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::CheckBox, true, a11y(&format!("{key} {name}"))));
                        if r.changed() {
                            if on {
                                list.push(name.clone());
                            } else {
                                list.retain(|x| x != name);
                            }
                        }
                    }
                });
                r.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, a11y(key)));
            };
            well(ui, "Rows", "rows", &mut p.rows, false);
            well(ui, "Columns", "cols", &mut p.cols, false);
            // count works on any column; the other aggregates want numbers
            let numeric_only = !matches!(p.agg, Agg::Count | Agg::CountDistinct);
            well(ui, "Values", "values", &mut p.values, numeric_only);
            let r = egui::ComboBox::from_id_salt(("pivot-agg", set)).width(120.0).selected_text(RichText::new(p.agg.label()).size(12.0)).show_ui(ui, |ui| {
                for a in Agg::ALL.into_iter().filter(|a| *a != Agg::None) {
                    if ui.selectable_label(p.agg == a, a.label()).clicked() {
                        p.agg = a;
                    }
                }
            });
            r.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, a11y("agg")));
            if let Some(t) = &p.table {
                let mut note = format!("{} rows in", crate::state::fmt_count(t.rows_in as u64));
                if t.truncated {
                    note.push_str(" · truncated");
                }
                ui.label(RichText::new(note).size(11.0).color(theme.text_faint));
            }
            let r = ui.add(egui::Button::new(RichText::new(egui_phosphor::regular::X).size(12.0)).small()).on_hover_text("Back to the grid");
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, a11y("close")));
            if r.clicked() {
                actions.push(PivotAction::Close);
            }
        });
    });
    match &p.table {
        _ if p.values.is_empty() => {
            ui.label(RichText::new("Pick a value column above (and rows, columns or both).").color(theme.text_muted));
        }
        Some(t) => {
            for a in matrix::show(ui, theme, t, &a11y("matrix")) {
                match a {
                    matrix::MatrixAction::CopyTsv(s) => actions.push(PivotAction::CopyTsv(s)),
                }
            }
        }
        None => {
            ui.label(RichText::new("A field isn't a column of this result.").color(theme.warning));
        }
    }
    actions
}
