//! The conditional formatting dialog: a column's rules (colour scale, data bars, highlights),
//! each removable, and a form to add one.

use crate::state::{CondDialog, ResultSetView};
use crate::ui::theme::Theme;
use cobalt_core::condfmt::{CmpOp, CondRule, Rgb};
use egui::{Color32, RichText};
use egui_phosphor::regular as icons;

/// Colour choices: (name, colour).
pub const COLORS: [(&str, Rgb); 5] = [("Red", Rgb::RED), ("Amber", Rgb::YELLOW), ("Green", Rgb::GREEN), ("Blue", Rgb::BLUE), ("Orange", Rgb::ORANGE)];
/// Colour scales: (name, low, high).
pub const SCALES: [(&str, Rgb, Rgb); 4] = [("White → red", Rgb::WHITE, Rgb::RED), ("White → green", Rgb::WHITE, Rgb::GREEN), ("Green → red", Rgb::GREEN, Rgb::RED), ("Red → green", Rgb::RED, Rgb::GREEN)];
const KINDS: [&str; 3] = ["Highlight", "Colour scale", "Data bars"];

impl CondDialog {
    pub fn new(column: usize) -> Self {
        CondDialog { column, kind: 0, op: CmpOp::Gt, value: String::new(), value2: String::new(), color: 0, text_only: false }
    }
    /// The rule the form describes.
    pub fn rule(&self) -> CondRule {
        match self.kind {
            1 => {
                let (_, lo, hi) = SCALES[self.color.min(SCALES.len() - 1)];
                CondRule::Scale { low: lo, high: hi }
            }
            2 => CondRule::Bars { color: COLORS[self.color.min(COLORS.len() - 1)].1 },
            _ => {
                let c = COLORS[self.color.min(COLORS.len() - 1)].1;
                CondRule::Highlight { op: self.op, value: self.value.clone(), value2: self.value2.clone(), fill: (!self.text_only).then_some(c), text: self.text_only.then_some(c) }
            }
        }
    }
}

fn swatch(ui: &mut egui::Ui, c: Rgb) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
    ui.painter().rect_filled(r, 3.0, Color32::from_rgb(c.0, c.1, c.2));
}

pub fn cond_window(ctx: &egui::Context, tab_id: cobalt_core::TabId, set: usize, view: &mut ResultSetView, theme: &Theme) {
    let Some(d) = view.grid.cond_dialog.as_mut() else { return };
    let Some(name) = view.rs.columns.get(d.column).map(|c| c.name.clone()) else {
        view.grid.cond_dialog = None;
        return;
    };
    let mut open = true;
    let mut add: Option<CondRule> = None;
    let mut remove: Option<usize> = None;
    let mut clear = false;
    let rules = view.grid.cond_formats.get(&name).cloned().unwrap_or_default();
    crate::ui::chrome::Window::new(format!("Conditional formatting · {name}"))
        .id(egui::Id::unique(("cond-format", tab_id, set)))
        .open(&mut open)
        .default_width(460.0)
        .resizable(true)
        .show(ctx, theme, |ui| {
            if rules.is_empty() {
                ui.label(RichText::new("No rules yet.").color(theme.text_muted));
            }
            for (i, r) in rules.iter().enumerate() {
                ui.horizontal(|ui| {
                    match r {
                        CondRule::Scale { low, high } => {
                            swatch(ui, *low);
                            swatch(ui, *high);
                        }
                        CondRule::Bars { color } => swatch(ui, *color),
                        CondRule::Highlight { fill, text, .. } => swatch(ui, fill.or(*text).unwrap_or(Rgb::WHITE)),
                    }
                    ui.label(r.label());
                    if ui.small_button(icons::X).on_hover_text("Remove this rule").clicked() {
                        remove = Some(i);
                    }
                });
            }
            ui.separator();
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt(("cf-kind", tab_id, set)).width(120.0).selected_text(KINDS[d.kind]).show_ui(ui, |ui| {
                    for (i, k) in KINDS.iter().enumerate() {
                        ui.selectable_value(&mut d.kind, i, *k);
                    }
                });
                if d.kind == 0 {
                    egui::ComboBox::from_id_salt(("cf-op", tab_id, set)).width(80.0).selected_text(d.op.label()).show_ui(ui, |ui| {
                        for op in CmpOp::ALL {
                            ui.selectable_value(&mut d.op, op, op.label());
                        }
                    });
                    if d.op != CmpOp::IsNull {
                        ui.add(egui::TextEdit::singleline(&mut d.value).desired_width(80.0).hint_text("value"));
                    }
                    if d.op == CmpOp::Between {
                        ui.label("and");
                        ui.add(egui::TextEdit::singleline(&mut d.value2).desired_width(80.0));
                    }
                }
            });
            ui.horizontal(|ui| {
                if d.kind == 1 {
                    for (i, (n, lo, hi)) in SCALES.iter().enumerate() {
                        swatch(ui, *lo);
                        swatch(ui, *hi);
                        ui.radio_value(&mut d.color, i, *n);
                    }
                } else {
                    for (i, (n, c)) in COLORS.iter().enumerate() {
                        swatch(ui, *c);
                        ui.radio_value(&mut d.color, i, *n);
                    }
                }
            });
            if d.kind == 0 {
                ui.checkbox(&mut d.text_only, "Colour the text instead of the cell");
            }
            ui.horizontal(|ui| {
                let b = ui.button(format!("{} Add rule", icons::PLUS));
                b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "conditional format add"));
                if b.clicked() {
                    add = Some(d.rule());
                }
                if !rules.is_empty() && ui.button("Clear all").clicked() {
                    clear = true;
                }
            });
            ui.label(RichText::new("Scales and bars span the column's lowest to highest value in the visible rows. Rules apply to this result and follow the column by name.").size(11.0).color(theme.text_faint));
        });
    let list = view.grid.cond_formats.entry(name).or_default();
    if let Some(r) = add {
        list.push(r);
    }
    if let Some(i) = remove {
        if i < list.len() {
            list.remove(i);
        }
    }
    if clear {
        list.clear();
    }
    if !open {
        view.grid.cond_dialog = None;
    }
}
