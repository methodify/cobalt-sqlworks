//! Top values and the filter builder for a result grid.
//!
//! *Top values* counts the most frequent values of one column over the visible rows; a click
//! keeps only that value, the × hides it. The *filter builder* edits the grid's filters as a
//! list of conditions that must all hold plus OR groups (`A AND B AND (C OR D)`), applies them
//! to the grid, or writes them into the query's WHERE clause and runs it again (*Apply to
//! Query*), so the server does the filtering.


pub use cobalt_workbench::results::filters::*;
use crate::state::{FilterCond, ResultSetView};
use crate::ui::results::ResultsAction;
use crate::ui::theme::Theme;
use egui::{RichText, Ui};
use egui_phosphor::regular as icons;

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

