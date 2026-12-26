//! `CobaltView`: the window. Owns the [`Workbench`], runs its tick when a background task wakes
//! the window, keeps one editor and one grid per query tab in step with the workbench state, and
//! draws the shell: Servers tree, tab strip, editor, toolbar, results, status bar, dialogs.

use crate::grid::{Grid, GridCmd, Queue};
use crate::host::Wake;

use cobalt_workbench::actions::{ResultsAction, TreeAction};
use cobalt_workbench::ops;
use cobalt_workbench::state::{fmt_count, ConnState, Dialog, ResultsTab, RunMode, RunViewState, ToastKind};
use cobalt_core::TabId;
use cobalt_workbench::commands::Command;
use cobalt_workbench::dispatch::Dispatched;
use crate::keymap::Cmd;
use cobalt_workbench::workbench::Workbench;
use futures_channel::mpsc::UnboundedReceiver;
use futures_util::StreamExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    h_flex,
    input::{Editor, EditorState, Input, InputState},
    table::{DataTable, TableSelection, TableState},
    v_flex, ActiveTheme as _, Disableable as _, Sizable as _,
};
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

actions!(cobalt, [CopyCells]);

/// Keys the window binds itself (the command keys are in `keymap`).
pub fn bind_keys(cx: &mut App, settings: &cobalt_core::Settings) {
    crate::keymap::bind(cx, settings);
    crate::editkeys::bind(cx);
    cx.bind_keys([KeyBinding::new("ctrl-c", CopyCells, Some("DataTable"))]);
}

/// The widgets of one query tab.
pub(crate) struct TabUi {
    pub(crate) editor: Entity<EditorState>,
    /// The statement band and the batch times.
    pub(crate) marks: crate::marks::Marks,
    /// The editor's selections (UTF-8 byte ranges) last copied into the state's cursors.
    pub(crate) synced_sels: Vec<(std::ops::Range<usize>, bool)>,
    /// The text last written into the editor from the state (or read back from it).
    pub(crate) synced: String,
    pub(crate) grid: Entity<TableState<Grid>>,
    /// The grid's requests (sort, copy, save, totals), drained each frame.
    pub(crate) queue: Queue,
    /// The result set (index into `run.result_sets`) the grid shows.
    pub(crate) shown: Option<usize>,
    /// What the grid last refreshed for (set, rows, sort, totals, column look).
    refreshed: Option<GridKey>,
    /// The stacked and canvas layouts: a plain table for each other visible set, by set index.
    pub(crate) others: HashMap<usize, OtherGrid>,
}

/// A table showing a result set other than the active one (stacked and canvas layouts).
pub(crate) struct OtherGrid {
    pub(crate) grid: Entity<TableState<Grid>>,
    queue: Queue,
    refreshed: Option<GridKey>,
}

/// When any of these change, the table rebuilds its columns and row count.
#[derive(Clone, PartialEq)]
struct GridKey {
    rs: usize,
    generation: u64,
    rows: usize,
    sort: String,
    totals: bool,
    look: (bool, usize, usize),
}

impl GridKey {
    fn of(g: &Grid, s: &cobalt_workbench::state::ResultSetView) -> Self {
        GridKey {
            rs: Arc::as_ptr(&s.rs) as *const () as usize,
            generation: s.rs.generation(),
            rows: s.rs.visible_count(),
            sort: format!("{:?}", s.grid.view.sort),
            totals: s.grid.totals.is_some(),
            look: (g.look.gutter, g.look.frozen, g.look.widths.len()),
        }
    }
}

/// Show set `s` in table `grid`, refreshing the table only when what it shows changed.
/// The GPUI editor's selections (UTF-8 byte ranges, the active one first) as the workbench's
/// cursor set (characters).
pub(crate) fn cursors_of(text: &str, sels: &[(std::ops::Range<usize>, bool)]) -> cobalt_workbench::editor_core::Cursors {
    use cobalt_workbench::editor_core::{Cursors, Sel};
    use cobalt_workbench::editor_text::byte_to_char;
    let sels: Vec<Sel> = sels
        .iter()
        .map(|(r, reversed)| {
            let (a, b) = (byte_to_char(text, r.start), byte_to_char(text, r.end));
            if *reversed { Sel::range(b, a) } else { Sel::range(a, b) }
        })
        .collect();
    let mut c = Cursors { sels, primary: 0 };
    c.normalize();
    c
}

/// The workbench's cursor set as the GPUI editor's selections, the primary first.
fn selections_of(text: &str, c: &cobalt_workbench::editor_core::Cursors) -> Vec<(std::ops::Range<usize>, bool)> {
    use cobalt_workbench::editor_text::char_to_byte;
    let one = |s: &cobalt_workbench::editor_core::Sel| (char_to_byte(text, s.min())..char_to_byte(text, s.max()), !s.is_empty() && !s.is_forward());
    let p = c.primary.min(c.sels.len().saturating_sub(1));
    c.sels.get(p).map(one).into_iter().chain(c.sels.iter().enumerate().filter(|(i, _)| *i != p).map(|(_, s)| one(s))).collect()
}

/// Turn an editor's text from `old` into `text` as one undoable replacement of the span that
/// changed, and set its cursors.
pub(crate) fn put_edit(e: &mut EditorState, old: &str, text: &str, cursors: &cobalt_workbench::editor_core::Cursors, window: &mut Window, cx: &mut Context<EditorState>) {
    change_text(e, old, text, cursors, window, cx);
    e.focus(window, cx);
}

/// [`put_edit`] for a change that didn't start in the editor: the focus stays where it is.
fn change_text(e: &mut EditorState, old: &str, text: &str, cursors: &cobalt_workbench::editor_core::Cursors, window: &mut Window, cx: &mut Context<EditorState>) {
    if text != old {
        let (pre, suf) = changed_span(old, text);
        e.set_selected_range(pre..old.len() - suf, cx);
        e.replace(text[pre..text.len() - suf].to_string(), window, cx);
    }
    e.set_selections(selections_of(text, cursors), cx);
}

/// The bytes `old` and `new` share at the start and at the end (on char boundaries, not
/// overlapping): replacing `old[pre..old.len() - suf]` with `new[pre..new.len() - suf]` turns one
/// into the other.
fn changed_span(old: &str, new: &str) -> (usize, usize) {
    let pre = old.char_indices().zip(new.chars()).find(|((_, a), b)| a != b).map(|((i, _), _)| i).unwrap_or(old.len().min(new.len()));
    let room = old.len().min(new.len()) - pre;
    let mut suf = 0;
    for (a, b) in old[pre..].chars().rev().zip(new[pre..].chars().rev()) {
        if a != b || suf + a.len_utf8() > room {
            break;
        }
        suf += a.len_utf8();
    }
    (pre, suf)
}

fn show_set(grid: &Entity<TableState<Grid>>, s: Option<&cobalt_workbench::state::ResultSetView>, fmt: &cobalt_results::CellFormatter, last: &mut Option<GridKey>, cx: &mut App) {
    grid.update(cx, |g, cx| {
        let key = match s {
            Some(s) => {
                g.delegate_mut().set(&s.rs, fmt, &s.grid.view.sort, s.grid.totals.is_some());
                Some(GridKey::of(g.delegate(), s))
            }
            None => {
                g.delegate_mut().clear();
                None
            }
        };
        if key != *last {
            *last = key;
            g.refresh(cx);
        }
    });
}

/// The data sets shown side by side or one under another, and how many across
/// (`None`: the tabs layout, one set at a time).
fn tiled_sets(run: &cobalt_workbench::state::RunView) -> Option<(Vec<usize>, usize)> {
    use cobalt_sql::directives::Layout;
    let data: Vec<usize> = run.result_sets.iter().enumerate().filter(|(_, s)| !s.is_plan).map(|(i, _)| i).collect();
    if let Some(m) = run.maximized.filter(|m| data.contains(m)) {
        return Some((vec![m], 1));
    }
    if data.len() < 2 {
        return None;
    }
    match run.layout {
        Layout::Tabs => None,
        Layout::Stacked => Some((data, 1)),
        Layout::Canvas { columns } => {
            let n = data.len();
            Some((data, columns.clamp(1, n)))
        }
    }
}

/// How a run stands, in a word.
pub(crate) fn state_word(s: RunViewState) -> &'static str {
    match s {
        RunViewState::Running => "Running",
        RunViewState::Paused => "Paused",
        RunViewState::Cancelling => "Cancelling",
        RunViewState::Done => "Completed",
        RunViewState::Failed => "Failed",
        RunViewState::Cancelled => "Cancelled",
    }
}

struct Toast {
    kind: ToastKind,
    text: SharedString,
    until: Instant,
}

#[allow(dead_code)] // the module states fill in as the port lands
pub struct CobaltView {
    pub(crate) wb: Workbench,
    pub(crate) tabs: HashMap<TabId, TabUi>,
    toasts: Vec<Toast>,
    pub(crate) focus: FocusHandle,
    password: Entity<InputState>,
    /// The dialog the password box was last filled for (so it is cleared once per prompt).
    password_for: Option<cobalt_core::ProfileId>,
    /// The connection picker: its keyboard focus, the highlighted row, and the tab it opened for.
    choose_focus: FocusHandle,
    choose_ix: usize,
    choose_for: Option<usize>,
    /// What has been typed into the picker to narrow it, and its list's scroll.
    choose_filter: String,
    choose_scroll: ScrollHandle,
    /// Each group's tab strip scroll, the tab it last scrolled into view, and how many more
    /// frames to scroll it (a new tab's width is only known after it has been laid out).
    strip_scroll: HashMap<cobalt_workbench::layout::GroupId, (ScrollHandle, Option<TabId>, u8)>,
    /// Each tab's editor toolbar fit: how much it drops (labels, then tools into ⋯) so a narrow
    /// group still gets one row, measured at every paint.
    toolbar_fit: HashMap<TabId, std::rc::Rc<std::cell::RefCell<ToolbarFit>>>,
    /// While a toolbar renders: what it drops and what that saves.
    toolbar_build: std::cell::RefCell<ToolbarBuild>,
    /// A dialog was open at the last pump (its closing hands the keyboard back).
    dialog_was_open: bool,
    /// The next timed wake already scheduled (coalesces `request_repaint_after`).
    next_wake: Option<Instant>,
    // each module's widget state
    pub(crate) servers_ui: crate::servers::State,
    pub(crate) panes_ui: crate::panes::State,
    pub(crate) dialogs_ui: crate::dialogs::State,
    pub(crate) overlays_ui: crate::overlays::State,
    pub(crate) edit_keys: crate::editkeys::State,
    pub(crate) pages_ui: crate::pages::State,
    pub(crate) setviews_ui: crate::setviews::State,
    pub(crate) grid_ui: crate::grid::State,
    pub(crate) tabbody_ui: crate::tabbody::State,
    pub(crate) completion_ui: crate::completion::State,
    pub(crate) fonts_ui: crate::fonts::State,
    pub(crate) plan_ui: crate::plan::State,
    pub(crate) popouts: crate::popout::State,
    pub(crate) messages_ui: crate::messages::State,
    /// Files dropped on the window since the last pump.
    dropped: Vec<std::path::PathBuf>,
    /// Files held over the window, and the lines that say what dropping them does.
    hovering: Option<(Vec<std::path::PathBuf>, Vec<(String, String, bool)>)>,
}

impl CobaltView {
    pub fn new(mut wb: Workbench, wakes: UnboundedReceiver<Wake>, startup: Vec<(ToastKind, String)>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        wb.state.sidebar_visible = true;
        let password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let mut view = Self {
            wb,
            plan_ui: Default::default(),
            popouts: Default::default(),
            messages_ui: Default::default(),
            tabs: HashMap::new(),
            toasts: Vec::new(),
            focus: cx.focus_handle(),
            password,
            password_for: None,
            choose_focus: cx.focus_handle(),
            choose_ix: 0,
            choose_for: None,
            choose_filter: String::new(),
            choose_scroll: ScrollHandle::new(),
            strip_scroll: HashMap::new(),
            toolbar_fit: HashMap::new(),
            toolbar_build: std::cell::RefCell::new(ToolbarBuild::default()),
            dialog_was_open: false,
            next_wake: None,
            servers_ui: crate::servers::State::new(window, cx),
            panes_ui: Default::default(),
            dialogs_ui: Default::default(),
            overlays_ui: Default::default(),
            edit_keys: Default::default(),
            pages_ui: Default::default(),
            setviews_ui: Default::default(),
            grid_ui: Default::default(),
            tabbody_ui: Default::default(),
            completion_ui: Default::default(),
            fonts_ui: Default::default(),
            dropped: Vec::new(),
            hovering: None,
        };
        crate::fonts::watch_missing(&mut view, cx);
        view.listen(wakes, window, cx);
        view.add_toasts(startup);
        view.sync_tabs(window, cx);
        view.focus.focus(window, cx);
        view
    }

    /// Receive wakes from background tasks: tick the workbench and redraw.
    /// The window's foreground task: every wake runs the pump, so sessions, timers and agent
    /// verbs make progress even when no frame is painted (a locked or minimized window).
    fn listen(&mut self, mut wakes: UnboundedReceiver<Wake>, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            while let Some(first) = wakes.next().await {
                let mut copies = Vec::new();
                let mut after: Option<Duration> = None;
                let mut now = false;
                let mut handle = |w: Wake| match w {
                    Wake::Repaint => now = true,
                    Wake::After(d) => after = Some(after.map(|a| a.min(d)).unwrap_or(d)),
                    Wake::Copy(t) => copies.push(t),
                };
                handle(first);
                // coalesce whatever else is queued into one tick
                while let Ok(w) = wakes.try_recv() {
                    handle(w);
                }
                // not `update_in`: that is the window that drew last, which can be a pop-out, and
                // the pump makes editors and closes the window for an update
                let ok = cx
                    .update(|window, cx| {
                        this.update(cx, |v, cx| {
                            for t in copies.drain(..) {
                                cx.write_to_clipboard(ClipboardItem::new_string(t));
                            }
                            if let Some(d) = after {
                                v.schedule_wake(d, cx);
                            }
                            // The pump itself asks for timed wakes (a dashboard's clock), so running it
                            // for one would ask again at once and never let the window go.
                            if now {
                                v.pump(window, cx);
                                cx.notify();
                            }
                        })
                    })
                    .is_ok_and(|r| r.is_ok());
                if !ok {
                    break;
                }
            }
        })
        .detach();
    }

    pub(crate) fn schedule_wake(&mut self, d: Duration, cx: &mut Context<Self>) {
        let due = Instant::now() + d;
        if self.next_wake.map(|w| w <= due && w > Instant::now()).unwrap_or(false) {
            return;
        }
        self.next_wake = Some(due);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(d).await;
            let _ = this.update(cx, |v, _| {
                v.next_wake = None;
                // through the wake channel, so the pump runs even without a frame
                v.wb.host.request_repaint();
            });
        })
        .detach();
    }

    /// One frame of workbench logic, then the widgets follow the state.
    pub(crate) fn pump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pull_editors(cx);
        for i in crate::popout::with_grids(self) {
            self.drain_grid(i, cx);
        }
        let dropped = std::mem::take(&mut self.dropped);
        let tick = self.wb.tick(&dropped);
        self.add_toasts(tick.toasts);
        // closing for an update: shut down as the window's close button does (save the tabs and
        // the window, stop the sessions, start the downloaded installer), then close
        if tick.close {
            crate::save_window(&self.wb.store, "window", window);
            self.shutdown(cx);
            window.remove_window();
        }
        if tick.raise_window {
            window.activate_window();
        }
        if tick.fonts_reload {
            self.fonts_ui.reload = true;
        }
        let (_, toasts) = self.wb.apply_settings_patches();
        self.add_toasts(toasts);
        crate::logs::set_level(&self.wb.settings.advanced.log_level);
        let at_end = self.wb.settings.appearance.new_tab_at_end;
        cobalt_workbench::layout::sync_layout(&mut self.wb.state, at_end);
        // commands queued by widgets that could not run them in place
        for c in std::mem::take(&mut self.wb.state.pending_commands) {
            self.command(c, window, cx);
        }
        self.finish_kernel_restart(cx);
        for i in 0..self.wb.state.tabs.len() {
            if self.wb.state.tabs[i].local.as_ref().is_some_and(|l| l.diff.is_some()) {
                cobalt_workbench::localq::update_diff_counts(&mut self.wb.state, i);
            }
        }
        self.sync_tabs(window, cx);
        // a dialog that closed leaves the keyboard on a handle nothing draws: give it to the editor
        let dialog_open = !matches!(self.wb.state.dialog, Dialog::None);
        if self.dialog_was_open && !dialog_open {
            if self.wb.state.active().is_some() {
                self.focus_editor(window, cx);
            } else {
                window.focus(&self.focus, cx);
            }
        }
        if dialog_open && !self.dialog_was_open {
            crate::completion::dismiss(self, cx);
        }
        self.dialog_was_open = dialog_open;
        // an operation asked for the query editor's keyboard focus (a new tab, a file opened)
        if let Some(t) = self.wb.state.active_tab.and_then(|i| self.wb.state.tabs.get_mut(i)) {
            if !(t.is_notebook() || t.is_explore() || t.is_dashboard()) && t.editor.request_focus && self.tabs.contains_key(&t.id) {
                t.editor.request_focus = false;
                self.focus_editor(window, cx);
            }
        }
        crate::pages::follow_front(self, window, cx);
        crate::completion::refresh(self, cx);
        crate::editkeys::watch_typing(self, cx);
        crate::dialogs::watch_alt_keys(self, window, cx);
        crate::popout::follow(self, window, cx);
        if self.wb.is_live() {
            self.schedule_wake(Duration::from_millis(100), cx);
        }
        let now = Instant::now();
        self.toasts.retain(|t| t.until > now);
        if let Some(next) = self.toasts.iter().map(|t| t.until).min() {
            self.schedule_wake(next.saturating_duration_since(now) + Duration::from_millis(20), cx);
        }
    }

    /// A Spark restart finishes once the old session is gone; it rebinds to the active notebook.
    fn finish_kernel_restart(&mut self, cx: &mut Context<Self>) {
        use cobalt_workbench::kernel::{KernelState, StartError};
        let s = &self.wb.state;
        if !s.kernel_restart_pending || !matches!(s.kernel.state, KernelState::Stopped | KernelState::Failed(_)) || s.kernel.busy.is_some() {
            return;
        }
        self.wb.state.kernel_restart_pending = false;
        let active_nb = self.wb.state.active_tab.filter(|i| {
            let t = &self.wb.state.tabs[*i];
            t.spark.is_some() || t.notebook.as_deref().map(|nb| nb.kernel == cobalt_workbench::state::NotebookKernel::Spark).unwrap_or(false)
        });
        self.op(
            |state, c| {
                if let Some(i) = active_nb {
                    let _ = cobalt_workbench::notebook::ensure_session(state, c, i);
                } else if let Err(StartError::NotProvisioned) = cobalt_workbench::kernel::start(&mut state.kernel, c.settings, c.paths, c.host, None) {
                    c.toast(ToastKind::Warning, cobalt_workbench::kernel::not_installed_text(c.settings));
                }
            },
            cx,
        );
    }

    pub(crate) fn add_toasts(&mut self, list: Vec<(ToastKind, String)>) {
        if list.is_empty() {
            return;
        }
        self.wb.note_toasts(&list);
        for (kind, text) in list {
            let secs = if kind == ToastKind::Error { 9 } else { 4 };
            self.toasts.push(Toast { kind, text: text.into(), until: Instant::now() + Duration::from_secs(secs) });
        }
    }

    /// Run an op with the state and a `Ctx`; its toasts are shown.
    pub(crate) fn op<R>(&mut self, f: impl FnOnce(&mut cobalt_workbench::state::AppState, &ops::Ctx) -> R, cx: &mut Context<Self>) -> R {
        self.pull_editors(cx);
        let (r, toasts) = self.wb.with_cx(f);
        self.add_toasts(toasts);
        cx.notify();
        r
    }

    /// Editor text and selections into the state: the workbench runs, saves and snapshots from
    /// `tab.text`, and runs the selection (or the statement at the caret) from `tab.editor`.
    pub(crate) fn pull_editors(&mut self, cx: &mut Context<Self>) {
        for t in self.wb.state.tabs.iter_mut() {
            if let Some(ui) = self.tabs.get_mut(&t.id) {
                let e = ui.editor.read(cx);
                let text = e.value().to_string();
                let sels = e.selections();
                let changed = text != ui.synced;
                if changed {
                    ui.synced = text.clone();
                    t.text = text;
                } else if sels == ui.synced_sels {
                    continue;
                }
                t.editor.cursors = cursors_of(&t.text, &sels);
                ui.synced_sels = sels;
                let p = t.editor.cursors.primary();
                t.editor.cursor = p.head;
                t.editor.selection = (!p.is_empty()).then_some((p.min(), p.max()));
                let (line, col) = cobalt_workbench::editor_text::line_col(&t.text, cobalt_workbench::editor_text::char_to_byte(&t.text, p.head));
                t.editor.line = line;
                t.editor.col = col;
                t.editor.line_count = t.text.matches('\n').count() + 1;
            }
        }
        crate::pages::pull_cells(self, cx);
    }

    /// Run an edit of the workbench's editor model (text plus cursor set, in characters) on the
    /// editor in use (`editkeys::target`: a query editor or a notebook cell): the change goes in as one undoable replacement of the span that
    /// changed (the view keeps its scroll), and the resulting cursors come back.
    pub(crate) fn edit_active(&mut self, window: &mut Window, cx: &mut Context<Self>, f: impl FnOnce(&mut String, &mut cobalt_workbench::editor_core::Cursors)) {
        let Some(on) = crate::editkeys::target(self, window, cx) else { return };
        on.editor.update(cx, |e, cx| {
            let old = e.value().to_string();
            let mut text = old.clone();
            let mut cursors = cursors_of(&old, &e.selections());
            f(&mut text, &mut cursors);
            put_edit(e, &old, &text, &cursors, window, cx);
        });
        self.pull_editors(cx);
        cx.notify();
    }

    /// One editor and grid per tab; state text changed elsewhere goes into the editor; the grid
    /// shows the active result set.
    pub(crate) fn sync_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<TabId> = self.wb.state.tabs.iter().map(|t| t.id).collect();
        self.tabs.retain(|id, _| ids.contains(id));
        let fmt = self.wb.state.formatter.clone();
        let editor_settings = self.wb.settings.editor.clone();
        let mut fresh: Vec<TabId> = Vec::new();
        for t in self.wb.state.tabs.iter_mut() {
            let undoable = std::mem::take(&mut t.editor.undoable);
            let ui = self.tabs.entry(t.id).or_insert_with(|| {
                fresh.push(t.id);
                let text = t.text.clone();
                let editor = cx.new(|cx| crate::editkeys::configure(EditorState::new(window, cx).language("sql").line_number(true), &editor_settings, editor_settings.word_wrap).default_value(text.clone()));
                let g = Grid::default();
                let queue = g.queue.clone();
                let grid = cx.new(|cx| TableState::new(g, window, cx).cell_selectable(true).sortable(true));
                let marks = crate::marks::attach(&editor, cx);
                TabUi { editor, marks, synced: text, synced_sels: Vec::new(), grid, queue, shown: None, refreshed: None, others: HashMap::new() }
            });
            if t.text != ui.synced {
                ui.synced = t.text.clone();
                let text = t.text.clone();
                let cursors = &t.editor.cursors;
                ui.editor.update(cx, |e, cx| {
                    if undoable {
                        let old = e.value().to_string();
                        change_text(e, &old, &text, cursors, window, cx);
                    } else {
                        e.set_value(text, window, cx);
                    }
                });
            }
            ui.shown = t.run.as_ref().and_then(shown_set);
            let set = t.run.as_ref().zip(ui.shown).map(|(r, i)| &r.result_sets[i]);
            show_set(&ui.grid, set, &fmt, &mut ui.refreshed, cx);
            // the other visible sets of a stacked or canvas layout
            let others: Vec<usize> = t.run.as_ref().and_then(tiled_sets).map(|(sets, _)| sets.into_iter().filter(|s| Some(*s) != ui.shown).collect()).unwrap_or_default();
            ui.others.retain(|k, _| others.contains(k));
            for set in others {
                let o = ui.others.entry(set).or_insert_with(|| {
                    let g = Grid::default();
                    let queue = g.queue.clone();
                    let grid = cx.new(|cx| TableState::new(g, window, cx).cell_selectable(true).sortable(true));
                    OtherGrid { grid, queue, refreshed: None }
                });
                let s = t.run.as_ref().and_then(|r| r.result_sets.get(set));
                show_set(&o.grid, s, &fmt, &mut o.refreshed, cx);
            }
        }
        for id in fresh {
            if let Some(editor) = self.tabs.get(&id).map(|u| u.editor.clone()) {
                crate::completion::attach(&mut self.completion_ui, crate::editkeys::EditorKey::tab(id), &editor, cx);
                // a restored tab's caret
                if let Some(t) = self.wb.state.tabs.iter().find(|t| t.id == id).filter(|t| t.editor.cursor > 0) {
                    let b = cobalt_workbench::editor_text::char_to_byte(&t.text, t.editor.cursor);
                    editor.update(cx, |e, cx| e.set_selected_range(b..b, cx));
                }
            }
        }
        self.apply_pending_edits(window, cx);
    }

    /// Edits the workbench asks of an editor (set text, replace a range, move the caret, select):
    /// applied through the editor so they are undoable; the state's text follows.
    fn apply_pending_edits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use cobalt_workbench::state::PendingEdit;
        let active = self.wb.state.active().map(|t| t.id);
        for t in self.wb.state.tabs.iter_mut() {
            let Some(edit) = t.editor.pending_edit.take() else { continue };
            // a notebook's own text is hidden: an insert (a name from a tree) goes to the selected cell
            if t.is_notebook() {
                if let (PendingEdit::Replace { text, .. }, Some(on)) = (edit, self.pages_ui.cell_target(t, window, cx)) {
                    on.editor.update(cx, |e, cx| {
                        e.insert(text, window, cx);
                        e.focus(window, cx);
                    });
                }
                continue;
            }
            let Some(ui) = self.tabs.get_mut(&t.id) else { continue };
            // the state's positions are characters; the editor's are UTF-8 bytes
            let byte_at = |text: &str, c: usize| text.char_indices().nth(c).map(|(b, _)| b).unwrap_or(text.len());
            let focus = active == Some(t.id);
            ui.editor.update(cx, |e, cx| {
                match edit {
                    PendingEdit::SetCursor(c) => {
                        let b = byte_at(&e.value(), c);
                        e.set_selected_range(b..b, cx);
                    }
                    PendingEdit::Select(a, b) => {
                        let v = e.value();
                        let (a, b) = (byte_at(&v, a), byte_at(&v, b));
                        e.set_selected_range(a.min(b)..a.max(b), cx);
                    }
                    PendingEdit::Replace { start, end, text, cursor_after } => {
                        let len = e.value().len();
                        let start = start.min(len);
                        let end = end.clamp(start, len);
                        e.set_selected_range(start..end, cx);
                        e.replace(text.clone(), window, cx);
                        let after = match cursor_after {
                            Some(c) => byte_at(&e.value(), c),
                            None => start + text.len(),
                        };
                        e.set_selected_range(after..after, cx);
                    }
                    PendingEdit::SetText { text, cursor } => {
                        e.replace_all(text.clone(), window, cx);
                        let b = byte_at(&text, cursor);
                        e.set_selected_range(b..b, cx);
                    }
                }
                if focus {
                    e.focus(window, cx);
                }
            });
            let text = ui.editor.read(cx).value().to_string();
            ui.synced = text.clone();
            t.text = text;
        }
    }

    /// Whether tab `i`'s grids asked for something that `drain_grid` has not done yet.
    pub(crate) fn grid_waits(&self, i: usize) -> bool {
        self.tabs.get(&self.wb.state.tabs[i].id).is_some_and(|ui| !ui.queue.borrow().is_empty() || ui.others.values().any(|o| !o.queue.borrow().is_empty()))
    }

    /// Tab `i`'s grid requests, as results actions on the set it shows.
    pub(crate) fn drain_grid(&mut self, i: usize, cx: &mut Context<Self>) {
        let id = self.wb.state.tabs[i].id;
        let Some(ui) = self.tabs.get(&id) else { return };
        // a table of another set was used: that set becomes the active one
        let mut other: Vec<(usize, Vec<GridCmd>, TableSelection)> = Vec::new();
        for (set, o) in &ui.others {
            let cmds: Vec<GridCmd> = o.queue.borrow_mut().drain(..).collect();
            if !cmds.is_empty() {
                other.push((*set, cmds, o.grid.read(cx).selection()));
            }
        }
        let cmds: Vec<GridCmd> = ui.queue.borrow_mut().drain(..).collect();
        let main = ui.shown.filter(|_| !cmds.is_empty()).map(|set| (set, cmds, ui.grid.read(cx).selection()));
        for (set, cmds, selection) in other {
            if let Some(r) = self.wb.state.tabs[i].run.as_mut() {
                r.active_set = Some(set);
            }
            crate::grid::apply(self, i, set, cmds, selection, cx);
        }
        if let Some((set, cmds, selection)) = main {
            crate::grid::apply(self, i, set, cmds, selection, cx);
        }
    }

    pub(crate) fn active_index(&self) -> Option<usize> {
        self.wb.state.active_tab.filter(|i| *i < self.wb.state.tabs.len())
    }

    pub(crate) fn run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.active_index() else { return };
        let t = &self.wb.state.tabs[i];
        let connected = t.conn.is_connected();
        let has_profile = t.profile.is_some();
        // a dashboard has no connection of its own: its tiles do
        if t.is_dashboard() {
            self.op(|s, c| cobalt_workbench::dashboard::refresh_all(s, c, i), cx);
            return;
        }
        // notebooks and Explore run through the workbench, which connects what they need
        if t.is_notebook() || t.is_explore() {
            self.op(|s, c| ops::run(s, c, i, RunMode::All), cx);
            cx.notify();
            return;
        }
        if connected {
            self.op(|s, c| ops::run(s, c, i, RunMode::All), cx);
        } else if has_profile {
            // connect, then run (the workbench runs `pending_run` once connected)
            self.op(
                |s, c| {
                    let t = &mut s.tabs[i];
                    t.pending_run = Some(RunMode::All);
                    let (p, tab, db) = (t.profile.clone().unwrap(), t.id, t.reconnect_database());
                    ops::begin_connect(s, c, p, cobalt_workbench::state::ConnectPurpose::Tab { tab, database: db });
                },
                cx,
            );
        } else {
            self.wb.state.tabs[i].pending_run = Some(RunMode::All);
            self.wb.state.dialog = Dialog::ChangeConnection { tab_index: i };
        }
        self.sync_tabs(window, cx);
        cx.notify();
    }

    pub(crate) fn focus_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // a notebook, Explore or dashboard tab has no query editor: focus the page
        if self.wb.state.active().is_some_and(|t| t.is_notebook() || t.is_explore() || t.is_dashboard()) {
            crate::pages::focus(self, window, cx);
            return;
        }
        if let Some(id) = self.wb.state.active().map(|t| t.id) {
            if let Some(ui) = self.tabs.get(&id) {
                ui.editor.update(cx, |e, cx| e.focus(window, cx));
            }
        }
    }

    pub(crate) fn close_tab(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.op(|s, c| ops::close_tab(s, c, ix, false), cx);
        if self.wb.state.tabs.is_empty() {
            self.wb.state.new_tab();
        }
        self.sync_tabs(window, cx);
    }

    pub(crate) fn tree_actions(&mut self, actions: Vec<TreeAction>, window: &mut Window, cx: &mut Context<Self>) {
        for a in actions {
            self.op(|s, c| ops::tree_action(s, c, a), cx);
        }
        self.sync_tabs(window, cx);
    }

    // ---- drawing ----

    /// The activity strip (Servers, Local, Fabric, Lakehouse, Files, History; Settings at the
    /// bottom) and the sidebar pane it shows.
    fn render_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        use crate::kit::{icon, ph};
        use cobalt_workbench::state::SidebarView;
        let theme = cx.theme().clone();
        let items = [
            (SidebarView::Servers, ph::HARD_DRIVES, "Servers (Ctrl+Shift+E)"),
            (SidebarView::Local, ph::LIGHTNING, "Local tables: results, files, scratch tables, and lakehouse tables in the in-process engine (Ctrl+Shift+L)"),
            (SidebarView::Fabric, ph::CUBE, "Fabric (Ctrl+Shift+B)"),
            (SidebarView::Lakehouse, ph::DROP, "Lakehouse: tables and Files of the active notebook's lakehouse"),
            (SidebarView::Files, ph::FOLDER_OPEN, "Files"),
            (SidebarView::History, ph::CLOCK_COUNTER_CLOCKWISE, "History (Ctrl+Shift+Y)"),
        ];
        let visible = self.wb.state.sidebar_visible;
        let current = self.wb.state.sidebar_view;
        let strip = v_flex()
            .w(px(44.))
            .h_full()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.border)
            .py_1()
            .children(items.into_iter().map(|(view, glyph, tip)| {
                let active = visible && current == view;
                div()
                    .id(SharedString::from(format!("sidebar-{view:?}")))
                    .role(Role::Tab)
                    .aria_label(format!("sidebar {view:?}"))
                    .aria_selected(active)
                    .test_support()
                    .h(px(40.))
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(22.))
                    .text_color(if active { theme.primary } else { theme.muted_foreground })
                    .when(active, |d| d.border_l_2().border_color(theme.primary))
                    .hover(|s| s.bg(theme.list_hover))
                    .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx))
                    .child(icon(glyph))
                    .on_click(cx.listener(move |v, _, _, cx| {
                        let s = &mut v.wb.state;
                        if s.sidebar_visible && s.sidebar_view == view {
                            s.sidebar_visible = false;
                        } else {
                            s.sidebar_visible = true;
                            s.sidebar_view = view;
                        }
                        cx.notify();
                    }))
            }))
            .child(div().flex_1())
            .child(
                div()
                    .id("sidebar-settings")
                    .role(Role::Button)
                    .aria_label("settings")
                    .test_support()
                    .h(px(40.))
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(22.))
                    .text_color(theme.muted_foreground)
                    .hover(|s| s.bg(theme.list_hover))
                    .tooltip(|window, cx| crate::kit::tip("Settings (Ctrl+,)", window, cx))
                    .child(icon(ph::GEAR))
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.wb.state.settings_open = true;
                        cx.notify();
                    })),
            );
        let mut row = h_flex().h_full().child(strip);
        if visible {
            let body = match current {
                SidebarView::Servers => crate::servers::render(self, window, cx),
                other => crate::panes::render(self, other, window, cx),
            };
            row = row.child(v_flex().w(px(self.wb.state.sidebar_width.clamp(200., 640.))).h_full().border_r_1().border_color(theme.border).bg(theme.sidebar).child(body));
        }
        row.into_any_element()
    }

    /// Run a command (shortcut, toolbar, menu, palette) through the shared dispatcher; the ones
    /// about this front end's editor, focus or window come back here.
    pub(crate) fn command(&mut self, cmd: Command, window: &mut Window, cx: &mut Context<Self>) {
        // Run keeps its connect-first path (connect, then run what was asked)
        if cmd == Command::RunQuery {
            self.run(window, cx);
            return;
        }
        match cmd {
            Command::PlanZoomIn => return crate::plan::zoom_active(self, 1.2, cx),
            Command::PlanZoomOut => return crate::plan::zoom_active(self, 1.0 / 1.2, cx),
            Command::PlanZoomFit => return crate::plan::zoom_active(self, 0.0, cx),
            Command::PopOutPlan | Command::PopOutCell | Command::PopOutResults | Command::PopOutDashboard => {
                let kind = match cmd {
                    Command::PopOutPlan => crate::popout::Kind::Plan,
                    Command::PopOutCell => crate::popout::Kind::Cell,
                    Command::PopOutDashboard => crate::popout::Kind::Dashboard,
                    _ => crate::popout::Kind::Results,
                };
                if let Some(tab) = self.wb.state.active().map(|t| t.id) {
                    crate::popout::open(self, tab, kind, window, cx);
                }
                return;
            }
            Command::SendFeedback => return crate::overlays::feedback::open(self, window, cx),
            // the find bar needs the keyboard too, so the shown set's is opened here
            Command::FindInResults => {
                if let Some((i, set)) = self.active_index().and_then(|i| Some((i, self.tabs.get(&self.wb.state.tabs[i].id)?.shown?))) {
                    return crate::grid::results::find::open(self, i, set, window, cx);
                }
            }
            _ => {}
        }
        self.pull_editors(cx);
        let dark = cx.theme().is_dark();
        let (r, toasts) = self.wb.with_cx(|s, c| cobalt_workbench::dispatch::dispatch(s, c, cmd, dark));
        self.add_toasts(toasts);
        if let Dispatched::Front(cmd) = r {
            self.front_command(cmd, window, cx);
        }
        self.sync_tabs(window, cx);
        cx.notify();
    }

    fn front_command(&mut self, cmd: Command, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.active_index() else {
            if cmd == Command::Quit && !self.hold_quit(cx) {
                crate::save_window(&self.wb.store, "window", window);
                self.wb.shutdown();
                window.remove_window();
            }
            return;
        };
        // the query editor, or the notebook cell in use; None on a page without an editor
        let on = crate::editkeys::target(self, window, cx);
        let lang = on.as_ref().map(|t| t.lang).unwrap_or("");
        match cmd {
            Command::Quit if self.hold_quit(cx) => {}
            Command::Quit => {
                crate::save_window(&self.wb.store, "window", window);
                self.shutdown(cx);
                window.remove_window();
            }
            Command::FormatDocument | Command::UppercaseKeywords => {
                if lang != "sql" {
                    return;
                }
                // the SQL formatter does not know DAX
                if cmd == Command::FormatDocument && self.wb.state.tabs[i].tabular.is_some() {
                    return;
                }
                let s = &self.wb.settings.editor;
                let opts = cobalt_sql::format::FormatOptions { uppercase_keywords: s.format_uppercase_keywords, indent: s.format_indent as usize, lines_between_queries: s.format_blank_lines as usize };
                // one undoable change; the caret stays on its line
                self.edit_active(window, cx, |text, cursors| {
                    let line = text.chars().take(cursors.primary().head).filter(|c| *c == '\n').count();
                    // a cell's `%%sql` line stays as it is
                    let start = text.len() - text.trim_start().len();
                    let sql = if text[start..].starts_with("%%") { text[start..].find('\n').map_or(text.len(), |n| start + n + 1) } else { 0 };
                    let (magic, sql) = text.split_at(sql);
                    *text = format!("{magic}{}", if cmd == Command::FormatDocument { cobalt_sql::format::format(sql, &opts) } else { cobalt_sql::casing::uppercase_keywords(sql) });
                    let at = text.split_inclusive('\n').take(line).map(|l| l.chars().count()).sum::<usize>();
                    cursors.set_single(cobalt_workbench::editor_core::Sel::cursor(at));
                });
            }
            Command::Find | Command::Replace => {
                // Find follows the keyboard: in the results it looks in them
                if let Some(set) = crate::grid::results::find::focused_set(self, i, window, cx).filter(|_| cmd == Command::Find) {
                    return crate::grid::results::find::open(self, i, set, window, cx);
                }
                if let Some(on) = on {
                    on.editor.update(cx, |e, cx| e.focus(window, cx));
                    window.dispatch_action(Box::new(gpui_kit::component::input::Search), cx);
                }
            }
            Command::FocusEditorOrResults => {
                let t = &self.wb.state.tabs[i];
                if t.is_notebook() || t.is_explore() || t.is_dashboard() {
                    return self.focus_editor(window, cx);
                }
                let in_grid = self.tabs.get(&self.wb.state.tabs[i].id).map(|u| u.grid.read(cx).focus_handle(cx).is_focused(window)).unwrap_or(false);
                if in_grid {
                    self.focus_editor(window, cx);
                } else if let Some(u) = self.tabs.get(&self.wb.state.tabs[i].id) {
                    let fh = u.grid.read(cx).focus_handle(cx);
                    window.focus(&fh, cx);
                }
            }
            // the editor's own keys do these while it has focus
            Command::TriggerCompletion => crate::completion::trigger(self, window, cx),
            Command::SaveCompletionReport => crate::completion::save_report(self, window, cx),
            Command::ToggleLineComment => {
                let marker = match lang {
                    "sql" => "--",
                    "python" | "r" => "#",
                    "scala" | "kql" => "//",
                    _ => return,
                };
                self.edit_active(window, cx, |text, cursors| cobalt_workbench::editor_core::toggle_line_comment(text, cursors, marker));
            }
            Command::ToggleBlockComment if matches!(lang, "sql" | "scala") => self.edit_active(window, cx, cobalt_workbench::editor_core::toggle_block_comment),
            // the palette in line mode (VS Code's Ctrl+G)
            Command::GoToLine => {
                self.wb.state.palette_query = ":".into();
                self.wb.state.palette_selected = 0;
                self.wb.state.palette_open = true;
            }
            _ => {}
        }
    }

    /// The editor area: one group, or the split tree of groups.
    fn render_main(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        match self.wb.state.layout.maximized() {
            Some(g) => self.render_group(g, window, cx),
            None => {
                let root = self.wb.state.layout.root().clone();
                self.render_node(&root, &mut Vec::new(), window, cx)
            }
        }
    }

    fn render_node(&mut self, node: &cobalt_workbench::layout::Node, path: &mut Vec<usize>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        use cobalt_workbench::layout::{Axis, Node};
        use gpui_kit::component::resizable::{h_resizable, resizable_panel, v_resizable};
        match node {
            Node::Group(g) => self.render_group(*g, window, cx),
            Node::Split { axis, children, ratios } => {
                // The saved ratios start each panel at its share (a relative basis); the group's
                // state is keyed by them, so a ratio changed elsewhere (equalize, a loaded layout)
                // lays the split out afresh. A drag writes the measured sizes back as ratios.
                let id = SharedString::from(format!("split-{path:?}-{}", ratio_key(ratios)));
                let mut grp = match axis {
                    Axis::Row => h_resizable(id),
                    Axis::Col => v_resizable(id),
                };
                let at = path.clone();
                let view = cx.entity().downgrade();
                grp = grp.on_resize(move |state, _, cx| {
                    let sizes: Vec<f32> = state.read(cx).sizes().iter().map(|s| s.as_f32()).collect();
                    let at = at.clone();
                    let _ = view.update(cx, |v, cx| {
                        v.wb.state.layout.set_ratios(&at, &sizes);
                        cx.notify();
                    });
                });
                for (i, c) in children.iter().enumerate() {
                    path.push(i);
                    let share = ratios.get(i).copied().unwrap_or(1.0 / children.len() as f32);
                    grp = grp.child(resizable_panel().flex_basis(relative(share)).child(self.render_node(c, path, window, cx)));
                    path.pop();
                }
                grp.into_any_element()
            }
        }
    }

    /// One editor group: its tab strip, then the active tab's body. A press anywhere in it makes
    /// it the active group; a tab dragged over its body can split it or join it.
    fn render_group(&mut self, gid: cobalt_workbench::layout::GroupId, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let group = self.wb.state.layout.group(gid).cloned().unwrap_or_default();
        let idx = group.active.and_then(|id| self.wb.state.tab_index(id));
        let strip = self.render_strip(gid, window, cx);
        let body = match idx {
            Some(i) => self.render_tab_body(i, window, cx),
            None => self.render_welcome(cx),
        };
        let dragging = cx.has_active_drag();
        v_flex()
            .id(("group", gid.0 as usize))
            .size_full()
            .min_w_0()
            .min_h_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |v, _, _, cx| {
                    if v.wb.state.layout.active_group() != gid {
                        v.wb.state.layout.set_active_group(gid);
                        v.wb.state.active_tab = v.wb.state.layout.active_tab().and_then(|id| v.wb.state.tab_index(id));
                        cx.notify();
                    }
                }),
            )
            .child(strip)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(body)
                    // a file from the Files pane opens in this group
                    .drag_over::<crate::kit::DragFile>({
                        let hl = theme.drop_target;
                        move |s, _, _, _| s.bg(hl)
                    })
                    .on_drop(cx.listener(move |v, d: &crate::kit::DragFile, _, cx| {
                        v.wb.state.layout.set_active_group(gid);
                        v.wb.state.active_tab = v.wb.state.layout.active_tab().and_then(|id| v.wb.state.tab_index(id));
                        v.dropped.push(d.0.clone());
                        cx.notify();
                    }))
                    .when(dragging, |d| d.child(drop_zones(gid, &theme, cx))),
            )
            .into_any_element()
    }

    /// A group's tab strip: the tabs (click, middle-click or × closes, double-click renames,
    /// right-click for more, drag to reorder or into another group), then + (the default new tab;
    /// its arrow offers the other kinds) and the group menu.
    fn render_strip(&mut self, gid: cobalt_workbench::layout::GroupId, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        use crate::kit::{glyph_text, icon, ph};
        use cobalt_workbench::layout::{Side, Target};
        use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
        let theme = cx.theme().clone();
        let layout = &self.wb.state.layout;
        let group = layout.group(gid).cloned().unwrap_or_default();
        let is_active_group = layout.active_group() == gid;
        let group_count = layout.group_count();
        let maximized = layout.maximized() == Some(gid);
        let others: Vec<(cobalt_workbench::layout::GroupId, String)> = layout.groups_in_order().into_iter().filter(|g| *g != gid).map(|g| (g, layout.group(g).and_then(|x| x.active).and_then(|id| self.wb.state.tab_index(id)).map(|i| self.wb.state.tabs[i].title.clone()).unwrap_or_else(|| "empty".into()))).collect();
        let spid_in_title = self.wb.settings.appearance.spid_in_tab_title;
        let weak = cx.entity().downgrade();
        // the tabs scroll sideways when they do not fit; + and the group menu stay put
        let (scroll, seen, frames) = self.strip_scroll.entry(gid).or_insert_with(|| (ScrollHandle::new(), None, 0));
        let scroll = scroll.clone();
        if *seen != group.active {
            *seen = group.active;
            *frames = 3;
        }
        if *frames > 0 {
            *frames -= 1;
            if let Some(ix) = group.active.and_then(|a| group.tabs.iter().position(|t| *t == a)) {
                scroll.scroll_to_item(ix);
                window.request_animation_frame();
            }
        }
        let mut strip = h_flex().id("strip").h(px(32.)).bg(theme.sidebar).border_b_1().border_color(theme.border);
        let mut tab_row = h_flex().id("tabs").h_full().flex_shrink(1.).min_w_0().overflow_x_scroll().track_scroll(&scroll);
        for (n, tid) in group.tabs.iter().copied().enumerate() {
            let Some(i) = self.wb.state.tab_index(tid) else { continue };
            let t = &self.wb.state.tabs[i];
            let active = group.active == Some(tid);
            let mut title = t.display_title();
            let plain = title.clone();
            if spid_in_title {
                if let ConnState::Connected { spid: Some(sp), .. } = &t.conn {
                    title.push_str(&format!("  ({sp})"));
                }
            }
            let dup = self.wb.state.tabs.iter().filter(|x| x.display_title() == plain).count() > 1;
            let a11y = if dup { format!("tab {title} (group {gid})") } else { format!("tab {title}") };
            let (pinned, preview, running) = (t.pinned, t.preview, t.is_running());
            let color = t.profile.as_ref().and_then(|p| self.wb.state.library.color_for(p)).map(rgb_hsla);
            let stripe = color.unwrap_or(if active && is_active_group { theme.primary } else if active { theme.muted_foreground } else { gpui::transparent_black() });
            let w = weak.clone();
            let others2 = others.clone();
            let ghost = title.clone();
            let tab = h_flex()
                .id(("tab", n))
                .role(Role::Tab)
                .aria_label(a11y)
                .aria_selected(active && is_active_group)
                .test_support()
                .h_full()
                .flex_shrink_0()
                .min_w(px(90.))
                .max_w(px(260.))
                .pl_2()
                .pr_1()
                .gap_1()
                .border_t_2()
                .border_color(stripe)
                .text_sm()
                .when(active, |d| d.bg(theme.background))
                .when(!active, |d| d.hover(|s| s.bg(theme.list_hover)))
                .text_color(if active && is_active_group { theme.foreground } else { theme.muted_foreground })
                .when(pinned, |d| d.child(div().text_xs().child(icon(ph::PUSH_PIN))))
                .when(running, |d| d.child(div().text_color(theme.primary).child(icon(ph::CIRCLE_NOTCH))))
                .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().when(preview, |d| d.italic()).map(|d| if title.chars().any(|c| ('\u{E000}'..='\u{F8FF}').contains(&c)) { d.child(glyph_text(&title)) } else { d.child(title.clone()) }))
                .child(
                    Button::new(("close-tab", n))
                        .xsmall()
                        .ghost()
                        .accessibility_label(format!("close {title}"))
                        .tooltip("Close (Ctrl+W)")
                        .child(icon(ph::X))
                        .on_click(cx.listener(move |v, _, window, cx| {
                            cx.stop_propagation();
                            if let Some(i) = v.wb.state.tab_index(tid) {
                                if !v.wb.state.tabs[i].pinned {
                                    v.close_tab(i, window, cx);
                                }
                            }
                        })),
                )
                .on_click(cx.listener(move |v, e: &ClickEvent, window, cx| {
                    let Some(i) = v.wb.state.tab_index(tid) else { return };
                    if e.click_count() >= 2 {
                        v.wb.state.tabs[i].preview = false;
                        v.wb.state.dialog = Dialog::Rename { tab_index: i, title: v.wb.state.tabs[i].title.clone() };
                    } else {
                        v.wb.state.active_tab = Some(i);
                        v.wb.state.layout.set_active_group(gid);
                        v.focus_editor(window, cx);
                    }
                    cx.notify();
                }))
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |v, _, window, cx| {
                        if let Some(i) = v.wb.state.tab_index(tid) {
                            if !v.wb.state.tabs[i].pinned {
                                v.close_tab(i, window, cx);
                            }
                        }
                    }),
                )
                .on_drag(DragTab { tab: tid, title: ghost }, |d, _, _, cx| cx.new(|_| d.clone()))
                .drag_over::<DragTab>(move |s, _, _, _| s.border_l_2().border_color(gpui::blue()))
                .on_drop(cx.listener(move |v, d: &DragTab, window, cx| {
                    if let Some(i) = v.wb.state.tab_index(d.tab) {
                        v.wb.state.tabs[i].preview = false;
                    }
                    ops::move_tab(&mut v.wb.state, d.tab, Target::Strip { group: gid, index: n });
                    v.sync_tabs(window, cx);
                    cx.notify();
                }))
                .context_menu(move |menu, _, _| {
                    let w = w.clone();
                    let act = move |f: Box<dyn Fn(&mut CobaltView, usize, &mut Window, &mut Context<CobaltView>)>| {
                        let w = w.clone();
                        move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                            let _ = w.update(cx, |v, cx| {
                                if let Some(i) = v.wb.state.tab_index(tid) {
                                    f(v, i, window, cx);
                                    v.sync_tabs(window, cx);
                                    cx.notify();
                                }
                            });
                        }
                    };
                    let mut menu = menu
                        .item(PopupMenuItem::new("Rename…").on_click(act(Box::new(|v, i, _, _| {
                            v.wb.state.tabs[i].preview = false;
                            v.wb.state.dialog = Dialog::Rename { tab_index: i, title: v.wb.state.tabs[i].title.clone() };
                        }))))
                        .item(PopupMenuItem::new(if pinned { "Unpin" } else { "Pin" }).on_click(act(Box::new(|v, i, _, _| {
                            v.wb.state.tabs[i].pinned = !v.wb.state.tabs[i].pinned;
                            v.wb.state.tabs[i].preview = false;
                        }))))
                        .separator()
                        .item(crate::kit::tip_item("Split right", "This tab in a new group to the right (Ctrl+\\)", false).on_click(act(Box::new(move |v, _, _, _| ops::move_tab(&mut v.wb.state, tid, Target::Split { group: gid, side: Side::Right })))))
                        .item(crate::kit::tip_item("Split down", "This tab in a new group below (Ctrl+Shift+\\)", false).on_click(act(Box::new(move |v, _, _, _| ops::move_tab(&mut v.wb.state, tid, Target::Split { group: gid, side: Side::Down })))));
                    for (g, label) in &others2 {
                        let g = *g;
                        menu = menu.item(PopupMenuItem::new(format!("Move to group {g} · {label}")).on_click(act(Box::new(move |v, _, _, _| ops::move_tab(&mut v.wb.state, tid, Target::Strip { group: g, index: usize::MAX })))));
                    }
                    menu.separator()
                        .item(PopupMenuItem::new("Close").on_click(act(Box::new(|v, i, window, cx| {
                            if !v.wb.state.tabs[i].pinned {
                                v.close_tab(i, window, cx);
                            }
                        }))))
                        .item(PopupMenuItem::new("Close others").on_click(act(Box::new(move |v, _, _, cx| v.close_group_tabs(gid, Some(tid), cx)))))
                        .item(PopupMenuItem::new("Close all").on_click(act(Box::new(move |v, _, _, cx| v.close_group_tabs(gid, None, cx)))))
                });
            tab_row = tab_row.child(tab);
        }
        strip = strip.child(tab_row);
        // + opens the default kind; the arrow offers the others
        let kind = self.wb.settings.appearance.new_tab_kind.clone();
        let (label, cmd) = match kind.as_str() {
            "spark" => ("Spark SQL query", Command::NewSparkQuery),
            "dax" => ("DAX query", Command::NewDaxQuery),
            "local" => ("local query", Command::NewLocalQuery),
            "notebook" => ("notebook", Command::NewNotebook),
            _ => ("query", Command::NewQuery),
        };
        let new_in_group = move |v: &mut CobaltView, cmd: Command, window: &mut Window, cx: &mut Context<CobaltView>| {
            v.wb.state.layout.set_active_group(gid);
            v.wb.state.active_tab = v.wb.state.layout.active_tab().and_then(|id| v.wb.state.tab_index(id));
            v.command(cmd, window, cx);
            v.focus_editor(window, cx);
        };
        let w = weak.clone();
        strip = strip
            .child(
                Button::new("new-tab")
                    .xsmall()
                    .ghost()
                    .accessibility_label(if is_active_group { "new tab".to_string() } else { format!("new tab (group {gid})") })
                    .tooltip(format!("New {label} · the arrow offers the other kinds"))
                    .child(icon(ph::PLUS))
                    .on_click(cx.listener(move |v, _, window, cx| new_in_group(v, cmd, window, cx))),
            )
            .child(Button::new("new-tab-menu").xsmall().ghost().accessibility_label("new tab menu").child(icon(ph::CARET_DOWN)).on_click(crate::kit::invoke_opens).dropdown_menu(move |mut menu, _, _| {
                for (k, label, cmd) in [("query", "New query", Command::NewQuery), ("spark", "New Spark SQL query", Command::NewSparkQuery), ("dax", "New DAX query", Command::NewDaxQuery), ("local", "New local query", Command::NewLocalQuery), ("notebook", "New notebook", Command::NewNotebook)] {
                    let w = w.clone();
                    let text = if k == kind { format!("{label}   (default)") } else { label.to_string() };
                    let entry = match k {
                        "dax" => crate::kit::tip_item(text, "A query on a semantic model (Power BI, Fabric, or Analysis Services)", false),
                        "local" => crate::kit::tip_item(text, "SQL over the results of open tabs and over files, in Cobalt itself: join, aggregate, and diff without a server round trip", false),
                        _ => PopupMenuItem::new(text),
                    };
                    menu = menu.item(entry.on_click(move |_, window, cx| {
                        let _ = w.update(cx, |v, cx| new_in_group(v, cmd, window, cx));
                    }));
                }
                menu = menu.separator().label("A click on + opens");
                for (k, label) in [("query", "a query"), ("spark", "a Spark SQL query"), ("dax", "a DAX query"), ("local", "a local query"), ("notebook", "a notebook")] {
                    let w = w.clone();
                    menu = menu.item(PopupMenuItem::new(label).checked(k == kind).on_click(move |_, _, cx| {
                        let _ = w.update(cx, |v, cx| {
                            v.wb.state.settings_patch.push(cobalt_workbench::state::SettingsPatch::NewTabKind(k.to_string()));
                            cx.notify();
                        });
                    }));
                }
                menu
            }));
        // the group menu: its tabs, split, maximize, equalize, close
        let tabs: Vec<(TabId, String, bool)> = group.tabs.iter().filter_map(|id| self.wb.state.tab_index(*id).map(|i| (*id, self.wb.state.tabs[i].display_title(), group.active == Some(*id)))).collect();
        let active_tab = group.active;
        let w = weak.clone();
        strip = strip.child(div().flex_1()).child(
            Button::new("group-menu")
                .xsmall()
                .ghost()
                .accessibility_label(format!("group menu {gid}"))
                .child(icon(if maximized { ph::ARROWS_IN_SIMPLE } else { ph::DOTS_THREE }))
                .on_click(crate::kit::invoke_opens).dropdown_menu(move |mut menu, _, _| {
                    let item = |label: String, tip: &'static str, f: Box<dyn Fn(&mut CobaltView, &mut Window, &mut Context<CobaltView>)>| {
                        let w = w.clone();
                        let entry = if tip.is_empty() { PopupMenuItem::new(label) } else { crate::kit::tip_item(label, tip, false) };
                        entry.on_click(move |_, window, cx| {
                            let _ = w.update(cx, |v, cx| {
                                f(v, window, cx);
                                v.sync_tabs(window, cx);
                                cx.notify();
                            });
                        })
                    };
                    for (id, title, on) in &tabs {
                        let id = *id;
                        menu = menu.item(item(title.clone(), "", Box::new(move |v, window, cx| {
                            v.wb.state.layout.set_active_group(gid);
                            v.wb.state.active_tab = v.wb.state.tab_index(id);
                            v.focus_editor(window, cx);
                        })).checked(*on));
                    }
                    if !tabs.is_empty() {
                        menu = menu.separator();
                    }
                    if let Some(a) = active_tab {
                        menu = menu
                            .item(item("Split right".into(), "This tab in a new group to the right (Ctrl+\\)", Box::new(move |v, _, _| ops::move_tab(&mut v.wb.state, a, Target::Split { group: gid, side: Side::Right }))))
                            .item(item("Split down".into(), "This tab in a new group below (Ctrl+Shift+\\)", Box::new(move |v, _, _| ops::move_tab(&mut v.wb.state, a, Target::Split { group: gid, side: Side::Down }))));
                    }
                    if group_count > 1 {
                        menu = menu
                            .item(item(if maximized { "Restore group".into() } else { "Maximize group".into() }, "", Box::new(move |v, _, _| v.wb.state.layout.toggle_maximize(gid))))
                            .item(item("Equalize group sizes".into(), "", Box::new(|v, _, _| v.wb.state.layout.equalize())))
                            .item(item("Close group".into(), "Close every tab of this group (pinned tabs stay)", Box::new(move |v, _, cx| {
                                v.op(|s, c| ops::close_group(s, c, gid), cx);
                            })));
                    }
                    menu
                }),
        );
        strip
            .on_drop(cx.listener(move |v, d: &DragTab, window, cx| {
                ops::move_tab(&mut v.wb.state, d.tab, Target::Strip { group: gid, index: usize::MAX });
                v.sync_tabs(window, cx);
                cx.notify();
            }))
            .into_any_element()
    }

    /// Close this group's tabs (all, or all but `keep`); pinned tabs stay, dirty ones are
    /// confirmed together.
    fn close_group_tabs(&mut self, gid: cobalt_workbench::layout::GroupId, keep: Option<TabId>, cx: &mut Context<Self>) {
        let tabs = self.wb.state.layout.group_tabs(gid);
        let victims: Vec<TabId> = tabs.into_iter().filter(|id| Some(*id) != keep).filter(|id| self.wb.state.tab_index(*id).map(|i| !self.wb.state.tabs[i].pinned).unwrap_or(false)).collect();
        self.op(|s, c| ops::close_many(s, c, victims), cx);
    }

    /// A tab's body: a notebook, Explore or dashboard page, or the editor toolbar, the editor and
    /// the results (under it or beside it, the split draggable).
    fn render_tab_body(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        use gpui_kit::component::resizable::{h_resizable, resizable_panel, v_resizable};
        if let Some(page) = crate::pages::render(self, i, window, cx) {
            return page;
        }
        let theme = cx.theme().clone();
        let t = &self.wb.state.tabs[i];
        let id = t.id;
        let results_visible = t.results_visible && t.run.is_some();
        let maximized = results_visible && !crate::popout::is_out(self, id, crate::popout::Kind::Results) && t.run.as_ref().map(|r| r.maximized.is_some()).unwrap_or(false);
        let side = results_visible && t.results_side.unwrap_or(self.wb.settings.appearance.results_side);
        let editor = self.tabs.get(&id).map(|u| u.editor.clone());
        let chips = if t.spark.is_some() { crate::tabbody::spark_chips(self, i, window, cx) } else { Vec::new() };
        let toolbar = self.render_toolbar(i, chips, window, cx);
        let times = crate::marks::follow(self, i, window, cx);
        let hl = theme.drop_target;
        let editor_el = div()
            .id("editor-drop")
            .relative()
            .size_full()
            .children(editor.map(|e| Editor::new(&e).text_size(crate::editkeys::font_size(&self.wb.settings)).h_full().aria_label("editor")))
            .children(times)
            .on_action(cx.listener(|v, a: &crate::editkeys::Ed, window, cx| crate::editkeys::run(v, a.0, window, cx)))
            .capture_any_mouse_down(cx.listener(crate::editkeys::alt_click))
            // an object's name dragged from a tree lands at the pointer
            .drag_over::<crate::kit::DragText>(move |s, _, _, _| s.bg(hl))
            .on_drop(cx.listener(move |v, d: &crate::kit::DragText, window, cx| {
                if let Some(e) = v.tabs.get(&id).map(|u| u.editor.clone()) {
                    crate::editkeys::drop_text(&e, d, window, cx);
                    v.pull_editors(cx);
                    cx.notify();
                }
            }))
            .into_any_element();
        // a fresh, empty tab gets the getting-started pane on its right (until something is typed)
        if crate::tabbody::pristine(self, i) {
            let pane = crate::tabbody::welcome_pane(self, i, window, cx);
            let t = &self.wb.state.tabs[i];
            let bar = if t.spark.is_some() || t.tabular.is_some() || t.local.is_some() { Some(toolbar) } else { None };
            let split = SharedString::from(format!("welcome-split-{}", id.0));
            return v_flex()
                .size_full()
                .min_h_0()
                .children(bar)
                .child(div().flex_1().min_h_0().bg(theme.background).child(h_resizable(split).child(resizable_panel().child(editor_el)).child(resizable_panel().size(px(360.)).child(pane))))
                .into_any_element();
        }
        let params = if self.wb.settings.editor.parameter_strip { crate::tabbody::param_strip(self, i, window, cx) } else { None };
        let body = if !results_visible {
            editor_el
        } else if maximized {
            self.render_results(i, window, cx)
        } else {
            let results = self.render_results(i, window, cx);
            // the results' share is the tab's `results_fraction`, saved with the tab
            let frac = self.wb.state.tabs[i].results_fraction.clamp(0.1, 0.92);
            let split = SharedString::from(format!("results-split-{}-{}", id.0, ratio_key(&[frac])));
            let view = cx.entity().downgrade();
            let grp = if side { h_resizable(split) } else { v_resizable(split) };
            grp.on_resize(move |state, _, cx| {
                let sizes: Vec<f32> = state.read(cx).sizes().iter().map(|s| s.as_f32()).collect();
                let total: f32 = sizes.iter().sum();
                if sizes.len() == 2 && total > 0.0 {
                    let _ = view.update(cx, |v, cx| {
                        if let Some(t) = v.wb.state.tabs.iter_mut().find(|t| t.id == id) {
                            t.results_fraction = (sizes[1] / total).clamp(0.1, 0.92);
                        }
                        cx.notify();
                    });
                }
            })
            .child(resizable_panel().flex_basis(relative(1.0 - frac)).child(editor_el))
            .child(resizable_panel().flex_basis(relative(frac)).child(results))
            .into_any_element()
        };
        let proposal = crate::tabbody::proposal_bar(self, i, cx);
        v_flex().size_full().min_h_0().child(toolbar).children(proposal).children(params).child(div().flex_1().min_h_0().bg(theme.background).child(body)).into_any_element()
    }

    /// A group with no tab: how to start.
    fn render_welcome(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_2()
            .text_color(theme.muted_foreground)
            .child(div().text_lg().child(cobalt_core::APP_NAME))
            .child(div().text_sm().child("Ctrl+N new query · Ctrl+Shift+N new connection · Ctrl+Shift+P commands"))
            .child(Button::new("welcome-new").small().primary().label("New query").on_click(cx.listener(|v, _, window, cx| v.command(Command::NewQuery, window, cx))))
            .into_any_element()
    }

    /// A toolbar button that runs a command: a Phosphor glyph and a label.
    fn tool(&self, id: &'static str, glyph: &'static str, label: impl Into<SharedString>, tip: impl Into<SharedString>, enabled: bool, cmd: Command, cx: &mut Context<Self>) -> AnyElement {
        let label: SharedString = label.into();
        let tip: SharedString = tip.into();
        // icon-only buttons are named by their tooltip's first line
        let name = if label.is_empty() { SharedString::from(tip.lines().next().unwrap_or("").to_string()) } else { label.clone() };
        // a narrow toolbar drops labels in TOOLBAR_DROP's order (every other one last), then
        // moves tools into its ⋯ menu in TOOLBAR_MORE's order; the tooltip and the accessible
        // name keep the label
        let rank = TOOLBAR_DROP.iter().position(|d| *d == id).unwrap_or(TOOLBAR_DROP.len());
        let more = TOOLBAR_MORE.iter().position(|d| *d == id);
        let mut b = self.toolbar_build.borrow_mut();
        b.base += 1.0;
        if !label.is_empty() {
            b.labels[rank] += toolbar_text_w(&label) + 4.0;
        }
        if let Some(m) = more {
            b.movable[m] = true;
            if toolbar_step_at(ToolbarStep::Move(m)) < b.level {
                b.moved.push((name.clone(), enabled, cmd));
                return div().into_any_element();
            }
        }
        let label = if toolbar_step_at(ToolbarStep::Label(rank)) < b.level { SharedString::default() } else { label };
        drop(b);
        Button::new(id)
            .small()
            .ghost()
            .accessibility_label(name)
            .tooltip(tip)
            .disabled(!enabled)
            .child(h_flex().gap_1().child(crate::kit::icon(glyph)).child(label))
            .on_click(cx.listener(move |v, _, window, cx| v.command(cmd, window, cx)))
            .into_any_element()
    }

    /// A Local tab's toolbar segment: the engine's tables, Est. plan, a diff's sides and class
    /// filter, a file's name and its import.
    fn local_tools(&self, i: usize, cx: &mut Context<Self>) -> Vec<AnyElement> {
        use crate::kit::{icon, ph};
        use gpui_kit::component::{menu::PopupMenuItem, Selectable as _};
        let theme = cx.theme().clone();
        let t = &self.wb.state.tabs[i];
        let Some(l) = &t.local else { return Vec::new() };
        let (tab, running) = (t.id, t.is_running());
        let sep = || div().w(px(1.)).h(px(18.)).bg(theme.border).into_any_element();
        let tables = self.wb.local.tables();
        let n = tables.len();
        let mut tip = format!("Local query engine (DataFusion {}): SQL over the local tables, in-process.\n", cobalt_local::ENGINE_VERSION);
        if tables.is_empty() {
            tip.push_str("No local tables yet: run a query in any tab and its result becomes one.");
        } else {
            tip.push_str("Tables:");
            for t in tables.iter().take(20) {
                tip.push_str(&format!("\n  {}  ({} rows, {} columns)", t.name, t.rows, t.columns.len()));
            }
            if n > 20 {
                tip.push_str(&format!("\n  and {} more", n - 20));
            }
        }
        if !l.notes.is_empty() {
            tip.push_str(&format!("\n\nLast run rewrote: {}", l.notes.join("; ")));
        }
        let mut out = vec![
            self.tool("tab-local", ph::LIGHTNING, format!("Local · {n} table{}", if n == 1 { "" } else { "s" }), tip, true, Command::ShowLocal, cx),
            self.tool("est-plan", ph::TREE_STRUCTURE, "Est. plan", "The engine's logical and physical plan of the statement (Ctrl+L)", !running, Command::EstimatedPlan, cx),
        ];
        if let Some(d) = &l.diff {
            out.push(sep());
            let text = format!("{} was · {} now · key {}", d.spec.a, d.spec.b, d.spec.keys.join(", "));
            let tip = format!("{text}\n\nRows only in {b} are added, rows only in {a} are removed. Rows in both are changed when a compared column differs: the cell shows {b}'s value, and <column>__was shows {a}'s.", a = d.spec.a, b = d.spec.b);
            out.push(self.toolbar_note("diff-sides", ph::ARROWS_LEFT_RIGHT, text, tip, cx));
            // the class filter: a chip per class, or one menu in a narrow toolbar
            let mut classes: Vec<(Option<String>, String)> = vec![(None, "All".into())];
            for (class, n) in d.counts.iter().flat_map(|c| c.1.iter()) {
                classes.push((Some(class.clone()), format!("{} {class}", fmt_count(*n))));
            }
            let shown = classes.iter().find(|(c, _)| *c == d.class).map(|(_, l)| l.clone()).unwrap_or_else(|| "All".into());
            let chips = {
                let mut b = self.toolbar_build.borrow_mut();
                let all: f32 = classes.iter().map(|(_, l)| toolbar_text_w(l) + 20.0).sum();
                b.chips = (all - toolbar_text_w(&shown) - 40.0).max(1.0);
                toolbar_step_at(ToolbarStep::Chips) >= b.level
            };
            let color = |class: Option<&str>| match class {
                Some("added") => theme.success,
                Some("removed") => theme.danger,
                Some("changed") => theme.warning,
                Some(_) => theme.muted_foreground,
                None => theme.foreground,
            };
            let set = move |v: &mut Self, class: Option<String>, cx: &mut Context<Self>| {
                if let Some(i) = v.wb.state.tabs.iter().position(|t| t.id == tab) {
                    v.op(|s, c| cobalt_workbench::localq::diff_class_filter(s, c, i, class), cx);
                }
            };
            if chips {
                for (n, (class, label)) in classes.into_iter().enumerate() {
                    out.push(
                        Button::new(("diff-class", n))
                            .small()
                            .ghost()
                            .selected(class == d.class)
                            .accessibility_label(format!("diff filter {}", class.as_deref().unwrap_or("all")))
                            .child(div().text_color(color(class.as_deref())).child(label))
                            .on_click(cx.listener(move |v, _, _, cx| set(v, class.clone(), cx)))
                            .into_any_element(),
                    );
                }
            } else {
                let (weak, now) = (cx.entity().downgrade(), d.class.clone());
                out.push(
                    Button::new("diff-class-menu")
                        .small()
                        .outline()
                        .accessibility_label(format!("diff filter: {shown}"))
                        .tooltip("Show one kind of difference")
                        .child(h_flex().gap_1().child(div().text_color(color(d.class.as_deref())).child(shown)).child(icon(ph::CARET_DOWN)))
                        .on_click(crate::kit::invoke_opens)
                        .dropdown_menu(move |mut menu, _, _| {
                            for (class, label) in &classes {
                                let (w, c) = (weak.clone(), class.clone());
                                menu = menu.item(PopupMenuItem::new(label.clone()).checked(*class == now).on_click(move |_, _, cx| {
                                    let _ = w.update(cx, |v, cx| set(v, c.clone(), cx));
                                }));
                            }
                            menu
                        })
                        .into_any_element(),
                );
            }
        }
        if let Some(file) = &l.file {
            out.push(sep());
            let name = file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            out.push(self.toolbar_note("local-file", ph::FILE, name, format!("{}\nRead on every scan; the table stays while this tab is open.", file.display()), cx));
            let can = cobalt_workbench::localq::importable(file);
            let tip = if can { "Load this file into a table on a server (the Import dialog on a connected tab)" } else { "Import reads delimited text, Parquet, and Arrow files. Save the results as one of those, then import that file." };
            out.push(self.tool("import-file", ph::UPLOAD_SIMPLE, "Import into a connection…", tip, !running && can, Command::ImportLocalFile, cx));
        }
        out
    }

    /// Text on the toolbar about the tab: a glyph and words, only the glyph in a narrow toolbar
    /// (the tooltip and the accessible name keep the words).
    fn toolbar_note(&self, id: &'static str, glyph: &'static str, text: String, tip: String, cx: &Context<Self>) -> AnyElement {
        let mut b = self.toolbar_build.borrow_mut();
        b.base += 1.0;
        b.info += toolbar_text_w(&text) + 4.0;
        let words = toolbar_step_at(ToolbarStep::Info) >= b.level;
        h_flex()
            .id(id)
            .role(Role::Group)
            .aria_label(text.clone())
            .test_support()
            .gap_1()
            .px_1()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(crate::kit::icon(glyph))
            .when(words, |e| e.child(div().whitespace_nowrap().child(text)))
            .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
            .into_any_element()
    }

    /// The editor toolbar: run, cancel, run to file; the connection and database; plans, parse,
    /// format; execution options and the results toggle on the right.
    fn render_toolbar(&mut self, i: usize, spark_chips: Vec<AnyElement>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        use crate::kit::ph;
        let theme = cx.theme().clone();
        let settings = self.wb.settings.clone();
        let key = |c: Command| crate::keymap::shortcut_text(&settings, c);
        let t = &self.wb.state.tabs[i];
        let running = t.is_running();
        let connected = t.conn.is_connected();
        let tab_id = t.id;
        let fit = self.toolbar_fit.entry(tab_id).or_default().clone();
        let level = fit.borrow().level;
        *self.toolbar_build.borrow_mut() = ToolbarBuild { level, ..Default::default() };
        // one row: what does not fit is dropped (see ToolbarFit); the wrap only shows for the
        // frame that finds the overflow (and keeps a no-wrap row from widening the group)
        let mut bar = h_flex().id("editor-toolbar").relative().flex_wrap().gap_1().px_2().py_0p5().min_h(px(34.)).border_b_1().border_color(theme.border);
        bar = bar
            .child(self.tool("run", ph::PLAY, "Run", format!("Run (F5) · current statement: {}", key(Command::RunCurrentStatement)), !running, Command::RunQuery, cx))
            .child(self.tool("cancel", ph::STOP, "Cancel", format!("Cancel ({})", key(Command::CancelQuery)), running, Command::CancelQuery, cx))
            .child(self.tool("run-to-file", ph::EXPORT, "Run to file", format!("Run the query straight into a file or lakehouse, without filling the grid ({})", key(Command::RunToFile)), !running, Command::RunToFile, cx))
            .child(div().w(px(1.)).h(px(18.)).bg(theme.border));
        if matches!(self.wb.state.tabs[i].conn, ConnState::Connecting) {
            // the time that a file has taken goes on without other wakes
            self.schedule_wake(Duration::from_millis(500), cx);
        }
        let t = &self.wb.state.tabs[i];
        let is_query = t.tabular.is_none() && t.local.is_none() && t.spark.is_none();
        bar = bar.children(spark_chips);
        if let Some(tt) = &t.tabular {
            bar = bar.child(self.tool("tab-model", ph::CUBE, tt.target.model().to_string(), format!("Semantic model {} in {}\nClick to query another model", tt.target.model(), tt.target.host_label()), true, Command::ChangeConnection, cx));
        } else if t.local.is_some() {
            bar = bar.children(self.local_tools(i, cx));
        } else if t.spark.is_none() {
            match &t.conn {
                ConnState::Connected { engine, spid, .. } => {
                    let name = t.profile.as_ref().map(|p| p.display_name()).unwrap_or_default();
                    let tip = format!("{}\n{}\nSPID {}\n\nClick to change the connection", engine.short_label(), engine.version, spid.map(|s| s.to_string()).unwrap_or_default());
                    bar = bar
                        .child(self.tool("tab-connection", ph::PLUGS_CONNECTED, name, tip, true, Command::ChangeConnection, cx))
                        .child(self.tool("change-connection", ph::ARROWS_LEFT_RIGHT, "Change…", "Change the connection of this tab: another server, or another database on it", !running, Command::ChangeConnection, cx))
                        .child(self.tool("disconnect", ph::PLUGS, "Disconnect", "Disconnect", !running, Command::DisconnectTab, cx));
                }
                ConnState::Connecting => {
                    let text = connecting(t);
                    bar = bar
                        .child(div().id("tab-connecting").role(Role::Status).aria_label(text.clone()).test_support().text_sm().text_color(theme.muted_foreground).child(text))
                        .child(self.tool("stop-connecting", ph::X, "Stop connecting", "Don't wait for this connection", true, Command::DisconnectTab, cx));
                }
                ConnState::Failed { error, hint } => {
                    let tip = format!("{error}{}", hint.as_ref().map(|h| format!("\n\n{h}")).unwrap_or_default());
                    bar = bar
                        .child(div().id("conn-failed").text_sm().text_color(theme.danger).child("Connection failed").tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)))
                        .child(self.tool("connect", ph::PLUG, "Connect", "Connect again", true, Command::ConnectTab, cx))
                        .child(self.tool("change-connection", ph::ARROWS_LEFT_RIGHT, "Change…", "Connect this tab to a different server or database instead", true, Command::ChangeConnection, cx));
                }
                ConnState::Disconnected => match t.profile.as_ref() {
                    Some(p) => {
                        bar = bar
                            .child(self.tool("connect", ph::PLUG, format!("Connect to {}", p.display_name()), "Connect this tab to its last connection", true, Command::ConnectTab, cx))
                            .child(self.tool("change-connection", ph::ARROWS_LEFT_RIGHT, "Change…", "Connect this tab to a different server or database instead", true, Command::ChangeConnection, cx));
                    }
                    None => bar = bar.child(self.tool("change-connection", ph::PLUG, "Connect…", "Choose a connection for this tab", true, Command::ChangeConnection, cx)),
                },
            }
            // the database switcher
            if connected {
                let current = t.conn.database().unwrap_or("").to_string();
                let mut dbs: Vec<String> = t.databases.get().map(|d| d.iter().filter(|x| !x.is_system || x.name == current).map(|x| x.name.clone()).collect()).unwrap_or_default();
                if !dbs.contains(&current) && !current.is_empty() {
                    dbs.insert(0, current.clone());
                }
                let loading = t.databases.is_loading();
                let reconnects = dbs.len() > 1 && !t.conn.capabilities().map(|c| c.multiple_databases).unwrap_or(true);
                let db_tip = match &t.databases {
                    cobalt_workbench::state::Loadable::Failed(e) => format!("Could not list databases: {e}\nUse Refresh list to try again."),
                    _ => format!("Database: {current}"),
                };
                let weak = cx.entity().downgrade();
                // the last thing a narrow toolbar gives up: the name on the picker
                let db_label = {
                    let mut b = self.toolbar_build.borrow_mut();
                    b.db_label = toolbar_text_w(&current) + 4.0;
                    toolbar_step_at(ToolbarStep::Database) >= b.level
                };
                bar = bar.child(
                    Button::new("database")
                        .small()
                        .outline()
                        .accessibility_label(format!("database {current}"))
                        .tooltip(db_tip)
                        .child(h_flex().gap_1().child(crate::kit::icon(ph::DATABASE)).when(db_label, |e| e.child(current.clone())).child(crate::kit::icon(ph::CARET_DOWN)))
                        .on_click(crate::kit::invoke_opens).dropdown_menu(move |mut menu, _, _| {
                            for d in &dbs {
                                let (w, d2) = (weak.clone(), d.clone());
                                menu = menu.item(gpui_kit::component::menu::PopupMenuItem::new(d.clone()).checked(*d == current).on_click(move |_, window, cx| {
                                    let d2 = d2.clone();
                                    let _ = w.update(cx, |v, cx| {
                                        if let Some(i) = v.active_index() {
                                            v.op(|s, c| ops::change_database(s, c, i, d2), cx);
                                            v.sync_tabs(window, cx);
                                        }
                                    });
                                }));
                            }
                            if reconnects {
                                menu = menu.item(gpui_kit::component::menu::PopupMenuItem::label("Switching reconnects on this engine"));
                            }
                            let w = weak.clone();
                            menu = menu.separator();
                            if loading {
                                menu.item(gpui_kit::component::menu::PopupMenuItem::label("Loading databases…"))
                            } else {
                                menu.item(gpui_kit::component::menu::PopupMenuItem::new("Refresh list").on_click(move |_, window, cx| {
                                    let _ = w.update(cx, |v, cx| v.command(Command::RefreshDatabases, window, cx));
                                }))
                            }
                        }),
                );
            }
            let actual_supported = t.conn.capabilities().map(|c| c.actual_plans).unwrap_or(true);
            let actual = t.actual_plan && actual_supported;
            let (estimated, parse) = (t.has_estimated_plans(), t.can_parse());
            bar = bar
                .child(div().w(px(1.)).h(px(18.)).bg(theme.border))
                .child(self.tool("est-plan", ph::TREE_STRUCTURE, "Est. plan", if estimated { "Display estimated execution plan (Ctrl+L)" } else { "This engine does not support estimated execution plans" }, !running && estimated, Command::EstimatedPlan, cx))
                .child(self.tool("actual-plan", if actual { ph::CHECK_SQUARE } else { ph::SQUARE }, "Actual plan", if actual_supported { "Include actual execution plan (Ctrl+M)" } else { "This engine does not support actual execution plans" }, !running && actual_supported, Command::ToggleActualPlan, cx))
                .child(self.tool("parse", ph::CHECK, "Parse", if parse { "Parse (Shift+Alt+P)" } else { "Parse works on SQL Server connections" }, !running && connected && parse, Command::ParseQuery, cx));
        }
        let t = &self.wb.state.tabs[i];
        if t.tabular.is_none() {
            bar = bar.child(self.tool("format", ph::TEXT_INDENT, "Format", "Format document (Shift+Alt+F)", true, Command::FormatDocument, cx));
        }
        let guard = t.profile.as_ref().map(|p| p.read_only_guard).unwrap_or(false);
        let has_results = t.run.is_some();
        let results_visible = t.results_visible;
        let f2 = fit.clone();
        bar = bar.child(div().flex_1().h_full().child(canvas(move |b, _, _| f2.borrow_mut().spacer = b.size.width.as_f32(), |_, _, _, _| {}).size_full()));
        if guard && is_query {
            bar = bar.child(div().id("read-only-guard").text_xs().text_color(theme.warning).child("read-only guard").tooltip(|window, cx| crate::kit::tip("Statements that may modify data ask for confirmation on this connection", window, cx)));
        }
        bar = bar
            .child(self.tool("toggle-results", if results_visible { ph::ARROWS_IN_LINE_VERTICAL } else { ph::ARROWS_OUT_LINE_VERTICAL }, "", "Toggle results (Ctrl+Shift+R)", has_results, Command::ToggleResults, cx))
            .child(self.tool("exec-options", ph::SLIDERS_HORIZONTAL, "", "Execution options", true, Command::ExecutionOptions, cx));
        // the level for the width painted last; a change shows from the next frame
        // the tools moved out go in the ⋯ menu
        let moved = std::mem::take(&mut self.toolbar_build.borrow_mut().moved);
        if !moved.is_empty() {
            let weak = cx.entity().downgrade();
            bar = bar.child(Button::new("toolbar-more").small().ghost().accessibility_label("more tools").tooltip("More tools").child(crate::kit::icon(ph::DOTS_THREE)).on_click(crate::kit::invoke_opens).dropdown_menu(move |mut menu, _, _| {
                for (label, enabled, cmd) in &moved {
                    let (w, cmd) = (weak.clone(), *cmd);
                    menu = menu.item(gpui_kit::component::menu::PopupMenuItem::new(label.clone()).disabled(!enabled).on_click(move |_, window, cx| {
                        let _ = w.update(cx, |v, cx| v.command(cmd, window, cx));
                    }));
                }
                menu
            }));
        }
        // measured at paint: where the content ends, then (last) the bar itself
        // settled here from the last paint at this level (a paint at another level: wait for
        // the next one), one step per frame; a notify in render draws nothing until the next
        // input, so each step asks for the next frame
        let (sig, gains) = self.toolbar_build.borrow().shape();
        {
            let mut f = fit.borrow_mut();
            f.reshape(sig, gains);
            match f.measured {
                Some((at, width, height, spacer)) if at == level => {
                    if f.settle(width, height > 40.0, spacer) {
                        window.request_animation_frame();
                    }
                }
                Some(_) => window.request_animation_frame(),
                None => {}
            }
        }
        bar.child(
            canvas(
                move |b, _, _| {
                    let mut f = fit.borrow_mut();
                    f.measured = Some((level, b.size.width.as_f32(), b.size.height.as_f32(), f.spacer));
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
        .into_any_element()
    }

    /// The stacked and canvas layouts (and a maximized set): every visible set at once, each with
    /// a header line. The active set has the full grid and its tools; the others a plain table
    /// that makes its set the active one when used.
    fn render_tiled(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let t = &self.wb.state.tabs[i];
        let id = t.id;
        let Some((sets, across)) = t.run.as_ref().and_then(tiled_sets) else { return div().into_any_element() };
        let shown = self.tabs.get(&id).and_then(|u| u.shown);
        let n = sets.len();
        let mut cells: Vec<AnyElement> = Vec::new();
        for (k, &set) in sets.iter().enumerate() {
            let run = self.wb.state.tabs[i].run.as_ref().unwrap();
            let rs = &run.result_sets[set].rs;
            let rows = if rs.visible_count() != rs.row_count() { format!("{} of {} rows", fmt_count(rs.visible_count() as u64), fmt_count(rs.row_count() as u64)) } else { format!("{} rows", fmt_count(rs.row_count() as u64)) };
            let rows = match &run.export_target {
                Some(target) => format!("preview of the first {} rows  ·  {} {target}", fmt_count(rs.row_count() as u64), if run.is_live() { "streaming to" } else { "exported to" }),
                None => rows,
            };
            let active = Some(set) == shown;
            let header = div()
                .id(("set-header", k))
                .px_2()
                .h(px(20.))
                .text_xs()
                .text_color(if active && n > 1 { theme.primary } else { theme.muted_foreground })
                .child(format!("Result {}  ·  {rows}", set + 1))
                .on_click(cx.listener(move |v, _, _, cx| {
                    if let Some(r) = v.wb.state.tab_mut(id).and_then(|t| t.run.as_mut()) {
                        r.active_set = Some(set);
                    }
                    cx.notify();
                }));
            // each cell its own id scope: the tables inside would otherwise share element ids
            // clipped: a table never draws past its tile onto the next one
            let mut cell = v_flex().id(("set-cell", set)).flex_1().min_w_0().overflow_hidden().when(k + 1 < n, |c| c.border_b_1().border_color(theme.border)).child(header);
            let alt = crate::setviews::render(self, i, set, window, cx);
            if let Some(el) = alt {
                cell = cell.child(div().flex_1().min_h_0().child(el));
            } else if active {
                if let Some(g) = self.tabs.get(&id).map(|u| u.grid.clone()) {
                    cell = cell.child(div().flex_1().min_h_0().child(crate::grid::dense(DataTable::new(&g).stripe(true))));
                }
            } else if let Some(g) = self.tabs.get(&id).and_then(|u| u.others.get(&set)).map(|o| o.grid.clone()) {
                cell = cell.child(div().flex_1().min_h_0().child(crate::grid::dense(DataTable::new(&g).stripe(true))));
            }
            if active {
                cell = cell.children(crate::grid::extras(self, i, set, window, cx));
            }
            cells.push(cell.into_any_element());
        }
        let mut col = v_flex().id("tiled-sets").flex_1().min_h_0().overflow_y_scroll();
        let mut cells = cells.into_iter();
        let mut r = 0usize;
        loop {
            let row: Vec<AnyElement> = cells.by_ref().take(across).collect();
            if row.is_empty() {
                break;
            }
            // a row keeps its tiles' height when the pane is short: the pane scrolls instead
            let min = if across > 1 { 200. } else { 160. };
            col = col.child(h_flex().id(("set-row", r)).flex_1().flex_shrink_0().min_h(px(min)).gap_1().items_stretch().children(row));
            r += 1;
        }
        col.into_any_element()
    }

    fn render_results(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let t = &self.wb.state.tabs[i];
        let Some(run) = t.run.as_ref() else {
            return div().flex_1().p_3().text_sm().text_color(theme.muted_foreground).child("Run a query (F5) to see results here.").into_any_element();
        };
        let data_sets: Vec<usize> = run.result_sets.iter().enumerate().filter(|(_, s)| !s.is_plan).map(|(i, _)| i).collect();
        let errors = run.messages.iter().filter(|m| m.is_error).count();
        let has_plan = !run.plans.is_empty() || run.text_plan.is_some();
        let pane = if t.results_tab == ResultsTab::Plan && !has_plan { ResultsTab::Results } else { t.results_tab };
        let id = t.id;
        let shown = self.tabs.get(&id).and_then(|u| u.shown);

        // the strip: Results, Messages, Plan, then the run's state
        let mut strip = h_flex().id("results-strip").h(px(30.)).px_2().gap_3().border_b_1().border_color(theme.border).bg(theme.sidebar).text_sm();
        for (which, label) in [(ResultsTab::Results, "Results"), (ResultsTab::Messages, "Messages"), (ResultsTab::Plan, "Plan")] {
            if which == ResultsTab::Plan && !has_plan {
                continue;
            }
            let text = match which {
                ResultsTab::Results if data_sets.len() > 1 => format!("{label} ({})", data_sets.len()),
                ResultsTab::Messages if errors > 0 => format!("{label} ({errors} error{})", if errors == 1 { "" } else { "s" }),
                _ => label.to_string(),
            };
            let selected = pane == which;
            strip = strip.child(
                div()
                    .id(SharedString::from(format!("results-tab-{label}")))
                    .role(Role::Tab)
                    .aria_label(format!("results tab {label}"))
                    .aria_selected(selected)
                    .test_support()
                    .px_1()
                    .py_1()
                    .when(selected, |d| d.text_color(theme.primary).border_b_2().border_color(theme.primary))
                    .when(!selected, |d| d.text_color(theme.muted_foreground))
                    .child(text)
                    .on_click(cx.listener(move |v, _, _, cx| {
                        if let Some(t) = v.active_index().and_then(|i| v.wb.state.tabs.get_mut(i)) {
                            t.results_tab = which;
                        }
                        cx.notify();
                    })),
            );
        }
        let (status, color) = match run.state {
            RunViewState::Running => ("Executing…", theme.muted_foreground),
            RunViewState::Paused => ("Paused at row cap", theme.warning),
            RunViewState::Cancelling => ("Cancelling…", theme.muted_foreground),
            RunViewState::Done => ("Completed", theme.success),
            RunViewState::Failed => ("Completed with errors", theme.danger),
            RunViewState::Cancelled => ("Cancelled", theme.muted_foreground),
        };
        strip = strip.child(div().text_xs().text_color(color).child(status)).child(div().flex_1());
        // the layout and side buttons are on the tools row under the grid (grid::extras)
        if run.state == RunViewState::Paused {
            strip = strip.child(Button::new("fetch-more").xsmall().ghost().label("Fetch the rest").on_click(cx.listener(|v, _, _, cx| {
                if let Some(i) = v.active_index() {
                    v.op(|s, c| ops::results_action(s, c, i, ResultsAction::FetchMore { rows: None }), cx);
                }
            })));
        }
        if let Some(set) = shown.filter(|_| pane == ResultsTab::Results) {
            if !run.result_sets[set].grid.view.is_identity() {
                strip = strip.child(Button::new("clear-view").xsmall().ghost().label("Clear sort and filters").on_click(cx.listener(move |v, _, _, cx| {
                    if let Some(i) = v.active_index() {
                        v.op(|s, c| ops::results_action(s, c, i, ResultsAction::ApplyView { set, spec: Default::default() }), cx);
                    }
                })));
            }
        }

        let body: AnyElement = match pane {
            ResultsTab::Results if crate::popout::is_out(self, id, crate::popout::Kind::Results) => crate::popout::placeholder(id, crate::popout::Kind::Results, cx),
            ResultsTab::Results => self.render_sets(i, window, cx),
            ResultsTab::Messages => crate::messages::render(self, i, true, cx),
            ResultsTab::Plan if crate::popout::is_out(self, self.wb.state.tabs[i].id, crate::popout::Kind::Plan) => crate::popout::placeholder(self.wb.state.tabs[i].id, crate::popout::Kind::Plan, cx),
            ResultsTab::Plan => self.render_plans(i, window, cx),
        };
        // never wider than the group: a wide child (a chart's strip, a long message) scrolls or
        // clips inside instead of widening the pane
        v_flex().flex_1().min_h_0().min_w_0().size_full().overflow_hidden().child(strip).child(body).into_any_element()
    }

    /// The Results pane of tab `i`, under its strip or in a window of its own: every set the layout
    /// shows, as a grid or as what replaces it (a chart, a pivot, a graph, a map), and the tools.
    pub(crate) fn render_sets(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let t = &self.wb.state.tabs[i];
        let id = t.id;
        let Some(run) = t.run.as_ref() else { return div().into_any_element() };
        let data_sets: Vec<usize> = run.result_sets.iter().enumerate().filter(|(_, s)| !s.is_plan).map(|(i, _)| i).collect();
        let shown = self.tabs.get(&id).and_then(|u| u.shown);
        if data_sets.is_empty() {
            let text = if run.is_live() { "Waiting for results…" } else if run.rows_affected.is_empty() { "The query returned no result sets." } else { "Command(s) completed successfully." };
            let message = div().id("no-results").role(Role::Status).aria_label(text).test_support().flex_1().p_4().text_sm().text_color(theme.muted_foreground).child(text);
            // the history stays, so another run is a click away
            return match crate::grid::results::tools::history_bar(self, i, cx) {
                Some(bar) => v_flex().flex_1().min_h_0().child(message).child(bar).into_any_element(),
                None => message.into_any_element(),
            };
        }
        if tiled_sets(run).is_some() {
            return self.render_tiled(i, window, cx);
        }
        let mut col = v_flex().flex_1().min_h_0().min_w_0();
        // one set at a time, a tab for each
        if data_sets.len() > 1 {
            let active = shown.unwrap_or(data_sets[0]);
            col = col.child(h_flex().id("set-tabs").px_2().gap_2().h(px(26.)).text_xs().children(data_sets.iter().enumerate().map(|(n, &set)| {
                let rows = run.result_sets[set].rs.visible_count();
                let selected = set == active;
                div()
                    .id(("set-tab", n))
                    .role(Role::Tab)
                    .aria_label(format!("result set tab {}", n + 1))
                    .aria_selected(selected)
                    .test_support()
                    .px_2()
                    .py_0p5()
                    .rounded_sm()
                    .when(selected, |d| d.bg(theme.accent).text_color(theme.accent_foreground))
                    .when(!selected, |d| d.text_color(theme.muted_foreground).hover(|s| s.bg(theme.list_hover)))
                    .child(format!("Result {}  ·  {} rows", n + 1, fmt_count(rows as u64)))
                    .on_click(cx.listener(move |v, _, _, cx| {
                        if let Some(r) = v.wb.state.tab_mut(id).and_then(|t| t.run.as_mut()) {
                            r.active_set = Some(set);
                        }
                        cx.notify();
                    }))
            })));
        }
        match shown.and_then(|set| crate::setviews::render(self, i, set, window, cx)) {
            Some(el) => col = col.child(div().flex_1().min_h_0().child(el)),
            None => {
                if let Some(g) = self.tabs.get(&id).map(|u| u.grid.clone()) {
                    col = col.child(div().flex_1().min_h_0().child(crate::grid::dense(DataTable::new(&g).stripe(true))));
                }
            }
        }
        if let Some(set) = shown {
            col = col.children(crate::grid::extras(self, i, set, window, cx));
        }
        col.into_any_element()
    }

    /// The Plan pane: the viewer on the plan in view. A Spark `EXPLAIN` shows as text.
    pub(crate) fn render_plans(&mut self, tab: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(run) = self.wb.state.tabs[tab].run.as_ref() else { return div().into_any_element() };
        if run.plans.is_empty() {
            let sections = run.text_plan.clone().unwrap_or_default();
            return v_flex()
                .id("text-plan")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p_2()
                .gap_2()
                .text_sm()
                .font_family(crate::fonts::mono())
                .children(sections.into_iter().map(|(title, text)| v_flex().child(div().text_color(theme.muted_foreground).child(title)).child(div().child(text))))
                .into_any_element();
        }
        let shown = run.shown_plan.min(run.plans.len() - 1);
        crate::plan::render(self, tab, shown, window, cx)
    }

    /// While files hover over the window: a card naming each file and what the drop does with it.
    fn render_drop_hint(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        // the files left the window, or were dropped somewhere else
        if !cx.has_active_drag() {
            self.hovering = None;
        }
        let (paths, lines) = self.hovering.as_ref()?;
        let theme = cx.theme().clone();
        let more = paths.len() - lines.len();
        let row = |(i, (name, what, ok)): (usize, &(String, String, bool))| {
            let color = if *ok { theme.muted_foreground } else { theme.warning };
            h_flex()
                .id(("drop-line", i))
                .role(Role::Status)
                .aria_label(format!("drop {name}: {what}"))
                .test_support()
                .gap_2()
                .text_sm()
                .child(div().text_color(color).child(crate::kit::icon(if *ok { crate::kit::ph::FILE } else { crate::kit::ph::PROHIBIT })))
                .child(div().font_weight(FontWeight::SEMIBOLD).max_w(px(260.)).truncate().child(name.clone()))
                .child(div().flex_1().min_w_0().truncate().text_color(color).child(what.clone()))
        };
        let card = v_flex()
            .w(px(560.))
            .max_w_full()
            .p_4()
            .gap_1()
            .rounded_lg()
            .bg(theme.popover)
            .border_1()
            .border_color(theme.border)
            .shadow_lg()
            .child(h_flex().gap_2().pb_1().text_color(theme.primary).child(crate::kit::icon(crate::kit::ph::DOWNLOAD_SIMPLE)).child("Drop to open"))
            .children(lines.iter().enumerate().map(row))
            .when(more > 0, |d| d.child(div().text_sm().text_color(theme.muted_foreground).child(format!("… and {more} more"))));
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .p_4()
                .flex()
                .items_center()
                .justify_center()
                .bg(theme.background.opacity(0.6))
                .border_2()
                .border_color(theme.primary)
                .child(card)
                .into_any_element(),
        )
    }

    /// The status bar: what the tab is connected to, the run (time, rows), the selection's
    /// aggregates, a flash message; on the right the Spark session, the language, the cursor and
    /// the file.
    fn render_status(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        use cobalt_workbench::state::fmt_duration;
        let theme = cx.theme().clone();
        let settings = &self.wb.settings;
        let mut left = h_flex().gap_3().min_w_0().overflow_hidden();
        let mut right = h_flex().gap_3().flex_none();
        let sep = || div().w(px(1.)).h(px(12.)).bg(theme.border);
        let cursor = self.wb.state.active().and_then(|t| self.tabs.get(&t.id)).map(|u| {
            let e = u.editor.read(cx);
            let sels = e.selections();
            let pos = e.cursor_position();
            // only a selection needs the text, which is copied to read it
            let selected = if sels.iter().any(|(r, _)| !r.is_empty()) {
                let text = e.value();
                sels.iter().map(|(r, _)| text.get(r.clone()).map_or(0, |s| s.chars().count())).sum()
            } else {
                0
            };
            cobalt_workbench::editor_core::status_text(pos.line as usize + 1, pos.character as usize + 1, sels.len(), selected)
        });
        if let Some(t) = self.wb.state.active() {
            if let Some(tt) = &t.tabular {
                left = left.child(div().child(format!("{} · {}", tt.target.model(), tt.target.host_label())));
                let text = match self.wb.state.model_catalogs.get(&tt.model_key()) {
                    Some(cobalt_workbench::state::Loadable::Loaded(c)) => format!("{} tables · {} measures", c.tables.len(), c.measure_count()),
                    Some(cobalt_workbench::state::Loadable::Loading) => "loading the model…".to_string(),
                    Some(cobalt_workbench::state::Loadable::Failed(e)) => format!("model not loaded: {}…", e.lines().next().unwrap_or("").chars().take(60).collect::<String>()),
                    _ => "semantic model".to_string(),
                };
                left = left.child(div().text_color(theme.muted_foreground).child(text)).child(div().id("status-transport").text_color(theme.muted_foreground).child(tt.transport_label(settings)).tooltip(|window, cx| crate::kit::tip("The transport of the last run. To choose Auto, the Arrow query API, or XMLA, go to Settings › Connections › Semantic models.", window, cx)));
            } else if t.local.is_some() {
                left = left.child(div().child(format!("Local · {} tables", self.wb.local.tables().len())));
            } else if let Some(sp) = &t.spark {
                let (label, ready) = cobalt_workbench::sparkq::session_label(&self.wb.state, &settings.spark);
                let lh = match (&sp.lakehouse_name, sp.workspace_name.is_empty()) {
                    (Some(lh), false) => format!("{lh} ({})", sp.workspace_name),
                    (Some(lh), true) => lh.clone(),
                    (None, _) => "no lakehouse".into(),
                };
                left = left.child(div().size(px(7.)).rounded_full().bg(if ready { theme.success } else { theme.muted_foreground })).child(div().child(lh)).child(div().text_color(theme.muted_foreground).child(label));
            } else {
                let conn = match &t.conn {
                    ConnState::Connected { engine, spid, database } => {
                        let name = t.profile.as_ref().map(|p| p.display_name()).unwrap_or_default();
                        Some((format!("{name} · {database}"), format!("{}{}", engine.short_label(), spid.map(|s| format!(" · SPID {s}")).unwrap_or_default())))
                    }
                    _ => None,
                };
                match conn {
                    Some((name, detail)) => {
                        let label = format!("{name}   {detail}");
                        left = left
                            .child(div().size(px(7.)).rounded_full().bg(theme.success))
                            .child(div().id("status-connection").role(Role::Status).aria_label(label).test_support().child(name))
                            .child(div().text_color(theme.muted_foreground).child(detail));
                    }
                    None => {
                        let text = if matches!(t.conn, ConnState::Connecting) { connecting(t) } else { "Not connected".into() };
                        left = left.child(div().id("status-connection").role(Role::Status).aria_label(text.clone()).test_support().text_color(theme.muted_foreground).child(text));
                    }
                }
            }
            if let Some(nb) = t.notebook.as_deref() {
                let total = nb.cells.len();
                let code = nb.nb.cells.iter().filter(|c| c.kind == cobalt_notebook::CellKind::Code).count();
                let ran = nb.cells.iter().filter(|c| c.run.is_some()).count();
                left = left.child(sep()).child(div().text_color(theme.muted_foreground).child(format!("{total} cell{} · {code} code · {ran} with output", if total == 1 { "" } else { "s" })));
            }
            if let Some(r) = &t.run {
                let live = r.is_live();
                let elapsed = if live && r.state != RunViewState::Paused { r.started.elapsed() } else { r.elapsed };
                let state = state_word(r.state);
                let rows: u64 = r.result_sets.iter().filter(|s| !s.is_plan).map(|s| s.rs.row_count() as u64).sum();
                let affected: u64 = r.rows_affected.iter().sum();
                let rows_text = if rows > 0 || affected == 0 { format!("{} rows", fmt_count(rows)) } else { format!("{} rows affected", fmt_count(affected)) };
                left = left
                    .child(sep())
                    .child(div().id("status-run").role(Role::Status).aria_label(state).test_support().text_color(if live { theme.primary } else { theme.foreground }).child(fmt_duration(elapsed)))
                    .child(div().id("status-rows").role(Role::Status).aria_label(rows_text.clone()).test_support().child(rows_text));
            }
            if let Some(p) = &t.file_path {
                right = right.child(div().text_color(theme.muted_foreground).child(p.display().to_string()));
            }
            let lang = if t.tabular.as_ref().map(|tt| tt.may_use_xmla(settings)).unwrap_or(false) {
                "DAX / MDX"
            } else if t.tabular.is_some() {
                "DAX"
            } else if t.spark.is_some() {
                "Spark SQL"
            } else if t.local.is_some() {
                "Local SQL"
            } else if t.syntax() == cobalt_workbench::editor_text::Syntax::Kql {
                "KQL"
            } else if let Some(p) = t.profile.as_ref().filter(|p| p.engine != cobalt_core::EngineFamily::Tds) {
                p.engine.label()
            } else {
                "MSSQL"
            };
            if let Some(text) = cursor {
                right = right.child(div().id("status-cursor").role(Role::Status).aria_label(text.clone()).test_support().child(text));
            }
            right = right.child(div().id("status-language").role(Role::Status).aria_label(format!("language: {lang}")).test_support().text_color(theme.muted_foreground).child(lang));
        }
        if let Some(text) = self.wb.state.active_mut().and_then(cobalt_workbench::results::summary::selection_summary) {
            left = left.child(sep()).child(div().id("status-selection").role(Role::Status).aria_label(text.clone()).test_support().child(text).tooltip(|window, cx| crate::kit::tip("Aggregates over the selected cells (the first 200,000)", window, cx)));
        }
        if let Some((msg, at)) = &self.wb.state.status_flash {
            if at.elapsed().as_secs_f32() < 4.0 {
                left = left.child(sep()).child(div().text_color(theme.primary).child(msg.clone()));
            }
        }
        if let Some(p) = &self.wb.state.export_progress {
            let (done, total) = *p.lock();
            let text = if total == 0 { format!("Exporting {} rows", fmt_count(done as u64)) } else { format!("Exporting {} / {}", fmt_count(done as u64), fmt_count(total as u64)) };
            right = right.child(div().text_color(theme.primary).child(text));
        }
        // the local Spark session, once anything has used it
        let k = &self.wb.state.kernel;
        let show_kernel = !matches!(k.state, cobalt_workbench::kernel::KernelState::Stopped) || self.wb.state.tabs.iter().any(|t| t.notebook.as_deref().map(|nb| nb.kernel == cobalt_workbench::state::NotebookKernel::Spark).unwrap_or(false));
        if show_kernel {
            let color = match &k.state {
                cobalt_workbench::kernel::KernelState::Ready { .. } if k.busy.is_some() => theme.primary,
                cobalt_workbench::kernel::KernelState::Ready { .. } => theme.success,
                cobalt_workbench::kernel::KernelState::Starting { .. } => theme.warning,
                cobalt_workbench::kernel::KernelState::Failed(_) => theme.danger,
                cobalt_workbench::kernel::KernelState::Stopped => theme.muted_foreground,
            };
            let mut label = if k.busy.is_some() { format!("{} · running a cell", k.state_label()) } else { k.state_label() };
            if !k.contexts.is_empty() {
                label.push_str(&format!(" · {} tab{}", k.contexts.len(), if k.contexts.len() == 1 { "" } else { "s" }));
            }
            right = right.child(div().id("status-spark").text_color(color).child(label).tooltip(|window, cx| crate::kit::tip("The local Spark session, shared by Spark notebooks and Spark tabs (one context per tab).", window, cx)));
        }
        if let Some(j) = &self.wb.state.bacpac {
            let label = j.label();
            let color = if matches!(j.phase, cobalt_workbench::bacpac::Phase::Failed(_)) { theme.danger } else { theme.primary };
            right = right.child(
                h_flex()
                    .id("status-bacpac")
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .test_support()
                    .cursor_pointer()
                    .text_color(color)
                    .child(label)
                    .tooltip(|window, cx| crate::kit::tip("Show it", window, cx))
                    .on_click(cx.listener(|v, _, _, cx| {
                        if !v.wb.state.dialog.is_open() {
                            v.wb.state.dialog = cobalt_workbench::state::Dialog::Bacpac;
                        }
                        cx.notify();
                    })),
            );
        }
        if cobalt_core::diag::is_on() {
            right = right.child(
                h_flex()
                    .id("status-diagnostics")
                    .role(Role::Button)
                    .aria_label("Collecting diagnostics")
                    .test_support()
                    .gap_1()
                    .cursor_pointer()
                    .text_color(theme.primary)
                    .child(crate::kit::icon(crate::kit::ph::RECORD))
                    .child("Collecting diagnostics")
                    .tooltip(|window, cx| crate::kit::tip("Cobalt keeps steps and times for a report. Click to see it, or to stop.", window, cx))
                    .on_click(cx.listener(|v, _, window, cx| v.command(Command::Diagnostics, window, cx))),
            );
        }
        let agents = self.wb.agents.present();
        if !agents.is_empty() {
            let label = if agents.len() == 1 { "Agent connected".to_string() } else { format!("{} agents connected", agents.len()) };
            right = right.child(
                h_flex()
                    .id("status-agents")
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .test_support()
                    .gap_1()
                    .cursor_pointer()
                    .text_color(theme.primary)
                    .child(crate::kit::icon(crate::kit::ph::ROBOT))
                    .child(label)
                    .tooltip(move |window, cx| crate::kit::tip(format!("{}. Click for what it did, and to stop it.", agents.join(", ")), window, cx))
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.wb.state.agents_open = !v.wb.state.agents_open;
                        cx.notify();
                    })),
            );
        }
        h_flex()
            .h(px(24.))
            .px_2()
            .gap_4()
            .justify_between()
            .border_t_1()
            .border_color(theme.border)
            .bg(theme.sidebar)
            .text_xs()
            .child(left)
            .child(right)
    }

    fn render_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let card = |title: String| {
            v_flex()
                .id("dialog")
                .role(Role::Dialog)
                .aria_label(title.clone())
                .test_support()
                .w(px(460.))
                .p_4()
                .gap_3()
                .rounded_lg()
                .bg(theme.background)
                .border_1()
                .border_color(theme.border)
                .shadow_lg()
                .child(div().text_lg().child(title))
        };
        // the dialogs module draws every dialog but these two
        if !matches!(self.wb.state.dialog, Dialog::None | Dialog::Password { .. } | Dialog::ChangeConnection { .. }) {
            if let Some(el) = crate::dialogs::render(self, window, cx) {
                return Some(modal(el, cx));
            }
        }
        let body = match &self.wb.state.dialog {
            Dialog::None => return None,
            Dialog::Password { profile, error, remember, .. } => {
                if self.password_for != Some(profile.id) {
                    self.password_for = Some(profile.id);
                    self.password.update(cx, |p, cx| {
                        p.set_value("", window, cx);
                        p.focus(window, cx);
                    });
                }
                let user = match &profile.auth {
                    cobalt_core::AuthMethod::SqlLogin { user, .. } => user.clone(),
                    _ => String::new(),
                };
                let quack = profile.engine == cobalt_core::EngineFamily::Quack;
                let title = format!("{} for {}", if quack { "Token" } else { "Password" }, profile.display_name());
                let remember = *remember;
                card(title.clone())
                    .child(div().text_sm().text_color(theme.muted_foreground).child(if quack { format!("DuckDB server {}", profile.server) } else { format!("{user} on {}", profile.server) }))
                    .child(Input::new(&self.password).aria_label(title))
                    .when_some(error.clone(), |d, e| d.child(div().text_sm().text_color(theme.danger).child(e)))
                    .child(Checkbox::new("remember").label("Remember in the OS keychain").checked(remember).on_click(cx.listener(|v, checked: &bool, _, cx| {
                        if let Dialog::Password { remember, .. } = &mut v.wb.state.dialog {
                            *remember = *checked;
                        }
                        cx.notify();
                    })))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(Button::new("connect").primary().label("Connect").on_click(cx.listener(|v, _, window, cx| v.submit_password(window, cx))))
                            .child(Button::new("cancel-dialog").label("Cancel").on_click(cx.listener(|v, _, _, cx| v.cancel_dialog(cx)))),
                    )
                    .into_any_element()
            }
            Dialog::ChangeConnection { tab_index } => {
                let tab_index = *tab_index;
                let current = self.wb.state.tabs.get(tab_index).and_then(|t| t.profile.as_ref()).map(|p| p.id);
                if self.choose_for != Some(tab_index) {
                    self.choose_for = Some(tab_index);
                    self.choose_filter.clear();
                    let rows = crate::choose::rows(&self.wb.state.library, "");
                    // start on the tab's own connection when it has one
                    self.choose_ix = rows.iter().position(|r| r.id().is_some() && r.id() == current).unwrap_or_else(|| crate::choose::first(&rows));
                    self.choose_scroll.scroll_to_item(self.choose_ix);
                    window.focus(&self.choose_focus, cx);
                }
                let rows = crate::choose::rows(&self.wb.state.library, &self.choose_filter);
                let chosen = self.choose_ix;
                let filter = self.choose_filter.clone();
                let none = rows.is_empty();
                let search = h_flex()
                    .id("choose-filter")
                    .role(Role::SearchInput)
                    .aria_label("filter connections")
                    .test_support()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .border_1()
                    .border_color(theme.border)
                    .text_sm()
                    .child(crate::kit::icon(crate::kit::ph::MAGNIFYING_GLASS).text_color(theme.muted_foreground))
                    .child(if filter.is_empty() {
                        div().text_color(theme.muted_foreground).child("Type to filter")
                    } else {
                        div().child(filter.clone())
                    });
                let list = v_flex().id("choose-list").max_h(px(380.)).overflow_y_scroll().track_scroll(&self.choose_scroll).children(rows.into_iter().enumerate().map(|(i, r)| match r {
                    crate::choose::Pick::Group { name, color, depth, count } => h_flex()
                        .id(("choose", i))
                        .gap_2()
                        .pl(px(8. + 14. * depth as f32))
                        .pr_2()
                        .pt_2()
                        .pb(px(2.))
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(crate::kit::icon(crate::kit::ph::FOLDER).text_color(rgb_hsla(color)))
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
                        .child(div().text_color(theme.muted_foreground.opacity(0.7)).child(count.to_string()))
                        .into_any_element(),
                    crate::choose::Pick::Conn { id, name, detail, color, depth } => {
                        let label = if detail.is_empty() { name.clone() } else { format!("{name}   {detail}") };
                        h_flex()
                            .id(("choose", i))
                            .role(Role::Button)
                            .aria_label(label)
                            .test_support()
                            .gap_2()
                            .pl(px(8. + 14. * depth as f32))
                            .pr_2()
                            .py_1()
                            .rounded_md()
                            .text_sm()
                            .hover(|s| s.bg(theme.list_hover))
                            .when(i == chosen, |d| d.bg(theme.list_active))
                            .child(match color {
                                Some(c) => div().size(px(8.)).flex_shrink_0().rounded_full().bg(rgb_hsla(c)),
                                None => div().size(px(8.)).flex_shrink_0().rounded_full().border_1().border_color(theme.muted_foreground.opacity(0.6)),
                            })
                            .child(div().flex_shrink_0().max_w(px(220.)).truncate().child(name))
                            .child(div().flex_1().min_w_0().truncate().text_xs().text_color(theme.muted_foreground).child(detail))
                            .when(current == Some(id), |d| d.child(div().flex_shrink_0().text_xs().text_color(theme.muted_foreground).child("current")))
                            .on_click(cx.listener(move |v, _, window, cx| v.choose_connection(tab_index, id, window, cx)))
                            .into_any_element()
                    }
                }));
                card("Choose a connection".into())
                    .w(px(560.))
                    .track_focus(&self.choose_focus)
                    .child(search)
                    .child(list)
                    .when(none, |d| {
                        let msg = if filter.is_empty() { "No connections yet. Add one from the Servers sidebar." } else { "No connection matches." };
                        d.child(div().px_2().text_sm().text_color(theme.muted_foreground).child(msg))
                    })
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().flex_1().text_xs().text_color(theme.muted_foreground).child("\u{2191}\u{2193} to move, Enter to connect, Esc to cancel"))
                            .child(Button::new("cancel-dialog").label("Cancel").on_click(cx.listener(move |v, _, _, cx| {
                                if let Some(t) = v.wb.state.tabs.get_mut(tab_index) {
                                    t.pending_run = None;
                                }
                                v.cancel_dialog(cx);
                            }))),
                    )
                    .into_any_element()
            }
            other => {
                // not ported yet: say so instead of leaving a dialog nobody can see
                let name = dialog_name(other);
                card(format!("{name}: not available yet"))
                    .child(Button::new("cancel-dialog").label("Close").on_click(cx.listener(|v, _, _, cx| v.cancel_dialog(cx))))
                    .into_any_element()
            }
        };
        // Enter confirms and Escape cancels, from the password box or the picker
        let keys = cx.listener(|v, e: &KeyDownEvent, window, cx| {
            let m = &e.keystroke.modifiers;
            if m.control || m.alt || m.platform {
                return;
            }
            if v.dialog_key(&e.keystroke.key, window, cx) || v.choose_type(e.keystroke.key_char.as_deref(), cx) {
                cx.stop_propagation();
            }
        });
        Some(modal(div().key_context("CobaltDialog").on_key_down(keys).child(body).into_any_element(), cx))
    }

    pub(crate) fn submit_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pw = self.password.read(cx).value().to_string();
        if let Dialog::Password { password, .. } = &mut self.wb.state.dialog {
            *password = pw;
        }
        self.submit_password_value(window, cx);
    }

    /// Connect with the password already in the dialog's state.
    pub(crate) fn submit_password_value(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.password_for = None;
        self.op(ops::submit_password, cx);
        self.sync_tabs(window, cx);
    }

    /// Escape that reached the window: close the open dialog, Settings or the palette, else the
    /// newest floating window. False when nothing was open.
    fn escape_fallback(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.wb.state.palette_open {
            self.wb.state.palette_open = false;
            self.wb.state.palette_query.clear();
        } else if self.wb.state.settings_open {
            self.wb.state.settings_open = false;
            self.wb.state.settings_draft = None;
        } else if !matches!(self.wb.state.dialog, Dialog::None) {
            if matches!(self.wb.state.dialog, Dialog::Password { .. } | Dialog::ChangeConnection { .. }) {
                self.dialog_key("escape", window, cx);
            } else {
                crate::dialogs::escape(self, window, cx);
            }
        } else {
            return crate::floats::close_top(self, window, cx);
        }
        cx.notify();
        true
    }

    pub(crate) fn cancel_dialog(&mut self, cx: &mut Context<Self>) {
        // no password, no connection: the tab isn't connecting any more, and its run doesn't wait
        if let Dialog::Password { purpose: cobalt_workbench::state::ConnectPurpose::Tab { tab, .. }, .. } = std::mem::take(&mut self.wb.state.dialog) {
            if let Some(t) = self.wb.state.tab_mut(tab) {
                t.conn = cobalt_workbench::state::ConnState::Disconnected;
                t.pending_run = None;
            }
        }
        self.password_for = None;
        self.choose_for = None;
        cx.notify();
    }

    /// Connect tab `tab_index` with profile `id` (a row of the connection picker).
    fn choose_connection(&mut self, tab_index: usize, id: cobalt_core::ProfileId, window: &mut Window, cx: &mut Context<Self>) {
        self.wb.state.dialog = Dialog::None;
        self.choose_for = None;
        let Some(tab) = self.wb.state.tabs.get(tab_index).map(|t| t.id) else { return };
        if let Some(p) = self.wb.state.library.profile(id).cloned() {
            self.op(|s, c| ops::begin_connect(s, c, p, cobalt_workbench::state::ConnectPurpose::Tab { tab, database: None }), cx);
        }
        self.sync_tabs(window, cx);
        cx.notify();
    }

    /// A key in the password prompt or the connection picker: Enter confirms, Escape cancels, the
    /// arrows move the picker's highlight. Returns whether the key was used.
    fn dialog_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match (&self.wb.state.dialog, key) {
            (Dialog::Password { .. }, "enter") => self.submit_password(window, cx),
            (Dialog::Password { .. }, "escape") => self.cancel_dialog(cx),
            (Dialog::ChangeConnection { tab_index }, k) => {
                let tab_index = *tab_index;
                let rows = crate::choose::rows(&self.wb.state.library, &self.choose_filter);
                match k {
                    "down" | "up" => {
                        self.choose_ix = crate::choose::step(&rows, self.choose_ix, k == "down");
                        self.choose_scroll.scroll_to_item(self.choose_ix);
                    }
                    "enter" => {
                        let Some(id) = rows.get(self.choose_ix).and_then(|r| r.id()) else { return false };
                        self.choose_connection(tab_index, id, window, cx);
                    }
                    "backspace" if !self.choose_filter.is_empty() => {
                        self.choose_filter.pop();
                        self.refilter();
                    }
                    "escape" if !self.choose_filter.is_empty() => {
                        self.choose_filter.clear();
                        self.refilter();
                    }
                    "escape" => {
                        if let Some(t) = self.wb.state.tabs.get_mut(tab_index) {
                            t.pending_run = None;
                        }
                        self.cancel_dialog(cx);
                    }
                    _ => return false,
                }
                cx.notify();
            }
            _ => return false,
        }
        true
    }

    /// Typed text in the connection picker narrows it. Returns whether it was used.
    fn choose_type(&mut self, typed: Option<&str>, cx: &mut Context<Self>) -> bool {
        let Dialog::ChangeConnection { .. } = self.wb.state.dialog else { return false };
        let Some(t) = typed.filter(|t| !t.is_empty() && t.chars().all(|c| !c.is_control())) else { return false };
        self.choose_filter.push_str(t);
        self.refilter();
        cx.notify();
        true
    }

    /// After the picker's filter changes: highlight its first match and scroll to the top.
    fn refilter(&mut self) {
        let rows = crate::choose::rows(&self.wb.state.library, &self.choose_filter);
        self.choose_ix = crate::choose::first(&rows);
        self.choose_scroll.scroll_to_item(self.choose_ix);
    }

    pub(crate) fn render_toasts(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        v_flex().absolute().bottom(px(32.)).right(px(12.)).gap_2().children(self.toasts.iter().enumerate().map(|(i, t)| {
            let color = match t.kind {
                ToastKind::Error => theme.danger,
                ToastKind::Warning => theme.warning,
                ToastKind::Success => theme.success,
                ToastKind::Info => theme.info,
            };
            div()
                .id(("toast", i))
                .role(Role::Alert)
                .aria_label(t.text.clone())
                .test_support()
                .max_w(px(420.))
                .px_3()
                .py_2()
                .rounded_md()
                .bg(theme.popover)
                .border_l_4()
                .border_color(color)
                .shadow_md()
                .text_sm()
                .child(t.text.clone())
        }))
    }
}

impl Render for CobaltView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.pump(window, cx);
        crate::floats::begin();
        let theme = cx.theme().clone();
        let main = v_flex().flex_1().h_full().min_w_0().child(self.render_main(window, cx));
        let sidebar = self.render_sidebar(window, cx);
        let status = self.render_status(cx);
        let dialog = self.render_dialog(window, cx);
        let mut overlays = crate::grid::overlays(self, window, cx);
        overlays.extend(crate::overlays::render(self, window, cx));
        if crate::floats::end(window, cx) {
            self.focus_editor(window, cx);
        }
        let toasts = self.render_toasts(cx);
        let menu_bar = self.render_menu_bar(cx);
        let drop_hint = self.render_drop_hint(cx);
        let fallbacks = self.fonts_ui.fallbacks.clone();
        v_flex()
            .id("cobalt")
            .key_context(crate::keymap::CONTEXT)
            .track_focus(&self.focus)
            .size_full()
            // the downloaded font packs draw what the theme's font has no glyphs for
            .map(|mut d| {
                d.text_style().font_fallbacks = fallbacks;
                d
            })
            .bg(theme.background)
            .text_color(theme.foreground)
            .on_action(cx.listener(|v, c: &Cmd, window, cx| v.command(c.0, window, cx)))
            .on_action(cx.listener(|v, q: &crate::keymap::QueryShortcut, window, cx| {
                v.op(|s, c| ops::run_query_shortcut(s, c, &q.0), cx);
                v.sync_tabs(window, cx);
            }))
            // Escape that nothing else used: close what is open (a dialog whose focus went
            // elsewhere, then the newest floating window)
            .on_action(cx.listener(|v, _: &gpui_kit::component::input::Escape, window, cx| {
                if !v.escape_fallback(window, cx) {
                    cx.propagate();
                }
            }))
            .on_key_down(cx.listener(|v, e: &KeyDownEvent, window, cx| {
                let m = &e.keystroke.modifiers;
                if e.keystroke.key == "escape" && !(m.control || m.alt || m.platform || m.shift) && v.escape_fallback(window, cx) {
                    cx.stop_propagation();
                }
            }))
            .on_action(cx.listener(|v, _: &CopyCells, _, cx| {
                if let Some(ui) = v.wb.state.active().and_then(|t| v.tabs.get(&t.id)) {
                    ui.queue.borrow_mut().push(GridCmd::Copy(cobalt_workbench::copy::CopyKind::Tsv));
                }
                cx.notify();
            }))
            // files over the window: say what a drop will do with them
            .on_drag_move(cx.listener(|v, e: &DragMoveEvent<ExternalPaths>, _, cx| {
                let paths = e.drag(cx).paths();
                if v.hovering.as_ref().map(|h| h.0.as_slice()) != Some(paths) {
                    let paths = paths.to_vec();
                    let lines = cobalt_workbench::drop::hover_lines(&paths, &v.wb.settings.appearance.new_tab_kind);
                    v.hovering = Some((paths, lines));
                    cx.notify();
                }
            }))
            .on_drop(cx.listener(|v, paths: &ExternalPaths, _, cx| {
                v.hovering = None;
                v.dropped.extend(paths.paths().iter().cloned());
                cx.notify();
            }))
            .child(menu_bar)
            .child(h_flex().flex_1().min_h_0().child(sidebar).child(main))
            .child(status)
            .children(dialog)
            .children(overlays)
            .child(toasts)
            .children(drop_hint)
    }
}

impl CobaltView {
    /// The window is closing: save tabs, stop sessions.
    /// A bacpac export or import runs: show it instead of quitting, which would cut it off.
    pub fn hold_quit(&mut self, cx: &mut Context<Self>) -> bool {
        let hold = cobalt_workbench::bacpac::hold_quit(&mut self.wb.state);
        if hold {
            self.op(|_, cx| cx.toast(cobalt_workbench::state::ToastKind::Warning, "To quit, stop this first, or wait until it is done."), cx);
        }
        hold
    }

    pub fn shutdown(&mut self, cx: &mut Context<Self>) {
        crate::popout::close_all(self, cx);
        self.pull_editors(cx);
        self.wb.shutdown();
    }
}

/// A dialog body centred over a dimmed window. The window behind takes no pointer input; a click
/// on the dimmed part is the dialog's Escape (its Cancel), sent to the dialog's focus so each
/// dialog cancels its own way (the window's fallback closes it when the focus is elsewhere).
pub(crate) fn modal(body: AnyElement, cx: &mut Context<CobaltView>) -> AnyElement {
    div()
        .id("modal-backdrop")
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        // near black: the renderer draws a translucent pure black (lightness 0) as nothing
        .bg(gpui::hsla(0., 0., 0.02, 0.3))
        // a click outside closes it, except a long form (it would lose what you typed)
        .on_mouse_down(MouseButton::Left, cx.listener(|v, _, window, cx| {
            if !crate::dialogs::is_long_form(v) {
                window.dispatch_action(Box::new(gpui_kit::component::input::Escape), cx);
            }
            cx.stop_propagation();
        }))
        // the card takes its own clicks (and keeps them from the backdrop)
        .child(div().occlude().child(body))
        .into_any_element()
}

/// The result set the grid shows: the active one in the tabs layout, else the first.
fn shown_set(run: &cobalt_workbench::state::RunView) -> Option<usize> {
    let data = |i: &usize| run.result_sets.get(*i).is_some_and(|s| !s.is_plan);
    run.active_set.filter(data).or_else(|| run.result_sets.iter().position(|s| !s.is_plan))
}

/// A dialog's name, for the placeholder shown while it is not ported.
fn dialog_name(d: &Dialog) -> &'static str {
    match d {
        Dialog::Connection(_) => "Connection",
        Dialog::AuthWaiting { .. } => "Signing in",
        _ => "This dialog",
    }
}

/// A tab being dragged (its title follows the pointer).
#[derive(Clone)]
pub(crate) struct DragTab {
    tab: TabId,
    title: String,
}

impl Render for DragTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        div().px_2().py_1().rounded_md().border_1().border_color(theme.primary).bg(theme.popover).text_sm().child(crate::kit::glyph_text(&self.title))
    }
}

/// While a tab is dragged over a group's body: its edges split the group on that side, the
/// middle moves the tab into the group.
fn drop_zones(gid: cobalt_workbench::layout::GroupId, theme: &gpui_kit::component::Theme, cx: &mut Context<CobaltView>) -> AnyElement {
    use cobalt_workbench::layout::{Side, Target};
    let hl = theme.primary.opacity(0.25);
    let zone = |id: &'static str, target: Option<Side>, cx: &mut Context<CobaltView>| {
        div()
            .id(id)
            .absolute()
            .drag_over::<DragTab>(move |s, _, _, _| s.bg(hl))
            .on_drop(cx.listener(move |v, d: &DragTab, window, cx| {
                let t = match target {
                    Some(side) => Target::Split { group: gid, side },
                    None => Target::Strip { group: gid, index: usize::MAX },
                };
                ops::move_tab(&mut v.wb.state, d.tab, t);
                v.sync_tabs(window, cx);
                cx.notify();
            }))
    };
    div()
        .absolute()
        .size_full()
        .child(zone("drop-center", None, cx).top(relative(0.25)).bottom(relative(0.25)).left(relative(0.25)).right(relative(0.25)))
        .child(zone("drop-left", Some(Side::Left), cx).top_0().bottom_0().left_0().w(relative(0.25)))
        .child(zone("drop-right", Some(Side::Right), cx).top_0().bottom_0().right_0().w(relative(0.25)))
        .child(zone("drop-up", Some(Side::Up), cx).top_0().left(relative(0.25)).right(relative(0.25)).h(relative(0.25)))
        .child(zone("drop-down", Some(Side::Down), cx).bottom_0().left(relative(0.25)).right(relative(0.25)).h(relative(0.25)))
        .into_any_element()
}

/// A connection colour as a GPUI colour.
pub(crate) fn rgb_hsla(c: cobalt_core::Color) -> Hsla {
    gpui::rgb(((c.0 as u32) << 16) | ((c.1 as u32) << 8) | c.2 as u32).into()
}

/// A key for a split's saved ratios, in thousandths, so the panel group's state follows them.
fn ratio_key(ratios: &[f32]) -> String {
    ratios.iter().map(|r| ((r * 1000.0).round() as i32).to_string()).collect::<Vec<_>>().join("_")
}

/// The editor toolbar's labels in the order a narrow toolbar drops them (the button, its
/// tooltip and its accessible name stay); the rest (Run, the connection) go last.
const TOOLBAR_DROP: [&str; 9] = ["change-connection", "run-to-file", "disconnect", "parse", "format", "est-plan", "actual-plan", "cancel", "import-file"];

/// What a narrow editor toolbar can move into its ⋯ menu, first to last.
const TOOLBAR_MORE: [&str; 11] = ["format", "parse", "actual-plan", "est-plan", "run-to-file", "disconnect", "change-connection", "cancel", "exec-options", "toggle-results", "import-file"];

/// One thing a narrow toolbar gives up: a label rank (TOOLBAR_DROP's index; its length is every
/// other label) or a tool moved into ⋯ (TOOLBAR_MORE's index).
#[derive(Clone, Copy, PartialEq)]
enum ToolbarStep {
    Label(usize),
    Move(usize),
    /// The words of a Local tab's notes (`toolbar_note`): what a diff compares, the file's name.
    Info,
    /// A diff's class chips, which become one menu.
    Chips,
    Database,
}

/// The order a narrow toolbar gives things up: the secondary labels and a Local tab's notes, then the secondary tools
/// into ⋯, then the Run and connection labels, then Cancel and the right-hand buttons, then
/// the database picker's name. Level
/// `n` has the first `n` steps taken.
const TOOLBAR_STEPS: [ToolbarStep; TOOLBAR_LEVELS] = {
    use ToolbarStep::*;
    [Label(0), Label(1), Label(2), Label(3), Label(4), Label(5), Label(6), Info, Label(7), Label(8), Chips, Move(0), Move(1), Move(2), Move(3), Move(4), Move(5), Move(6), Move(10), Label(9), Move(7), Move(8), Move(9), Database]
};

/// Where a step comes in TOOLBAR_STEPS: it is taken at every level above this.
fn toolbar_step_at(step: ToolbarStep) -> usize {
    TOOLBAR_STEPS.iter().position(|s| *s == step).unwrap_or(usize::MAX)
}

/// A toolbar button's width without its label, gap included.
const TOOL_W: f32 = 36.0;

/// Drop levels that only take labels away: one per TOOLBAR_DROP entry, then all the rest.
const LABEL_LEVELS: usize = TOOLBAR_DROP.len() + 1;

/// The editor toolbar while it renders: its level (labels dropped, then tools moved into ⋯),
/// each label rank's estimated width, which tools could move, and the tools moved this time.
#[derive(Default)]
struct ToolbarBuild {
    level: usize,
    base: f32,
    labels: [f32; LABEL_LEVELS],
    movable: [bool; TOOLBAR_MORE.len()],
    db_label: f32,
    /// The width of the notes' words, and what a diff's chips take beyond their menu.
    info: f32,
    chips: f32,
    moved: Vec<(SharedString, bool, Command)>,
}

/// Toolbar levels: nothing given up (0) to every step taken.
const TOOLBAR_LEVELS: usize = LABEL_LEVELS + TOOLBAR_MORE.len() + 3;

impl ToolbarBuild {
    /// What the toolbar holds (a change forgets the widths measured for it), and for each level
    /// `k` the estimated width gained going from `k + 1` to `k` (`None`: nothing changes).
    fn shape(&self) -> (u64, [Option<f32>; TOOLBAR_LEVELS]) {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.base.to_bits().hash(&mut h);
        for w in &self.labels {
            w.to_bits().hash(&mut h);
        }
        self.movable.hash(&mut h);
        for w in [self.db_label, self.info, self.chips] {
            w.to_bits().hash(&mut h);
        }
        let mut gains = [None; TOOLBAR_LEVELS];
        for (k, g) in gains.iter_mut().enumerate() {
            *g = match TOOLBAR_STEPS[k] {
                ToolbarStep::Label(r) => (self.labels[r] > 0.0).then_some(self.labels[r]),
                // a tool back from ⋯ (the first one also takes the ⋯ button away)
                ToolbarStep::Move(m) => self.movable[m].then_some(if m == 0 { 0.0 } else { TOOL_W }),
                ToolbarStep::Info => (self.info > 0.0).then_some(self.info),
                ToolbarStep::Chips => (self.chips > 0.0).then_some(self.chips),
                ToolbarStep::Database => (self.db_label > 0.0).then_some(self.db_label),
            };
        }
        (h.finish(), gains)
    }
}

/// How a tab's editor toolbar fits its group, settled one step per paint. A bar that wrapped
/// overflows (drop one more thing); on one row the spacer between the tools and the right-hand
/// buttons is the slack, so the content is exactly the bar less the spacer. A level
/// down is taken only when its width (measured before, or estimated) fits and it has not been
/// seen overflowing at this width, so it never flips back and forth.
#[derive(Default)]
struct ToolbarFit {
    level: usize,
    sig: u64,
    gains: [Option<f32>; TOOLBAR_LEVELS],
    /// The content width measured at each level, for this shape.
    known: HashMap<usize, f32>,
    /// The widest bar each level overflowed, for this shape.
    too_wide: HashMap<usize, f32>,
    /// The spacer's width, from this paint.
    spacer: f32,
    /// The last paint: its level, the bar's width and height, and the spacer's width.
    measured: Option<(usize, f32, f32, f32)>,
}

impl ToolbarFit {
    fn reshape(&mut self, sig: u64, gains: [Option<f32>; TOOLBAR_LEVELS]) {
        if sig != self.sig {
            self.sig = sig;
            self.known.clear();
            self.too_wide.clear();
        }
        self.gains = gains;
    }

    /// Take the bar's width, whether it wrapped, and the spacer's width; true when the level
    /// changed (paint again).
    fn settle(&mut self, width: f32, wrapped: bool, spacer: f32) -> bool {
        let next = if wrapped {
            let w = self.too_wide.entry(self.level).or_insert(0.0);
            *w = w.max(width);
            (self.level + 1..=TOOLBAR_LEVELS).find(|&j| self.gains[j - 1].is_some())
        } else {
            let natural = width - spacer;
            self.known.insert(self.level, natural);
            (0..self.level).rev().find(|&j| self.gains[j].is_some()).filter(|&down| {
                if self.too_wide.get(&down).is_some_and(|w| *w >= width) {
                    return false;
                }
                // a little slack left over, so a level that only just fits is not taken
                let predicted = self.known.get(&down).copied().unwrap_or_else(|| natural + (down..self.level).filter_map(|k| self.gains[k]).sum::<f32>());
                predicted + 2.0 <= width
            })
        };
        match next {
            Some(l) if l != self.level => {
                self.level = l;
                true
            }
            _ => false,
        }
    }
}

/// The width of a toolbar label at the UI font (an estimate: about 7.4 px a character at 14 px).
fn toolbar_text_w(text: &str) -> f32 {
    text.chars().count() as f32 * 7.4
}

/// What a tab that connects says: for a bacpac, the step it is at and the time so far.
fn connecting(t: &cobalt_workbench::state::EditorTab) -> String {
    let file = t.profile.as_ref().is_some_and(|p| p.engine == cobalt_core::EngineFamily::Bacpac);
    match file.then(cobalt_local::bacpac::opening).flatten() {
        Some((step, time)) => format!("{step}… {}:{:02}", time.as_secs() / 60, time.as_secs() % 60),
        None => "Connecting…".into(),
    }
}
