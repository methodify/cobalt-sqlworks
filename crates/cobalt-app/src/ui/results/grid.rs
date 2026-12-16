//! The results grid: `egui_table` over a `ResultSet`, with a row-number gutter, selection,
//! sorting, header filters, and keyboard navigation.

use crate::state::{FilterPopup, GridEdits, GridState, Selection};
use crate::ui::theme::Theme;
use cobalt_results::{CellFormatter, ColumnFilter, FilterOp, ResultSet, SortKey, ViewSpec};
use egui::{Align2, Color32, FontId, Key, Modifiers, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use egui_table::{CellInfo, Column, HeaderCellInfo, HeaderRow, Table, TableDelegate};
use std::collections::HashSet;
use std::sync::Arc;

const TOTALS_H: f32 = 22.0;

pub const ROW_H: f32 = 24.0;
pub const HEADER_H: f32 = 26.0;
pub const GUTTER_W: f32 = 56.0;

/// Things the grid asks the app to do.
#[derive(Debug, Clone)]
pub enum GridAction {
    ApplyView(ViewSpec),
    OpenViewer(usize, usize),
    ContextMenu(Pos2),
    Copy,
}

/// Row tints for a Diff result: the `__change` column decides the row's class, and for
/// changed rows the compared cells whose `<col>__was` differs are lit.
#[derive(Clone, Debug)]
pub struct DiffTint {
    pub change_col: usize,
    /// (column, its `__was` column).
    pub pairs: Vec<(usize, usize)>,
}

impl DiffTint {
    pub fn from_columns(columns: &[cobalt_core::ColumnInfo]) -> Option<Self> {
        let change_col = columns.iter().position(|c| c.name == "__change")?;
        let pairs = columns.iter().enumerate().filter_map(|(i, c)| {
            let was = format!("{}__was", c.name);
            columns.iter().position(|w| w.name == was).map(|j| (i, j))
        }).collect();
        Some(Self { change_col, pairs })
    }
}

pub struct GridArgs<'a> {
    pub rs: &'a Arc<ResultSet>,
    pub grid: &'a mut GridState,
    pub theme: &'a Theme,
    pub fmt: &'a CellFormatter,
    pub font_size: f32,
    pub id_salt: egui::Id,
    pub show_row_numbers: bool,
    pub max_col_width: f32,
    pub sample_rows: usize,
    /// A Diff result: tint rows by their class.
    pub row_tint: Option<DiffTint>,
    /// Edit Data: staged changes drawn over the cells, inserted rows after the data, inline editing.
    pub edits: Option<&'a mut GridEdits>,
}

struct Delegate<'a> {
    rs: &'a Arc<ResultSet>,
    grid: &'a mut GridState,
    theme: &'a Theme,
    fmt: &'a CellFormatter,
    font: FontId,
    header_font: FontId,
    cols: usize,
    gutter: bool,
    actions: Vec<GridAction>,
    click: Option<(usize, usize, bool, bool)>,
    drag_to: Option<(usize, usize)>,
    header_click: Option<(usize, bool)>,
    corner_click: bool,
    gutter_click: Option<(usize, bool)>,
    funnel_click: Option<(usize, Pos2)>,
    double_click: Option<(usize, usize)>,
    secondary: Option<Pos2>,
    /// Find-bar matches (highlighted) and the current one.
    find_set: std::sync::Arc<HashSet<(usize, usize)>>,
    find_current: Option<(usize, usize)>,
    /// Totals row values (one per data column) and its label.
    totals: Option<(String, Vec<String>)>,
    tint: Option<DiffTint>,
    edits: Option<&'a mut GridEdits>,
    /// Rows of the result set; rows from here on are inserted rows.
    data_rows: usize,
    /// Conditional formatting: rules by column index, and each such column's (min, max).
    cond: std::collections::HashMap<usize, Vec<cobalt_core::condfmt::CondRule>>,
    cond_ranges: std::collections::HashMap<usize, (f64, f64)>,
}

impl Delegate<'_> {
    fn data_col(&self, table_col: usize) -> Option<usize> {
        if self.gutter {
            if table_col == 0 { None } else { Some(table_col - 1) }
        } else {
            Some(table_col)
        }
    }
}

impl TableDelegate for Delegate<'_> {
    fn header_cell_ui(&mut self, ui: &mut Ui, cell: &HeaderCellInfo) {
        let rect = ui.max_rect();
        // egui_table paints the header row once per scroll region (sticky and scrolling columns),
        // so every cell is visited twice and one visit is fully clipped away. Interacting in the
        // clipped visit registers a second identical widget, which stacks a duplicate tooltip.
        if !ui.clip_rect().intersects(rect) {
            return;
        }
        let painter = ui.painter();
        if cell.row_nr == 1 {
            // totals row: one aggregate per column, the kind in the gutter
            let Some((label, values)) = &self.totals else { return };
            painter.rect_filled(rect, 0.0, self.theme.bg_grid_header);
            painter.line_segment([rect.left_bottom(), rect.right_bottom()], Stroke::new(1.0, self.theme.border));
            painter.line_segment([rect.right_top(), rect.right_bottom()], Stroke::new(1.0, self.theme.border));
            match self.data_col(cell.col_range.start) {
                None => {
                    painter.text(Pos2::new(rect.right() - 6.0, rect.center().y), Align2::RIGHT_CENTER, label, FontId::proportional((self.font.size - 1.0).max(9.0)), self.theme.accent);
                }
                Some(col) => {
                    let Some(v) = values.get(col) else { return };
                    let right = self.rs.columns.get(col).map(|c| c.sql_type.right_align()).unwrap_or(false);
                    let text_rect = rect.shrink2(Vec2::new(6.0, 0.0));
                    let clip = painter.with_clip_rect(text_rect.intersect(painter.clip_rect()));
                    crate::fonts::note(clip.ctx(), v);
                    let galley = clip.layout_no_wrap(v.clone(), self.font.clone(), self.theme.accent);
                    let x = if right { text_rect.right() - galley.size().x } else { text_rect.left() };
                    clip.galley(Pos2::new(x.max(text_rect.left()), rect.center().y - galley.size().y / 2.0), galley, self.theme.accent);
                    if !self.gutter && col == 0 {
                        // no gutter: the label goes in front of the first value
                        let _ = label;
                    }
                }
            }
            return;
        }
        painter.rect_filled(rect, 0.0, self.theme.bg_grid_header);
        painter.line_segment([rect.left_bottom(), rect.right_bottom()], Stroke::new(1.0, self.theme.border));
        painter.line_segment([rect.right_top(), rect.right_bottom()], Stroke::new(1.0, self.theme.border));
        let Some(col) = self.data_col(cell.col_range.start) else {
            // gutter header: select-all corner (like ADS/Excel)
            let resp = ui.interact(rect, ui.scope_id().with("corner"), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "select all cells"));
            if resp.hovered() {
                ui.painter().rect_filled(rect.shrink(2.0), 2.0, self.theme.bg_selection_inactive);
            }
            if resp.clicked() {
                self.grid.selection = Selection::All;
                self.grid.anchor = Some((0, 0));
                self.grid.focused = true;
                self.corner_click = true;
            }
            resp.on_hover_text("Select all");
            return;
        };
        let Some(info) = self.rs.columns.get(col) else { return };
        let selected_col = matches!(&self.grid.selection, Selection::Cols { c0, c1 } if col >= *c0 && col <= *c1) || self.grid.selection == Selection::All;
        if selected_col {
            painter.rect_filled(rect.shrink2(Vec2::new(0.0, 1.0)), 0.0, self.theme.bg_selection);
        }
        let sort = self.grid.view.sort.iter().position(|k| k.column == col).map(|i| (i, self.grid.view.sort[i].descending));
        let filtered = self.grid.view.filters.iter().any(|f| f.column == col);
        let name = if info.name.is_empty() { "(No column name)".to_string() } else { info.name.clone() };
        let label_rect = Rect::from_min_max(rect.min + Vec2::new(6.0, 0.0), rect.max - Vec2::new(22.0, 0.0));
        crate::fonts::note(painter.ctx(), &name);
        let galley = painter.layout_no_wrap(name, self.header_font.clone(), self.theme.text);
        let clip = painter.with_clip_rect(label_rect.intersect(painter.clip_rect()));
        clip.galley(Pos2::new(label_rect.left(), rect.center().y - galley.size().y / 2.0), galley, self.theme.text);
        if let Some((i, desc)) = sort {
            let icon = if desc { egui_phosphor::regular::SORT_DESCENDING } else { egui_phosphor::regular::SORT_ASCENDING };
            let x = rect.right() - 36.0;
            painter.text(Pos2::new(x, rect.center().y), Align2::CENTER_CENTER, icon, FontId::proportional(12.0), self.theme.accent);
            if self.grid.view.sort.len() > 1 {
                painter.text(Pos2::new(x + 8.0, rect.center().y - 6.0), Align2::CENTER_CENTER, (i + 1).to_string(), FontId::proportional(8.0), self.theme.accent);
            }
        }
        // funnel
        let funnel_rect = Rect::from_center_size(Pos2::new(rect.right() - 11.0, rect.center().y), Vec2::new(18.0, 18.0));
        let funnel_resp = ui.interact(funnel_rect, ui.scope_id().with(("funnel", col)), Sense::click());
        let funnel_color = if filtered { self.theme.accent } else if funnel_resp.hovered() { self.theme.text } else { self.theme.text_faint };
        painter.text(funnel_rect.center(), Align2::CENTER_CENTER, egui_phosphor::regular::FUNNEL, FontId::proportional(13.0), funnel_color);
        funnel_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("filter {}", info.name)));
        if funnel_resp.clicked() {
            self.funnel_click = Some((col, Pos2::new(rect.left(), rect.bottom() + 2.0)));
        }
        let head_resp = ui.interact(Rect::from_min_max(rect.min, Pos2::new(funnel_rect.left(), rect.max.y)), ui.scope_id().with(("head", col)), Sense::click());
        head_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("column {}", info.name)));
        if head_resp.clicked() {
            let shift = ui.input(|i| i.modifiers.shift);
            self.header_click = Some((col, shift));
        }
        if head_resp.secondary_clicked() {
            self.grid.selection = Selection::Cols { c0: col, c1: col };
            self.secondary = ui.input(|i| i.pointer.interact_pos());
        }
        head_resp.on_hover_ui(|ui| {
            ui.label(egui::RichText::new(&info.name).strong());
            ui.label(info.type_label());
            ui.label(egui::RichText::new("Click: sort · Shift+click: add sort · funnel: filter").small().weak());
        });
    }

    fn cell_ui(&mut self, ui: &mut Ui, cell: &CellInfo) {
        let rect = ui.max_rect();
        let row = cell.row_nr as usize;
        let painter = ui.painter();
        let Some(col) = self.data_col(cell.col_nr) else {
            // row number gutter
            let selected_row = self.grid.selection.contains(row, 0) && matches!(self.grid.selection, Selection::Rows { .. } | Selection::All);
            painter.rect_filled(rect, 0.0, if selected_row { self.theme.bg_selection } else { self.theme.bg_grid_header });
            painter.line_segment([rect.right_top(), rect.right_bottom()], Stroke::new(1.0, self.theme.border));
            let label = if row >= self.data_rows { "+".to_string() } else { (row + 1).to_string() };
            painter.text(Pos2::new(rect.right() - 6.0, rect.center().y), Align2::RIGHT_CENTER, label, FontId::proportional((self.font.size - 1.0).max(9.0)), self.theme.text_muted);
            let resp = ui.interact(rect, ui.scope_id().with(("gutter", row)), Sense::click());
            if resp.clicked() {
                self.gutter_click = Some((row, ui.input(|i| i.modifiers.shift)));
            }
            if resp.secondary_clicked() {
                self.grid.selection = Selection::Rows { r0: row, r1: row };
                self.secondary = ui.input(|i| i.pointer.interact_pos());
            }
            return;
        };
        if col >= self.cols {
            return;
        }
        let selected = self.grid.selection.contains(row, col);
        let is_anchor = self.grid.anchor == Some((row, col));
        let is_match = !self.find_set.is_empty() && self.find_set.contains(&(row, col));
        // Edit Data: the staged value and a tint (changed, deleted, inserted)
        let tint_of = |c: Color32, a: u8| Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a);
        let (edit_text, edit_tint): (Option<Option<String>>, Option<Color32>) = match &self.edits {
            Some(e) if row >= self.data_rows => (Some(e.inserted.get(row - self.data_rows).and_then(|r| r.get(col).cloned()).flatten()), Some(tint_of(self.theme.success, 40))),
            Some(e) if e.deleted.contains(&row) => (None, Some(tint_of(self.theme.error, 44))),
            Some(e) => match e.cells.get(&(row, col)) {
                Some(v) => (Some(v.clone()), Some(tint_of(self.theme.warning, 90))),
                None => (None, None),
            },
            None => (None, None),
        };
        let bg = if selected {
            if self.grid.focused { self.theme.bg_selection } else { self.theme.bg_selection_inactive }
        } else if is_match {
            let w = self.theme.warning;
            Color32::from_rgba_unmultiplied(w.r(), w.g(), w.b(), 60)
        } else if let Some(t) = &self.tint {
            let class = self.rs.cell_text(row, t.change_col, self.fmt);
            let tint = |c: Color32, a: u8| Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a);
            match class.as_ref() {
                "added" => tint(self.theme.success, 48),
                "removed" => tint(self.theme.error, 44),
                "changed" => {
                    let lit = t.pairs.iter().any(|(c, w)| (*c == col || *w == col) && self.rs.cell_text(row, *c, self.fmt) != self.rs.cell_text(row, *w, self.fmt));
                    tint(self.theme.warning, if lit { 110 } else { 40 })
                }
                _ if row % 2 == 1 => self.theme.bg_grid_alt,
                _ => self.theme.bg_grid,
            }
        } else if row % 2 == 1 {
            self.theme.bg_grid_alt
        } else {
            self.theme.bg_grid
        };
        let bg = match (selected, edit_tint) {
            (false, Some(c)) => c,
            _ => bg,
        };
        // conditional formatting (not on a selected cell, an edited one or an inserted row)
        let style = match self.cond.get(&col) {
            Some(rules) if !selected && edit_tint.is_none() && row < self.data_rows => {
                let null = self.rs.is_null(row, col);
                let text = self.rs.cell_text(row, col, self.fmt);
                Some(cobalt_core::condfmt::cell_style(rules, self.rs.cell_value(row, col).as_f64(), &text, null, self.cond_ranges.get(&col).copied()))
            }
            _ => None,
        };
        let rgb = |c: cobalt_core::condfmt::Rgb, a: u8| Color32::from_rgba_unmultiplied(c.0, c.1, c.2, a);
        let bg = match style.and_then(|s| s.fill) {
            Some(f) => rgb(f, if self.theme.is_dark() { 150 } else { 200 }),
            None => bg,
        };
        painter.rect_filled(rect, 0.0, bg);
        if let Some((share, c)) = style.and_then(|s| s.bar) {
            let w = (rect.width() - 4.0) * share as f32;
            let bar = egui::Rect::from_min_size(rect.min + Vec2::new(2.0, 3.0), Vec2::new(w.max(1.0), rect.height() - 6.0));
            painter.rect_filled(bar, 2.0, rgb(c, 110));
        }
        if self.find_current == Some((row, col)) {
            painter.rect_stroke(rect.shrink(1.0), 0.0, Stroke::new(1.5, self.theme.warning), egui::StrokeKind::Inside);
        }
        painter.line_segment([rect.right_top(), rect.right_bottom()], Stroke::new(1.0, self.theme.border));
        painter.line_segment([rect.left_bottom(), rect.right_bottom()], Stroke::new(1.0, self.theme.border));
        if is_anchor && self.grid.focused {
            painter.rect_stroke(rect.shrink(1.0), 0.0, Stroke::new(1.5, self.theme.accent), egui::StrokeKind::Inside);
        }
        // the inline editor takes the cell while a value is being typed
        if let Some(e) = self.edits.as_mut() {
            if let Some(ce) = e.editing.as_mut() {
                if ce.row == row && ce.col == col && ui.clip_rect().intersects(rect) {
                    let id = ui.scope_id().with(("cell-edit", row, col));
                    let r = ui.put(rect.shrink2(Vec2::new(2.0, 1.0)), egui::TextEdit::singleline(&mut ce.text).id(id).font(self.font.clone()).frame(egui::Frame::new()).margin(egui::Margin::symmetric(4, 2)));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, format!("edit cell {row} {col}")));
                    if !ce.focused {
                        r.request_focus();
                        let mut st = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
                        let n = ce.text.chars().count();
                        st.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(n))));
                        st.store(ui.ctx(), id);
                        ce.focused = true;
                    } else if r.lost_focus() {
                        ce.blur = true;
                    }
                    ui.painter().rect_stroke(rect.shrink(1.0), 0.0, Stroke::new(1.5, self.theme.accent), egui::StrokeKind::Inside);
                    return;
                }
            }
        }
        let (is_null, text): (bool, Arc<str>) = match edit_text {
            Some(None) => (true, Arc::from("")),
            Some(Some(v)) => (false, Arc::from(v.as_str())),
            None if row >= self.data_rows => (true, Arc::from("")),
            None => (self.rs.is_null(row, col), self.rs.cell_text(row, col, self.fmt)),
        };
        let deleted_row = self.edits.as_ref().map(|e| e.deleted.contains(&row)).unwrap_or(false);
        let color = match style.and_then(|s| s.text) {
            Some(t) if !is_null => Color32::from_rgb(t.0, t.1, t.2),
            _ if is_null => self.theme.null_text,
            _ => self.theme.text,
        };
        let right = self.rs.columns[col].sql_type.right_align();
        let text_rect = rect.shrink2(Vec2::new(6.0, 0.0));
        let clip = painter.with_clip_rect(text_rect.intersect(painter.clip_rect()));
        let mut font = self.font.clone();
        if is_null {
            font = FontId::new(font.size, egui::FontFamily::Proportional);
        }
        let single_line: String = if text.contains('\n') || text.contains('\r') { text.replace(['\r', '\n'], " ") } else { text.to_string() };
        let galley = clip.layout_no_wrap(single_line, font, color);
        let y = rect.center().y - galley.size().y / 2.0;
        let x = if right { text_rect.right() - galley.size().x } else { text_rect.left() };
        let w = galley.size().x;
        clip.galley(Pos2::new(x.max(text_rect.left()), y), galley, color);
        if deleted_row && w > 0.0 {
            let x0 = x.max(text_rect.left());
            clip.line_segment([Pos2::new(x0, rect.center().y), Pos2::new((x0 + w).min(text_rect.right()), rect.center().y)], Stroke::new(1.0, self.theme.error));
        }

        if !ui.clip_rect().intersects(rect) {
            return; // clipped duplicate visit (see header_cell_ui)
        }
        let resp = ui.interact(rect, ui.scope_id().with(("cell", row, col)), Sense::click_and_drag());
        // Selection is press-driven, not click-driven: the press picks the cell (or extends with
        // Shift) and, while the button stays down, whichever cell the pointer is over extends the
        // range. egui stops reporting `hovered`/`dragged` on other widgets once a drag has begun
        // on one cell, so range selection has to go by geometry (`contains_pointer`).
        let (primary_pressed, primary_down) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down()));
        // the press goes by `hovered`, which egui hit-tests against the topmost widget: a press on
        // the scroll bar lying over the rightmost column must not pick (and then drag-select) it
        if primary_pressed && resp.hovered() {
            let (shift, ctrl) = ui.input(|i| (i.modifiers.shift, i.modifiers.command));
            self.click = Some((row, col, shift, ctrl));
        } else if self.grid.drag_select && primary_down && resp.contains_pointer() {
            self.drag_to = Some((row, col));
        }
        if resp.double_clicked() {
            self.double_click = Some((row, col));
        }
        if resp.secondary_clicked() {
            if !selected {
                self.grid.selection = Selection::Cells { r0: row, c0: col, r1: row, c1: col };
                self.grid.anchor = Some((row, col));
            }
            self.secondary = ui.input(|i| i.pointer.interact_pos());
        }
        if resp.hovered() && text.len() > 60 {
            resp.on_hover_text(if text.len() > 2000 { format!("{}…", &text[..2000]) } else { text.to_string() });
        }
    }

    fn default_row_height(&self) -> f32 {
        ROW_H
    }
}

fn measure(ui: &mut Ui, font: &FontId, s: &str) -> f32 {
    ui.fonts_mut(|f| f.layout_no_wrap(s.to_owned(), font.clone(), Color32::WHITE).size().x)
}

/// Initialize column widths from header + a sample of rows.
fn init_widths(ui: &mut Ui, args: &mut GridArgs<'_>, font: &FontId, header_font: &FontId) {
    let rs = args.rs;
    let n = rs.column_count();
    let sample = args.sample_rows.min(rs.visible_count());
    let mut widths = Vec::with_capacity(n);
    for c in 0..n {
        let name = if rs.columns[c].name.is_empty() { "(No column name)" } else { rs.columns[c].name.as_str() };
        let mut w = measure(ui, header_font, name) + 40.0;
        for r in 0..sample {
            let t = rs.cell_text(r, c, args.fmt);
            let first = t.split('\n').next().unwrap_or("");
            let shown = if first.chars().count() > 120 { first.chars().take(120).collect::<String>() } else { first.to_string() };
            w = w.max(measure(ui, font, &shown) + 14.0);
        }
        widths.push(w.clamp(48.0, args.max_col_width));
    }
    args.grid.col_widths = widths;
    args.grid.widths_initialized = true;
}

/// Draw the grid; returns actions for the caller.
pub fn show(ui: &mut Ui, mut args: GridArgs<'_>) -> Vec<GridAction> {
    let font = FontId::monospace(args.font_size);
    let header_font = FontId::proportional(args.font_size);
    let rs = args.rs.clone();
    let data_rows = rs.visible_count();
    let inserted_rows = args.edits.as_ref().map(|e| e.inserted.len()).unwrap_or(0);
    let rows = data_rows + inserted_rows;
    let cols = rs.column_count();
    let plain = cobalt_export::export_formatter(args.fmt);
    let editing_now = args.edits.as_ref().map(|e| e.editing.is_some()).unwrap_or(false);
    // keys the inline editor answers to, read before the table draws it (so the text box does not)
    let (edit_enter, edit_tab, edit_back_tab, edit_escape) = if editing_now {
        ui.input_mut(|i| (i.consume_key(Modifiers::NONE, Key::Enter), i.consume_key(Modifiers::NONE, Key::Tab), i.consume_key(Modifiers::SHIFT, Key::Tab), i.key_pressed(Key::Escape)))
    } else {
        (false, false, false, false)
    };
    let mut seed_state = false;
    if !args.grid.widths_initialized && (rows > 0 || !rs.state().is_live()) {
        init_widths(ui, &mut args, &font, &header_font);
        seed_state = true;
    } else if args.grid.col_widths.len() != cols {
        args.grid.col_widths.resize(cols, 120.0);
        seed_state = true;
    }
    let gutter = args.show_row_numbers;

    // Keyboard focus: the grid owns a focusable id so a click on a cell takes focus away from the
    // editor's text box (otherwise Ctrl+A / Ctrl+C keep acting on the SQL text).
    let focus_id = args.id_salt.with("kb-focus");
    let kb_focus = ui.memory(|m| m.has_focus(focus_id));
    if args.grid.focused && !kb_focus && ui.memory(|m| m.focused().is_some()) {
        args.grid.focused = false; // something else (the editor, a dialog field) took the keyboard
    }

    // keyboard navigation when focused
    let mut actions = Vec::new();
    if kb_focus && ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy))) {
        actions.push(GridAction::Copy);
    }
    // Edit Data keys while the grid (not a text box) has the keyboard: F2 edits, typing edits with
    // the typed text, Delete marks the selected rows
    if args.grid.focused && !editing_now && rows > 0 && cols > 0 {
        if let Some(e) = args.edits.as_mut() {
            let (f2, del, typed) = ui.input_mut(|i| {
                let f2 = i.consume_key(Modifiers::NONE, Key::F2);
                let del = i.consume_key(Modifiers::NONE, Key::Delete);
                let typed: String = i.events.iter().filter_map(|ev| if let egui::Event::Text(t) = ev { Some(t.clone()) } else { None }).collect();
                (f2, del, typed)
            });
            if let Some((r, c)) = args.grid.anchor {
                if f2 {
                    e.start_edit(&rs, &plain, r, c, None);
                } else if !typed.is_empty() && !ui.input(|i| i.modifiers.command || i.modifiers.alt) {
                    e.start_edit(&rs, &plain, r, c, Some(typed));
                }
            }
            if del && !e.saving {
                let sel: Vec<usize> = match args.grid.selection {
                    Selection::Rows { r0, r1 } | Selection::Cells { r0, r1, .. } => (r0.min(r1)..=r0.max(r1)).collect(),
                    Selection::All => (0..rows).collect(),
                    _ => args.grid.anchor.map(|(r, _)| vec![r]).unwrap_or_default(),
                };
                for row in sel.into_iter().rev() {
                    if row >= data_rows {
                        if row - data_rows < e.inserted.len() {
                            e.inserted.remove(row - data_rows);
                        }
                    } else if !e.deleted.remove(&row) {
                        e.deleted.insert(row);
                    }
                }
            }
        }
    }
    if args.grid.focused && !editing_now && rows > 0 && cols > 0 {
        let (anchor_r, anchor_c) = args.grid.anchor.unwrap_or((0, 0));
        let mut mv: Option<(isize, isize)> = None;
        let mut shift = false;
        let mut select_all = false;
        let page = 20isize;
        ui.input_mut(|i| {
            shift = i.modifiers.shift;
            if i.consume_key(Modifiers::NONE, Key::ArrowDown) || i.consume_key(Modifiers::SHIFT, Key::ArrowDown) {
                mv = Some((1, 0));
            } else if i.consume_key(Modifiers::NONE, Key::ArrowUp) || i.consume_key(Modifiers::SHIFT, Key::ArrowUp) {
                mv = Some((-1, 0));
            } else if i.consume_key(Modifiers::NONE, Key::ArrowLeft) || i.consume_key(Modifiers::SHIFT, Key::ArrowLeft) {
                mv = Some((0, -1));
            } else if i.consume_key(Modifiers::NONE, Key::ArrowRight) || i.consume_key(Modifiers::SHIFT, Key::ArrowRight) {
                mv = Some((0, 1));
            } else if i.consume_key(Modifiers::NONE, Key::PageDown) || i.consume_key(Modifiers::SHIFT, Key::PageDown) {
                mv = Some((page, 0));
            } else if i.consume_key(Modifiers::NONE, Key::PageUp) || i.consume_key(Modifiers::SHIFT, Key::PageUp) {
                mv = Some((-page, 0));
            } else if i.consume_key(Modifiers::COMMAND, Key::Home) {
                mv = Some((-(rows as isize), -(cols as isize)));
            } else if i.consume_key(Modifiers::COMMAND, Key::End) {
                mv = Some((rows as isize, cols as isize));
            } else if i.consume_key(Modifiers::NONE, Key::Home) {
                mv = Some((0, -(cols as isize)));
            } else if i.consume_key(Modifiers::NONE, Key::End) {
                mv = Some((0, cols as isize));
            } else if i.consume_key(Modifiers::COMMAND, Key::A) {
                // Ctrl/Cmd+A: select every cell (copy/export then take the whole set)
                select_all = true;
            }
            if i.consume_key(Modifiers::NONE, Key::Enter) {
                mv = None;
                // open viewer
            }
        });
        if ui.input(|i| i.key_pressed(Key::Enter)) {
            if let Some((r, c)) = args.grid.anchor {
                actions.push(GridAction::OpenViewer(r, c));
            }
        }
        if select_all {
            args.grid.selection = Selection::All;
            if args.grid.anchor.is_none() {
                args.grid.anchor = Some((0, 0));
            }
        }
        if let Some((dr, dc)) = mv {
            let nr = (anchor_r as isize + dr).clamp(0, rows as isize - 1) as usize;
            let nc = (anchor_c as isize + dc).clamp(0, cols as isize - 1) as usize;
            if shift {
                extend_selection(args.grid, nr, nc);
            } else {
                args.grid.selection = Selection::Cells { r0: nr, c0: nc, r1: nr, c1: nc };
                args.grid.anchor = Some((nr, nc));
            }
            args.grid.scroll_to = Some((nr, nc));
        }
    }

    let mut columns: Vec<Column> = Vec::with_capacity(cols + 1);
    if gutter {
        columns.push(Column::new(GUTTER_W).range(GUTTER_W..=GUTTER_W).resizable(false));
    }
    for (i, w) in args.grid.col_widths.iter().enumerate() {
        columns.push(Column::new(*w).range(32.0..=4000.0).resizable(true).id(args.id_salt.with(("col", i))));
    }
    let sticky = if gutter { 1 + args.grid.frozen_cols } else { args.grid.frozen_cols };
    let (find_set, find_current) = match &args.grid.find {
        Some(f) if !f.matches.is_empty() => (f.match_set.clone(), f.matches.get(f.current).copied()),
        _ => (Default::default(), None),
    };
    let totals = args.grid.totals.as_ref().map(|t| (t.kind.label().to_string(), t.values.clone()));
    let has_totals = totals.is_some();

    // conditional formatting: the rules by column, and the ranges scales and bars need (over the
    // visible rows, recomputed when the view or the row count changes)
    let cond: std::collections::HashMap<usize, Vec<cobalt_core::condfmt::CondRule>> = rs.columns.iter().enumerate().filter_map(|(i, c)| args.grid.cond_formats.get(&c.name).filter(|r| !r.is_empty()).map(|r| (i, r.clone()))).collect();
    let want: Vec<usize> = cond.iter().filter(|(_, r)| r.iter().any(|x| x.needs_range())).map(|(i, _)| *i).collect();
    let key = (rs.generation(), rs.visible_count());
    if !want.is_empty() && ((args.grid.cond_ranges.0, args.grid.cond_ranges.1) != key || want.iter().any(|c| !args.grid.cond_ranges.2.contains_key(c))) {
        let mut ranges = std::collections::HashMap::new();
        let n = rs.visible_count().min(2_000_000);
        for &c in &want {
            let mut lo = f64::INFINITY;
            let mut hi = f64::NEG_INFINITY;
            for r in 0..n {
                if let Some(v) = rs.cell_value(r, c).as_f64() {
                    lo = lo.min(v);
                    hi = hi.max(v);
                }
            }
            if lo.is_finite() {
                ranges.insert(c, (lo, hi));
            }
        }
        args.grid.cond_ranges = (key.0, key.1, ranges);
    }
    let cond_ranges = args.grid.cond_ranges.2.clone();
    let mut delegate = Delegate {
        cond,
        cond_ranges,
        tint: args.row_tint.clone(),
        edits: args.edits.as_deref_mut(),
        data_rows,
        rs: &rs,
        grid: args.grid,
        theme: args.theme,
        fmt: args.fmt,
        font,
        header_font,
        cols,
        gutter,
        actions: Vec::new(),
        click: None,
        drag_to: None,
        header_click: None,
        corner_click: false,
        gutter_click: None,
        funnel_click: None,
        double_click: None,
        secondary: None,
        find_set,
        find_current,
        totals,
    };
    let header_rows: Vec<HeaderRow> = if has_totals { vec![HeaderRow::new(HEADER_H), HeaderRow::new(TOTALS_H)] } else { vec![HeaderRow::new(HEADER_H)] };
    let mut table = Table::new()
        .id_salt(args.id_salt)
        .num_rows(rows as u64)
        .columns(columns)
        .num_sticky_cols(sticky)
        .headers(header_rows)
        .auto_size_mode(egui_table::AutoSizeMode::Never);
    if let Some((r, c)) = delegate.grid.scroll_to.take() {
        table = table.scroll_to_row(r as u64, None).scroll_to_column(if gutter { c + 1 } else { c }, None);
    }
    let table_id = table.get_id(ui);
    if seed_state || egui_table::TableState::load(ui.ctx(), table_id).is_none() {
        // egui_table auto-sizes brand-new tables from cell content (which we paint, not lay out),
        // so seed its state with our measured widths.
        let mut st = egui_table::TableState::default();
        for (i, w) in delegate.grid.col_widths.iter().enumerate() {
            st.col_widths.insert(args.id_salt.with(("col", i)), *w);
        }
        st.store(ui.ctx(), table_id);
    }
    let response = table.show(ui, &mut delegate);

    // persist resized widths back into our state
    if let Some(state) = egui_table::TableState::load(ui.ctx(), table_id) {
        for i in 0..cols {
            let cid = args.id_salt.with(("col", i));
            if let Some(w) = state.col_widths.get(&cid) {
                delegate.grid.col_widths[i] = *w;
            }
        }
    }

    // keep the focus id alive every frame (egui drops focus for ids it does not see)
    ui.interact(response.rect, focus_id, Sense::focusable_noninteractive());

    // resolve interactions
    if response.clicked() || response.drag_started() || delegate.click.is_some() || delegate.gutter_click.is_some() || delegate.corner_click {
        delegate.grid.focused = true;
        ui.memory_mut(|m| m.request_focus(focus_id));
    }
    if let Some((row, col, shift, _ctrl)) = delegate.click {
        if shift && delegate.grid.anchor.is_some() {
            extend_selection(delegate.grid, row, col);
        } else {
            delegate.grid.selection = Selection::Cells { r0: row, c0: col, r1: row, c1: col };
            delegate.grid.anchor = Some((row, col));
        }
        delegate.grid.drag_select = true;
    } else if let Some((row, col)) = delegate.drag_to {
        if delegate.grid.anchor.is_some() {
            extend_selection(delegate.grid, row, col);
        }
    }
    if delegate.grid.drag_select && !ui.input(|i| i.pointer.primary_down()) {
        delegate.grid.drag_select = false;
    }
    if let Some((row, shift)) = delegate.gutter_click {
        match (&delegate.grid.selection, shift) {
            (Selection::Rows { r0, .. }, true) => {
                let a = *r0;
                delegate.grid.selection = Selection::Rows { r0: a.min(row), r1: a.max(row) };
            }
            _ => {
                delegate.grid.selection = Selection::Rows { r0: row, r1: row };
                delegate.grid.anchor = Some((row, 0));
            }
        }
    }
    if let Some((col, shift)) = delegate.header_click {
        let mut spec = delegate.grid.view.clone();
        if shift {
            if let Some(k) = spec.sort.iter_mut().find(|k| k.column == col) {
                k.descending = !k.descending;
            } else {
                spec.sort.push(SortKey { column: col, descending: false });
            }
        } else {
            let existing = spec.sort.iter().find(|k| k.column == col).map(|k| k.descending);
            spec.sort = match existing {
                None => vec![SortKey { column: col, descending: false }],
                Some(false) => vec![SortKey { column: col, descending: true }],
                Some(true) => vec![],
            };
        }
        delegate.actions.push(GridAction::ApplyView(spec));
    }
    if let Some((col, pos)) = delegate.funnel_click {
        let (values, truncated) = rs.distinct_values(col, 2000, args.fmt);
        let checked = match delegate.grid.view.filters.iter().find(|f| f.column == col) {
            Some(ColumnFilter { op: FilterOp::In(set), .. }) => values.iter().filter(|(v, _)| set.contains(&**v)).map(|(v, _)| v.clone()).collect(),
            _ => values.iter().map(|(v, _)| v.clone()).collect(),
        };
        delegate.grid.filter_popup = Some(FilterPopup { column: col, pos, placed: false, search: String::new(), values, truncated, checked, condition_op: 0, condition_value: String::new(), condition_value2: String::new() });
        delegate.grid.focused = true;
    }
    if let Some((r, c)) = delegate.double_click {
        let started = delegate.edits.as_deref_mut().map(|e| e.start_edit(&rs, &plain, r, c, None)).unwrap_or(false);
        if started {
            delegate.grid.selection = Selection::Cells { r0: r, c0: c, r1: r, c1: c };
            delegate.grid.anchor = Some((r, c));
        } else {
            delegate.actions.push(GridAction::OpenViewer(r, c));
        }
    }
    // the inline editor: Enter commits, Tab commits and moves on, Escape cancels, a click away commits
    if let Some(e) = delegate.edits.as_deref_mut() {
        let blur = e.editing.as_ref().map(|c| c.blur).unwrap_or(false);
        if edit_escape {
            e.editing = None;
            delegate.grid.focused = true;
            ui.memory_mut(|m| m.request_focus(focus_id));
        } else if edit_enter || edit_tab || edit_back_tab || blur {
            if let Some(ce) = e.editing.take() {
                e.set_cell(&rs, &plain, ce.row, ce.col, Some(ce.text));
                let next = if edit_tab || edit_back_tab { e.next_cell(rows, ce.row, ce.col, edit_back_tab) } else { None };
                match next {
                    Some((nr, nc)) => {
                        e.start_edit(&rs, &plain, nr, nc, None);
                        delegate.grid.selection = Selection::Cells { r0: nr, c0: nc, r1: nr, c1: nc };
                        delegate.grid.anchor = Some((nr, nc));
                        delegate.grid.scroll_to = Some((nr, nc));
                    }
                    None => {
                        if !blur {
                            delegate.grid.focused = true;
                            ui.memory_mut(|m| m.request_focus(focus_id));
                        }
                    }
                }
            }
        }
    }
    if let Some(pos) = delegate.secondary {
        delegate.actions.push(GridAction::ContextMenu(pos));
    }
    actions.append(&mut delegate.actions);

    // filter popup
    if let Some(action) = filter_popup(ui, delegate.grid, args.theme, &rs) {
        actions.push(action);
    }
    actions
}

fn extend_selection(grid: &mut GridState, row: usize, col: usize) {
    let (ar, ac) = grid.anchor.unwrap_or((row, col));
    grid.selection = Selection::Cells { r0: ar.min(row), c0: ac.min(col), r1: ar.max(row), c1: ac.max(col) };
}

const CONDITION_OPS: &[&str] = &["(none)", "contains", "not contains", "equals", "not equals", "starts with", "ends with", ">", ">=", "<", "<=", "between", "is NULL", "is not NULL"];

fn filter_popup(ui: &mut Ui, grid: &mut GridState, theme: &Theme, rs: &Arc<ResultSet>) -> Option<GridAction> {
    let mut result = None;
    let mut close = false;
    let popup = grid.filter_popup.as_mut()?;
    let col = popup.column;
    let name = rs.columns.get(col).map(|c| c.name.clone()).unwrap_or_default();
    let id = egui::Id::unique(("filter-popup", rs.index, col));
    let mut window = crate::ui::chrome::Window::new(format!("Filter: {name}"))
        .id(id)
        .resizable(true)
        .default_width(300.0)
        .default_height(420.0);
    if !popup.placed {
        // open under the column header (egui keeps the window on screen); afterwards the user may
        // drag it wherever they like
        window = window.current_pos(popup.pos);
        popup.placed = true;
    }
    let mut open = true;
    window.open(&mut open).show(ui.ctx(), theme, |ui| {
            ui.horizontal(|ui| {
                ui.label("Condition");
                egui::ComboBox::from_id_salt(id.with("op")).selected_text(CONDITION_OPS[popup.condition_op]).show_ui(ui, |ui| {
                    for (i, op) in CONDITION_OPS.iter().enumerate() {
                        ui.selectable_value(&mut popup.condition_op, i, *op);
                    }
                });
            });
            if (1..=11).contains(&popup.condition_op) {
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut popup.condition_value).desired_width(120.0));
                    if popup.condition_op == 11 {
                        ui.label("and");
                        ui.add(egui::TextEdit::singleline(&mut popup.condition_value2).desired_width(120.0));
                    }
                });
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(egui_phosphor::regular::MAGNIFYING_GLASS);
                ui.add(egui::TextEdit::singleline(&mut popup.search).hint_text("Search values").desired_width(f32::INFINITY));
            });
            let search = popup.search.to_lowercase();
            let visible: Vec<usize> = popup.values.iter().enumerate().filter(|(_, (v, _))| search.is_empty() || v.to_lowercase().contains(&search)).map(|(i, _)| i).collect();
            ui.horizontal(|ui| {
                if ui.small_button("Select all").clicked() {
                    for &i in &visible {
                        popup.checked.insert(popup.values[i].0.clone());
                    }
                }
                if ui.small_button("Clear").clicked() {
                    for &i in &visible {
                        popup.checked.remove(&popup.values[i].0);
                    }
                }
                if popup.truncated {
                    ui.label(egui::RichText::new("showing first 2,000 values").small().color(theme.warning));
                }
            });
            egui::ScrollArea::vertical().max_height(240.0).auto_shrink([false, false]).show_rows(ui, 20.0, visible.len(), |ui, range| {
                for vi in range {
                    let i = visible[vi];
                    let (v, count) = &popup.values[i];
                    let mut on = popup.checked.contains(v);
                    let label = if v.is_empty() { "(Blank)".to_string() } else { v.to_string() };
                    let shown = if label.chars().count() > 80 { format!("{}…", label.chars().take(80).collect::<String>()) } else { label };
                    if ui.checkbox(&mut on, format!("{shown}   ({count})")).changed() {
                        if on {
                            popup.checked.insert(v.clone());
                        } else {
                            popup.checked.remove(v);
                        }
                    }
                }
            });
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("OK").clicked() {
                    let mut spec = grid_view_without(&grid_view_spec_clone(&popup_view(rs, grid.view.clone())), col);
                    let all_checked = popup.checked.len() == popup.values.len();
                    if !all_checked {
                        spec.filters.push(ColumnFilter { column: col, op: FilterOp::In(popup.checked.iter().map(|s| s.to_string()).collect()) });
                    }
                    let v1 = popup.condition_value.trim().to_string();
                    let v2 = popup.condition_value2.trim().to_string();
                    let cond = match popup.condition_op {
                        1 => Some(FilterOp::Contains(v1)),
                        2 => Some(FilterOp::NotContains(v1)),
                        3 => Some(FilterOp::Equals(v1)),
                        4 => Some(FilterOp::NotEquals(v1)),
                        5 => Some(FilterOp::StartsWith(v1)),
                        6 => Some(FilterOp::EndsWith(v1)),
                        7 => Some(FilterOp::Gt(v1)),
                        8 => Some(FilterOp::Gte(v1)),
                        9 => Some(FilterOp::Lt(v1)),
                        10 => Some(FilterOp::Lte(v1)),
                        11 => Some(FilterOp::Between(v1, v2)),
                        12 => Some(FilterOp::IsNull),
                        13 => Some(FilterOp::NotNull),
                        _ => None,
                    };
                    if let Some(op) = cond {
                        spec.filters.push(ColumnFilter { column: col, op });
                    }
                    result = Some(GridAction::ApplyView(spec));
                    close = true;
                }
                if ui.button("Clear filter").clicked() {
                    let spec = grid_view_without(&grid.view, col);
                    result = Some(GridAction::ApplyView(spec));
                    close = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
    if !open || ui.input(|i| i.key_pressed(Key::Escape)) {
        close = true;
    }
    if close {
        grid.filter_popup = None;
    }
    result
}

fn popup_view(_rs: &Arc<ResultSet>, v: ViewSpec) -> ViewSpec {
    v
}
fn grid_view_spec_clone(v: &ViewSpec) -> ViewSpec {
    v.clone()
}
fn grid_view_without(v: &ViewSpec, col: usize) -> ViewSpec {
    let mut spec = v.clone();
    spec.filters.retain(|f| f.column != col);
    spec
}
