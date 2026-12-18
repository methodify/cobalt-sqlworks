//! `CobaltView`: the window. Owns the [`Workbench`], runs its tick when a background task wakes
//! the window, keeps one editor and one grid per query tab in step with the workbench state, and
//! draws the shell: Servers tree, tab strip, editor, toolbar, results, status bar, dialogs.

use crate::grid::{Grid, GridCmd, Queue};
use crate::host::Wake;

use cobalt_workbench::actions::{ResultsAction, TreeAction};
use cobalt_workbench::ops;
use cobalt_workbench::state::{fmt_count, ConnState, Dialog, ResultsTab, RunMode, RunViewState, Selection, ToastKind};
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
    tab::{Tab, TabBar},
    table::{ColumnSort, DataTable, TableSelection, TableState},
    v_flex, ActiveTheme as _, Disableable as _, Sizable as _,
};
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;
use std::collections::HashMap;
use std::time::{Duration, Instant};

actions!(cobalt, [CopyCells]);

/// Keys the window binds itself (the command keys are in `keymap`).
pub fn bind_keys(cx: &mut App, settings: &cobalt_core::Settings) {
    crate::keymap::bind(cx, settings);
    cx.bind_keys([KeyBinding::new("ctrl-c", CopyCells, Some("DataTable"))]);
}

/// The widgets of one query tab.
pub(crate) struct TabUi {
    pub(crate) editor: Entity<EditorState>,
    /// The text last written into the editor from the state (or read back from it).
    pub(crate) synced: String,
    pub(crate) grid: Entity<TableState<Grid>>,
    /// The grid's requests (sort, copy, save, totals), drained each frame.
    pub(crate) queue: Queue,
    /// The result set (index into `run.result_sets`) the grid shows.
    pub(crate) shown: Option<usize>,
}

struct Toast {
    kind: ToastKind,
    text: SharedString,
    until: Instant,
}

#[allow(dead_code)] // the module states fill in as the port lands
pub struct CobaltView {
    pub(crate) wb: Workbench,
    /// The plan shown in the Plan pane, per run (index into `run.plans`).
    pub(crate) plan_shown: usize,
    pub(crate) tabs: HashMap<TabId, TabUi>,
    toasts: Vec<Toast>,
    pub(crate) focus: FocusHandle,
    password: Entity<InputState>,
    /// The dialog the password box was last filled for (so it is cleared once per prompt).
    password_for: Option<cobalt_core::ProfileId>,
    /// The next timed wake already scheduled (coalesces `request_repaint_after`).
    next_wake: Option<Instant>,
    // each module's widget state
    pub(crate) servers_ui: crate::servers::State,
    pub(crate) panes_ui: crate::panes::State,
    pub(crate) dialogs_ui: crate::dialogs::State,
    pub(crate) overlays_ui: crate::overlays::State,
    pub(crate) pages_ui: crate::pages::State,
    pub(crate) setviews_ui: crate::setviews::State,
}

impl CobaltView {
    pub fn new(mut wb: Workbench, wakes: UnboundedReceiver<Wake>, startup: Vec<(ToastKind, String)>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        wb.state.sidebar_visible = true;
        let password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let mut view = Self {
            wb,
            plan_shown: 0,
            tabs: HashMap::new(),
            toasts: Vec::new(),
            focus: cx.focus_handle(),
            password,
            password_for: None,
            next_wake: None,
            servers_ui: crate::servers::State::new(window, cx),
            panes_ui: Default::default(),
            dialogs_ui: Default::default(),
            overlays_ui: Default::default(),
            pages_ui: Default::default(),
            setviews_ui: Default::default(),
        };
        view.listen(wakes, cx);
        view.add_toasts(startup);
        view.sync_tabs(window, cx);
        view.focus.focus(window, cx);
        view
    }

    /// Receive wakes from background tasks: tick the workbench and redraw.
    fn listen(&mut self, mut wakes: UnboundedReceiver<Wake>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            while let Some(first) = wakes.next().await {
                let mut copies = Vec::new();
                let mut after: Option<Duration> = None;
                let mut handle = |w: Wake| match w {
                    Wake::Repaint => {}
                    Wake::After(d) => after = Some(after.map(|a| a.min(d)).unwrap_or(d)),
                    Wake::Copy(t) => copies.push(t),
                };
                handle(first);
                // coalesce whatever else is queued into one tick
                while let Ok(w) = wakes.try_recv() {
                    handle(w);
                }
                let ok = this
                    .update(cx, |v, cx| {
                        for t in copies.drain(..) {
                            cx.write_to_clipboard(ClipboardItem::new_string(t));
                        }
                        if let Some(d) = after {
                            v.schedule_wake(d, cx);
                        }
                        cx.notify();
                    })
                    .is_ok();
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
            let _ = this.update(cx, |v, cx| {
                v.next_wake = None;
                cx.notify();
            });
        })
        .detach();
    }

    /// One frame of workbench logic, then the widgets follow the state.
    fn pump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pull_editors(cx);
        self.drain_grid(cx);
        let tick = self.wb.tick(&[]);
        self.add_toasts(tick.toasts);
        if tick.close {
            window.remove_window();
        }
        let (_, toasts) = self.wb.apply_settings_patches();
        self.add_toasts(toasts);
        self.sync_tabs(window, cx);
        if let Some(t) = self.active_index().and_then(|i| self.wb.state.tabs.get_mut(i)) {
            if t.results_tab == ResultsTab::Plan {
                if let Some(pv) = t.run.as_mut().and_then(|r| r.plans.get_mut(self.plan_shown)) {
                    cobalt_workbench::plan::ensure_parsed(pv);
                }
            }
        }
        if self.wb.is_live() {
            self.schedule_wake(Duration::from_millis(100), cx);
        }
        let now = Instant::now();
        self.toasts.retain(|t| t.until > now);
        if let Some(next) = self.toasts.iter().map(|t| t.until).min() {
            self.schedule_wake(next.saturating_duration_since(now) + Duration::from_millis(20), cx);
        }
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

    /// Editor text into the state (the workbench runs, saves and snapshots from `tab.text`).
    pub(crate) fn pull_editors(&mut self, cx: &mut Context<Self>) {
        for t in self.wb.state.tabs.iter_mut() {
            if let Some(ui) = self.tabs.get_mut(&t.id) {
                let text = ui.editor.read(cx).value().to_string();
                if text != ui.synced {
                    ui.synced = text.clone();
                    t.text = text;
                }
            }
        }
    }

    /// One editor and grid per tab; state text changed elsewhere goes into the editor; the grid
    /// shows the active result set.
    pub(crate) fn sync_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<TabId> = self.wb.state.tabs.iter().map(|t| t.id).collect();
        self.tabs.retain(|id, _| ids.contains(id));
        let fmt = self.wb.state.formatter.clone();
        for t in self.wb.state.tabs.iter() {
            let ui = self.tabs.entry(t.id).or_insert_with(|| {
                let text = t.text.clone();
                let editor = cx.new(|cx| EditorState::new(window, cx).language("sql").line_number(true).default_value(text.clone()));
                let g = Grid::default();
                let queue = g.queue.clone();
                let grid = cx.new(|cx| TableState::new(g, window, cx).cell_selectable(true).sortable(true));
                TabUi { editor, synced: text, grid, queue, shown: None }
            });
            if t.text != ui.synced {
                ui.synced = t.text.clone();
                let text = t.text.clone();
                ui.editor.update(cx, |e, cx| e.set_value(text, window, cx));
            }
            ui.shown = t.run.as_ref().and_then(shown_set);
            let set = t.run.as_ref().zip(ui.shown).map(|(r, i)| &r.result_sets[i]);
            ui.grid.update(cx, |g, cx| {
                match set {
                    Some(s) => {
                        g.delegate_mut().set(&s.rs, &fmt, &s.grid.view.sort, s.grid.totals.is_some());
                    }
                    None => g.delegate_mut().clear(),
                }
                g.refresh(cx);
            });
        }
    }

    /// The active tab's grid requests, as results actions on the set it shows.
    fn drain_grid(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.active_index() else { return };
        let id = self.wb.state.tabs[i].id;
        let Some(ui) = self.tabs.get(&id) else { return };
        let cmds: Vec<GridCmd> = ui.queue.borrow_mut().drain(..).collect();
        let Some(set) = ui.shown else { return };
        if cmds.is_empty() {
            return;
        }
        let selection = match ui.grid.read(cx).selection() {
            TableSelection::None => Selection::None,
            TableSelection::Row(r) => Selection::Rows { r0: r, r1: r },
            TableSelection::Column(c) => Selection::Cols { c0: c, c1: c },
            TableSelection::Cell(r, c) => Selection::Cells { r0: r, c0: c, r1: r, c1: c },
        };
        let Some(view) = self.wb.state.tabs[i].run.as_mut().and_then(|r| r.result_sets.get_mut(set)) else { return };
        view.grid.selection = selection.clone();
        let spec0 = view.grid.view.clone();
        for cmd in cmds {
            let action = match cmd {
                GridCmd::Sort { col, sort } => {
                    let mut spec = spec0.clone();
                    spec.sort = match sort {
                        ColumnSort::Ascending => vec![cobalt_results::SortKey { column: col, descending: false }],
                        ColumnSort::Descending => vec![cobalt_results::SortKey { column: col, descending: true }],
                        ColumnSort::Default => vec![],
                    };
                    ResultsAction::ApplyView { set, spec }
                }
                GridCmd::Copy(kind) => ResultsAction::Copy { set, kind },
                GridCmd::Export => ResultsAction::Export { set, selection_only: false },
                GridCmd::Totals(kind) => ResultsAction::SetTotals { set, kind },
                GridCmd::Record { row } => ResultsAction::OpenRecord { set, row, col: 0 },
            };
            self.op(|s, c| ops::results_action(s, c, i, action), cx);
            // the selection is set again for the next one (ops clear it on a view change)
            if let Some(v) = self.wb.state.tabs[i].run.as_mut().and_then(|r| r.result_sets.get_mut(set)) {
                v.grid.selection = selection.clone();
            }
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

    pub(crate) fn new_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (profile, db) = self.wb.state.active().map(|t| (t.profile.as_ref().map(|p| p.id), t.conn.database().map(str::to_string))).unwrap_or((None, None));
        self.op(|s, c| ops::new_query_tab(s, c, profile, db, None, false), cx);
        self.sync_tabs(window, cx);
        self.focus_editor(window, cx);
    }

    pub(crate) fn focus_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
            (SidebarView::Local, ph::LIGHTNING, "Local tables (Ctrl+Shift+L)"),
            (SidebarView::Fabric, ph::CUBE, "Fabric (Ctrl+Shift+B)"),
            (SidebarView::Lakehouse, ph::DROP, "Lakehouse"),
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
                    .role(Role::Button)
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
            if cmd == Command::Quit {
                self.wb.shutdown();
                window.remove_window();
            }
            return;
        };
        let editor = self.tabs.get(&self.wb.state.tabs[i].id).map(|u| u.editor.clone());
        match cmd {
            Command::Quit => {
                self.shutdown(cx);
                window.remove_window();
            }
            Command::FormatDocument | Command::UppercaseKeywords => {
                let s = &self.wb.settings.editor;
                let text = self.wb.state.tabs[i].text.clone();
                let out = if cmd == Command::FormatDocument {
                    let opts = cobalt_sql::format::FormatOptions { uppercase_keywords: s.format_uppercase_keywords, indent: s.format_indent as usize, lines_between_queries: s.format_blank_lines as usize };
                    cobalt_sql::format::format(&text, &opts)
                } else {
                    cobalt_sql::casing::uppercase_keywords(&text)
                };
                if let Some(e) = editor {
                    // replace_all keeps the change on the editor's undo stack
                    e.update(cx, |e, cx| e.replace_all(out, window, cx));
                }
            }
            Command::Find | Command::Replace => {
                if let Some(e) = editor {
                    e.update(cx, |e, cx| e.focus(window, cx));
                    window.dispatch_action(Box::new(gpui_kit::component::input::Search), cx);
                }
            }
            Command::FocusEditorOrResults => {
                let in_grid = self.tabs.get(&self.wb.state.tabs[i].id).map(|u| u.grid.read(cx).focus_handle(cx).is_focused(window)).unwrap_or(false);
                if in_grid {
                    self.focus_editor(window, cx);
                } else if let Some(u) = self.tabs.get(&self.wb.state.tabs[i].id) {
                    let fh = u.grid.read(cx).focus_handle(cx);
                    window.focus(&fh, cx);
                }
            }
            // the editor's own keys do these while it has focus
            Command::ToggleLineComment | Command::ToggleBlockComment | Command::TriggerCompletion | Command::GoToLine => {
                self.focus_editor(window, cx);
            }
            _ => {}
        }
    }

    fn render_tabs(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.active_index().unwrap_or(0);
        let titles: Vec<String> = self.wb.state.tabs.iter().map(|t| t.display_title()).collect();
        let weak = cx.entity().downgrade();
        TabBar::new("tabs")
            .selected_index(active)
            .children(titles.into_iter().enumerate().map(|(i, title)| {
                let w = weak.clone();
                Tab::new().label(title.clone()).aria_label(format!("tab {title}")).suffix(
                    Button::new(("close-tab", i)).xsmall().ghost().label("×").tooltip("Close (Ctrl+W)").on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        let _ = w.update(cx, |v, cx| v.close_tab(i, window, cx));
                    }),
                )
            }))
            .suffix(Button::new("new-tab").xsmall().ghost().label("+").tooltip("New query (Ctrl+N)").on_click(cx.listener(|v, _, window, cx| v.new_query(window, cx))))
            .on_click(cx.listener(|v, ix: &usize, window, cx| {
                v.wb.state.active_tab = Some(*ix);
                v.focus_editor(window, cx);
                cx.notify();
            }))
    }

    /// A toolbar button that runs a command: a Phosphor glyph and a label.
    fn tool(&self, id: &'static str, glyph: &'static str, label: impl Into<SharedString>, tip: impl Into<SharedString>, enabled: bool, cmd: Command, cx: &mut Context<Self>) -> Button {
        let label: SharedString = label.into();
        let tip: SharedString = tip.into();
        // icon-only buttons are named by their tooltip's first line
        let name = if label.is_empty() { SharedString::from(tip.lines().next().unwrap_or("").to_string()) } else { label.clone() };
        Button::new(id)
            .small()
            .ghost()
            .accessibility_label(name)
            .tooltip(tip)
            .disabled(!enabled)
            .child(h_flex().gap_1().child(crate::kit::icon(glyph)).child(label))
            .on_click(cx.listener(move |v, _, window, cx| v.command(cmd, window, cx)))
    }

    /// The editor toolbar: run, cancel, run to file; the connection and database; plans, parse,
    /// format; execution options and the results toggle on the right.
    fn render_toolbar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        use crate::kit::ph;
        let theme = cx.theme().clone();
        let Some(i) = self.active_index() else { return div().into_any_element() };
        let settings = self.wb.settings.clone();
        let key = |c: Command| crate::keymap::shortcut_text(&settings, c);
        let t = &self.wb.state.tabs[i];
        let running = t.is_running();
        let connected = t.conn.is_connected();
        let mut bar = h_flex().id("editor-toolbar").flex_wrap().gap_1().px_2().py_0p5().min_h(px(34.)).border_b_1().border_color(theme.border);
        bar = bar
            .child(self.tool("run", ph::PLAY, "Run", format!("Run (F5) · current statement: {}", key(Command::RunCurrentStatement)), !running, Command::RunQuery, cx))
            .child(self.tool("cancel", ph::STOP, "Cancel", "Cancel (Alt+Break)", running, Command::CancelQuery, cx))
            .child(self.tool("run-to-file", ph::EXPORT, "Run to file", format!("Run the query straight into a file or lakehouse, without filling the grid ({})", key(Command::RunToFile)), !running, Command::RunToFile, cx))
            .child(div().w(px(1.)).h(px(18.)).bg(theme.border));
        let t = &self.wb.state.tabs[i];
        let is_query = t.tabular.is_none() && t.local.is_none() && t.spark.is_none();
        if let Some(tt) = &t.tabular {
            bar = bar.child(self.tool("tab-model", ph::CUBE, tt.target.model().to_string(), format!("Semantic model {} in {}\nClick to query another model", tt.target.model(), tt.target.host_label()), true, Command::ChangeConnection, cx));
        } else if t.local.is_some() {
            let n = self.wb.local.tables().len();
            bar = bar
                .child(self.tool("tab-local", ph::LIGHTNING, format!("Local · {n} table{}", if n == 1 { "" } else { "s" }), "Local query engine: SQL over the local tables, in-process", true, Command::ShowLocal, cx))
                .child(self.tool("est-plan", ph::TREE_STRUCTURE, "Est. plan", "The engine's logical and physical plan of the statement (Ctrl+L)", !running, Command::EstimatedPlan, cx));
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
                ConnState::Connecting => bar = bar.child(div().text_sm().text_color(theme.muted_foreground).child("Connecting…")),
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
                let weak = cx.entity().downgrade();
                bar = bar.child(
                    Button::new("database")
                        .small()
                        .outline()
                        .accessibility_label(format!("database {current}"))
                        .child(h_flex().gap_1().child(crate::kit::icon(ph::DATABASE)).child(current.clone()).child(crate::kit::icon(ph::CARET_DOWN)))
                        .dropdown_menu(move |mut menu, _, _| {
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
            bar = bar
                .child(div().w(px(1.)).h(px(18.)).bg(theme.border))
                .child(self.tool("est-plan", ph::TREE_STRUCTURE, "Est. plan", "Display estimated execution plan (Ctrl+L)", !running, Command::EstimatedPlan, cx))
                .child(self.tool("actual-plan", if actual { ph::CHECK_SQUARE } else { ph::SQUARE }, "Actual plan", if actual_supported { "Include actual execution plan (Ctrl+M)" } else { "This engine does not support actual execution plans" }, !running && actual_supported, Command::ToggleActualPlan, cx))
                .child(self.tool("parse", ph::CHECK, "Parse", "Parse (Shift+Alt+P)", !running && connected, Command::ParseQuery, cx));
        }
        let t = &self.wb.state.tabs[i];
        if t.tabular.is_none() {
            bar = bar.child(self.tool("format", ph::TEXT_INDENT, "Format", "Format document (Shift+Alt+F)", true, Command::FormatDocument, cx));
        }
        let guard = t.profile.as_ref().map(|p| p.read_only_guard).unwrap_or(false);
        let has_results = t.run.is_some();
        let results_visible = t.results_visible;
        bar = bar.child(div().flex_1());
        if guard && is_query {
            bar = bar.child(div().text_xs().text_color(theme.warning).child("read-only guard"));
        }
        bar = bar
            .child(self.tool("toggle-results", if results_visible { ph::ARROWS_IN_LINE_VERTICAL } else { ph::ARROWS_OUT_LINE_VERTICAL }, "", "Toggle results (Ctrl+Shift+R)", has_results, Command::ToggleResults, cx))
            .child(self.tool("exec-options", ph::SLIDERS_HORIZONTAL, "", "Execution options", true, Command::ExecutionOptions, cx));
        bar.into_any_element()
    }

    fn render_results(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(i) = self.active_index() else { return div().into_any_element() };
        let t = &self.wb.state.tabs[i];
        let Some(run) = t.run.as_ref() else {
            return div().flex_1().p_3().text_sm().text_color(theme.muted_foreground).child("Run a query (F5) to see results here.").into_any_element();
        };
        let data_sets: Vec<usize> = run.result_sets.iter().enumerate().filter(|(_, s)| !s.is_plan).map(|(i, _)| i).collect();
        let errors = run.messages.iter().filter(|m| m.is_error).count();
        let has_plan = !run.plans.is_empty() || run.text_plan.is_some();
        let pane = if t.results_tab == ResultsTab::Plan && !has_plan { ResultsTab::Results } else { t.results_tab };
        let ui = self.tabs.get(&t.id);
        let shown = ui.and_then(|u| u.shown);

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
        strip = strip.child(div().text_xs().text_color(color).child(status));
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
            ResultsTab::Results if data_sets.is_empty() => {
                let text = if run.is_live() { "Waiting for results…" } else if run.rows_affected.is_empty() { "The query returned no result sets." } else { "Command(s) completed successfully." };
                div().flex_1().p_4().text_sm().text_color(theme.muted_foreground).child(text).into_any_element()
            }
            ResultsTab::Results => {
                let mut col = v_flex().flex_1().min_h_0();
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
                                if let Some(r) = v.active_index().and_then(|i| v.wb.state.tabs.get_mut(i)).and_then(|t| t.run.as_mut()) {
                                    r.active_set = Some(set);
                                }
                                cx.notify();
                            }))
                    })));
                }
                let alt = shown.and_then(|set| crate::setviews::render(self, i, set, window, cx));
                let ui = self.tabs.get(&self.wb.state.tabs[i].id);
                let run = self.wb.state.tabs[i].run.as_ref().unwrap();
                match alt {
                    Some(el) => col = col.child(div().flex_1().min_h_0().child(el)),
                    None => {
                        if let Some(g) = ui.map(|u| u.grid.clone()) {
                            col = col.child(div().flex_1().min_h_0().child(DataTable::new(&g).stripe(true)));
                        }
                    }
                }
                if let Some(set) = shown {
                    let v = &run.result_sets[set];
                    if let Some(tot) = &v.grid.totals {
                        let parts: Vec<String> = v.rs.columns.iter().zip(&tot.values).filter(|(_, val)| !val.is_empty()).map(|(c, val)| format!("{} {val}", c.name)).collect();
                        col = col.child(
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
                                .child(format!("{}: {}", tot.kind.label(), parts.join("  ·  "))),
                        );
                    }
                    if let Some((row, _)) = v.grid.viewer.filter(|_| v.grid.viewer_record) {
                        col = col.child(self.render_record(set, row, cx));
                    }
                }
                col.into_any_element()
            }
            ResultsTab::Messages => {
                let msgs: Vec<(SharedString, bool, bool)> = run.messages.iter().map(|m| (SharedString::from(m.text.clone()), m.is_error, m.is_batch_header)).collect();
                v_flex()
                    .id("messages")
                    .role(Role::List)
                    .aria_label("messages")
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .p_2()
                    .gap_1()
                    .overflow_y_scroll()
                    .text_sm()
                    .font_family("Cascadia Mono")
                    .children(msgs.into_iter().map(|(m, err, header)| div().when(err, |d| d.text_color(theme.danger)).when(header, |d| d.text_color(theme.muted_foreground)).child(m)))
                    .into_any_element()
            }
            ResultsTab::Plan => self.render_plans(i, cx),
        };
        v_flex().flex_1().min_h_0().child(strip).child(body).into_any_element()
    }

    /// The Plan pane: a tab per captured plan, then the viewer. A Spark `EXPLAIN` shows as text.
    fn render_plans(&mut self, tab: usize, cx: &mut Context<Self>) -> AnyElement {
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
                .font_family("Cascadia Mono")
                .children(sections.into_iter().map(|(title, text)| v_flex().child(div().text_color(theme.muted_foreground).child(title)).child(div().child(text))))
                .into_any_element();
        }
        let n = run.plans.len();
        if self.plan_shown >= n {
            self.plan_shown = 0;
        }
        let shown = self.plan_shown;
        let mut col = v_flex().flex_1().min_h_0();
        if n > 1 {
            col = col.child(h_flex().px_2().gap_2().h(px(26.)).text_xs().children((0..n).map(|i| {
                let selected = i == shown;
                div()
                    .id(("plan-tab", i))
                    .role(Role::Tab)
                    .aria_label(format!("plan tab {}", i + 1))
                    .aria_selected(selected)
                    .test_support()
                    .px_2()
                    .py_0p5()
                    .rounded_sm()
                    .when(selected, |d| d.bg(theme.accent).text_color(theme.accent_foreground))
                    .when(!selected, |d| d.text_color(theme.muted_foreground).hover(|s| s.bg(theme.list_hover)))
                    .child(format!("Plan {}", i + 1))
                    .on_click(cx.listener(move |v, _, _, cx| {
                        v.plan_shown = i;
                        cx.notify();
                    }))
            })));
        }
        let pv = &run.plans[shown];
        col.child(crate::plan::render(pv, crate::plan::PlanAt { tab, plan: shown }, cx)).into_any_element()
    }

    /// One row as a record: every column, one per line (context menu → View row as record).
    fn render_record(&self, set: usize, row: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(v) = self.wb.state.active().and_then(|t| t.run.as_ref()).and_then(|r| r.result_sets.get(set)) else { return div().into_any_element() };
        let fmt = &self.wb.state.formatter;
        let lines: Vec<(String, String)> = v.rs.columns.iter().enumerate().map(|(c, col)| (col.name.clone(), v.rs.cell_text(row, c, fmt).to_string())).collect();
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
                        if let Some(view) = v.active_index().and_then(|i| v.wb.state.tabs.get_mut(i)).and_then(|t| t.run.as_mut()).and_then(|r| r.result_sets.get_mut(set)) {
                            view.grid.viewer = None;
                            view.grid.viewer_record = false;
                        }
                        cx.notify();
                    }))),
            )
            .children(lines.into_iter().map(|(name, value)| h_flex().gap_3().child(div().w(px(180.)).text_color(theme.muted_foreground).child(name)).child(div().flex_1().child(value))))
            .into_any_element()
    }

    fn render_status(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let t = self.wb.state.active();
        let conn = t.map(|t| match &t.conn {
            ConnState::Connected { engine, database, spid } => {
                let name = t.profile.as_ref().map(|p| p.display_name()).unwrap_or_default();
                let spid = spid.map(|s| format!(" · SPID {s}")).unwrap_or_default();
                format!("{name} · {database}   {}{spid}", engine.short_label())
            }
            ConnState::Connecting => "Connecting…".to_string(),
            _ => "Not connected".to_string(),
        });
        let run = t.and_then(|t| t.run.as_ref()).map(|r| {
            let state = match r.state {
                RunViewState::Running => "Running".to_string(),
                RunViewState::Paused => "Paused".to_string(),
                RunViewState::Cancelling => "Cancelling".to_string(),
                RunViewState::Done => "Completed".to_string(),
                RunViewState::Failed => "Failed".to_string(),
                RunViewState::Cancelled => "Cancelled".to_string(),
            };
            (state, format!("{:.3} s", r.elapsed.as_secs_f64()), format!("{} rows", fmt_count(r.total_rows)))
        });
        h_flex()
            .h(px(24.))
            .px_2()
            .gap_4()
            .border_t_1()
            .border_color(theme.border)
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(div().id("status-connection").role(Role::Status).aria_label(conn.clone().unwrap_or_default()).test_support().children(conn))
            .when_some(run, |d, (state, elapsed, rows)| {
                d.child(div().id("status-run").role(Role::Status).aria_label(state.clone()).test_support().child(state))
                    .child(div().child(elapsed))
                    .child(div().id("status-rows").role(Role::Status).aria_label(rows.clone()).test_support().child(rows))
            })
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
                return Some(modal(el));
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
                let title = format!("Password for {}", profile.display_name());
                let remember = *remember;
                card(title.clone())
                    .child(div().text_sm().text_color(theme.muted_foreground).child(format!("{user} on {}", profile.server)))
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
                let profiles: Vec<(cobalt_core::ProfileId, String)> = self.wb.state.library.profiles.iter().map(|p| (p.id, format!("{}   {}", p.display_name(), p.database.clone().unwrap_or_default()))).collect();
                card("Choose a connection".into())
                    .child(v_flex().id("choose-list").max_h(px(360.)).overflow_y_scroll().children(profiles.into_iter().enumerate().map(|(i, (id, label))| {
                        div()
                            .id(("choose", i))
                            .role(Role::Button)
                            .aria_label(label.clone())
                            .test_support()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .text_sm()
                            .hover(|s| s.bg(theme.list_hover))
                            .child(label)
                            .on_click(cx.listener(move |v, _, window, cx| {
                                v.wb.state.dialog = Dialog::None;
                                let Some(tab) = v.wb.state.tabs.get(tab_index).map(|t| t.id) else { return };
                                if let Some(p) = v.wb.state.library.profile(id).cloned() {
                                    v.op(|s, c| ops::begin_connect(s, c, p, cobalt_workbench::state::ConnectPurpose::Tab { tab, database: None }), cx);
                                }
                                v.sync_tabs(window, cx);
                            }))
                    })))
                    .child(h_flex().gap_2().child(Button::new("cancel-dialog").label("Cancel").on_click(cx.listener(move |v, _, _, cx| {
                        if let Some(t) = v.wb.state.tabs.get_mut(tab_index) {
                            t.pending_run = None;
                        }
                        v.cancel_dialog(cx);
                    }))))
                    .into_any_element()
            }
            other => {
                // not ported yet: say so instead of leaving a dialog nobody can see
                let name = dialog_name(other);
                card(format!("{name}: not in the GPUI build yet"))
                    .child(div().text_sm().child("Use the egui build for this for now."))
                    .child(Button::new("cancel-dialog").label("Close").on_click(cx.listener(|v, _, _, cx| v.cancel_dialog(cx))))
                    .into_any_element()
            }
        };
        Some(modal(body))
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
        self.op(|s, c| ops::submit_password(s, c), cx);
        self.sync_tabs(window, cx);
    }

    pub(crate) fn cancel_dialog(&mut self, cx: &mut Context<Self>) {
        self.wb.state.dialog = Dialog::None;
        self.password_for = None;
        cx.notify();
    }

    fn render_toasts(&self, cx: &mut Context<Self>) -> impl IntoElement {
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
        let theme = cx.theme().clone();
        let page = self.active_index().and_then(|i| crate::pages::render(self, i, window, cx));
        let mut main = v_flex().flex_1().h_full().min_w_0().child(self.render_tabs(cx));
        main = match page {
            Some(page) => main.child(page),
            None => {
                let editor = self.wb.state.active().and_then(|t| self.tabs.get(&t.id)).map(|u| u.editor.clone());
                main.child(self.render_toolbar(cx))
                    .child(div().h(px(260.)).border_b_1().border_color(theme.border).children(editor.map(|e| Editor::new(&e).h_full().aria_label("editor"))))
                    .child(self.render_results(window, cx))
            }
        };
        let sidebar = self.render_sidebar(window, cx);
        let status = self.render_status(cx);
        let dialog = self.render_dialog(window, cx);
        let overlays = crate::overlays::render(self, window, cx);
        let toasts = self.render_toasts(cx);
        v_flex()
            .id("cobalt")
            .key_context("Cobalt")
            .track_focus(&self.focus)
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .on_action(cx.listener(|v, c: &Cmd, window, cx| v.command(c.0, window, cx)))
            .on_action(cx.listener(|v, _: &CopyCells, _, cx| {
                if let Some(ui) = v.wb.state.active().and_then(|t| v.tabs.get(&t.id)) {
                    ui.queue.borrow_mut().push(GridCmd::Copy(cobalt_workbench::copy::CopyKind::Tsv));
                }
                cx.notify();
            }))
            .child(h_flex().flex_1().min_h_0().child(sidebar).child(main))
            .child(status)
            .children(dialog)
            .children(overlays)
            .child(toasts)
    }
}

impl CobaltView {
    /// The window is closing: save tabs, stop sessions.
    pub fn shutdown(&mut self, cx: &mut Context<Self>) {
        self.pull_editors(cx);
        self.wb.shutdown();
    }
}

/// A dialog body centred over a dimmed window.
pub(crate) fn modal(body: AnyElement) -> AnyElement {
    div().absolute().size_full().flex().items_center().justify_center().bg(gpui::black().opacity(0.35)).child(body).into_any_element()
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
