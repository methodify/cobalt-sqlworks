//! The grid's context menu, every entry of the egui one: the copies, select all, the viewer and
//! record, open cell as query, save, pin, find, number format, top values, edit row and the
//! referenced row, conditional formatting, Edit Data's transforms, the filter builder, totals,
//! profile, save as table, Excel, filter to / exclude the selection, clear, maximize.

use super::{tab_index, view, view_mut};
use crate::app::CobaltView;
use crate::grid::Grid;
use cobalt_core::TabId;
use cobalt_results::{CellFormatter, ColumnFilter, FilterOp, ResultSet, ViewSpec};
use cobalt_workbench::actions::ResultsAction;
use cobalt_workbench::copy::CopyKind;
use cobalt_workbench::results::rowform::{self, LinkKind};
use cobalt_workbench::state::{CondDialog, FilterBuilder, FilterCond, GridState, Loadable, Selection, TotalKind};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::table::TableState;
use gpui_kit::*;
use std::sync::Arc;

/// What an entry does, where its label doesn't say it all.
fn tip(label: &str) -> Option<&'static str> {
    Some(match label {
        "View row as record" => "Every column of this row, one per line, for wide tables",
        "Open cell as query" => "This cell's text in a new query tab on the same connection (Query Insights' command column, a saved script)",
        "Pin to dashboard…" => "A tile with this query, its connection, and its chart, refreshed on an interval",
        "Find in results…" => "Ctrl+F while the grid has focus, with match case, whole word, and regular expressions",
        "Edit row…" => "This row as a form: types, the rows its keys point at, and related rows. You can change it with Edit Data on.",
        "Filter builder…" => "Conditions with AND and OR groups. Apply to Query writes them into the WHERE clause.",
        "Profile columns…" => "Nulls, distinct values, min, max, average, top values, and distribution for each column",
        "Save as table…" => "Load these rows into a new or existing table on any connected tab's database",
        "Open in Excel" => "Writes a temporary .xlsx file and opens it",
        "Filter to this value" | "Filter to selected values" => "Keep only rows whose values in the selected columns match the selected cells",
        "Exclude this value" | "Exclude selected values" => "Hide rows whose values in the selected columns match the selected cells",
        l if l.starts_with("Top values of ") => "The column's most frequent values over the visible rows. Click one to keep only it.",
        l if l.starts_with("Conditional formatting of ") => "Colour scales, data bars, and highlight rules for this column",
        _ => return None,
    })
}

/// A menu entry with its tooltip, if it has one.
fn entry(label: impl Into<SharedString>) -> PopupMenuItem {
    let label = label.into();
    match tip(&label) {
        Some(t) => crate::kit::tip_item(label, t, false),
        None => PopupMenuItem::new(label),
    }
}

/// A menu entry that runs `f` on the window for the tab (found again by id when clicked).
fn item<F>(label: impl Into<SharedString>, host: &WeakEntity<CobaltView>, tab: TabId, f: F) -> PopupMenuItem
where
    F: Fn(&mut CobaltView, usize, &mut Context<CobaltView>) + 'static,
{
    let host = host.clone();
    entry(label).on_click(move |_, _, cx| {
        let _ = host.update(cx, |v, cx| {
            if let Some(idx) = tab_index(v, tab) {
                f(v, idx, cx);
                cx.notify();
            }
        });
    })
}

/// A menu entry that raises a results action.
fn action(label: impl Into<SharedString>, host: &WeakEntity<CobaltView>, tab: TabId, a: ResultsAction) -> PopupMenuItem {
    item(label, host, tab, move |v, idx, cx| super::act(v, idx, a.clone(), cx))
}

/// Build the menu for set `set` of tab `tab`. The grid's selection (a right click may just have
/// changed it) is published to the state first, so every entry acts on it.
pub(crate) fn build(mut menu: PopupMenu, host: WeakEntity<CobaltView>, table: WeakEntity<TableState<Grid>>, tab: TabId, set: usize, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    let Some(hv) = host.upgrade() else { return menu };
    if let Some(t) = table.upgrade() {
        let (sel, anchor) = {
            let d = t.read(cx).delegate();
            (d.look.sel.clone(), d.look.anchor)
        };
        hv.update(cx, |v, _| {
            if let Some(view) = tab_index(v, tab).and_then(|idx| view_mut(v, idx, set)) {
                view.grid.selection = sel;
                view.grid.anchor = anchor;
                view.grid.focused = true;
            }
        });
    }
    // what the entries need, read once
    struct Info {
        anchor: Option<(usize, usize)>,
        rows: usize,
        cols: usize,
        text_cell: bool,
        fmt_cols: Vec<String>,
        current_format: Option<cobalt_core::NumberFormat>,
        anchor_col_name: Option<(usize, String)>,
        link: Option<(usize, String)>,
        stored: Option<(i64, Option<i64>)>,
        links_missing: bool,
        editing: bool,
        totals: Option<TotalKind>,
        single: bool,
        to_sel: Option<ViewSpec>,
        excl: Option<ViewSpec>,
        maximized: bool,
    }
    let info = {
        let v = hv.read(cx);
        let Some(idx) = tab_index(v, tab) else { return menu };
        // what a filter compares: the value's text without its number format
        let fmt = CellFormatter::default();
        let Some(vw) = view(v, idx, set) else { return menu };
        let g = &vw.grid;
        let rows = vw.rs.visible_count();
        let cols = vw.rs.columns.len();
        let anchor = g.anchor;
        let text_cell = anchor.filter(|&(r, c)| r < rows && c < cols).is_some_and(|(r, c)| matches!(vw.rs.cell_value(r, c), cobalt_results::CellValue::Text(_)));
        // the columns the number format applies to: the selected ones, else the clicked one
        let (c0, c1) = match g.selection {
            Selection::Cols { c0, c1 } | Selection::Cells { c0, c1, .. } => (c0.min(c1), c0.max(c1)),
            _ => match anchor {
                Some((_, c)) => (c, c),
                None => (usize::MAX, 0),
            },
        };
        let fmt_cols: Vec<String> = vw.rs.columns.iter().enumerate().filter(|(i, c)| *i >= c0 && *i <= c1 && c.sql_type.is_numeric()).map(|(_, c)| c.name.clone()).collect();
        let current_format = fmt_cols.first().and_then(|n| g.formats.get(n).copied());
        let anchor_col_name = anchor.filter(|(_, c)| *c < cols).map(|(_, c)| (c, vw.rs.columns[c].name.clone()));
        let (link, links_missing) = match (&vw.links, anchor.filter(|(r, _)| *r < rows)) {
            (Some(Loadable::Loaded(l)), Some((_, c))) => (
                vw.rs.columns.get(c).and_then(|col| rowform::key_of_column(l, &col.name)).map(|k| (k, l.outgoing[k].references.as_ref().map(|(t, _)| t.name.clone()).unwrap_or_default())),
                false,
            ),
            (None, Some(_)) => (None, true),
            _ => (None, false),
        };
        let maximized = v.wb.state.tabs[idx].run.as_ref().is_some_and(|r| r.maximized == Some(set));
        Info {
            anchor,
            rows,
            cols,
            text_cell,
            fmt_cols,
            current_format,
            anchor_col_name,
            link,
            stored: anchor.filter(|(r, _)| *r < rows).filter(|_| v.wb.settings.features.query_store).and_then(|(r, _)| cobalt_workbench::querystore::plans_of(&v.wb.state, idx, set, r)).map(|p| (p.id, p.other)),
            links_missing,
            editing: vw.edits.is_some(),
            totals: g.totals.as_ref().map(|t| t.kind),
            single: matches!(g.selection, Selection::Cells { r0, c0, r1, c1 } if r0 == r1 && c0 == c1),
            to_sel: filter_to_selection(g, &vw.rs, &fmt),
            excl: exclude_selection(g, &vw.rs, &fmt),
            maximized,
        }
    };
    if info.links_missing {
        // the referenced-row entry needs the table's keys: ask once
        hv.update(cx, |v, cx| {
            if let Some(idx) = tab_index(v, tab) {
                super::act(v, idx, ResultsAction::LoadLinks { set }, cx);
            }
        });
    }
    let h = &host;
    for (label, kind) in [
        ("Copy", CopyKind::Tsv),
        ("Copy with headers", CopyKind::TsvWithHeaders),
        ("Copy headers", CopyKind::HeadersOnly),
        ("Copy as CSV", CopyKind::Csv),
        ("Copy as Markdown table", CopyKind::Markdown),
        ("Copy as JSON", CopyKind::Json),
        ("Copy as INSERT statements", CopyKind::Insert),
        ("Copy as IN list", CopyKind::InList),
    ] {
        menu = menu.item(action(label, h, tab, ResultsAction::Copy { set, kind }));
    }
    menu = menu.separator();
    menu = menu.item(item("Select all", h, tab, move |v, idx, _| {
        if let Some(view) = view_mut(v, idx, set) {
            view.grid.selection = Selection::All;
            view.grid.anchor.get_or_insert((0, 0));
        }
    }));
    let anchor = info.anchor;
    menu = menu.item(item("Open cell in viewer", h, tab, move |v, idx, cx| {
        if let Some((r, c)) = anchor {
            super::act(v, idx, ResultsAction::OpenViewer { set, row: r, col: c }, cx);
        }
    }));
    menu = menu.item(item("View row as record", h, tab, move |v, idx, cx| {
        if let Some((r, c)) = anchor {
            super::act(v, idx, ResultsAction::OpenRecord { set, row: r, col: c }, cx);
        }
    }));
    if let (true, Some((r, c))) = (info.text_cell, anchor) {
        menu = menu.item(action("Open cell as query", h, tab, ResultsAction::OpenCellAsQuery { set, row: r, col: c }));
    }
    if let (Some((_, other)), Some((r, _))) = (info.stored, anchor) {
        menu = menu.separator();
        menu = menu.item(action("Open plan", h, tab, ResultsAction::OpenStoredPlan { set, row: r, compare: false }));
        if other.is_some() {
            menu = menu.item(action("Compare plans", h, tab, ResultsAction::OpenStoredPlan { set, row: r, compare: true }));
        }
    }
    menu = menu.separator();
    menu = menu.item(action("Save results as…", h, tab, ResultsAction::Export { set, selection_only: false }));
    menu = menu.item(action("Save selection as…", h, tab, ResultsAction::Export { set, selection_only: true }));
    menu = menu.item(action("Pin to dashboard…", h, tab, ResultsAction::PinToDashboard { set }));
    menu = menu.item(item("Find in results…", h, tab, move |v, idx, _| {
        let tab = v.wb.state.tabs[idx].id;
        if let Some(view) = view_mut(v, idx, set) {
            view.grid.find.get_or_insert_with(Default::default);
        }
        v.grid_ui.find.want_focus(tab, set);
    }));
    if !info.fmt_cols.is_empty() {
        let cols = info.fmt_cols.clone();
        let current = info.current_format;
        let host = host.clone();
        menu = menu.submenu("Number format", window, cx, move |mut m, _, _| {
            m = m.label(if cols.len() == 1 { cols[0].clone() } else { format!("{} columns", cols.len()) });
            m = m.item(action("As the engine sends it", &host, tab, ResultsAction::SetFormat { set, columns: cols.clone(), format: None }).checked(current.is_none()));
            for p in cobalt_core::NumberFormat::PRESETS {
                m = m.item(action(p.label(), &host, tab, ResultsAction::SetFormat { set, columns: cols.clone(), format: Some(p) }).checked(current == Some(p)));
            }
            m
        });
    }
    if let Some((c, name)) = info.anchor_col_name.clone() {
        menu = menu.item(item(format!("Top values of {name}…"), h, tab, move |v, idx, _| {
            if let Some(view) = view_mut(v, idx, set) {
                cobalt_workbench::results::filters::open_top_values(view, c);
            }
        }));
    }
    if let Some((r, _)) = anchor.filter(|(r, _)| *r < info.rows) {
        menu = menu.item(
            item("Edit row…", h, tab, move |v, idx, cx| {
                if let Some(view) = view_mut(v, idx, set) {
                    view.grid.row_form = Some(r);
                }
                super::act(v, idx, ResultsAction::LoadLinks { set }, cx);
            }),
        );
        if let Some((k, target)) = info.link.clone() {
            menu = menu.item(action(format!("Open referenced row in {target}"), h, tab, ResultsAction::OpenLink { set, row: r, link: LinkKind::Referenced(k) }));
        }
    }
    if let Some((c, name)) = info.anchor_col_name.clone() {
        menu = menu.item(
            item(format!("Conditional formatting of {name}…"), h, tab, move |v, idx, _| {
                if let Some(view) = view_mut(v, idx, set) {
                    view.grid.cond_dialog = Some(CondDialog::new(c));
                }
            }),
        );
    }
    if info.editing {
        let host = host.clone();
        menu = menu.submenu("Transform cells", window, cx, move |mut m, _, _| {
            for tr in cobalt_workbench::editq::Transform::ALL {
                m = m.item(action(tr.label(), &host, tab, ResultsAction::TransformCells { set, transform: tr }));
            }
            m
        });
    }
    menu = menu.item(item("Filter builder…", h, tab, move |v, idx, _| {
        if let Some(view) = view_mut(v, idx, set) {
            let b = FilterBuilder::from_view(&view.grid.view);
            let col = view.grid.anchor.map(|(_, c)| c).unwrap_or(0);
            view.grid.builder = Some(if b.all.is_empty() && b.any.is_empty() { FilterBuilder { all: vec![FilterCond { column: col, ..Default::default() }], ..b } } else { b });
        }
    }));
    {
        let current = info.totals;
        let host = host.clone();
        menu = menu.submenu("Totals row", window, cx, move |mut m, _, _| {
            m = m.item(action("None", &host, tab, ResultsAction::SetTotals { set, kind: None }).checked(current.is_none()));
            for k in TotalKind::ALL {
                m = m.item(action(k.label(), &host, tab, ResultsAction::SetTotals { set, kind: Some(k) }).checked(current == Some(k)));
            }
            m
        });
    }
    menu = menu.item(action("Profile columns…", h, tab, ResultsAction::Profile { set }));
    menu = menu.item(action("Save as table…", h, tab, ResultsAction::SaveAsTable { set, selection_only: false }));
    menu = menu.item(action("Open in Excel", h, tab, ResultsAction::OpenInExcel { set, selection_only: false }));
    menu = menu.separator();
    // filter every column the selection spans to the selected values
    let to_label = if info.single { "Filter to this value" } else { "Filter to selected values" };
    menu = menu.item(match info.to_sel.clone() {
        Some(spec) => action(to_label, h, tab, ResultsAction::ApplyView { set, spec }),
        None => entry(to_label).disabled(true),
    });
    let ex_label = if info.single { "Exclude this value" } else { "Exclude selected values" };
    menu = menu.item(match info.excl.clone() {
        Some(spec) => action(ex_label, h, tab, ResultsAction::ApplyView { set, spec }),
        None => entry(ex_label).disabled(true),
    });
    menu = menu.item(action("Clear filters and sorts", h, tab, ResultsAction::ApplyView { set, spec: ViewSpec::default() }));
    menu = menu.item(item(if info.maximized { "Restore" } else { "Maximize" }, h, tab, move |v, idx, _| {
        if let Some(r) = v.wb.state.tabs[idx].run.as_mut() {
            r.maximized = if r.maximized == Some(set) { None } else { Some(set) };
        }
    }));
    let _ = info.cols;
    menu
}

/// A view spec that hides the selected values: one `NotEquals` filter per distinct selected value
/// per spanned column (at most 50 values per column), keeping existing filters and sorts.
// TODO(shared): `cobalt-app/src/ui/results/mod.rs` `exclude_selection`.
fn exclude_selection(grid: &GridState, rs: &Arc<ResultSet>, fmt: &CellFormatter) -> Option<ViewSpec> {
    if !matches!(grid.selection, Selection::Cells { .. } | Selection::Rows { .. }) {
        return None;
    }
    let (rows, cols) = grid.selection.resolve(rs.visible_count(), rs.column_count())?;
    if rows.end() - rows.start() >= 10_000 {
        return None;
    }
    let mut spec = grid.view.clone();
    for c in cols {
        let mut seen = std::collections::HashSet::new();
        for r in rows.clone() {
            let v = rs.cell_text(r, c, fmt).to_string();
            if seen.insert(v.clone()) {
                if seen.len() > 50 {
                    return None;
                }
                spec.filters.push(ColumnFilter { column: c, op: FilterOp::NotEquals(v) });
            }
        }
    }
    Some(spec)
}

/// A view spec that adds an `In` filter per column spanned by the selection, whose set is the
/// selected cells' display values in that column (existing filters on those columns are
/// replaced, other filters and sorts are kept).
// TODO(shared): `cobalt-app/src/ui/results/mod.rs` `filter_to_selection`.
fn filter_to_selection(grid: &GridState, rs: &Arc<ResultSet>, fmt: &CellFormatter) -> Option<ViewSpec> {
    if !matches!(grid.selection, Selection::Cells { .. } | Selection::Rows { .. }) {
        return None;
    }
    let (rows, cols) = grid.selection.resolve(rs.visible_count(), rs.column_count())?;
    if rows.end() - rows.start() >= 10_000 {
        return None;
    }
    let mut spec = grid.view.clone();
    for c in cols {
        let set: std::collections::HashSet<String> = rows.clone().map(|r| rs.cell_text(r, c, fmt).to_string()).collect();
        spec.filters.retain(|f| f.column != c);
        spec.filters.push(ColumnFilter { column: c, op: FilterOp::In(set) });
    }
    Some(spec)
}
