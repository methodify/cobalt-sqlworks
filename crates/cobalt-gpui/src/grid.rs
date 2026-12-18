//! The results grid: gpui-kit's `DataTable` over a workbench `ResultSet` (Arrow chunks, spill,
//! display cache). Only visible rows are formatted; rows still streaming in appear on refresh.
//!
//! What the user asks of the grid (sort, copy, save, totals) goes into a [`Queue`] the window
//! drains on its next frame and turns into `ops::results_action` calls, so the grid never holds
//! the workbench.

use cobalt_results::{CellFormatter, ResultSet, SortKey};
use cobalt_workbench::copy::CopyKind;
use cobalt_workbench::state::TotalKind;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::table::{Column, ColumnSort, TableDelegate, TableState};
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
