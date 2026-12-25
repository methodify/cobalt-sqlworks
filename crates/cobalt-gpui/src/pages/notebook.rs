//! The notebook tab body: a toolbar and a scrolling list of cells. Markdown cells render in place
//! (double-click to edit); code cells use a gpui-kit editor and show their result grids, charts,
//! messages and cached outputs underneath. Ported from `cobalt-app/src/ui/notebook.rs`; the
//! behaviour is `cobalt_workbench::notebook`.
//!
//! Keys: Ctrl+Enter runs the cell, Shift+Enter runs it and moves on, Alt+Enter runs it and inserts
//! a cell below, Ctrl+Shift+Enter runs the selected code, Escape leaves the editor. Out of an
//! editor (command mode) Jupyter's keys work: J/K or arrows, Enter, A, B, M, Y, Z, D D.

use crate::grid::results::chart::{self as results_chart, ChartHost, ChartKey};
use super::{glyph_button, grid_for, icon_button, icon_tip, item, tip_item, page_focus, push_grid_cmd, take_grid_cmds, GridKey, Weak};
use crate::app::CobaltView;
use crate::editkeys::{EditorKey, Target};
use crate::keymap::Cmd;
use crate::kit::{icon, ph};
use cobalt_core::{RunId, TabId};
use cobalt_notebook::{CellKind, CellLanguage};
use cobalt_workbench::actions::ResultsAction;
use cobalt_workbench::commands::Command;
use cobalt_workbench::copy::CopyKind;
use cobalt_workbench::kernel::KernelState;
use cobalt_workbench::notebook as nbops;
use cobalt_workbench::ops;
use cobalt_workbench::state::{fmt_count, AppState, ChartView, Dialog, Loadable, NotebookFabric, NotebookKernel, NotebookLoading, RunMode, RunViewState, Selection, EditorTab, ToastKind};
use gpui_kit::component::input::{Editor, EditorState, Enter, Escape};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::{DropdownMenu as _, PopupMenu},
    table::DataTable,
    text::TextView,
    v_flex, ActiveTheme as _, Disableable as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The cell kind for a Markdown (`true`) or code cell.
fn kind_of(markdown: bool) -> CellKind {
    if markdown { CellKind::Markdown } else { CellKind::Code }
}

/// Per-tab widget state: one editor per cell.
#[derive(Default)]
pub(crate) struct NbUi {
    cells: HashMap<(TabId, String), CellUi>,
    /// Result sets whose saved chart was already restored (so closing the chart sticks).
    restored: HashSet<(TabId, String, RunId, usize)>,
    /// The first D of D D (delete), with when it was pressed.
    dd: Option<Instant>,
}

struct CellUi {
    editor: Entity<EditorState>,
    /// The text last written into the editor from the state (or read back from it).
    synced: String,
    /// The selections last read back (byte range, reversed).
    synced_sels: Vec<(std::ops::Range<usize>, bool)>,
    lang: &'static str,
}

impl NbUi {
    pub(crate) fn retain(&mut self, ids: &HashSet<TabId>) {
        self.cells.retain(|(t, _), _| ids.contains(t));
        self.restored.retain(|(t, ..)| ids.contains(t));
    }
}

fn nb_mut(v: &mut CobaltView, idx: usize) -> Option<&mut cobalt_workbench::state::NotebookState> {
    v.wb.state.tabs.get_mut(idx).and_then(|t| t.notebook.as_deref_mut())
}

/// Cell editors into the state: text into `source`, the selections into the cell's cursors
/// (Run selected code reads them), the focused cell becomes the selected one.
pub(super) fn pull(v: &mut CobaltView, window: Option<&Window>, cx: &App) {
    let CobaltView { wb, pages_ui, .. } = v;
    for t in wb.state.tabs.iter_mut() {
        let tab = t.id;
        let Some(nb) = t.notebook.as_deref_mut() else { continue };
        for i in 0..nb.cells.len() {
            let Some(ui) = pages_ui.notebook.cells.get_mut(&(tab, nb.cells[i].id.clone())) else { continue };
            let e = ui.editor.read(cx);
            let text = e.value().to_string();
            if text != ui.synced {
                ui.synced = text.clone();
                nb.nb.cells[i].source = text.clone();
                nb.dirty = true;
            }
            let sels = e.selections();
            if sels != ui.synced_sels {
                nb.cells[i].editor.cursors = crate::app::cursors_of(&text, &sels);
                ui.synced_sels = sels;
            }
            if let Some(w) = window {
                if e.focus_handle(cx).is_focused(w) {
                    nb.selected = i;
                }
            }
        }
    }
}

/// Run a notebook op with the editors pulled first; its toasts are shown.
fn op(v: &mut CobaltView, cx: &mut Context<CobaltView>, f: impl FnOnce(&mut AppState, &ops::Ctx)) {
    pull(v, None, cx);
    v.op(f, cx);
}

/// A command through the window's dispatcher, editors pulled first.
fn command(v: &mut CobaltView, c: Command, window: &mut Window, cx: &mut Context<CobaltView>) {
    pull(v, None, cx);
    v.command(c, window, cx);
}

/// Insert a cell of `kind` at `at` (focused).
fn insert(v: &mut CobaltView, idx: usize, at: usize, markdown: bool, cx: &mut Context<CobaltView>) {
    pull(v, None, cx);
    nbops::insert_cell(&mut v.wb.state, idx, at, kind_of(markdown), true);
    cx.notify();
}

fn set_kind(v: &mut CobaltView, idx: usize, at: usize, markdown: bool, cx: &mut Context<CobaltView>) {
    pull(v, None, cx);
    nbops::set_kind(&mut v.wb.state, idx, at, kind_of(markdown));
    cx.notify();
}

/// The cell's language: SQL or PySpark (`None` when it is the notebook's default).
fn set_language(v: &mut CobaltView, idx: usize, at: usize, python: bool, cx: &mut Context<CobaltView>) {
    set_kind(v, idx, at, false, cx);
    let Some(nb) = v.wb.state.tabs.get(idx).and_then(|t| t.notebook.as_deref()) else { return };
    let lang = if python { CellLanguage::Python } else { CellLanguage::Sql };
    let lang = if nb.nb.default_language() == lang { None } else { Some(lang) };
    nbops::set_language(&mut v.wb.state, idx, at, lang);
    cx.notify();
}

/// Shift+Enter: run the cell and move to the next one (a new one after the last).
fn run_and_advance(v: &mut CobaltView, idx: usize, i: usize, window: &mut Window, cx: &mut Context<CobaltView>) {
    pull(v, None, cx);
    let Some(nb) = nb_mut(v, idx) else { return };
    let is_md = nb.nb.cells[i].kind == CellKind::Markdown;
    if is_md {
        nb.cells[i].md_editing = false;
    }
    let last = i + 1 >= nb.cells.len();
    let mut to_page = false;
    if !last {
        nb.selected = i + 1;
        let rendered_md = nb.nb.cells[i + 1].kind == CellKind::Markdown && !nb.cells[i + 1].md_editing;
        nb.cells[i + 1].editor.request_focus = !rendered_md;
        to_page = rendered_md;
    }
    if !is_md {
        v.op(|s, c| nbops::run_cells(s, c, idx, vec![i]), cx);
    }
    if last {
        insert(v, idx, i + 1, false, cx);
    }
    if to_page {
        let f = page_focus(v, cx);
        window.focus(&f, cx);
    }
    cx.notify();
}

/// Alt+Enter: run the cell and insert a code cell below it.
fn run_and_insert(v: &mut CobaltView, idx: usize, i: usize, cx: &mut Context<CobaltView>) {
    pull(v, None, cx);
    let Some(nb) = nb_mut(v, idx) else { return };
    if nb.nb.cells[i].kind == CellKind::Markdown {
        nb.cells[i].md_editing = false;
    } else {
        v.op(|s, c| nbops::run_cells(s, c, idx, vec![i]), cx);
    }
    insert(v, idx, i + 1, false, cx);
}

fn load_workspace(state: &mut AppState, cx: &ops::Ctx, ws: &str) {
    if matches!(state.fabric.workspaces, Loadable::NotLoaded | Loadable::Failed(_)) {
        cobalt_workbench::fabric::load_workspaces(state, cx);
    }
    if !state.fabric.items.contains_key(ws) {
        cobalt_workbench::fabric::load_items(state, cx, ws);
    }
}

/// Editors follow the cells (created, re-languaged, refilled when the state changed elsewhere,
/// focused on request); saved charts come back; grid requests become results actions.
fn sync(v: &mut CobaltView, idx: usize, window: &mut Window, cx: &mut Context<CobaltView>) {
    pull(v, Some(window), cx);
    let tab = v.wb.state.tabs[idx].id;
    let CobaltView { wb, pages_ui, completion_ui, .. } = v;
    let editor_settings = wb.settings.editor.clone();
    let t = &mut wb.state.tabs[idx];
    let Some(nb) = t.notebook.as_deref_mut() else { return };
    let ids: HashSet<String> = nb.cells.iter().map(|c| c.id.clone()).collect();
    pages_ui.notebook.cells.retain(|(t, id), _| *t != tab || ids.contains(id));
    let mut focus_now: Option<Entity<EditorState>> = None;
    for i in 0..nb.cells.len() {
        let cell = &nb.nb.cells[i];
        let lang: &'static str = match cell.kind.as_str() {
            "code" => match nb.nb.cell_language(cell).label() {
                "SQL" => "sql",
                "PySpark" => "python",
                "Scala" => "scala",
                "SparkR" => "r",
                _ => "text",
            },
            "markdown" => "markdown",
            _ => "text",
        };
        let key = (tab, nb.cells[i].id.clone());
        let md = lang == "markdown";
        if !pages_ui.notebook.cells.contains_key(&key) {
            let src = cell.source.clone();
            let editor = cx.new(|cx| crate::editkeys::configure(EditorState::new(window, cx).language(lang).line_number(false), &editor_settings, md).default_value(src.clone()));
            crate::completion::attach(completion_ui, EditorKey { tab, cell: Some(key.1.clone()) }, &editor, cx);
            pages_ui.notebook.cells.insert(key.clone(), CellUi { editor, synced: src, synced_sels: Vec::new(), lang });
        }
        let ui = pages_ui.notebook.cells.get_mut(&key).unwrap();
        // typing `%%pyspark` changes the language: the editor keeps its caret and its undo
        if ui.lang != lang {
            ui.lang = lang;
            ui.editor.update(cx, |e, cx| {
                e.set_highlighter(lang, cx);
                e.set_soft_wrap(md, window, cx);
            });
        }
        if cell.source != ui.synced {
            ui.synced = cell.source.clone();
            let text = cell.source.clone();
            ui.editor.update(cx, |e, cx| e.set_value(text, window, cx));
        }
        if std::mem::take(&mut nb.cells[i].editor.request_focus) && (cell.kind != CellKind::Markdown || nb.cells[i].md_editing) {
            focus_now = Some(ui.editor.clone());
        }
        // a chart saved with the cell comes back on open and after a re-run; its settings go
        // back into the cell's metadata (saved with the notebook)
        let cell_id = nb.cells[i].id.clone();
        if let Some(run) = nb.cells[i].run.as_mut() {
            for (set, view) in run.result_sets.iter_mut().enumerate().filter(|(_, s)| !s.is_plan) {
                let saved = nb.nb.cells[i].chart_spec(set).cloned();
                if pages_ui.notebook.restored.insert((tab, cell_id.clone(), run.id, set)) && view.chart.is_none() {
                    if let Some(spec) = saved.as_ref().and_then(|s| serde_json::from_value::<cobalt_core::ChartSpec>(s.clone()).ok()) {
                        view.chart = Some(ChartView::new(spec));
                    }
                }
                let current = view.chart.as_ref().and_then(|c| serde_json::to_value(&c.spec).ok());
                if current != saved {
                    nb.nb.cells[i].set_chart_spec(set, current);
                    nb.dirty = true;
                }
            }
        }
    }
    if let Some(e) = focus_now {
        e.update(cx, |e, cx| e.focus(window, cx));
    }
    // the cells' grid requests (sort, copy, save, totals, record) as results actions on the cell
    let mut work: Vec<(usize, usize, Vec<crate::grid::GridCmd>, gpui_kit::component::table::TableSelection)> = Vec::new();
    for (i, cs) in nb.cells.iter().enumerate() {
        let Some(run) = cs.run.as_ref() else { continue };
        for set in 0..run.result_sets.len() {
            if let Some((cmds, sel)) = take_grid_cmds(pages_ui, &GridKey { tab, owner: cs.id.clone(), set }, cx) {
                work.push((i, set, cmds, sel));
            }
        }
    }
    for (i, set, cmds, sel) in work {
        swap_run(v, idx, i);
        crate::grid::apply(v, idx, set, cmds, sel, cx);
        swap_run(v, idx, i);
    }
}

/// Lend cell `i`'s run to the tab's run slot (every results op reads `tabs[idx].run`), or take it
/// back.
fn swap_run(v: &mut CobaltView, idx: usize, i: usize) {
    let t = &mut v.wb.state.tabs[idx];
    if let Some(nb) = t.notebook.as_deref_mut() {
        if let Some(cs) = nb.cells.get_mut(i) {
            std::mem::swap(&mut cs.run, &mut t.run);
        }
    }
}

pub(crate) fn render(v: &mut CobaltView, idx: usize, window: &mut Window, cx: &mut Context<CobaltView>) -> AnyElement {
    if let Some(l) = v.wb.state.tabs[idx].notebook.as_deref().and_then(|nb| nb.loading.clone()) {
        return loading(idx, l, cx);
    }
    sync(v, idx, window, cx);
    // a bound notebook resolves its workspace and lakehouse names on its own
    if let Some(b) = v.wb.state.tabs[idx].notebook.as_deref().and_then(|nb| nb.fabric.clone()) {
        let f = &v.wb.state.fabric;
        let known = f.workspace(&b.workspace_id).is_some() && f.lakehouses(&b.workspace_id).is_some();
        let (status_none, signed_in, asked) = (f.status.is_none(), f.slot.is_some(), f.items.contains_key(&b.workspace_id) && !matches!(f.workspaces, Loadable::NotLoaded));
        if status_none || (signed_in && !known && !asked) {
            let (_, toasts) = v.wb.with_cx(|s, c| {
                if status_none {
                    cobalt_workbench::fabric::on_panel_shown(s, c);
                } else {
                    load_workspace(s, c, &b.workspace_id);
                }
            });
            v.add_toasts(toasts);
        }
    }
    let theme = cx.theme().clone();
    let tab = v.wb.state.tabs[idx].id;
    let focus = page_focus(v, cx);
    let toolbar = toolbar(v, idx, cx);
    let warnings = v.wb.state.tabs[idx].notebook.as_deref().map(|nb| nb.warnings.clone()).unwrap_or_default();
    let warn = (!warnings.is_empty()).then(|| {
        let n = warnings.len();
        let details = warnings.join("\n");
        h_flex()
            .px_2()
            .py_1()
            .gap_2()
            .bg(theme.warning.opacity(0.12))
            .text_sm()
            .child(icon(ph::WARNING))
            .child(format!("{n} note{} while reading the Fabric source file", if n == 1 { "" } else { "s" }))
            .child(Button::new("nb-warn-details").xsmall().ghost().label("Details").tooltip(details))
            .child(Button::new("nb-warn-dismiss").xsmall().ghost().label("Dismiss").on_click(cx.listener(move |v, _, _, cx| {
                if let Some(nb) = nb_mut(v, idx) {
                    nb.warnings.clear();
                }
                cx.notify();
            })))
    });
    let n = v.wb.state.tabs[idx].notebook.as_deref().map(|nb| nb.cells.len()).unwrap_or(0);
    let mut list = v_flex().id(SharedString::from(format!("nb-cells-{tab:?}"))).flex_1().min_h_0().overflow_y_scroll().pt_2().pb_10();
    for i in 0..n {
        list = list.child(cell(v, idx, i, window, cx));
    }
    list = list.child(
        h_flex()
            .pl(px(56.))
            .gap_1()
            .child(glyph_button("nb-end-code", ph::PLUS, "Code").accessibility_label("add code cell at end").on_click(cx.listener(move |v, _, _, cx| insert(v, idx, n, false, cx))))
            .child(glyph_button("nb-end-md", ph::PLUS, "Markdown").accessibility_label("add markdown cell at end").on_click(cx.listener(move |v, _, _, cx| insert(v, idx, n, true, cx)))),
    );
    v_flex()
        .id("notebook")
        .key_context("Notebook")
        .track_focus(&focus)
        .flex_1()
        .min_h_0()
        .size_full()
        .capture_action(cx.listener(move |v, c: &Cmd, _, cx| match c.0 {
            // F5 runs every cell whatever the kernel (the window's Run would ask for a connection)
            Command::RunQuery => {
                op(v, cx, |s, c| ops::run(s, c, idx, RunMode::All));
                cx.stop_propagation();
            }
            Command::RunCellSelection => {
                let sel = v.wb.state.tabs[idx].notebook.as_deref().map(|nb| nb.selected).unwrap_or(0);
                op(v, cx, |s, c| nbops::run_selection(s, c, idx, sel));
                cx.stop_propagation();
            }
            _ => {}
        }))
        .on_key_down(cx.listener(move |v, ev: &KeyDownEvent, window, cx| command_mode_key(v, idx, ev, window, cx)))
        .child(toolbar)
        .children(warn)
        .child(list)
        .into_any_element()
}

/// Jupyter's command-mode keys, while the page itself (no cell editor) has focus.
fn command_mode_key(v: &mut CobaltView, idx: usize, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<CobaltView>) {
    let focus = page_focus(v, cx);
    let m = &ev.keystroke.modifiers;
    if !focus.is_focused(window) || m.control || m.alt || m.platform || m.shift || v.wb.state.dialog.is_open() {
        return;
    }
    let Some(nb) = nb_mut(v, idx) else { return };
    let n = nb.cells.len();
    let sel = nb.selected.min(n.saturating_sub(1));
    let key = ev.keystroke.key.as_str();
    if key != "d" {
        v.pages_ui.notebook.dd = None;
    }
    let nb = nb_mut(v, idx).unwrap();
    match key {
        "down" | "j" => {
            if sel + 1 < n {
                nb.selected = sel + 1;
            }
        }
        "up" | "k" => {
            if sel > 0 {
                nb.selected = sel - 1;
            }
        }
        "enter" => {
            if nb.nb.cells[sel].kind == CellKind::Markdown {
                nb.cells[sel].md_editing = true;
            }
            nb.cells[sel].editor.request_focus = true;
        }
        "a" => insert(v, idx, sel, false, cx),
        "b" => insert(v, idx, sel + 1, false, cx),
        "m" => set_kind(v, idx, sel, true, cx),
        "y" => set_kind(v, idx, sel, false, cx),
        "z" => nbops::undo_delete(&mut v.wb.state, idx),
        "d" => match v.pages_ui.notebook.dd {
            Some(t) if t.elapsed() < Duration::from_secs(1) => {
                v.pages_ui.notebook.dd = None;
                nbops::delete_cell(&mut v.wb.state, idx, sel);
            }
            _ => v.pages_ui.notebook.dd = Some(Instant::now()),
        },
        _ => return,
    }
    cx.stop_propagation();
    cx.notify();
}

/// A notebook still on its way from Fabric: a spinner, or the error with Retry and Close.
fn loading(idx: usize, l: NotebookLoading, cx: &mut Context<CobaltView>) -> AnyElement {
    let theme = cx.theme().clone();
    let mut col = v_flex().id("notebook-loading").size_full().items_center().justify_center().gap_2().text_sm();
    if l.failed {
        let (item_id, copy) = (l.item_id.clone(), l.copy);
        col = col
            .child(div().text_size(px(28.)).text_color(theme.danger).child(icon(ph::WARNING)))
            .child(div().id("nb-load-error").role(Role::Alert).aria_label(l.message.clone()).test_support().max_w(px(560.)).text_color(theme.danger).child(l.message.clone()))
            .child(
                h_flex()
                    .gap_2()
                    .child(glyph_button("nb-retry", ph::ARROWS_CLOCKWISE, "Retry").on_click(cx.listener(move |v, _, _, cx| {
                        if let Some(ld) = nb_mut(v, idx).and_then(|nb| nb.loading.as_mut()) {
                            ld.failed = false;
                            ld.message = "Fetching from Fabric…".into();
                        }
                        let id = item_id.clone();
                        v.op(|s, c| cobalt_workbench::fabric::open_notebook_again(s, c, &id, copy), cx);
                    })))
                    .child(Button::new("nb-close-tab").xsmall().label("Close tab").on_click(cx.listener(move |v, _, window, cx| {
                        v.op(|s, c| ops::close_tab(s, c, idx, true), cx);
                        if v.wb.state.tabs.is_empty() {
                            v.wb.state.new_tab();
                        }
                        v.sync_tabs(window, cx);
                    }))),
            );
    } else {
        col = col.child(gpui_kit::component::spinner::Spinner::new()).child(div().text_color(theme.muted_foreground).child(l.message.clone()));
    }
    col.into_any_element()
}

/// The toolbar: run, stop, add cells, clear; on the right the kernel, the lakehouse binding, export
/// and save.
fn toolbar(v: &mut CobaltView, idx: usize, cx: &mut Context<CobaltView>) -> AnyElement {
    let theme = cx.theme().clone();
    let w: Weak = cx.entity().downgrade();
    let settings = v.wb.settings.clone();
    let st = &v.wb.state;
    let t = &st.tabs[idx];
    let nb = t.notebook.as_deref().unwrap();
    let (selected, running, n_cells, has_undo, nb_kernel) = (nb.selected, nb.is_running(), nb.cells.len(), nb.undo_delete.is_some(), nb.kernel);
    let has_params = nb.nb.parameters_cell().is_some();
    let connected = t.conn.is_connected();
    let conn_label = match &t.conn {
        cobalt_workbench::state::ConnState::Connected { database, .. } => format!("{} · {database}", t.profile.as_ref().map(|p| p.display_name()).unwrap_or_default()),
        cobalt_workbench::state::ConnState::Connecting => "Connecting…".into(),
        _ => t.profile.as_ref().map(|p| format!("{} (not connected)", p.display_name())).unwrap_or_else(|| "No connection".into()),
    };
    let kernel_state = st.kernel.state.clone();
    let kernel_busy = st.kernel.busy.is_some();
    let engine_name = st.kernel.engine_label(&settings.spark);
    let kernel_label = st.kernel.state_label();
    let sail_engine = cobalt_workbench::runtime::engine(&settings).is_sail();
    let sail_version = {
        let mut ss = settings.spark.clone();
        ss.engine = "sail".into();
        let l = cobalt_workbench::kernel::history_source(&ss);
        l.trim_start_matches("LakeSail (").trim_end_matches(')').to_string()
    };
    let effective_mode = move |m: &str| -> String { if sail_engine && m == "sandbox" { "readonly".to_string() } else { m.to_string() } };
    let nb_fabric = nb.fabric.clone();
    let fabric_item = t.fabric_item.as_ref().map(|fi| (fi.item.display_name.clone(), fi.saving, st.fabric.workspace(&fi.item.workspace_id).map(|w| w.display_name.clone()).unwrap_or_default()));
    let session_fabric = st.kernel.fabric.clone();
    let can_attach = st.kernel.has("register_lakehouse");
    let attached = st.kernel.contexts.len();
    let (ws_name, lh_name) = match &nb_fabric {
        Some(b) => (
            st.fabric.workspace(&b.workspace_id).map(|w| w.display_name.clone()).unwrap_or_else(|| b.workspace_id.chars().take(8).collect()),
            b.lakehouse_id.as_ref().map(|id| st.fabric.lakehouses(&b.workspace_id).and_then(|v| v.into_iter().find(|(_, i)| i == id).map(|(n, _)| n)).unwrap_or_else(|| id.chars().take(8).collect())),
        ),
        None => (String::new(), None),
    };
    let workspaces: Vec<(String, String)> = st.fabric.workspaces.get().map(|v| v.iter().map(|w| (w.id.clone(), w.display_name.clone())).collect()).unwrap_or_default();
    let ws_lakehouses: Option<Vec<(String, String)>> = nb_fabric.as_ref().and_then(|b| st.fabric.lakehouses(&b.workspace_id));
    let fabric_signed_in = st.fabric.slot.is_some();
    let lh_policy = nb_fabric.as_ref().and_then(|b| b.lakehouse_id.clone()).map(|id| {
        let p = v.wb.with_cx(|_, c| nbops::lakehouse_policy(c, &id)).0;
        (id, p)
    });

    let sep = || div().w(px(1.)).h(px(18.)).mx_1().bg(theme.border);
    let mut left = h_flex().gap_0p5().items_center();
    left = left
        .child(icon_button("nb-run-cell", ph::PLAY, "Run cell (Ctrl+Enter) · Shift+Enter runs and moves on", "run cell", !running).on_click(cx.listener(move |v, _, _, cx| op(v, cx, |s, c| nbops::run_cells(s, c, idx, vec![selected])))))
        .child(icon_button("nb-run-all", ph::FAST_FORWARD, "Run all cells (F5)", "run all cells", !running).on_click(cx.listener(move |v, _, _, cx| op(v, cx, |s, c| nbops::run_cells(s, c, idx, (0..n_cells).collect())))))
        .child(icon_tip("nb-run-above", ph::ARROW_LINE_UP, "Run cells above", !running && selected > 0).on_click(cx.listener(move |v, _, _, cx| op(v, cx, |s, c| nbops::run_cells(s, c, idx, (0..selected).collect())))))
        .child(
            Button::new("nb-run-params")
                .xsmall()
                .ghost()
                .label("Run with parameters…")
                .accessibility_label("run with parameters")
                .tooltip(if has_params { "Override the parameters cell's values for one run, then run every cell (what Fabric's Run with parameters and notebookutils.notebook.run(path, args) do)." } else { "Mark a Python cell as the parameters cell first (its run menu › Parameters cell)." })
                .disabled(running || !has_params)
                .on_click(cx.listener(move |v, _, _, cx| {
                    pull(v, None, cx);
                    match nbops::parameters_of(&v.wb.state, idx) {
                        Some((_, params)) => v.wb.state.dialog = Dialog::RunWithParameters { tab_index: idx, params },
                        None => v.add_toasts(vec![(ToastKind::Warning, "No parameters cell: mark one from a cell's run menu (Parameters cell).".into())]),
                    }
                    cx.notify();
                })),
        )
        .child(icon_button("nb-stop", ph::STOP, "Stop", "stop notebook", running).on_click(cx.listener(move |v, _, _, cx| op(v, cx, |s, c| nbops::cancel(s, c, idx)))))
        .child(sep())
        .child(glyph_button("nb-add-code", ph::PLUS, "Code").accessibility_label("add code cell").tooltip("Add a code cell below the current one (B)").on_click(cx.listener(move |v, _, _, cx| insert(v, idx, selected + 1, false, cx))))
        .child(glyph_button("nb-add-md", ph::PLUS, "Markdown").accessibility_label("add markdown cell").tooltip("Add a Markdown cell below the current one").on_click(cx.listener(move |v, _, _, cx| insert(v, idx, selected + 1, true, cx))))
        .child(sep())
        .child(icon_tip("nb-clear-all", ph::ERASER, "Clear all outputs", !running).on_click(cx.listener(move |v, _, _, cx| {
            nbops::clear_outputs(&mut v.wb.state, idx, None);
            cx.notify();
        })))
        .when(has_undo, |d| {
            d.child(glyph_button("nb-undo-delete", ph::ARROW_COUNTER_CLOCKWISE, "Undo delete").tooltip("Z").on_click(cx.listener(move |v, _, _, cx| {
                nbops::undo_delete(&mut v.wb.state, idx);
                cx.notify();
            })))
        });

    // ---- right: running, Fabric item, session mismatch, lakehouse, kernel, export, save ----
    let mut right = h_flex().gap_1().items_center();
    if running {
        right = right.child(h_flex().gap_1().text_xs().text_color(theme.accent_foreground).child(icon(ph::CIRCLE_NOTCH)).child("running"));
    }
    if let Some((name, saving, ws)) = &fabric_item {
        let tip = format!("Opened from workspace {ws}. Save (Ctrl+S) writes back to Fabric after confirmation; Save As… makes a local copy.");
        right = right.child(
            div()
                .id("nb-fabric-item")
                .text_xs()
                .text_color(theme.primary)
                .child(h_flex().gap_1().child(icon(ph::CLOUD)).child(format!("Fabric: {name}{}", if *saving { " · saving…" } else { "" })))
                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)),
        );
    }
    if nb_kernel == NotebookKernel::Spark {
        // the running session's binding, when it differs
        if let (Some(sf), Some(b), KernelState::Ready { .. }) = (&session_fabric, &nb_fabric, &kernel_state) {
            let mode_differs = effective_mode(&b.write_mode) != sf.write_mode;
            if mode_differs || (!sf.knows_workspace(&b.workspace_id) && !can_attach) {
                let tip = if mode_differs { "The running session is in a different write mode. Click to restart it with this notebook's." } else { "The running session does not know this workspace. Click to restart it with this notebook's." };
                right = right.child(
                    Button::new("nb-session-mismatch")
                        .xsmall()
                        .ghost()
                        .tooltip(tip)
                        .child(h_flex().gap_1().text_color(theme.warning).child(icon(ph::WARNING)).child(format!("session: {}", sf.label())))
                        .on_click(cx.listener(|v, _, window, cx| command(v, Command::KernelRestart, window, cx))),
                );
            }
        } else if session_fabric.is_none() && nb_fabric.is_some() && kernel_state.is_ready() {
            right = right.child(
                Button::new("nb-session-nolh")
                    .xsmall()
                    .ghost()
                    .tooltip("Restart the session to bind this notebook's lakehouse")
                    .child(h_flex().gap_1().text_color(theme.warning).child(icon(ph::WARNING)).child("session has no lakehouse"))
                    .on_click(cx.listener(|v, _, window, cx| command(v, Command::KernelRestart, window, cx))),
            );
        }
        // the lakehouse binding
        let (label, color) = match &nb_fabric {
            Some(b) => (format!("{}{} · {}", lh_name.clone().unwrap_or_else(|| "no default lakehouse".into()), if ws_name.is_empty() { String::new() } else { format!(" ({ws_name})") }, effective_mode(&b.write_mode)), if b.write_mode == "writethrough" { theme.warning } else { theme.foreground }),
            None => ("no lakehouse".to_string(), theme.muted_foreground),
        };
        let w2 = w.clone();
        let nbf = nb_fabric.clone();
        right = right.child(
            Button::new("nb-lakehouse")
                .xsmall()
                .ghost()
                .accessibility_label("notebook lakehouse")
                .tooltip("Which workspace's lakehouses the Spark session sees, the default lakehouse for unqualified names, and the write mode. Changing it takes effect at the next session start.")
                .child(h_flex().gap_1().text_color(color).child(icon(ph::DROP)).child(label))
                .on_click(crate::kit::invoke_opens).dropdown_menu(move |m, _, _| lakehouse_menu(m, &w2, idx, &nbf, &workspaces, &ws_lakehouses, fabric_signed_in, sail_engine, &lh_policy)),
        );
    }
    // the kernel picker: the tab's connection, or the local Spark session
    let (kglyph, klabel, kcolor) = match nb_kernel {
        NotebookKernel::Connection => (if connected { ph::PLUG } else { ph::PLUGS }, conn_label.clone(), if connected { theme.foreground } else { theme.muted_foreground }),
        NotebookKernel::Spark => {
            let (l, c) = match &kernel_state {
                KernelState::Ready { .. } if kernel_busy => (format!("{engine_name} · running"), theme.primary),
                KernelState::Ready { .. } => (format!("{engine_name} · ready"), theme.success),
                KernelState::Starting { since } => (format!("{engine_name} · starting {}s", since.elapsed().as_secs()), theme.warning),
                KernelState::Failed(_) => (format!("{engine_name} · failed"), theme.danger),
                KernelState::Stopped => (engine_name.clone(), theme.muted_foreground),
            };
            (ph::FIRE, l, c)
        }
    };
    let km = KernelMenu {
        w: w.clone(),
        idx,
        kernel: nb_kernel,
        conn_label,
        engine_name,
        sail_engine,
        sail_version,
        profile: settings.spark.profile.clone(),
        kernel_label,
        attached,
        ready_or_starting: kernel_state.is_ready() || kernel_state.is_starting(),
        starting: kernel_state.is_starting(),
        busy: kernel_busy,
    };
    right = right
        .child(
            Button::new("nb-kernel")
                .xsmall()
                .ghost()
                .accessibility_label("notebook kernel")
                .tooltip("Where code cells run. Click to choose: the tab's connection (SQL cells), or the local Spark session (PySpark and Spark SQL cells).")
                .child(h_flex().gap_1().text_color(kcolor).child(icon(kglyph)).child(klabel))
                .on_click(crate::kit::invoke_opens).dropdown_menu(move |m, _, _| km.menu(m)),
        )
        .child({
            let w = w.clone();
            Button::new("nb-export").xsmall().ghost().accessibility_label("Export").child(h_flex().gap_1().child(icon(ph::EXPORT)).child("Export")).on_click(crate::kit::invoke_opens).dropdown_menu(move |m, _, _| {
                m.item(item(&w, "HTML page…", |v, window, cx| command(v, Command::ExportNotebookHtml, window, cx))).item(item(&w, "Markdown…", |v, window, cx| command(v, Command::ExportNotebookMarkdown, window, cx)))
            })
        })
        .child(icon_tip("nb-save", ph::FLOPPY_DISK, "Save notebook (Ctrl+S)", true).on_click(cx.listener(|v, _, window, cx| command(v, Command::SaveFile, window, cx))));
    h_flex()
        .id("notebook-toolbar")
        .flex_wrap()
        .gap_1()
        .px_2()
        .py_0p5()
        .min_h(px(34.))
        .justify_between()
        .bg(theme.sidebar)
        .border_b_1()
        .border_color(theme.border)
        .child(left)
        .child(right)
        .into_any_element()
}

/// The kernel menu's data (the menu is rebuilt each time it opens).
struct KernelMenu {
    w: Weak,
    idx: usize,
    kernel: NotebookKernel,
    conn_label: String,
    engine_name: String,
    sail_engine: bool,
    sail_version: String,
    profile: String,
    kernel_label: String,
    attached: usize,
    ready_or_starting: bool,
    starting: bool,
    busy: bool,
}

impl KernelMenu {
    fn menu(&self, m: PopupMenu) -> PopupMenu {
        let (w, idx) = (&self.w, self.idx);
        let mut m = m
            .label("Kernel")
            .item(item(w, format!("SQL · {}", self.conn_label), move |v, _, cx| {
                nbops::set_kernel(&mut v.wb.state, idx, NotebookKernel::Connection);
                cx.notify();
            }).checked(self.kernel == NotebookKernel::Connection))
            .item(tip_item(w, format!("{} · PySpark + Spark SQL", self.engine_name), if self.sail_engine {
                "LakeSail: Spark SQL and the DataFrame API without Java. The first cell starts the session in a few seconds."
            } else {
                "Runs on the runtime from Settings › Spark runtime. The first cell starts the session (20–60 s)."
            }, move |v, _, cx| {
                nbops::set_kernel(&mut v.wb.state, idx, NotebookKernel::Spark);
                cx.notify();
            }).checked(self.kernel == NotebookKernel::Spark));
        let (other_key, other_label) = if self.sail_engine { ("pyspark", format!("Local Spark ({}) · JVM, sandbox clones", self.profile)) } else { ("sail", format!("LakeSail {} · experimental, no Java", self.sail_version)) };
        m = m.item(
            tip_item(w, other_label, if self.sail_engine {
                "Switch the Spark engine back to local-spark-mcp. This restarts a running session."
            } else {
                "Switch the Spark engine to Sail, a Rust Spark Connect server: read-only or write-through on OneLake, no sandbox. This restarts a running session."
            }, move |v, _, cx| {
                nbops::set_kernel(&mut v.wb.state, idx, NotebookKernel::Spark);
                v.op(|s, c| nbops::set_engine(s, c, other_key), cx);
            })
            .accessibility_label(format!("engine {other_key}")),
        );
        m = m.separator().item(item(w, "Change connection…", |v, window, cx| command(v, Command::ChangeConnection, window, cx)));
        let attached = if self.attached > 0 { format!(" · {} notebook{}", self.attached, if self.attached == 1 { "" } else { "s" }) } else { String::new() };
        m = m
            .separator()
            .label(format!("Session · {}{attached}", self.kernel_label))
            .item(item(w, if self.ready_or_starting { "Restart session" } else { "Start session" }, |v, window, cx| command(v, Command::KernelRestart, window, cx)).disabled(self.starting))
            .item(item(w, "Stop session", |v, window, cx| command(v, Command::KernelStop, window, cx)).disabled(!self.ready_or_starting));
        if self.busy {
            m = m.item(item(w, "Interrupt the running cell", |v, window, cx| command(v, Command::CancelQuery, window, cx)));
        }
        m = m.item(item(w, "Session log", |v, window, cx| command(v, Command::KernelLog, window, cx)));
        if !self.sail_engine {
            m = m.item(item(w, "Lakehouse shadows…", |v, window, cx| command(v, Command::Shadows, window, cx)));
        }
        m
    }
}

/// The lakehouse chip's menu: workspace, default lakehouse, write mode, the lakehouse's policy.
#[allow(clippy::too_many_arguments)]
fn lakehouse_menu(mut m: PopupMenu, w: &Weak, idx: usize, nb_fabric: &Option<NotebookFabric>, workspaces: &[(String, String)], ws_lakehouses: &Option<Vec<(String, String)>>, signed_in: bool, sail: bool, policy: &Option<(String, nbops::LakehousePolicy)>) -> PopupMenu {
    let set = |b: Option<NotebookFabric>, load: Option<String>| {
        move |v: &mut CobaltView, _: &mut Window, cx: &mut Context<CobaltView>| {
            nbops::set_fabric(&mut v.wb.state, idx, b.clone());
            if let Some(ws) = load.clone() {
                v.op(|s, c| load_workspace(s, c, &ws), cx);
            }
            cx.notify();
        }
    };
    if !signed_in {
        m = m.label("Sign in on the Fabric panel to bind a lakehouse.");
    }
    let cur_ws = nb_fabric.as_ref().map(|b| b.workspace_id.clone());
    m = m.label("Workspace").item(item(w, "None — plain local Spark", set(None, None)).checked(cur_ws.is_none()));
    for (id, name) in workspaces {
        let b = NotebookFabric { workspace_id: id.clone(), lakehouse_id: None, write_mode: nb_fabric.as_ref().map(|b| b.write_mode.clone()).unwrap_or_else(|| "sandbox".into()), preload: nb_fabric.as_ref().map(|b| b.preload).unwrap_or(false) };
        m = m.item(item(w, name.clone(), set(Some(b), Some(id.clone()))).checked(cur_ws.as_deref() == Some(id.as_str())));
    }
    if workspaces.is_empty() && signed_in {
        m = m.label("Loading workspaces…");
    }
    if let Some(b) = nb_fabric {
        m = m.separator().label("Default lakehouse");
        match ws_lakehouses {
            Some(lhs) => {
                m = m.item(item(w, "None", set(Some(NotebookFabric { lakehouse_id: None, ..b.clone() }), None)).checked(b.lakehouse_id.is_none()));
                for (name, id) in lhs {
                    m = m.item(item(w, name.clone(), set(Some(NotebookFabric { lakehouse_id: Some(id.clone()), ..b.clone() }), None)).checked(b.lakehouse_id.as_deref() == Some(id.as_str())));
                }
                if lhs.is_empty() {
                    m = m.label("No lakehouses in this workspace");
                }
            }
            None => m = m.label("Loading lakehouses…"),
        }
        m = m.separator().label("Write mode");
        for (mode, label) in [("sandbox", "Sandbox — writes go to local shallow clones"), ("readonly", "Read only — writes fail"), ("writethrough", "Write through — writes reach OneLake")].into_iter().filter(|(m, _)| !sail || *m != "sandbox") {
            m = m.item(tip_item(w, label, crate::pages::write_mode_tip(mode), set(Some(NotebookFabric { write_mode: mode.into(), ..b.clone() }), None)).checked(b.write_mode == mode));
        }
        if let Some((lh_id, p)) = policy {
            m = m.separator().label("This lakehouse, whenever a session attaches it");
            for (val, label, tip) in [
                ("", "Preload nothing", "Tables are cloned on first use (1.5–2 s each)"),
                ("last", "Preload the tables used before", "After the session starts, Cobalt clones the tables from earlier sessions (and those kept on disk) again in the background"),
                ("all", "Preload all tables", "Every table is cloned in the background right after the session starts, 32 at a time. See the progress in Lakehouse shadows."),
            ] {
                let sel = if val.is_empty() { p.preload.is_empty() || p.preload == "none" } else { p.preload == val };
                let mut np = p.clone();
                np.preload = val.into();
                let id = lh_id.clone();
                m = m.item(tip_item(w, label, tip, move |v, _, cx| {
                    let (id, np) = (id.clone(), np.clone());
                    v.op(|_, c| nbops::set_lakehouse_policy(c, &id, &np), cx);
                }).checked(sel));
            }
            let mut np = p.clone();
            np.keep_clones = !p.keep_clones;
            let id = lh_id.clone();
            m = m.item(tip_item(w, "Keep clones between sessions", "The shallow clones stay on disk when the session ends, and the next session uses them, frozen at the version they were cloned at. To clone again, use Discard in Lakehouse shadows. Applies from the next session start.", move |v, _, cx| {
                let (id, np) = (id.clone(), np.clone());
                v.op(|_, c| nbops::set_lakehouse_policy(c, &id, &np), cx);
            }).checked(p.keep_clones));
        }
        m = m.separator().item(tip_item(w, "Lakehouse pane", crate::pages::LAKEHOUSE_PANE_TIP, |v, window, cx| command(v, Command::ShowLakehouse, window, cx)));
        if !sail {
            m = m.item(item(w, "Lakehouse shadows…", |v, window, cx| command(v, Command::Shadows, window, cx)));
        }
    }
    m.max_h(px(520.)).scrollable(true)
}

/// One cell: the gutter (count, run button, run menu), the header (type, position controls), the
/// editor or the rendered Markdown, and the outputs.
fn cell(v: &mut CobaltView, idx: usize, i: usize, window: &mut Window, cx: &mut Context<CobaltView>) -> AnyElement {
    let theme = cx.theme().clone();
    let w: Weak = cx.entity().downgrade();
    let tab = v.wb.state.tabs[idx].id;
    let fmt = v.wb.state.formatter.clone();
    let grid_rows = v.wb.settings.notebooks.grid_rows.max(3) as usize;
    let row_cap = v.wb.settings.execution.row_cap.max(1000);
    let focus = page_focus(v, cx);
    let CobaltView { wb, pages_ui, setviews_ui, .. } = v;
    let t = &mut wb.state.tabs[idx];
    let nb = t.notebook.as_deref_mut().unwrap();
    let n = nb.cells.len();
    let nb_kernel = nb.kernel;
    let default_lang = nb.nb.default_language();
    let is_selected = nb.selected == i;
    let kind = nb.nb.cells[i].kind.as_str();
    let is_code = kind == "code";
    let is_md = kind == "markdown";
    let lang = nb.nb.cell_language(&nb.nb.cells[i]);
    let lang_label = lang.label().to_string();
    let cell_id = nb.cells[i].id.clone();
    let exec_count = nb.nb.cells[i].execution_count;
    let is_live = nb.cells[i].run.as_ref().map(|r| r.is_live()).unwrap_or(false);
    let queued = nb.is_queued(&cell_id);
    let has_selection = nb.cells[i].editor.cursors.has_selection();
    let is_params = nb.nb.cells[i].is_parameters();
    let pip = nb.cells[i].pip_packages.clone();
    let editing = !is_md || nb.cells[i].md_editing;
    let source = nb.nb.cells[i].source.clone();
    let collapsed = nb.cells[i].outputs_collapsed;
    let has_outputs = nb.cells[i].run.is_some() || !nb.cells[i].extra_outputs.is_empty();
    let n_out = nb.cells[i].run.as_ref().map(|r| r.result_sets.len()).unwrap_or(0) + nb.cells[i].extra_outputs.len();
    let editor = pages_ui.notebook.cells.get(&(tab, cell_id.clone())).map(|u| u.editor.clone());
    let n1 = i + 1;
    let sql_lang = lang_label == "SQL";
    let py_lang = lang_label == "PySpark";
    let _ = &default_lang;

    // ---- gutter ----
    let mut gutter = v_flex().w(px(48.)).flex_none().items_center().gap_0p5().pt_1();
    if is_code {
        let label = if is_live { "[*]".to_string() } else if queued { "[…]".to_string() } else { exec_count.map(|c| format!("[{c}]")).unwrap_or_else(|| "[ ]".into()) };
        let color = if is_live { theme.primary } else if queued { theme.warning } else { theme.muted_foreground };
        gutter = gutter.child(div().text_xs().font_family(crate::fonts::mono()).text_color(color).child(label));
        let (glyph, tip, name) = if is_live {
            (ph::STOP, "Stop", format!("stop cell {n1}"))
        } else if queued {
            (ph::HOURGLASS, "Queued — click to cancel", format!("dequeue cell {n1}"))
        } else {
            (ph::PLAY, "Run this cell (Ctrl+Enter) · Ctrl+Shift+Enter runs the selected code", format!("run cell {n1}"))
        };
        let run_btn = icon_button("cell-run", glyph, tip, name, true).on_click(cx.listener(move |v, _, _, cx| {
            if is_live {
                op(v, cx, |s, c| nbops::cancel(s, c, idx));
            } else if queued {
                nbops::dequeue(&mut v.wb.state, idx, i);
                cx.notify();
            } else {
                op(v, cx, |s, c| nbops::run_cells(s, c, idx, vec![i]));
            }
        }));
        let w2 = w.clone();
        let more = Button::new("cell-run-menu").xsmall().ghost().accessibility_label(format!("run options cell {n1}")).child(icon(ph::CARET_DOWN)).on_click(crate::kit::invoke_opens).dropdown_menu(move |mut m, _, _| {
            let w = &w2;
            m = m
                .item(item(w, "Run cell", move |v, _, cx| op(v, cx, |s, c| nbops::run_cells(s, c, idx, vec![i]))).disabled(is_live))
                .item(item(w, "Run selected code", move |v, _, cx| op(v, cx, |s, c| nbops::run_selection(s, c, idx, i))).disabled(!has_selection || is_live))
                .separator()
                .item(item(w, "Run all above this cell", move |v, _, cx| op(v, cx, |s, c| nbops::run_cells(s, c, idx, (0..i).collect()))).disabled(i == 0))
                .item(item(w, "Run this cell and all below", move |v, _, cx| op(v, cx, |s, c| nbops::run_cells(s, c, idx, (i..n).collect()))));
            if nb_kernel == NotebookKernel::Spark && py_lang {
                m = m.separator().item(
                    tip_item(w, "Parameters cell", "Fabric's convention: the cell tagged `parameters` holds `name = value` defaults. Run with parameters… on the toolbar overrides them for one run, as notebookutils.notebook.run(path, args) does.", move |v, _, cx| {
                        nbops::set_parameters(&mut v.wb.state, idx, i, !is_params);
                        cx.notify();
                    })
                    .checked(is_params)
                    .accessibility_label(format!("cell {n1} parameters")),
                );
            }
            if nb_kernel == NotebookKernel::Spark && sql_lang {
                m = m.separator().item(tip_item(w, "Open in a Spark SQL tab", "The cell's SQL in a query tab on the same lakehouse: streamed rows, plans, and exports", move |v, window, cx| {
                    op(v, cx, |s, c| cobalt_workbench::sparkq::open_from_cell(s, c, idx, i));
                    v.sync_tabs(window, cx);
                }).accessibility_label(format!("cell {n1} open in spark tab")));
            }
            if queued {
                m = m.separator().item(item(w, "Cancel queued run", move |v, _, cx| {
                    nbops::dequeue(&mut v.wb.state, idx, i);
                    cx.notify();
                }));
            }
            m
        });
        gutter = gutter.child(h_flex().child(run_btn).child(more));
    } else {
        gutter = gutter.child(div().id("cell-md-glyph").text_color(theme.muted_foreground).child(icon(ph::TEXT_AA)).tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("Markdown cell — double-click to edit").build(window, cx)));
    }

    // ---- header: type, position controls ----
    let kind_label = if is_md { "Markdown".to_string() } else if is_code { lang_label.clone() } else { "Raw".to_string() };
    let w2 = w.clone();
    let kind_btn = Button::new("cell-kind").xsmall().outline().label(kind_label.clone()).accessibility_label(format!("cell {n1} type {kind_label}")).on_click(crate::kit::invoke_opens).dropdown_menu(move |m, _, _| {
        m.item(item(&w2, "SQL", move |v, _, cx| set_language(v, idx, i, false, cx)).checked(is_code && sql_lang))
            .item(tip_item(&w2, "PySpark", "Runs on the local Spark session (the kernel button on the toolbar)", move |v, _, cx| set_language(v, idx, i, true, cx)).checked(is_code && py_lang))
            .item(item(&w2, "Markdown", move |v, _, cx| set_kind(v, idx, i, true, cx)).checked(is_md))
    });
    let mut tools = h_flex().gap_0p5().items_center();
    if is_code && has_outputs {
        tools = tools
            .child(icon_tip("cell-clear", ph::ERASER, "Clear this cell's outputs", !is_live).on_click(cx.listener(move |v, _, _, cx| {
                nbops::clear_outputs(&mut v.wb.state, idx, Some(i));
                cx.notify();
            })))
            .child(icon_tip("cell-collapse", if collapsed { ph::CARET_DOWN } else { ph::CARET_UP }, if collapsed { "Show outputs" } else { "Collapse outputs" }, true).on_click(cx.listener(move |v, _, _, cx| {
                if let Some(cs) = nb_mut(v, idx).and_then(|nb| nb.cells.get_mut(i)) {
                    cs.outputs_collapsed = !cs.outputs_collapsed;
                }
                cx.notify();
            })));
    }
    tools = tools
        .child(icon_tip("cell-insert-above", ph::ROWS_PLUS_TOP, "Insert code cell above (A)", true).on_click(cx.listener(move |v, _, _, cx| insert(v, idx, i, false, cx))))
        .child(icon_tip("cell-insert-below", ph::ROWS_PLUS_BOTTOM, "Insert code cell below (B)", true).on_click(cx.listener(move |v, _, _, cx| insert(v, idx, i + 1, false, cx))))
        .child(icon_tip("cell-up", ph::ARROW_UP, "Move up", i > 0).on_click(cx.listener(move |v, _, _, cx| {
            nbops::move_cell(&mut v.wb.state, idx, i, -1);
            cx.notify();
        })))
        .child(icon_tip("cell-down", ph::ARROW_DOWN, "Move down", i + 1 < n).on_click(cx.listener(move |v, _, _, cx| {
            nbops::move_cell(&mut v.wb.state, idx, i, 1);
            cx.notify();
        })))
        .child(icon_tip("cell-delete", ph::TRASH, "Delete cell (D D)", !is_live).on_click(cx.listener(move |v, _, _, cx| {
            pull(v, None, cx);
            nbops::delete_cell(&mut v.wb.state, idx, i);
            cx.notify();
        })));
    let header = h_flex()
        .gap_1()
        .items_center()
        .justify_between()
        .child(kind_btn)
        .child(h_flex().gap_1().items_center().when(is_params, |d| d.child(div().id("cell-params-tag").text_xs().text_color(theme.primary).child("parameters").tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("The parameters cell: Run with parameters… overrides the values assigned here.").build(window, cx)))).child(tools));

    // ---- body ----
    let mut body = v_flex().flex_1().min_w_0().gap_1().child(header);
    if editing {
        if let Some(e) = editor.clone() {
            let lines = source.split('\n').count().max(if is_md { 3 } else { 2 });
            let (hl, drop_e) = (theme.drop_target, e.clone());
            let font = crate::editkeys::font_size(&wb.settings);
            body = body.child(
                div()
                    .id(("cell-drop", n1))
                    .h(px((lines as f32 * f32::from(font) * 1.5).ceil() + 12.))
                    .border_1()
                    .border_color(theme.border)
                    .rounded_sm()
                    .child(Editor::new(&e).text_size(font).h_full().aria_label(format!("cell {n1} editor")))
                    .on_action(cx.listener(|v, a: &crate::editkeys::Ed, window, cx| crate::editkeys::run(v, a.0, window, cx)))
                    .capture_any_mouse_down(cx.listener(crate::editkeys::alt_click))
                    // a lakehouse table or Files/ path (or an object from Servers) lands at the pointer
                    .drag_over::<crate::kit::DragText>(move |s, _, _, _| s.bg(hl))
                    .on_drop(move |d: &crate::kit::DragText, window, cx| crate::editkeys::drop_text(&drop_e, d, window, cx)),
            );
        }
        if is_md {
            body = body.child(div().text_xs().text_color(theme.muted_foreground).child("Shift+Enter or Esc renders the Markdown"));
        }
    } else {
        let content: AnyElement = if source.trim().is_empty() {
            div().italic().text_color(theme.muted_foreground).child("Empty Markdown cell — double-click to edit").into_any_element()
        } else {
            TextView::markdown(SharedString::from(format!("md-{cell_id}")), source.clone()).selectable(false).into_any_element()
        };
        body = body.child(
            div()
                .id("cell-markdown")
                .role(Role::Button)
                .aria_label(format!("markdown cell {n1}"))
                .test_support()
                .min_h(px(24.))
                .px_1()
                .child(content)
                .on_click(cx.listener(move |v, e: &ClickEvent, _, cx| {
                    if let Some(nb) = nb_mut(v, idx) {
                        nb.selected = i;
                        if e.click_count() >= 2 {
                            nb.cells[i].md_editing = true;
                            nb.cells[i].editor.request_focus = true;
                        }
                    }
                    cx.notify();
                })),
        );
    }
    // `%pip install` lines the last run carried: reported here with the way in
    if is_code && !pip.is_empty() {
        body = body.child(
            h_flex()
                .gap_2()
                .pl_2()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(h_flex().id("cell-pip-list").gap_1().child(icon(ph::PACKAGE)).child(format!("pip: {}", pip.join(", "))).tooltip(|w, cx| crate::kit::tip("%pip lines don't run in the session. The packages belong to the runtime environment (Settings › Notebooks & Spark › Libraries).", w, cx)))
                .child(Button::new("cell-pip").xsmall().ghost().label("Add to runtime").accessibility_label(format!("cell {n1} add pip packages")).tooltip("Adds the packages to the runtime's Python packages and installs them into every installed engine environment.").on_click(cx.listener(move |v, _, _, cx| op(v, cx, |s, c| nbops::add_pip_packages(s, c, idx, i))))),
        );
    }
    // outputs: an indented block under the editor with a rule on the left, like a notebook's Out[]
    // area; text comes as blocks, result sets as grids or charts
    if is_code && has_outputs && !collapsed {
        let mut out = v_flex().gap_1().ml_2().pl_2().border_l_2().border_color(theme.border);
        let cs = &mut nb.cells[i];
        let cached = cs.cached;
        let extra = cs.extra_outputs.clone();
        if let Some(run) = cs.run.as_mut() {
            let state_text = match run.state {
                RunViewState::Running => Some(("Executing…", theme.muted_foreground)),
                RunViewState::Cancelling => Some(("Cancelling…", theme.muted_foreground)),
                RunViewState::Paused => Some(("Paused at the row cap", theme.warning)),
                _ => None,
            };
            if let Some((text, color)) = state_text {
                out = out.child(div().text_xs().text_color(color).child(text));
            }
            // messages: errors and PRINT output; the row counts and timing live on the grid header
            let has_grid = run.result_sets.iter().any(|s| !s.is_plan);
            let elapsed = run.messages.iter().find_map(|m| m.text.strip_prefix("Total execution time: ").map(str::to_string));
            let mut blocks: Vec<(bool, Vec<String>)> = Vec::new();
            for m in run.messages.iter().filter(|m| !m.is_batch_header) {
                if m.text.starts_with("Total execution time: ") || (has_grid && m.text.starts_with('(') && m.text.ends_with("returned)")) {
                    continue;
                }
                match blocks.last_mut() {
                    Some((err, lines)) if *err == m.is_error => lines.push(m.text.clone()),
                    _ => blocks.push((m.is_error, vec![m.text.clone()])),
                }
            }
            for (k, (is_err, lines)) in blocks.into_iter().enumerate() {
                let text = lines.join("\n");
                out = out.child(div().id(("cell-msg", k)).role(Role::Status).aria_label(text.clone()).test_support().text_xs().font_family(crate::fonts::mono()).whitespace_normal().text_color(if is_err { theme.danger } else { theme.foreground }).child(text));
            }
            if !has_grid && !run.is_live() {
                if let Some(e) = &elapsed {
                    out = out.child(h_flex().gap_1().text_xs().text_color(theme.muted_foreground).child(icon(ph::TIMER)).child(e.clone()));
                }
            }
            let n_sets = run.result_sets.len();
            let paused_set = run.paused_set;
            let sets: Vec<usize> = run.result_sets.iter().enumerate().filter(|(_, s)| !s.is_plan).map(|(k, _)| k).collect();
            for set in sets {
                let view = &mut run.result_sets[set];
                let rows = view.rs.row_count();
                let visible = view.rs.visible_count();
                let rows_label = if visible != rows { format!("{} of {} rows", fmt_count(visible as u64), fmt_count(rows as u64)) } else { format!("{} rows", fmt_count(rows as u64)) };
                let title = format!("{}{rows_label}{}", if n_sets > 1 { format!("Result {} · ", set + 1) } else { String::new() }, elapsed.as_ref().filter(|_| set + 1 == n_sets).map(|e| format!(" · {e}")).unwrap_or_default());
                let charted = view.chart.is_some();
                let not_identity = !view.rs.view_spec().is_identity();
                let ra = move |a: ResultsAction| move |v: &mut CobaltView, _: &mut Window, cx: &mut Context<CobaltView>| {
                    let a = a.clone();
                    op(v, cx, |s, c| nbops::results_action(s, c, idx, i, a));
                };
                let set_head = h_flex()
                    .id(("set-head", set))
                    .gap_1()
                    .justify_between()
                    .child(h_flex().gap_2().text_xs().text_color(theme.muted_foreground).child(div().id(("set-rows", set)).role(Role::Status).aria_label(format!("cell {n1} result {} {rows_label}", set + 1)).test_support().child(title)).when(cached, |d| d.child(div().id(("set-cached", set)).child("saved with the notebook").tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("These rows were loaded from the file. Run the cell for fresh results.").build(window, cx)))))
                    .child(
                        h_flex()
                            .gap_0p5()
                            .when(not_identity, |d| d.child(icon_tip(("set-clear-view", set), ph::FUNNEL_X, "Clear filters and sorts", true).on_click(cx.listener({
                                let f = ra(ResultsAction::ApplyView { set, spec: cobalt_results::ViewSpec::default() });
                                move |v, _, window, cx| f(v, window, cx)
                            }))))
                            .child(icon_tip(("set-save", set), ph::FLOPPY_DISK, "Save results as…", true).on_click(cx.listener({
                                let f = ra(ResultsAction::Export { set, selection_only: false });
                                move |v, _, window, cx| f(v, window, cx)
                            })))
                            .child(icon_tip(("set-copy", set), ph::COPY, "Copy with headers", true).on_click(cx.listener({
                                let f = ra(ResultsAction::Copy { set, kind: CopyKind::TsvWithHeaders });
                                move |v, _, window, cx| f(v, window, cx)
                            })))
                            .child(icon_tip(("set-excel", set), ph::MICROSOFT_EXCEL_LOGO, "Open in Excel", true).on_click(cx.listener({
                                let f = ra(ResultsAction::OpenInExcel { set, selection_only: false });
                                move |v, _, window, cx| f(v, window, cx)
                            })))
                            .child(icon_tip(("set-table", set), ph::TABLE, "Save as table…", true).on_click(cx.listener({
                                let f = ra(ResultsAction::SaveAsTable { set, selection_only: false });
                                move |v, _, window, cx| f(v, window, cx)
                            })))
                            .child(
                                icon_button(("set-chart", set), if charted { ph::TABLE } else { ph::CHART_LINE }, if charted { "Back to the grid" } else { "Chart this result (saved with the cell)" }, format!("cell {n1} chart toggle"), true).on_click(cx.listener(move |v, _, _, cx| {
                                    if let Some(view) = nb_mut(v, idx).and_then(|nb| nb.cells.get_mut(i)).and_then(|c| c.run.as_mut()).and_then(|r| r.result_sets.get_mut(set)) {
                                        if view.chart.is_some() {
                                            view.chart = None;
                                        } else {
                                            let selected: Vec<usize> = match view.grid.selection {
                                                Selection::Cols { c0, c1 } | Selection::Cells { c0, c1, .. } => (c0.min(c1)..=c0.max(c1)).collect(),
                                                _ => Vec::new(),
                                            };
                                            view.chart = Some(ChartView::new(cobalt_results::chart::default_spec(&view.rs, &selected)));
                                        }
                                    }
                                    cx.notify();
                                })),
                            )
                            .child(icon_tip(("set-popout", set), ph::ARROW_SQUARE_OUT, "Open result set in its own tab", true).on_click(cx.listener(move |v, _, window, cx| {
                                op(v, cx, |s, c| nbops::results_action(s, c, idx, i, ResultsAction::PopOut { set }));
                                v.sync_tabs(window, cx);
                            }))),
                    );
                out = out.child(set_head);
                if charted {
                    // the query tab's chart (strip, zoom, pictures) plus Keep in notebook
                    let (host, key) = (ChartHost::Cell { tab: idx, cell: i, set }, ChartKey::cell(tab, &cell_id, set));
                    out = out.child(results_chart::render_on_page(host, key, view, &fmt, &mut setviews_ui.charts, (grid_rows as f32 * 24.).max(260.), true, cx));
                } else {
                    let key = GridKey { tab, owner: cell_id.clone(), set };
                    let table = grid_for(pages_ui, key.clone(), &view.rs, &fmt, &view.grid.view.sort, view.grid.totals.is_some(), window, cx);
                    let shown_rows = visible.clamp(1, grid_rows);
                    let h = 30. + shown_rows as f32 * 26. + 14.;
                    let key2 = key.clone();
                    out = out.child(
                        div()
                            .id(("set-grid", set))
                            .h(px(h))
                            .w_full()
                            .on_action(cx.listener(move |v, _: &crate::app::CopyCells, _, cx| {
                                push_grid_cmd(&v.pages_ui, &key2, crate::grid::GridCmd::Copy(CopyKind::Tsv));
                                cx.notify();
                            }))
                            .child(crate::grid::dense(DataTable::new(&table).stripe(true).accessibility_label(format!("cell {n1} result {}", set + 1)))),
                    );
                    if let Some(tot) = &view.grid.totals {
                        let parts: Vec<String> = view.rs.columns.iter().zip(&tot.values).filter(|(_, val)| !val.is_empty()).map(|(c, val)| format!("{} {val}", c.name)).collect();
                        out = out.child(div().text_xs().child(format!("{}: {}", tot.kind.label(), parts.join("  ·  "))));
                    }
                    if let Some((row, _)) = view.grid.viewer.filter(|_| view.grid.viewer_record) {
                        out = out.child(record(view, &fmt, row, idx, i, set, cx));
                    }
                }
                if paused_set == Some(set) {
                    out = out.child(
                        h_flex()
                            .gap_2()
                            .text_xs()
                            .child(h_flex().gap_1().child(icon(ph::PAUSE_CIRCLE)).child(format!("Showing {} rows — the query is still open on the server.", fmt_count(rows as u64))))
                            .child(Button::new(("fetch-more", set)).xsmall().ghost().label(format!("Fetch {} more", fmt_count(row_cap))).on_click(cx.listener(move |v, _, _, cx| op(v, cx, |s, c| nbops::results_action(s, c, idx, i, ResultsAction::FetchMore { rows: Some(row_cap) })))))
                            .child(Button::new(("fetch-all", set)).xsmall().ghost().label("Fetch all").on_click(cx.listener(move |v, _, _, cx| op(v, cx, |s, c| nbops::results_action(s, c, idx, i, ResultsAction::FetchMore { rows: None }))))),
                    );
                }
            }
            if run.result_sets.is_empty() && !run.is_live() && run.messages.is_empty() {
                out = out.child(div().text_xs().text_color(theme.muted_foreground).child(if run.rows_affected.is_empty() { "No result sets." } else { "Command(s) completed successfully." }));
            }
        }
        for (k, o) in extra.iter().enumerate() {
            if let Some(png) = o.data().and_then(|d| d.binary("image/png")) {
                // a picture (a kept chart, matplotlib from Fabric)
                out = out.child(img(Arc::new(Image::from_bytes(ImageFormat::Png, png))).id(("cell-img", k)).max_w(px(1200.)));
            } else {
                let text = o.preview_text();
                if !text.trim().is_empty() {
                    let color = if o.is_error() { theme.danger } else { theme.foreground };
                    out = out.child(div().text_xs().font_family(crate::fonts::mono()).text_color(color).child(text.trim_end().to_string()));
                }
            }
        }
        body = body.child(out);
    } else if is_code && collapsed && n_out > 0 {
        body = body.child(h_flex().gap_1().text_xs().text_color(theme.muted_foreground).child(icon(ph::DOTS_THREE)).child(format!("{n_out} output{} hidden", if n_out == 1 { "" } else { "s" })));
    }

    let border = if is_selected { theme.primary } else { theme.border };
    let ed_for_keys = editor.clone();
    let ed_for_esc = editor.clone();
    let ed_for_alt = editor;
    h_flex()
        .id(("nbcell", i))
        .role(Role::Group)
        .aria_label(format!("cell {n1}"))
        .aria_selected(is_selected)
        .test_support()
        .items_start()
        .mx_2()
        .mb_2()
        .py_1()
        .pr_2()
        .rounded_md()
        .border_1()
        .border_color(border)
        .bg(theme.background)
        .hover(|s| s.border_color(theme.muted_foreground))
        .on_mouse_down(MouseButton::Left, cx.listener(move |v, _, window, cx| {
            if let Some(nb) = nb_mut(v, idx) {
                nb.selected = i;
            }
            // a click outside the editor puts the notebook in command mode
            if !focus.contains_focused(window, cx) {
                window.focus(&focus, cx);
            }
            cx.notify();
        }))
        // the notebook's own Enter keys, before the editor inserts a newline
        .capture_action(cx.listener(move |v, a: &Enter, window, cx| {
            let in_editor = ed_for_keys.as_ref().map(|e| e.read(cx).focus_handle(cx).is_focused(window)).unwrap_or(false);
            if !in_editor {
                return;
            }
            if a.secondary && !a.shift {
                op(v, cx, |s, c| nbops::run_cells(s, c, idx, vec![i]));
                cx.stop_propagation();
            } else if a.shift && !a.secondary {
                run_and_advance(v, idx, i, window, cx);
                cx.stop_propagation();
            }
        }))
        .capture_action(cx.listener(move |v, _: &Escape, window, cx| {
            let in_editor = ed_for_esc.as_ref().map(|e| e.read(cx).focus_handle(cx).is_focused(window)).unwrap_or(false);
            if !in_editor {
                return;
            }
            // the editor's own Escape first: close the suggestions, go back to one cursor
            if ed_for_esc.as_ref().is_some_and(|e| crate::editkeys::list_open(e, cx) || e.read(cx).selections().len() > 1) {
                return;
            }
            // Escape leaves the cell editor (command mode); a Markdown cell renders again
            pull(v, None, cx);
            if let Some(nb) = nb_mut(v, idx) {
                if nb.nb.cells[i].kind == CellKind::Markdown {
                    nb.cells[i].md_editing = false;
                }
            }
            let f = page_focus(v, cx);
            window.focus(&f, cx);
            cx.stop_propagation();
            cx.notify();
        }))
        .capture_key_down(cx.listener(move |v, ev: &KeyDownEvent, window, cx| {
            let k = &ev.keystroke;
            if k.key != "enter" || !k.modifiers.alt || k.modifiers.control || k.modifiers.shift {
                return;
            }
            let in_editor = ed_for_alt.as_ref().map(|e| e.read(cx).focus_handle(cx).is_focused(window)).unwrap_or(false);
            if in_editor {
                run_and_insert(v, idx, i, cx);
                cx.stop_propagation();
            }
        }))
        .child(gutter)
        .child(body)
        .into_any_element()
}

/// One row as a record under the grid (context menu › View row as record).
fn record(view: &cobalt_workbench::state::ResultSetView, fmt: &cobalt_results::CellFormatter, row: usize, idx: usize, i: usize, set: usize, cx: &mut Context<CobaltView>) -> AnyElement {
    let theme = cx.theme().clone();
    let lines: Vec<(String, String)> = view.rs.columns.iter().enumerate().map(|(c, col)| (col.name.clone(), view.rs.cell_text(row, c, fmt).to_string())).collect();
    v_flex()
        .id(("record", set))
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
                .child(Button::new(("close-record", set)).xsmall().ghost().label("Close").on_click(cx.listener(move |v, _, _, cx| {
                    if let Some(view) = nb_mut(v, idx).and_then(|nb| nb.cells.get_mut(i)).and_then(|c| c.run.as_mut()).and_then(|r| r.result_sets.get_mut(set)) {
                        view.grid.viewer = None;
                        view.grid.viewer_record = false;
                    }
                    cx.notify();
                }))),
        )
        .children(lines.into_iter().map(|(name, value)| h_flex().gap_3().child(div().w(px(180.)).text_color(theme.muted_foreground).child(name)).child(div().flex_1().child(value))))
        .into_any_element()
}

impl NbUi {
    pub(super) fn editors(&self) -> Vec<(Entity<EditorState>, bool)> {
        self.cells.values().map(|c| (c.editor.clone(), c.lang == "markdown")).collect()
    }

    /// The cell with the keyboard, else the selected one; never a rendered Markdown cell's editor.
    pub(super) fn target(&self, t: &EditorTab, window: &Window, cx: &App) -> Option<Target> {
        let nb = t.notebook.as_deref()?;
        let kql = t.syntax() == cobalt_workbench::editor_text::Syntax::Kql;
        let shown = |i: usize| {
            let c = nb.cells.get(i)?;
            if nb.nb.cells.get(i)?.kind == CellKind::Markdown && !c.md_editing {
                return None;
            }
            let ui = self.cells.get(&(t.id, c.id.clone()))?;
            Some(Target { key: EditorKey { tab: t.id, cell: Some(c.id.clone()) }, editor: ui.editor.clone(), lang: if kql && ui.lang == "sql" { "kql" } else { ui.lang } })
        };
        (0..nb.cells.len()).filter_map(shown).find(|x| x.editor.read(cx).focus_handle(cx).is_focused(window)).or_else(|| shown(nb.selected))
    }
}
