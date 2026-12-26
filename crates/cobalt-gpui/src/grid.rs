//! The results grid: gpui-kit's `DataTable` over a workbench `ResultSet` (Arrow chunks, spill,
//! display cache). Only visible rows are formatted; rows still streaming in appear on refresh.
//!
//! Ported from `cobalt-app/src/ui/results/grid.rs`: a row-number gutter, range selection (click,
//! Shift+click, drag, Shift+arrows, the gutter for rows, the corner for all), header sort
//! (click cycles, Shift+click adds) and funnels, frozen columns, find highlights, conditional
//! formats, Diff tints, and Edit Data's staged cells with an inline editor.
//!
//! The grid's `look` is a copy of what it draws, pushed from the workbench state every frame
//! by [`extras`]; what the user asks of the grid goes into a [`Queue`] the window drains on its
//! next frame and turns into `ops::results_action` calls ([`apply`]), so the grid never holds
//! the workbench. The selection lives in `GridState` (the status bar reads it there).

#[path = "results/mod.rs"]
pub(crate) mod results;

use crate::app::CobaltView;
use crate::kit::ph;
use cobalt_core::condfmt::CondRule;
use cobalt_core::TabId;
use cobalt_results::{CellFormatter, ColumnFilter, FilterOp, ResultSet, SortKey};
use cobalt_workbench::actions::ResultsAction;
use cobalt_workbench::copy::CopyKind;
use cobalt_workbench::state::{FilterPopup, GridEdits, Selection};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu};
use gpui_kit::component::table::{Column, TableDelegate, TableEvent, TableSelection, TableState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, ActiveTheme as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

const GUTTER_W: f32 = 56.0;

/// A request from the grid to the window.
#[derive(Clone, Debug)]
pub enum GridCmd {
    /// A header click: cycle the column's sort (ascending, descending, none); `add` (Shift)
    /// adds it to the sort or flips it there.
    HeaderSort { col: usize, add: bool },
    Copy(CopyKind),
    /// The selection changed (a click, a drag, the gutter, the corner).
    Select { sel: Selection, anchor: Option<(usize, usize)> },
    /// A double click: edit the cell with Edit Data on, else open it in the viewer.
    Activate { row: usize, col: usize },
    /// The funnel: open the filter popup of a column.
    Funnel { col: usize },
}

pub type Queue = Rc<RefCell<Vec<GridCmd>>>;

/// Row tints for a Diff result: the `__change` column decides the row's class, and for changed
/// rows the compared cells whose `<col>__was` differs are lit.
// TODO(shared): `cobalt-app/src/ui/results/grid.rs` `DiffTint`.
#[derive(Clone, Debug)]
pub(crate) struct DiffTint {
    change_col: usize,
    /// (column, its `__was` column).
    pairs: Vec<(usize, usize)>,
}

impl DiffTint {
    pub(crate) fn from_columns(columns: &[cobalt_core::ColumnInfo]) -> Option<Self> {
        let change_col = columns.iter().position(|c| c.name == "__change")?;
        let pairs = columns
            .iter()
            .enumerate()
            .filter_map(|(i, c)| {
                let was = format!("{}__was", c.name);
                columns.iter().position(|w| w.name == was).map(|j| (i, j))
            })
            .collect();
        Some(Self { change_col, pairs })
    }
}

/// What the grid draws besides the cells, copied from the workbench state each frame.
#[derive(Clone, Default)]
pub(crate) struct Look {
    /// The set's formatter (number formats on top of the app's).
    pub fmt: Option<CellFormatter>,
    pub sel: Selection,
    pub anchor: Option<(usize, usize)>,
    pub focused: bool,
    pub gutter: bool,
    pub frozen: usize,
    pub widths: Vec<f32>,
    pub filtered: HashSet<usize>,
    pub find_set: Arc<HashSet<(usize, usize)>>,
    pub find_current: Option<(usize, usize)>,
    pub cond: HashMap<usize, Vec<CondRule>>,
    pub cond_ranges: HashMap<usize, (f64, f64)>,
    pub edits: Option<GridEdits>,
    pub edit_input: Option<Entity<InputState>>,
    pub tint: Option<DiffTint>,
    /// The window, the tab and the set, for the context menu.
    pub host: Option<WeakEntity<CobaltView>>,
    pub tab: Option<TabId>,
    pub set: usize,
}

#[derive(Default)]
pub struct Grid {
    rs: Option<Arc<ResultSet>>,
    fmt: CellFormatter,
    sort: Vec<SortKey>,
    totals: bool,
    pub queue: Queue,
    pub(crate) look: Look,
    /// A press started on a cell (or the gutter) and the button is still down.
    dragging: bool,
}

impl Grid {
    /// Show this result set (no-op when it is already shown). Returns whether it changed.
    pub fn set(&mut self, rs: &Arc<ResultSet>, fmt: &CellFormatter, sort: &[SortKey], totals: bool) -> bool {
        let same = self.rs.as_ref().map(|r| Arc::ptr_eq(r, rs)).unwrap_or(false);
        self.fmt = fmt.clone();
        self.sort = sort.to_vec();
        self.totals = totals;
        if !same {
            self.rs = Some(Arc::clone(rs));
            // the previous set's look does not fit this one
            let host = self.look.host.take();
            let tab = self.look.tab;
            let edit_input = self.look.edit_input.take();
            self.look = Look { host, tab, edit_input, ..Default::default() };
            self.dragging = false;
        }
        !same
    }

    pub fn clear(&mut self) {
        self.rs = None;
    }

    fn fmt(&self) -> &CellFormatter {
        self.look.fmt.as_ref().unwrap_or(&self.fmt)
    }

    /// The result column of a table column (`None` = the row-number gutter).
    fn data_col(&self, tc: usize) -> Option<usize> {
        if self.look.gutter {
            tc.checked_sub(1)
        } else {
            Some(tc)
        }
    }

    fn data_rows(&self) -> usize {
        self.rs.as_ref().map(|r| r.visible_count()).unwrap_or(0)
    }

    fn total_rows(&self) -> usize {
        self.data_rows() + self.look.edits.as_ref().map(|e| e.inserted.len()).unwrap_or(0)
    }

    /// A cell's text and whether it is NULL, with Edit Data's staged value over the data.
    fn shown(&self, row: usize, col: usize) -> (bool, Arc<str>) {
        let Some(rs) = &self.rs else { return (true, Arc::from("")) };
        let data_rows = rs.visible_count();
        let staged: Option<Option<String>> = match &self.look.edits {
            Some(e) if row >= data_rows => Some(e.inserted.get(row - data_rows).and_then(|r| r.get(col).cloned()).flatten()),
            Some(e) => e.cells.get(&(row, col)).cloned(),
            None => None,
        };
        match staged {
            Some(None) => (true, Arc::from("NULL")),
            Some(Some(v)) => (false, Arc::from(v.as_str())),
            None if row >= data_rows => (true, Arc::from("")),
            None => (rs.is_null(row, col), rs.cell_text(row, col, self.fmt())),
        }
    }

    fn text(&self, row: usize, col: usize) -> SharedString {
        SharedString::from(self.shown(row, col).1.to_string())
    }

    fn push(&self, cmd: GridCmd, window: &mut Window) {
        self.queue.borrow_mut().push(cmd);
        window.refresh();
    }

    fn publish(&self, window: &mut Window) {
        self.push(GridCmd::Select { sel: self.look.sel.clone(), anchor: self.look.anchor }, window);
    }

    /// A press on a cell: pick it, or extend from the anchor with Shift; a double click activates.
    fn press(&mut self, row: usize, col: usize, ev: &MouseDownEvent, window: &mut Window) {
        if ev.click_count >= 2 {
            self.push(GridCmd::Activate { row, col }, window);
            return;
        }
        match self.look.anchor {
            Some((ar, ac)) if ev.modifiers.shift => self.look.sel = Selection::Cells { r0: ar.min(row), c0: ac.min(col), r1: ar.max(row), c1: ac.max(col) },
            _ => {
                self.look.sel = Selection::Cells { r0: row, c0: col, r1: row, c1: col };
                self.look.anchor = Some((row, col));
            }
        }
        self.dragging = true;
        self.publish(window);
    }

    /// The pointer moved over a cell: while the button is down, the range follows it.
    fn drag(&mut self, row: usize, col: usize, ev: &MouseMoveEvent, window: &mut Window) -> bool {
        if ev.pressed_button != Some(MouseButton::Left) {
            self.dragging = false;
            return false;
        }
        if !self.dragging {
            return false;
        }
        let next = match (&self.look.sel, self.look.anchor) {
            (Selection::Rows { .. }, Some((ar, _))) => Selection::Rows { r0: ar.min(row), r1: ar.max(row) },
            (_, Some((ar, ac))) => Selection::Cells { r0: ar.min(row), c0: ac.min(col), r1: ar.max(row), c1: ac.max(col) },
            _ => return false,
        };
        if next == self.look.sel {
            return false;
        }
        self.look.sel = next;
        self.publish(window);
        true
    }

    /// A right press: a cell outside the selection becomes the selection (the menu acts on it).
    fn press_right(&mut self, row: usize, col: usize, window: &mut Window) {
        if !self.look.sel.contains(row, col) {
            self.look.sel = Selection::Cells { r0: row, c0: col, r1: row, c1: col };
            self.look.anchor = Some((row, col));
            self.publish(window);
        }
    }

    /// A press on the gutter: the row, or the rows from the anchor with Shift.
    fn press_gutter(&mut self, row: usize, shift: bool, right: bool, window: &mut Window) {
        if right {
            if !matches!(self.look.sel, Selection::Rows { r0, r1 } if row >= r0 && row <= r1) && self.look.sel != Selection::All {
                self.look.sel = Selection::Rows { r0: row, r1: row };
                self.look.anchor = Some((row, 0));
                self.publish(window);
            }
            return;
        }
        match (&self.look.sel, shift) {
            (Selection::Rows { r0, .. }, true) => {
                let a = self.look.anchor.map(|(r, _)| r).unwrap_or(*r0);
                self.look.sel = Selection::Rows { r0: a.min(row), r1: a.max(row) };
            }
            _ => {
                self.look.sel = Selection::Rows { r0: row, r1: row };
                self.look.anchor = Some((row, 0));
            }
        }
        self.dragging = true;
        self.publish(window);
    }

    /// The context menu for the grid (cells and headers alike).
    fn menu(&self, cx: &mut Context<TableState<Self>>) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
        let host = self.look.host.clone();
        let tab = self.look.tab;
        let set = self.look.set;
        let table = cx.entity().downgrade();
        move |menu, window, cx| match (&host, tab) {
            (Some(host), Some(tab)) => results::menu::build(menu, host.clone(), table.clone(), tab, set, window, cx),
            _ => menu,
        }
    }

    fn render_gutter(&mut self, row: usize, cx: &mut Context<TableState<Self>>) -> AnyElement {
        let theme = cx.theme().clone();
        let selected = matches!(self.look.sel, Selection::Rows { r0, r1 } if row >= r0 && row <= r1) || self.look.sel == Selection::All;
        let label = if row >= self.data_rows() { "+".to_string() } else { (row + 1).to_string() };
        div()
            .id("gutter")
            .absolute()
            .inset_0()
            .px_2()
            .flex()
            .items_center()
            .justify_end()
            .text_xs()
            .text_color(theme.muted_foreground)
            .bg(if selected { theme.selection.opacity(0.5) } else { theme.table_head })
            .border_r_1()
            .border_color(theme.border)
            .child(label)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |t, ev: &MouseDownEvent, window, cx| {
                    t.delegate_mut().press_gutter(row, ev.modifiers.shift, false, window);
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |t, _: &MouseDownEvent, window, cx| {
                    t.delegate_mut().press_gutter(row, false, true, window);
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |t, ev: &MouseMoveEvent, window, cx| {
                if t.delegate_mut().drag(row, 0, ev, window) {
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|t, _: &MouseUpEvent, _, _| t.delegate_mut().dragging = false))
            .context_menu(self.menu(cx))
            .into_any_element()
    }
}

impl TableDelegate for Grid {
    fn columns_count(&self, _: &App) -> usize {
        self.rs.as_ref().map(|r| r.columns.len() + usize::from(self.look.gutter)).unwrap_or(0)
    }

    fn rows_count(&self, _: &App) -> usize {
        self.total_rows()
    }

    fn column(&self, tc: usize, _: &App) -> Column {
        let Some(col) = self.data_col(tc) else {
            return Column::new("gutter", "").width(px(GUTTER_W)).fixed_left().resizable(false).movable(false).selectable(false);
        };
        let (name, numeric) = self.rs.as_ref().and_then(|r| r.columns.get(col)).map(|c| (c.name.clone(), c.sql_type.right_align())).unwrap_or_default();
        let width = self.look.widths.get(col).copied().unwrap_or(if numeric { 110. } else { 170. });
        let name = if name.is_empty() { "(No column name)".to_string() } else { name };
        let c = Column::new(SharedString::from(format!("c{col}")), SharedString::from(name)).width(px(width)).min_width(px(32.)).movable(false);
        let c = if numeric { c.text_right() } else { c };
        if col < self.look.frozen { c.fixed_left() } else { c }
    }

    fn render_th(&mut self, tc: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let Some(col) = self.data_col(tc) else {
            // the corner: select every cell (like ADS and Excel)
            return div()
                .id("corner")
                .role(Role::Button)
                .aria_label("select all cells")
                .test_support()
                .size_full()
                .tooltip(|window, cx| Tooltip::new("Select all").build(window, cx))
                .hover(|s| s.bg(theme.muted))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|t, _: &MouseDownEvent, window, cx| {
                        let g = t.delegate_mut();
                        g.look.sel = Selection::All;
                        if g.look.anchor.is_none() {
                            g.look.anchor = Some((0, 0));
                        }
                        g.publish(window);
                        cx.notify();
                    }),
                )
                .into_any_element();
        };
        let Some(info) = self.rs.as_ref().and_then(|r| r.columns.get(col)).cloned() else { return div().into_any_element() };
        let name = if info.name.is_empty() { "(No column name)".to_string() } else { info.name.clone() };
        let sort = self.sort.iter().position(|k| k.column == col).map(|i| (i, self.sort[i].descending));
        let multi = self.sort.len() > 1;
        let filtered = self.look.filtered.contains(&col);
        let selected = matches!(self.look.sel, Selection::Cols { c0, c1 } if col >= c0 && col <= c1) || self.look.sel == Selection::All;
        let tip = format!("{}\n{}\nClick: sort · Shift+click: add sort · funnel: filter", info.name, info.type_label());
        h_flex()
            .id("th")
            .size_full()
            .gap_1()
            .when(selected, |d| d.text_color(theme.primary))
            .child(
                div()
                    .id(("col-name", col))
                    .role(Role::Button)
                    .aria_label(format!("column {}", info.name))
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .font_weight(FontWeight::MEDIUM)
                    .child(name)
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .on_click(cx.listener(move |t, ev: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        t.delegate_mut().push(GridCmd::HeaderSort { col, add: ev.modifiers().shift }, window);
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |t, _: &MouseDownEvent, window, cx| {
                            let g = t.delegate_mut();
                            g.look.sel = Selection::Cols { c0: col, c1: col };
                            g.look.anchor = Some((g.look.anchor.map(|(r, _)| r).unwrap_or(0), col));
                            g.publish(window);
                            cx.notify();
                        }),
                    ),
            )
            .when_some(sort, |d, (i, desc)| {
                d.child(
                    h_flex()
                        .text_color(theme.primary)
                        .text_xs()
                        .child(crate::kit::icon(if desc { ph::SORT_DESCENDING } else { ph::SORT_ASCENDING }))
                        .when(multi, |d| d.child(div().text_size(px(9.)).child((i + 1).to_string()))),
                )
            })
            .child(
                div()
                    .id(("funnel", col))
                    .role(Role::Button)
                    .aria_label(format!("filter {}", info.name))
                    .test_support()
                    .px_0p5()
                    .rounded_sm()
                    .text_xs()
                    .text_color(if filtered { theme.primary } else { theme.muted_foreground })
                    .hover(|s| s.text_color(theme.foreground).bg(theme.muted))
                    .child(crate::kit::icon(ph::FUNNEL))
                    .on_click(cx.listener(move |t, _: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        t.delegate_mut().push(GridCmd::Funnel { col }, window);
                    })),
            )
            .context_menu(self.menu(cx))
            .into_any_element()
    }

    fn cell_label(&self, row: usize, tc: usize, _: &App) -> Option<SharedString> {
        match self.data_col(tc) {
            None => Some(SharedString::from(if row >= self.data_rows() { "+".to_string() } else { (row + 1).to_string() })),
            Some(col) => Some(self.text(row, col)),
        }
    }

    fn cell_text(&self, row: usize, tc: usize, _: &App) -> String {
        self.data_col(tc).map(|col| self.text(row, col).to_string()).unwrap_or_default()
    }

    fn render_td(&mut self, row: usize, tc: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let Some(rs) = self.rs.clone() else { return div().into_any_element() };
        let Some(col) = self.data_col(tc) else { return self.render_gutter(row, cx) };
        if col >= rs.columns.len() {
            return div().into_any_element();
        }
        let theme = cx.theme().clone();
        let data_rows = rs.visible_count();
        let l = &self.look;
        let selected = l.sel.contains(row, col);
        let is_match = !l.find_set.is_empty() && l.find_set.contains(&(row, col));
        // Edit Data: a tint for changed, deleted and inserted rows
        let edit_tint = match &l.edits {
            Some(_) if row >= data_rows => Some(theme.success.opacity(0.16)),
            Some(e) if e.deleted.contains(&row) => Some(theme.danger.opacity(0.17)),
            Some(e) if e.cells.contains_key(&(row, col)) => Some(theme.warning.opacity(0.35)),
            _ => None,
        };
        let deleted = l.edits.as_ref().map(|e| e.deleted.contains(&row)).unwrap_or(false);
        let mut bg: Option<Hsla> = if selected {
            Some(if l.focused { theme.selection.opacity(0.55) } else { theme.muted })
        } else if is_match {
            Some(theme.warning.opacity(0.24))
        } else if let Some(t) = l.tint.as_ref().filter(|_| row < data_rows) {
            let class = rs.cell_text(row, t.change_col, self.fmt());
            match class.as_ref() {
                "added" => Some(theme.success.opacity(0.19)),
                "removed" => Some(theme.danger.opacity(0.17)),
                "changed" => {
                    let lit = t.pairs.iter().any(|(c, w)| (*c == col || *w == col) && rs.cell_text(row, *c, self.fmt()) != rs.cell_text(row, *w, self.fmt()));
                    Some(theme.warning.opacity(if lit { 0.43 } else { 0.16 }))
                }
                _ => None,
            }
        } else {
            None
        };
        if !selected && edit_tint.is_some() {
            bg = edit_tint;
        }
        // conditional formatting (not on a selected cell, an edited one or an inserted row)
        let style = match l.cond.get(&col) {
            Some(rules) if !selected && edit_tint.is_none() && row < data_rows => {
                let null = rs.is_null(row, col);
                let text = rs.cell_text(row, col, self.fmt());
                Some(cobalt_core::condfmt::cell_style(rules, rs.cell_value(row, col).as_f64(), &text, null, l.cond_ranges.get(&col).copied()))
            }
            _ => None,
        };
        if let Some(f) = style.and_then(|s| s.fill) {
            bg = Some(results::rgb(f, crate::themes::cell_fill(&theme)));
        }
        let editing = l.edits.as_ref().and_then(|e| e.editing.as_ref()).is_some_and(|ce| ce.row == row && ce.col == col);
        let input = l.edit_input.clone().filter(|_| editing);
        let current = l.find_current == Some((row, col));
        let (is_null, text) = self.shown(row, col);
        let right = rs.columns[col].sql_type.right_align();
        let color = match style.and_then(|s| s.text) {
            Some(t) if !is_null => crate::themes::cell_text(results::rgb(t, 1.0), &theme),
            _ if is_null => theme.muted_foreground,
            _ => theme.foreground,
        };
        let long = (text.len() > 60).then(|| if text.len() > 2000 { format!("{}…", text.chars().take(2000).collect::<String>()) } else { text.to_string() });
        let single: String = if text.contains(['\n', '\r']) { text.replace(['\r', '\n'], " ") } else { text.to_string() };
        let bar = style.and_then(|s| s.bar);
        div()
            .id("td")
            .absolute()
            .inset_0()
            .px_2()
            .flex()
            .items_center()
            .overflow_hidden()
            .when(right, |d| d.justify_end())
            .when_some(bg, |d, c| d.bg(c))
            .when_some(bar, |d, (share, c)| d.child(div().absolute().top(px(3.)).bottom(px(3.)).left(px(2.)).w(relative((share as f32).clamp(0.0, 1.0) * 0.97)).rounded_sm().bg(results::rgb(c, 0.43))))
            .when(current, |d| d.border_2().border_color(theme.warning))
            .map(|d| match input {
                Some(input) => d.border_1().border_color(theme.primary).px_0().child(Input::new(&input).xsmall().appearance(false).aria_label(format!("edit cell {row} {col}"))),
                None => d.child(
                    div()
                        .relative()
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .text_color(color)
                        .when(is_null, |d| d.italic())
                        .when(deleted, |d| d.line_through())
                        .child(single),
                ),
            })
            .when_some(long, |d, long| d.tooltip(move |window, cx| Tooltip::new(long.clone()).build(window, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |t, ev: &MouseDownEvent, window, cx| {
                    t.delegate_mut().press(row, col, ev, window);
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |t, _: &MouseDownEvent, window, cx| {
                    t.delegate_mut().press_right(row, col, window);
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |t, ev: &MouseMoveEvent, window, cx| {
                if t.delegate_mut().drag(row, col, ev, window) {
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|t, _: &MouseUpEvent, _, _| t.delegate_mut().dragging = false))
            .context_menu(self.menu(cx))
            .into_any_element()
    }
}

/// Widget state for the grid's extras (find bar, windows, inline editor), kept by the window.
#[derive(Default)]
pub struct State {
    pub(crate) inputs: results::Inputs,
    /// The keyboard hook (arrows, Shift+arrows, Ctrl+A, Enter, F2, Delete, Ctrl+F…).
    keys: Option<Subscription>,
    /// Per tab: the grid entity listened to (column widths) and the subscription.
    tables: HashMap<TabId, (EntityId, Subscription)>,
    pub(crate) find: results::find::Finds,
    pub(crate) edit: results::edit::Editors,
    pub(crate) viewers: results::viewer::Viewers,
}

/// The grid's requests for set `set` of tab `idx`, as workbench actions. The grid's selection
/// arrives as `GridCmd::Select` (the table's own single-cell selection is not used).
pub fn apply(v: &mut CobaltView, idx: usize, set: usize, cmds: Vec<GridCmd>, _selection: TableSelection, cx: &mut Context<CobaltView>) {
    for cmd in cmds {
        let Some(view) = results::view_mut(v, idx, set) else { return };
        let action = match cmd {
            GridCmd::Select { sel, anchor } => {
                view.grid.selection = sel;
                view.grid.anchor = anchor;
                view.grid.focused = true;
                continue;
            }
            GridCmd::HeaderSort { col, add } => {
                let mut spec = view.grid.view.clone();
                if add {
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
                ResultsAction::ApplyView { set, spec }
            }
            GridCmd::Copy(kind) => ResultsAction::Copy { set, kind },
            GridCmd::Activate { row, col } => {
                let fmt = results::plain_fmt(&results::view_fmt(v, idx, set));
                let Some(view) = results::view_mut(v, idx, set) else { return };
                let rs = view.rs.clone();
                let started = view.edits.as_mut().map(|e| e.start_edit(&rs, &fmt, row, col, None)).unwrap_or(false);
                if started {
                    view.grid.selection = Selection::Cells { r0: row, c0: col, r1: row, c1: col };
                    view.grid.anchor = Some((row, col));
                    cx.notify();
                    continue;
                }
                ResultsAction::OpenViewer { set, row, col }
            }
            GridCmd::Funnel { col } => {
                let Some(view) = results::view_mut(v, idx, set) else { return };
                open_filter_popup(view, col);
                cx.notify();
                continue;
            }
        };
        results::act(v, idx, action, cx);
    }
}

/// The funnel's popup: the column's distinct values (checked unless an `In` filter leaves them out).
// TODO(shared): the egui grid builds the popup the same way in `grid::show`.
/// The values are the text that a filter compares, without the column's number format.
fn open_filter_popup(view: &mut cobalt_workbench::state::ResultSetView, col: usize) {
    let (values, truncated) = view.rs.distinct_values(col, 2000, &CellFormatter::default());
    let checked = match view.grid.view.filters.iter().find(|f| f.column == col) {
        Some(ColumnFilter { op: FilterOp::In(set), .. }) => values.iter().filter(|(v, _)| set.contains(&**v)).map(|(v, _)| v.clone()).collect(),
        _ => values.iter().map(|(v, _)| v.clone()).collect(),
    };
    view.grid.filter_popup = Some(FilterPopup { column: col, pos: Default::default(), placed: false, search: String::new(), values, truncated, checked, condition_op: 0, condition_value: String::new(), condition_value2: String::new() });
    view.grid.focused = true;
}

/// What goes under the grid of set `set` (Edit Data's strip, the find bar, totals, the paused
/// bar, the tools and run history), in order. Also keeps the grid in step with the state: its
/// look, its scroll position, the keyboard hook and the column widths.
pub fn extras(v: &mut CobaltView, idx: usize, set: usize, window: &mut Window, cx: &mut Context<CobaltView>) -> Vec<AnyElement> {
    let mut out = Vec::new();
    let Some(tab) = v.wb.state.tabs.get(idx).map(|t| t.id) else { return out };
    if results::view(v, idx, set).is_none() {
        return out;
    }
    if v.grid_ui.keys.is_none() {
        let host = cx.weak_entity();
        v.grid_ui.keys = Some(cx.intercept_keystrokes(move |ev, window, cx| {
            let Some(host) = host.upgrade() else { return };
            if host.update(cx, |v, cx| results::keys::on_key(v, ev, window, cx)) {
                cx.stop_propagation();
            }
        }));
    }
    let grid = v.tabs.get(&tab).map(|u| u.grid.clone());
    if let Some(grid) = &grid {
        watch_table(v, tab, grid, cx);
        let focused = grid.read(cx).focus_handle(cx).is_focused(window);
        let editing = v.grid_ui.edit.focused(window, cx);
        if let Some(view) = results::view_mut(v, idx, set) {
            view.grid.focused = focused || editing;
        }
    }
    housekeeping(v, idx, set, cx);
    results::edit::frame(v, idx, set, window, cx);
    if let Some(grid) = &grid {
        sync_look(v, idx, set, grid, window, cx);
    }

    if let Some(el) = results::edit::strip(v, idx, set, cx) {
        out.push(el);
    }
    if let Some(el) = results::find::bar(v, idx, set, window, cx) {
        out.push(el);
    }
    if let Some(el) = totals_bar(v, idx, set, cx) {
        out.push(el);
    }
    out.extend(results::tools::banners(v, idx, set, cx));
    out.push(results::tools::bar(v, idx, set, window, cx));
    out
}

/// Listen to a tab's grid for column resizes (kept in `GridState.col_widths`).
fn watch_table(v: &mut CobaltView, tab: TabId, grid: &Entity<TableState<Grid>>, cx: &mut Context<CobaltView>) {
    let id = grid.entity_id();
    if v.grid_ui.tables.get(&tab).map(|(e, _)| *e == id).unwrap_or(false) {
        return;
    }
    let sub = cx.subscribe(grid, move |v: &mut CobaltView, table, ev: &TableEvent, cx| {
        if let TableEvent::ColumnWidthsChanged(widths) = ev {
            let gutter = table.read(cx).delegate().look.gutter;
            let Some(idx) = results::tab_index(v, tab) else { return };
            let Some(set) = v.tabs.get(&tab).and_then(|u| u.shown) else { return };
            if let Some(view) = results::view_mut(v, idx, set) {
                let ws: Vec<f32> = widths.iter().skip(usize::from(gutter)).map(|w| f32::from(*w)).collect();
                if ws.len() == view.rs.column_count() {
                    view.grid.col_widths = ws;
                    view.grid.widths_initialized = true;
                }
            }
        }
    });
    v.grid_ui.tables.insert(tab, (id, sub));
}

/// Per-frame upkeep of a set's grid state the egui grid does while drawing: column widths from
/// a sample of rows, the totals row and conditional-format ranges when rows arrive.
fn housekeeping(v: &mut CobaltView, idx: usize, set: usize, cx: &mut Context<CobaltView>) {
    let fmt = results::view_fmt(v, idx, set);
    let max_w = v.wb.settings.results.max_column_width;
    let sample = v.wb.settings.results.auto_size_sample_rows;
    let Some(view) = results::view_mut(v, idx, set) else { return };
    let rs = view.rs.clone();
    let cols = rs.column_count();
    if !view.grid.widths_initialized && (rs.visible_count() > 0 || !rs.state().is_live()) {
        view.grid.col_widths = init_widths(&rs, &fmt, sample, max_w);
        view.grid.widths_initialized = true;
    } else if view.grid.col_widths.len() != cols {
        view.grid.col_widths.resize(cols, 120.0);
    }
    // keep the totals row current when rows arrive or the view changes
    if let Some(t) = view.grid.totals.as_mut() {
        let g = rs.generation();
        if t.generation != g {
            t.values = cobalt_workbench::results::profile::totals(&rs, t.kind);
            t.generation = g;
        }
    }
    // conditional formatting: the ranges scales and bars need, over the visible rows
    let want: Vec<usize> = rs.columns.iter().enumerate().filter(|(_, c)| view.grid.cond_formats.get(&c.name).is_some_and(|r| r.iter().any(|x| x.needs_range()))).map(|(i, _)| i).collect();
    let key = (rs.generation(), rs.visible_count());
    if !want.is_empty() && ((view.grid.cond_ranges.0, view.grid.cond_ranges.1) != key || want.iter().any(|c| !view.grid.cond_ranges.2.contains_key(c))) {
        let mut ranges = HashMap::new();
        let n = rs.visible_count().min(2_000_000);
        for &c in &want {
            let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
            for r in 0..n {
                if let Some(x) = rs.cell_value(r, c).as_f64() {
                    lo = lo.min(x);
                    hi = hi.max(x);
                }
            }
            if lo.is_finite() {
                ranges.insert(c, (lo, hi));
            }
        }
        view.grid.cond_ranges = (key.0, key.1, ranges);
    }
    let _ = cx;
}

/// Column widths from the header and a sample of rows (about 7 px a character).
fn init_widths(rs: &ResultSet, fmt: &CellFormatter, sample: usize, max_w: f32) -> Vec<f32> {
    let n = rs.column_count();
    let rows = sample.min(rs.visible_count());
    (0..n)
        .map(|c| {
            let name = &rs.columns[c].name;
            let mut w = name.chars().count().max(16) as f32 * 7.2 + 40.0;
            for r in 0..rows {
                let t = rs.cell_text(r, c, fmt);
                let first = t.split('\n').next().unwrap_or("").chars().count().min(120);
                w = w.max(first as f32 * 7.2 + 20.0);
            }
            w.clamp(48.0, max_w.max(48.0))
        })
        .collect()
}

/// Copy what the grid draws from the state into the grid, and follow the state's selection and
/// scroll requests.
fn sync_look(v: &mut CobaltView, idx: usize, set: usize, grid: &Entity<TableState<Grid>>, window: &mut Window, cx: &mut Context<CobaltView>) {
    let fmt = results::view_fmt(v, idx, set);
    let gutter = v.wb.settings.results.show_row_numbers;
    let host = cx.weak_entity();
    let edit_input = v.grid_ui.edit.input(window);
    let t = &v.wb.state.tabs[idx];
    let tab = t.id;
    let diff = t.local.as_ref().map(|l| l.diff.is_some()).unwrap_or(false);
    let Some(view) = results::view_mut(v, idx, set) else { return };
    let g = &mut view.grid;
    let scroll = g.scroll_to.take();
    let (find_set, find_current) = match &g.find {
        Some(f) if !f.matches.is_empty() => (f.match_set.clone(), f.matches.get(f.current).copied()),
        _ => (Default::default(), None),
    };
    let rs = &view.rs;
    let look = Look {
        fmt: Some(fmt),
        sel: g.selection.clone(),
        anchor: g.anchor,
        focused: g.focused,
        gutter,
        frozen: g.frozen_cols,
        widths: g.col_widths.clone(),
        filtered: g.view.filters.iter().map(|f| f.column).collect(),
        find_set,
        find_current,
        cond: rs.columns.iter().enumerate().filter_map(|(i, c)| g.cond_formats.get(&c.name).filter(|r| !r.is_empty()).map(|r| (i, r.clone()))).collect(),
        cond_ranges: g.cond_ranges.2.clone(),
        edits: view.edits.clone(),
        edit_input,
        tint: if diff { DiffTint::from_columns(&rs.columns) } else { None },
        host: Some(host),
        tab: Some(tab),
        set,
    };
    let anchor = look.anchor;
    let off = usize::from(gutter);
    grid.update(cx, |t, cx| {
        let structure = {
            let d = t.delegate();
            d.look.gutter != look.gutter || d.look.frozen != look.frozen || d.look.widths != look.widths || d.look.edits.as_ref().map(|e| e.inserted.len()) != look.edits.as_ref().map(|e| e.inserted.len())
        };
        let d = t.delegate_mut();
        if !d.dragging {
            d.look = look;
        } else {
            // a drag in progress keeps its own selection until the button comes up
            let (sel, anchor) = (d.look.sel.clone(), d.look.anchor);
            d.look = look;
            d.look.sel = sel;
            d.look.anchor = anchor;
        }
        if structure {
            t.refresh(cx);
        }
        // the table's own cell follows the anchor (its keyboard focus ring)
        let want = anchor.map(|(r, c)| (r, c + off));
        if t.selected_cell() != want {
            match want {
                Some((r, c)) => t.set_selected_cell(r, c, cx),
                None => t.clear_selection(cx),
            }
        }
        if let Some((r, c)) = scroll {
            t.scroll_to_row(r, cx);
            t.scroll_to_col(c + off, cx);
        }
        cx.notify();
    });
}

/// The totals row: one aggregate per column.
fn totals_bar(v: &CobaltView, idx: usize, set: usize, cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    let theme = cx.theme().clone();
    let view = results::view(v, idx, set)?;
    let tot = view.grid.totals.as_ref()?;
    let parts: Vec<String> = view.rs.columns.iter().zip(&tot.values).filter(|(_, val)| !val.is_empty()).map(|(c, val)| format!("{} {val}", c.name)).collect();
    Some(
        div()
            .id("totals")
            .role(Role::Status)
            .aria_label(format!("totals {}", tot.kind.label()))
            .test_support()
            .px_2()
            .py_1()
            .border_t_1()
            .border_color(theme.border)
            .bg(theme.table_head)
            .text_xs()
            .text_color(theme.primary)
            .child(format!("{}: {}", tot.kind.label(), parts.join("  ·  ")))
            .into_any_element(),
    )
}

/// Results windows open over the app (filter popup, filter builder, top values, column profile,
/// row form, conditional formatting, cell viewer), for the active tab.
pub fn overlays(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) -> Vec<AnyElement> {
    v.grid_ui.inputs.begin();
    let out = match v.active_index() {
        // they open where the results are
        Some(idx) if !crate::popout::is_out(v, v.wb.state.tabs[idx].id, crate::popout::Kind::Results) => results::windows::render(v, idx, window, cx),
        _ => Vec::new(),
    };
    v.grid_ui.inputs.end();
    out
}

/// A data table at Cobalt's density: rows 24 px and headers 26 px at the default 13 px grid font
/// (both grow with Settings › Appearance › Grid font size), cells drawn at that size.
pub(crate) fn dense<D: TableDelegate>(table: gpui_kit::component::table::DataTable<D>) -> impl IntoElement {
    let font = crate::fonts::grid_px();
    let row = (font + 11.0).round().max(20.0);
    div().size_full().text_size(px(font)).child(table.with_size(gpui_kit::component::Size::Size(px(row))).header_row_height(px(row + 2.0)))
}
