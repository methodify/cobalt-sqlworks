//! The result set's tools (the egui results toolbar's icons: chart, pivot, maximize, save,
//! copy, find, profile, Excel, save as table, Edit Data, query / explore / save / diff
//! locally, pop out, clear filters, results side, layout), the run history chips, and the
//! banners (paused at the row cap, a capped Spark or DAX result).

use super::{act, count, icon_button, view, view_mut};
use crate::app::CobaltView;
use crate::kit::ph;
use cobalt_sql::directives::Layout;
use cobalt_workbench::actions::ResultsAction;
use cobalt_workbench::copy::CopyKind;
use cobalt_workbench::state::{ResultsTab, Selection};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, ActiveTheme as _, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;

/// The paused bar (the query is still open on the server) and the capped banner.
pub(crate) fn banners(v: &mut CobaltView, idx: usize, set: usize, cx: &mut Context<CobaltView>) -> Vec<AnyElement> {
    let theme = cx.theme().clone();
    let mut out = Vec::new();
    let t = &v.wb.state.tabs[idx];
    let Some(run) = t.run.as_ref() else { return out };
    if run.capped && (t.spark.is_some() || t.tabular.is_some()) {
        let cap = if t.tabular.is_some() { v.wb.settings.execution.row_cap } else { v.wb.settings.notebooks.spark_row_limit };
        let live = run.is_live();
        out.push(
            h_flex()
                .id("capped")
                .px_2()
                .py_1()
                .gap_2()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(crate::kit::icon(ph::INFO))
                .child(format!("Capped at {} rows per statement", count(cap)))
                .child(Button::new("rerun-uncapped").xsmall().label("Run again without the cap").tooltip("Streams every row of the result; large results take memory in the grid.").disabled(live).on_click(cx.listener(move |v, _, _, cx| act(v, idx, ResultsAction::RerunUncapped, cx))))
                .into_any_element(),
        );
    }
    if run.paused_set == Some(set) {
        let rows = run.result_sets.get(set).map(|s| s.rs.row_count()).unwrap_or(0);
        let cap = v.wb.settings.execution.row_cap.max(1000);
        out.push(
            h_flex()
                .id("paused")
                .px_2()
                .py_1()
                .gap_2()
                .text_xs()
                .bg(theme.warning.opacity(0.15))
                .child(crate::kit::icon(ph::PAUSE_CIRCLE))
                .child(format!("Showing {} rows — the query is still open on the server.", count(rows as u64)))
                .child(Button::new("fetch-cap").xsmall().label(format!("Fetch {} more", count(cap))).on_click(cx.listener(move |v, _, _, cx| act(v, idx, ResultsAction::FetchMore { rows: Some(cap) }, cx))))
                .child(Button::new("fetch-all").xsmall().label("Fetch all").on_click(cx.listener(move |v, _, _, cx| act(v, idx, ResultsAction::FetchMore { rows: None }, cx))))
                .child(Button::new("fetch-stop").xsmall().label("Stop").on_click(cx.listener(move |v, _, _, cx| act(v, idx, ResultsAction::Cancel, cx))))
                .into_any_element(),
        );
    }
    out
}

/// The history row alone, for a run with no result set to show (so the other runs stay in
/// reach); `None` when the tab has no other runs.
pub(crate) fn history_bar(v: &mut CobaltView, idx: usize, cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    if v.wb.state.tabs[idx].past_runs.is_empty() {
        return None;
    }
    let theme = cx.theme().clone();
    Some(h_flex().id("results-tools").h(px(28.)).px_1().gap_1().border_t_1().border_color(theme.border).bg(theme.sidebar).child(history(v, idx, cx)).into_any_element())
}

/// The tools row: run history chips on the left, the set's tools on the right.
pub(crate) fn bar(v: &mut CobaltView, idx: usize, set: usize, _window: &mut Window, cx: &mut Context<CobaltView>) -> AnyElement {
    let theme = cx.theme().clone();
    h_flex()
        .id("results-tools")
        .h(px(28.))
        .px_1()
        .gap_1()
        .border_t_1()
        .border_color(theme.border)
        .bg(theme.sidebar)
        .child(history(v, idx, cx))
        .child(div().flex_1().min_w(px(8.)))
        .child(div().flex_shrink_0().child(tools(v, idx, set, cx)))
        .into_any_element()
}

fn tools(v: &mut CobaltView, idx: usize, set: usize, cx: &mut Context<CobaltView>) -> AnyElement {
    let can_map = v.wb.settings.features.result_map && view_mut(v, idx, set).and_then(|vw| vw.mappable()).is_some();
    let t = &v.wb.state.tabs[idx];
    let side = t.results_side.unwrap_or(v.wb.settings.appearance.results_side);
    // Edit Data: every engine with a writable connection (begin() explains a refusal)
    let file_conn = t.profile.is_some() && t.tabular.is_none() && t.spark.is_none() && t.local.is_none();
    let Some(run) = t.run.as_ref() else { return div().into_any_element() };
    let live = run.is_live();
    let data_sets = run.result_sets.iter().filter(|s| !s.is_plan).count();
    let layout = run.layout;
    let is_max = run.maximized.is_some();
    let tab = t.id;
    let out = crate::popout::is_out(v, tab, crate::popout::Kind::Results);
    let can_pop = crate::popout::offered(v, tab, crate::popout::Kind::Results);
    let in_results = out || t.results_tab == ResultsTab::Results;
    let Some(vw) = view(v, idx, set) else { return div().into_any_element() };
    let charted = vw.chart.is_some();
    let pivoted = vw.pivot.is_some();
    let graphed = vw.graph.is_some();
    let can_graph = v.wb.settings.features.result_graph && vw.rs.columns.len() > 1;
    let (mapped, can_map) = (vw.map.is_some(), can_map);
    let editing = vw.edits.is_some();
    let filtered = !vw.rs.view_spec().is_identity();
    let mut row = h_flex().gap_0p5();
    // in a window of their own, the results have no side, and one set already has all the room
    row = row.when(!out, |d| d.child(icon_button("results-side", if side { ph::ROWS } else { ph::COLUMNS }, if side { "Results under the editor" } else { "Results beside the editor" }, "results side").on_click(cx.listener(move |v, _, _, cx| {
        if let Some(t) = v.wb.state.tabs.get_mut(idx) {
            t.results_side = Some(!side);
        }
        cx.notify();
    }))));
    if in_results && data_sets > 1 {
        let glyph = match layout {
            Layout::Stacked => ph::ROWS,
            Layout::Tabs => ph::TABS,
            Layout::Canvas { .. } => ph::SQUARES_FOUR,
        };
        row = row.child(
            Button::new("results-layout")
                .xsmall()
                .ghost()
                .accessibility_label("results layout")
                .tooltip("How the result sets share the area: stacked, tabs, or a canvas")
                .child(crate::kit::icon(glyph))
                .on_click(crate::kit::invoke_opens).dropdown_menu({
                    let host = cx.weak_entity();
                    move |mut menu, _, _| {
                        for (l, label) in [(Layout::Stacked, "Stacked"), (Layout::Tabs, "Tabs"), (Layout::Canvas { columns: 2 }, "Canvas, 2 across"), (Layout::Canvas { columns: 3 }, "Canvas, 3 across")] {
                            let host = host.clone();
                            menu = menu.item(PopupMenuItem::new(label).checked(layout == l).accessibility_label(format!("layout {}", label.to_lowercase())).on_click(move |_, _, cx| {
                                let _ = host.update(cx, |v, cx| {
                                    if let Some(r) = v.wb.state.tabs.get_mut(idx).and_then(|t| t.run.as_mut()) {
                                        r.layout = l;
                                    }
                                    cx.notify();
                                });
                            }));
                        }
                        menu
                    }
                }),
        );
    }
    if !in_results {
        return row.into_any_element();
    }
    let tool = |id: &'static str, glyph: &'static str, tip: &'static str, a11y: String| icon_button(id, glyph, tip, a11y);
    row = row
        .child(tool("chart-toggle", if charted { ph::TABLE } else { ph::CHART_LINE }, if charted { "Back to the grid" } else { "Chart this result set (bar, line, area, scatter, pie; follows the grid's sort and filter)" }, "chart toggle".into()).on_click(cx.listener(move |v, _, _, cx| {
            toggle_chart(v, idx, set);
            cx.notify();
        })))
        .child(tool("pivot-toggle", if pivoted { ph::TABLE } else { ph::GRID_NINE }, if pivoted { "Back to the grid" } else { "Pivot this result set (rows, columns and values, summed, counted or averaged)" }, "pivot toggle".into()).on_click(cx.listener(move |v, _, _, cx| {
            if let Some(view) = view_mut(v, idx, set) {
                if view.pivot.is_some() {
                    view.pivot = None;
                } else {
                    view.pivot = Some(cobalt_workbench::results::pivotview::default_pivot(view));
                    view.chart = None;
                    view.graph = None;
                    view.map = None;
                }
            }
            cx.notify();
        })))
        .when(can_graph, |d| {
            let tip = format!("Draw this result set as a graph: a from column and a to column make the edges (up to {} nodes)", cobalt_results::graph::MAX_NODES);
            d.child(icon_button("graph-toggle", if graphed { ph::TABLE } else { ph::GRAPH }, if graphed { "Back to the grid".to_string() } else { tip }, "graph toggle").on_click(cx.listener(move |v, _, _, cx| {
                toggle_graph(v, idx, set);
                cx.notify();
            })))
        })
        .when(can_map, |d| {
            let tip = format!("Draw this result set on a map (up to {} rows). The outlines are in the app, so nothing goes over the network.", count(cobalt_results::geo::MAX_SHAPES as u64));
            d.child(icon_button("map-toggle", if mapped { ph::TABLE } else { ph::MAP_TRIFOLD }, if mapped { "Back to the grid".to_string() } else { tip }, "map toggle").on_click(cx.listener(move |v, _, _, cx| {
                toggle_map(v, idx, set);
                cx.notify();
            })))
        })
        .when(!out || is_max || data_sets > 1, |d| d.child(tool("maximize", if is_max { ph::ARROWS_IN } else { ph::ARROWS_OUT }, if is_max && out { "Show every result set" } else if is_max { "Restore the editor" } else if out { "Show only this result set" } else { "Maximize this result set (hides the editor)" }, if is_max { "restore results" } else { "maximize results" }.into()).on_click(cx.listener(move |v, _, _, cx| {
            if let Some(r) = v.wb.state.tabs.get_mut(idx).and_then(|t| t.run.as_mut()) {
                r.maximized = if r.maximized.is_some() { None } else { Some(set) };
            }
            cx.notify();
        }))))
        .child(tool("save-results", ph::FLOPPY_DISK, "Save results as…", "Save results as…".into()).on_click(cx.listener(move |v, _, _, cx| act(v, idx, ResultsAction::Export { set, selection_only: false }, cx))))
        .child(tool("copy-headers", ph::COPY, "Copy with headers (Ctrl+Shift+C)", "Copy with headers (Ctrl+Shift+C)".into()).on_click(cx.listener(move |v, _, _, cx| act(v, idx, ResultsAction::Copy { set, kind: CopyKind::TsvWithHeaders }, cx))))
        .child(tool("find-results", ph::MAGNIFYING_GLASS, "Find in results (Ctrl+F while the grid has focus)", "Find in results (Ctrl+F while the grid has focus)".into()).on_click(cx.listener(move |v, _, _, cx| {
            let tab = v.wb.state.tabs[idx].id;
            if let Some(view) = view_mut(v, idx, set) {
                view.grid.find.get_or_insert_with(Default::default);
                view.grid.focused = true;
            }
            v.grid_ui.find.want_focus(tab, set);
            cx.notify();
        })))
        .child(tool("profile", ph::CHART_BAR, "Profile columns", "Profile columns".into()).on_click(cx.listener(move |v, _, _, cx| act(v, idx, ResultsAction::Profile { set }, cx))))
        .child(tool("excel", ph::MICROSOFT_EXCEL_LOGO, "Open in Excel", "Open in Excel".into()).on_click(cx.listener(move |v, _, _, cx| act(v, idx, ResultsAction::OpenInExcel { set, selection_only: false }, cx))))
        .child(tool("save-table", ph::TABLE, "Save as table…", "Save as table…".into()).on_click(cx.listener(move |v, _, _, cx| act(v, idx, ResultsAction::SaveAsTable { set, selection_only: false }, cx))));
    if file_conn {
        row = row.child(
            icon_button("edit-data", ph::PENCIL_SIMPLE, if editing { "Leave Edit Data (drops pending changes)" } else { "Edit Data: change cells, add and delete rows in this grid; Save writes them in one transaction (single-table SELECT with the key)" }, format!("edit data {set}"))
                .disabled(live)
                .when(editing, |b| b.primary())
                .on_click(cx.listener(move |v, _, _, cx| act(v, idx, if editing { ResultsAction::EditDiscard { set, off: true } } else { ResultsAction::EditBegin { set } }, cx))),
        );
    }
    row = row
        .child(tool("query-locally", ph::FUNNEL_SIMPLE, "Query this result (SQL over it in a Local tab; join it with other results)", format!("query locally {set}")).on_click(cx.listener(move |v, _, _, cx| act(v, idx, ResultsAction::QueryLocally { set }, cx))))
        .child(tool("explore-locally", ph::ROWS, "Explore this result (pivot: rows, columns, values, filters; no SQL)", format!("explore locally {set}")).on_click(cx.listener(move |v, _, _, cx| act(v, idx, ResultsAction::ExploreLocally { set }, cx))))
        .child(tool("save-locally", ph::ARCHIVE, "Save as local table… (scratch.<name>, kept across sessions in the app data folder)", format!("save locally {set}")).on_click(cx.listener(move |v, _, _, cx| act(v, idx, ResultsAction::SaveLocally { set }, cx))))
        .child(tool("diff-locally", ph::ARROWS_LEFT_RIGHT, "Diff with another result… (added / removed / changed rows by key)", format!("diff locally {set}")).on_click(cx.listener(move |v, _, _, cx| act(v, idx, ResultsAction::DiffLocally { set }, cx))))
        .child(tool("pop-out", ph::TABS, "Open result set in its own tab", "Open result set in its own tab".into()).on_click(cx.listener(move |v, _, _, cx| act(v, idx, ResultsAction::PopOut { set }, cx))));
    if can_pop {
        row = row.child(icon_button("results-pop-out", ph::ARROW_SQUARE_OUT, "Pop out: move the results to their own window", "pop out results").on_click(cx.listener(move |v, _, window, cx| crate::popout::open(v, tab, crate::popout::Kind::Results, window, cx))));
    }
    if filtered {
        row = row.child(tool("clear-filters", ph::FUNNEL_X, "Clear filters and sorts", "Clear filters and sorts".into()).on_click(cx.listener(move |v, _, _, cx| act(v, idx, ResultsAction::ApplyView { set, spec: Default::default() }, cx))));
    }
    row.into_any_element()
}

/// The chart toggle: a chart from the selected columns (or the set's first fit), or back.
pub(crate) fn toggle_chart(v: &mut CobaltView, idx: usize, set: usize) {
    let Some(view) = view_mut(v, idx, set) else { return };
    if view.chart.is_some() {
        view.chart = None;
        return;
    }
    let selected = selected_columns(view);
    view.chart = Some(cobalt_workbench::state::ChartView::new(cobalt_results::chart::default_spec(&view.rs, &selected)));
    view.pivot = None;
    view.graph = None;
    view.map = None;
}

fn selected_columns(view: &cobalt_workbench::state::ResultSetView) -> Vec<usize> {
    match view.grid.selection {
        Selection::Cols { c0, c1 } | Selection::Cells { c0, c1, .. } => (c0.min(c1)..=c0.max(c1)).collect(),
        _ => Vec::new(),
    }
}

/// The graph toggle: a graph of the first two selected columns (or the pair whose names fit), or back.
fn toggle_graph(v: &mut CobaltView, idx: usize, set: usize) {
    let tab = v.wb.state.tabs[idx].id;
    v.setviews_ui.graphs.remove(&(tab, set));
    let Some(view) = view_mut(v, idx, set) else { return };
    if view.graph.take().is_some() {
        return;
    }
    let selected = selected_columns(view);
    view.graph = cobalt_results::graph::default_spec(&view.rs, &selected).map(cobalt_workbench::state::GraphView::new);
    view.chart = None;
    view.pivot = None;
    view.map = None;
}

/// The map toggle: a map of the columns that hold places, or back.
fn toggle_map(v: &mut CobaltView, idx: usize, set: usize) {
    let tab = v.wb.state.tabs[idx].id;
    v.setviews_ui.maps.remove(&(tab, set));
    let Some(view) = view_mut(v, idx, set) else { return };
    if view.map.take().is_some() {
        return;
    }
    view.map = view.mappable().map(cobalt_workbench::state::MapView::new);
    view.chart = None;
    view.pivot = None;
    view.graph = None;
}

/// One line of chips, the tab's runs newest first, the one in view highlighted. Click shows a
/// run, the star keeps it past the history limit, × forgets it. Hover shows the script.
fn history(v: &mut CobaltView, idx: usize, cx: &mut Context<CobaltView>) -> AnyElement {
    let theme = cx.theme().clone();
    let t = &v.wb.state.tabs[idx];
    if t.past_runs.is_empty() || (t.results_tab != ResultsTab::Results && !crate::popout::is_out(v, t.id, crate::popout::Kind::Results)) {
        return div().into_any_element();
    }
    let live = t.is_running();
    let unstarred = t.past_runs.iter().filter(|p| !p.starred).count();
    // one timeline, newest first; the run in view is the highlighted chip
    let chips: Vec<(String, bool, bool, String, Option<usize>)> = t
        .run_chips()
        .into_iter()
        .map(|c| (if c.latest { format!("Latest · {}", c.run.chip_label()) } else { c.run.chip_label() }, c.past.is_none(), c.starred, c.run.script.clone(), c.past))
        .collect();
    h_flex()
        .id("run-history")
        .gap_1()
        .min_w_0()
        .overflow_x_scroll()
        .child(
            // the strip's label and its one action: clear the earlier runs
            div()
                .id("run-history-icon")
                .role(Role::Button)
                .aria_label("clear run history")
                .test_support()
                .flex_shrink_0()
                .px_0p5()
                .rounded_sm()
                .text_color(theme.muted_foreground)
                .hover(|s| s.bg(theme.list_hover).text_color(theme.foreground))
                .child(crate::kit::icon(ph::CLOCK_COUNTER_CLOCKWISE))
                .tooltip(move |window, cx| {
                    Tooltip::new(if unstarred > 0 {
                        "Run history: this tab's runs, newest first. The highlighted one is in view; click another to show it. Up to five earlier runs are kept.\n\nClick to clear the earlier runs (starred runs and the one in view stay)."
                    } else {
                        "Run history: this tab's runs, newest first. The highlighted one is in view; click another to show it.\n\nOnly starred runs are left: unstar a run to let Clear remove it."
                    })
                    .build(window, cx)
                })
                .on_click(cx.listener(move |v, _, _, cx| {
                    if !live {
                        act(v, idx, ResultsAction::ClearPastRuns, cx);
                    }
                })),
        )
        .children(chips.into_iter().enumerate().map(|(n, (label, current, starred, script, past))| {
            let a11y = match past {
                None => "run current".to_string(),
                Some(i) => format!("run past {i}"),
            };
            let preview: String = script.lines().take(12).collect::<Vec<_>>().join("\n");
            let preview = if preview.is_empty() { "(no script)".to_string() } else { preview };
            h_flex()
                .id(("run-chip", n))
                .flex_shrink_0()
                .gap_1()
                .px_2()
                .rounded_full()
                .text_xs()
                .bg(if current { theme.selection.opacity(0.5) } else { theme.muted })
                .text_color(if current { theme.foreground } else { theme.muted_foreground })
                .child(
                    div()
                        .id(("run-star", n))
                        .role(Role::Button)
                        .aria_label(format!("{a11y} star"))
                        .test_support()
                        .text_color(if starred { theme.warning } else { theme.muted_foreground })
                        .child(crate::kit::icon(ph::STAR))
                        .tooltip(move |window, cx| Tooltip::new(if starred { "Starred: kept when newer runs come" } else { "Star: keep this run when newer runs come" }).build(window, cx))
                        .on_click(cx.listener(move |v, _, _, cx| act(v, idx, ResultsAction::StarRun(past), cx))),
                )
                .child(
                    div()
                        .id(("run-label", n))
                        .role(Role::Button)
                        .aria_label(a11y.clone())
                        .test_support()
                        .child(label)
                        .tooltip(move |window, cx| Tooltip::new(preview.clone()).build(window, cx))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            if let (Some(i), false) = (past, live) {
                                act(v, idx, ResultsAction::ShowPastRun(i), cx);
                            }
                        })),
                )
                .when_some(past, |d, i| {
                    d.child(
                        div()
                            .id(("run-forget", n))
                            .role(Role::Button)
                            .aria_label(format!("run past {i} forget"))
                            .test_support()
                            .text_color(theme.muted_foreground)
                            .child(crate::kit::icon(ph::X))
                            .tooltip(|window, cx| Tooltip::new("Forget this run").build(window, cx))
                            .on_click(cx.listener(move |v, _, _, cx| act(v, idx, ResultsAction::ForgetPastRun(i), cx))),
                    )
                })
        }))
        .into_any_element()
}
