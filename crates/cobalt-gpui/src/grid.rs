//! The results grid: gpui-kit's `DataTable` over a workbench `ResultSet` (Arrow chunks, spill,
//! display cache). Only visible rows are formatted; rows still streaming in appear on refresh.
//!
//! What the user asks of the grid (sort, copy, save, totals) goes into a [`Queue`] the window
//! drains on its next frame and turns into `ops::results_action` calls, so the grid never holds
//! the workbench.

use crate::app::CobaltView;
use cobalt_results::{CellFormatter, ResultSet, SortKey};
use cobalt_workbench::copy::CopyKind;
use cobalt_workbench::actions::ResultsAction;
use cobalt_workbench::ops;
use cobalt_workbench::state::{Selection, TotalKind};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::table::{Column, ColumnSort, TableDelegate, TableSelection, TableState};
use gpui_kit::component::{button::{Button, ButtonVariants as _}, h_flex, v_flex, ActiveTheme as _, Sizable as _};
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// A request from the grid to the window.
#[derive(Clone, Debug)]
pub enum GridCmd {
    Sort { col: usize, sort: ColumnSort },
    Copy(CopyKind),
    Export,
    Totals(Option<TotalKind>),
    Record { row: usize },
}

pub type Queue = Rc<RefCell<Vec<GridCmd>>>;

#[derive(Default)]
pub struct Grid {
    rs: Option<Arc<ResultSet>>,
    fmt: CellFormatter,
    sort: Vec<SortKey>,
    totals: bool,
    pub queue: Queue,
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
        }
        !same
    }

    pub fn clear(&mut self) {
        self.rs = None;
    }

    fn text(&self, row: usize, col: usize) -> SharedString {
        match &self.rs {
            Some(rs) => SharedString::from(rs.cell_text(row, col, &self.fmt).to_string()),
            None => SharedString::default(),
        }
    }

    fn push(q: &Queue, cmd: GridCmd, window: &mut Window) {
        q.borrow_mut().push(cmd);
        window.refresh();
    }
}

impl TableDelegate for Grid {
    fn columns_count(&self, _: &App) -> usize {
        self.rs.as_ref().map(|r| r.columns.len()).unwrap_or(0)
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rs.as_ref().map(|r| r.visible_count()).unwrap_or(0)
    }

    fn column(&self, col: usize, _: &App) -> Column {
        let (name, numeric) = self.rs.as_ref().map(|r| (r.columns[col].name.clone(), r.columns[col].sql_type.is_numeric())).unwrap_or_default();
        let width = if numeric { 110. } else { 170. };
        let sort = match self.sort.first().filter(|k| k.column == col) {
            Some(k) if k.descending => ColumnSort::Descending,
            Some(_) => ColumnSort::Ascending,
            None => ColumnSort::Default,
        };
        // the accessible name matches the egui grid's header ("column id")
        Column::new(SharedString::from(format!("c{col}")), SharedString::from(name)).width(px(width)).sortable().sort(sort)
    }

    fn perform_sort(&mut self, col: usize, sort: ColumnSort, window: &mut Window, _: &mut Context<TableState<Self>>) {
        Self::push(&self.queue, GridCmd::Sort { col, sort }, window);
    }

    fn context_menu(&mut self, row: usize, menu: PopupMenu, _: &mut Window, _: &mut Context<TableState<Self>>) -> PopupMenu {
        let item = |label: &'static str, cmd: GridCmd, q: &Queue| {
            let q = q.clone();
            PopupMenuItem::new(label).on_click(move |_, window, _| Self::push(&q, cmd.clone(), window))
        };
        let q = &self.queue;
        let mut menu = menu
            .item(item("Copy", GridCmd::Copy(CopyKind::Tsv), q))
            .item(item("Copy with headers", GridCmd::Copy(CopyKind::TsvWithHeaders), q))
            .item(item("Copy as CSV", GridCmd::Copy(CopyKind::Csv), q))
            .item(item("Copy as JSON", GridCmd::Copy(CopyKind::Json), q))
            .item(item("Copy as Markdown", GridCmd::Copy(CopyKind::Markdown), q))
            .item(item("Copy as INSERT", GridCmd::Copy(CopyKind::Insert), q))
            .item(item("Copy as IN list", GridCmd::Copy(CopyKind::InList), q))
            .separator()
            .item(item("View row as record", GridCmd::Record { row }, q))
            .item(item("Save results as…", GridCmd::Export, q))
            .separator();
        menu = if self.totals {
            menu.item(item("Hide totals row", GridCmd::Totals(None), q))
        } else {
            menu.item(item("Totals row: sum", GridCmd::Totals(Some(TotalKind::Sum)), q)).item(item("Totals row: count", GridCmd::Totals(Some(TotalKind::Count)), q))
        };
        menu
    }

    fn cell_label(&self, row: usize, col: usize, _: &App) -> Option<SharedString> {
        Some(self.text(row, col))
    }

    fn cell_text(&self, row: usize, col: usize, _: &App) -> String {
        self.text(row, col).to_string()
    }

    fn render_td(&mut self, row: usize, col: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        div().child(self.text(row, col))
    }
}

/// Widget state for the grid's extras (find bar, filter popup, windows), kept by the window.
#[derive(Default)]
pub struct State {}

/// The grid's requests for set `set` of tab `idx`, as workbench actions. The grid's selection is
/// copied into the set's `GridState` first, so copies and the like act on it.
pub fn apply(v: &mut CobaltView, idx: usize, set: usize, cmds: Vec<GridCmd>, selection: TableSelection, cx: &mut Context<CobaltView>) {
    let selection = match selection {
        TableSelection::None => Selection::None,
        TableSelection::Row(r) => Selection::Rows { r0: r, r1: r },
        TableSelection::Column(c) => Selection::Cols { c0: c, c1: c },
        TableSelection::Cell(r, c) => Selection::Cells { r0: r, c0: c, r1: r, c1: c },
    };
    let Some(view) = v.wb.state.tabs[idx].run.as_mut().and_then(|r| r.result_sets.get_mut(set)) else { return };
    view.grid.selection = selection.clone();
    let spec0 = view.grid.view.clone();
    for cmd in cmds {
        let action = match cmd {
            GridCmd::Sort { col, sort } => {
                let mut spec = spec0.clone();
                spec.sort = match sort {
                    ColumnSort::Ascending => vec![SortKey { column: col, descending: false }],
                    ColumnSort::Descending => vec![SortKey { column: col, descending: true }],
                    ColumnSort::Default => vec![],
                };
                ResultsAction::ApplyView { set, spec }
            }
            GridCmd::Copy(kind) => ResultsAction::Copy { set, kind },
            GridCmd::Export => ResultsAction::Export { set, selection_only: false },
            GridCmd::Totals(kind) => ResultsAction::SetTotals { set, kind },
            GridCmd::Record { row } => ResultsAction::OpenRecord { set, row, col: 0 },
        };
        v.op(|s, c| ops::results_action(s, c, idx, action), cx);
        // ops clear the selection on a view change; the next command still acts on it
        if let Some(view) = v.wb.state.tabs[idx].run.as_mut().and_then(|r| r.result_sets.get_mut(set)) {
            view.grid.selection = selection.clone();
        }
    }
}

/// What goes under the grid of set `set` (find bar, totals, record view, row form…), in order.
pub fn extras(v: &mut CobaltView, idx: usize, set: usize, _window: &mut Window, cx: &mut Context<CobaltView>) -> Vec<AnyElement> {
    let theme = cx.theme().clone();
    let mut out = Vec::new();
    let Some(view) = v.wb.state.tabs.get(idx).and_then(|t| t.run.as_ref()).and_then(|r| r.result_sets.get(set)) else { return out };
    if let Some(tot) = &view.grid.totals {
        let parts: Vec<String> = view.rs.columns.iter().zip(&tot.values).filter(|(_, val)| !val.is_empty()).map(|(c, val)| format!("{} {val}", c.name)).collect();
        out.push(
            div()
                .id("totals")
                .role(Role::Status)
                .aria_label(format!("totals {}", tot.kind.label()))
                .test_support()
                .px_2()
                .py_1()
                .border_t_1()
                .border_color(theme.border)
                .text_xs()
                .child(format!("{}: {}", tot.kind.label(), parts.join("  ·  ")))
                .into_any_element(),
        );
    }
    if let Some((row, _)) = view.grid.viewer.filter(|_| view.grid.viewer_record) {
        out.push(render_record(v, idx, set, row, cx));
    }
    out
}

    /// One row as a record: every column, one per line (context menu → View row as record).
fn render_record(v: &CobaltView, idx: usize, set: usize, row: usize, cx: &mut Context<CobaltView>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(view) = v.wb.state.tabs.get(idx).and_then(|t| t.run.as_ref()).and_then(|r| r.result_sets.get(set)) else { return div().into_any_element() };
        let fmt = &v.wb.state.formatter;
        let lines: Vec<(String, String)> = view.rs.columns.iter().enumerate().map(|(c, col)| (col.name.clone(), view.rs.cell_text(row, c, fmt).to_string())).collect();
        v_flex()
            .id("record")
            .role(Role::Group)
            .aria_label(format!("record row {}", row + 1))
            .test_support()
            .max_h(px(240.))
            .overflow_y_scroll()
            .border_t_1()
            .border_color(theme.border)
            .p_2()
            .gap_0p5()
            .text_sm()
            .child(
                h_flex()
                    .justify_between()
                    .child(div().text_xs().text_color(theme.muted_foreground).child(format!("Row {}", row + 1)))
                    .child(Button::new("close-record").xsmall().ghost().label("Close").on_click(cx.listener(move |v, _, _, cx| {
                        if let Some(view) = v.wb.state.tabs.get_mut(idx).and_then(|t| t.run.as_mut()).and_then(|r| r.result_sets.get_mut(set)) {
                            view.grid.viewer = None;
                            view.grid.viewer_record = false;
                        }
                        cx.notify();
                    }))),
            )
            .children(lines.into_iter().map(|(name, value)| h_flex().gap_3().child(div().w(px(180.)).text_color(theme.muted_foreground).child(name)).child(div().flex_1().child(value))))
            .into_any_element()
    }



/// Results windows open over the app (filter popup, filter builder, top values, column profile,
/// cell viewer), for the active tab.
pub fn overlays(_v: &mut CobaltView, _window: &mut Window, _cx: &mut Context<CobaltView>) -> Vec<AnyElement> {
    Vec::new()
}
