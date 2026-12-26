//! Pop-out windows (docs/design/pop_out_windows.md): a tab's plan, results, cell viewer or dashboard in a
//! window of its own. The window draws the view from the app's state, so nothing is copied: closing it puts the
//! view back where it was.

use crate::app::CobaltView;
use crate::grid::results::Inputs;
use crate::keymap::Cmd;
use cobalt_core::TabId;
use cobalt_workbench::commands::{self, Command};
use cobalt_workbench::state::{fmt_count, fmt_duration, ResultsTab, RunViewState, ToastKind};
use gpui_kit::component::button::Button;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;
use std::collections::HashMap;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Kind {
    Plan,
    Cell,
    /// The Results pane: every set, as a grid, chart, pivot, graph or map, with its tools.
    Results,
    /// A whole dashboard tab, which goes on refreshing.
    Dashboard,
}

impl Kind {
    fn title(self) -> &'static str {
        match self {
            Kind::Plan => "Plan",
            Kind::Cell => "Cell value",
            Kind::Results => "Results",
            Kind::Dashboard => "Dashboard",
        }
    }

    /// Where its place is kept in the store.
    fn key(self) -> &'static str {
        match self {
            Kind::Plan => "window.plan",
            Kind::Cell => "window.cell",
            Kind::Results => "window.results",
            Kind::Dashboard => "window.dashboard",
        }
    }

    fn size(self) -> Size<Pixels> {
        match self {
            Kind::Plan => size(px(1100.), px(720.)),
            Kind::Cell => size(px(640.), px(560.)),
            Kind::Results => size(px(1000.), px(640.)),
            Kind::Dashboard => size(px(1200.), px(800.)),
        }
    }
}

/// The windows open now. A window that is still opening has no handle yet.
#[derive(Default)]
pub(crate) struct State {
    open: HashMap<(TabId, Kind), Option<AnyWindowHandle>>,
    main: Option<AnyWindowHandle>,
    /// At the last frame of the app: whether a dialog was open, and the tabs there were.
    seen: (bool, usize),
    /// The pop-out last clicked in, and when.
    clicked: Option<((TabId, Kind), Instant)>,
}

pub(crate) fn is_out(v: &CobaltView, tab: TabId, kind: Kind) -> bool {
    v.popouts.open.contains_key(&(tab, kind))
}

/// Whether the view shows its **Pop out** button.
pub(crate) fn offered(v: &CobaltView, tab: TabId, kind: Kind) -> bool {
    v.wb.settings.features.pop_out_windows && !is_out(v, tab, kind)
}

/// The tab whose results `window` shows, when it is a pop-out of them.
pub(crate) fn results_tab(v: &CobaltView, window: &Window) -> Option<TabId> {
    let here = window.window_handle().window_id();
    v.popouts.open.iter().find(|((_, k), h)| *k == Kind::Results && h.is_some_and(|h| h.window_id() == here)).map(|((tab, _), _)| *tab)
}

/// The tabs whose grids are on screen: the active one, and those with their results in a window.
pub(crate) fn with_grids(v: &CobaltView) -> Vec<usize> {
    let active = v.active_index();
    let out = v.popouts.open.keys().filter(|(_, k)| *k == Kind::Results).filter_map(|(t, _)| v.wb.state.tab_index(*t)).filter(|i| Some(*i) != active);
    active.into_iter().chain(out).collect()
}

/// The window `name` (`plan`, `results`, `dashboard` or `cell`), for the agent channel.
#[cfg(feature = "agent")]
pub(crate) fn handle(v: &CobaltView, name: &str) -> Option<AnyWindowHandle> {
    let kind = match name {
        "plan" => Kind::Plan,
        "results" => Kind::Results,
        "dashboard" => Kind::Dashboard,
        _ => Kind::Cell,
    };
    v.popouts.open.iter().find(|((_, k), _)| *k == kind).and_then(|(_, h)| *h)
}

/// Whether tab `tab` has something of this kind to show.
fn has(v: &CobaltView, tab: TabId, kind: Kind) -> bool {
    let Some(t) = v.wb.state.tabs.iter().find(|t| t.id == tab) else { return false };
    if kind == Kind::Dashboard {
        return t.is_dashboard();
    }
    let Some(run) = t.run.as_ref() else { return false };
    match kind {
        Kind::Plan => !run.plans.is_empty() || run.text_plan.is_some(),
        Kind::Results => run.result_sets.iter().any(|s| !s.is_plan),
        Kind::Cell => run.result_sets.iter().any(|s| s.grid.viewer.is_some() || s.grid.anchor.is_some()),
        Kind::Dashboard => false,
    }
}

/// Move the view to its own window, or bring the one it has to the front.
pub(crate) fn open(v: &mut CobaltView, tab: TabId, kind: Kind, window: &mut Window, cx: &mut Context<CobaltView>) {
    if !v.wb.settings.features.pop_out_windows {
        return;
    }
    if let Some(h) = v.popouts.open.get(&(tab, kind)) {
        if let Some(h) = *h {
            cx.defer(move |cx| {
                let _ = h.update(cx, |_, w, _| w.activate_window());
            });
        }
        return;
    }
    if !has(v, tab, kind) {
        v.add_toasts(vec![(
            ToastKind::Info,
            match kind {
                Kind::Plan => "This tab has no plan yet. Run Est. plan, or run the query with Actual plan on.".into(),
                Kind::Cell => "Select a cell in the results first.".into(),
                Kind::Results => "This tab has no results yet. Run a query first.".into(),
                Kind::Dashboard => "Open a dashboard first.".into(),
            },
        )]);
        cx.notify();
        return;
    }
    let others = v.popouts.open.keys().filter(|(_, k)| *k == kind).count();
    v.popouts.open.insert((tab, kind), None);
    moved(v, (tab, kind));
    if matches!(kind, Kind::Results | Kind::Dashboard) {
        // the grid or the text box that had the keyboard leaves this window
        v.focus_editor(window, cx);
    }
    let (bounds, maximized) = crate::saved_window(&v.wb.store, kind.key(), cx).unwrap_or_else(|| (Bounds::centered_at(window.bounds().center(), kind.size()), false));
    // a second one of its kind doesn't cover the first
    let off = px(28. * others as f32);
    let bounds = Bounds::new(bounds.origin + point(off, off), bounds.size);
    let title = title(v, tab, kind);
    let (app, main) = (cx.entity(), v.popouts.main.unwrap_or_else(|| window.window_handle()));
    let options = WindowOptions {
        window_bounds: Some(if maximized && others == 0 { WindowBounds::Maximized(bounds) } else { WindowBounds::Windowed(bounds) }),
        titlebar: Some(TitlebarOptions { title: Some(title.clone().into()), ..Default::default() }),
        ..Default::default()
    };
    cx.defer(move |cx| {
        let view = app.clone();
        let task = gpui_kit::open_window(options, cx, move |window, cx| {
            let v = view.clone();
            window.on_window_should_close(cx, move |window, cx| {
                v.update(cx, |v, cx| closed(v, (tab, kind), window, cx));
                true
            });
            cx.new(|cx| {
                let focus = cx.focus_handle();
                // the arrow keys move in the grid at once
                let grid = view.read(cx).tabs.get(&tab).filter(|_| kind == Kind::Results).map(|u| u.grid.read(cx).focus_handle(cx));
                window.focus(grid.as_ref().unwrap_or(&focus), cx);
                let follow = cx.observe(&view, |_, _, cx| cx.notify());
                PopOut { app: view, main, tab, kind, focus, inputs: Inputs::default(), floats: Default::default(), title, seen: None, _follow: follow }
            })
        });
        cx.spawn(async move |cx| {
            let opened = task.await;
            app.update(cx, |v, cx| match opened {
                Ok((h, _)) => match v.popouts.open.get_mut(&(tab, kind)) {
                    Some(slot) => *slot = Some(h),
                    // it was brought back while the window opened
                    None => close(v, kind, h, cx),
                },
                Err(e) => {
                    v.popouts.open.remove(&(tab, kind));
                    v.add_toasts(vec![(ToastKind::Error, format!("The window didn't open: {e}"))]);
                    cx.notify();
                }
            });
        })
        .detach();
    });
    cx.notify();
}

/// The user closed the window: the view goes back.
fn closed(v: &mut CobaltView, key: (TabId, Kind), window: &Window, cx: &mut Context<CobaltView>) {
    crate::save_window(&v.wb.store, key.1.key(), window);
    v.popouts.open.remove(&key);
    let pane = match key.1 {
        Kind::Plan => Some(ResultsTab::Plan),
        Kind::Results => Some(ResultsTab::Results),
        Kind::Cell | Kind::Dashboard => None,
    };
    if let (Some(pane), Some(t)) = (pane, v.wb.state.tab_mut(key.0)) {
        t.results_tab = pane;
    }
    v.grid_ui.edit.forget(window.window_handle().window_id());
    moved(v, key);
    cx.notify();
}

/// The view went to another window: text boxes belong to the window that made them, and a
/// maximized set would hide the editor of a tab that didn't ask for it.
fn moved(v: &mut CobaltView, key: (TabId, Kind)) {
    if key.1 == Kind::Dashboard {
        crate::pages::dashboard_moved(v, key.0);
    }
    if key.1 != Kind::Results {
        return;
    }
    v.grid_ui.find.moved(key.0);
    if let Some(r) = v.wb.state.tab_mut(key.0).and_then(|t| t.run.as_mut()) {
        r.maximized = None;
    }
}

/// Close a window from outside it, and remember its place.
fn close(v: &CobaltView, kind: Kind, h: AnyWindowHandle, cx: &mut Context<CobaltView>) {
    let store = v.wb.store.clone();
    cx.defer(move |cx| {
        let _ = h.update(cx, |_, window, _| {
            crate::save_window(&store, kind.key(), window);
            window.remove_window();
        });
    });
}

fn bring_back(v: &mut CobaltView, key: (TabId, Kind), cx: &mut Context<CobaltView>) {
    if let Some(Some(h)) = v.popouts.open.remove(&key) {
        v.grid_ui.edit.forget(h.window_id());
        close(v, key.1, h, cx);
    }
    moved(v, key);
    cx.notify();
}

pub(crate) fn close_all(v: &mut CobaltView, cx: &mut Context<CobaltView>) {
    for key in v.popouts.open.keys().copied().collect::<Vec<_>>() {
        bring_back(v, key, cx);
    }
}

/// Once per frame of the app: close the windows whose tab is gone, and redraw the others.
pub(crate) fn follow(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) {
    v.popouts.main = Some(window.window_handle());
    let before = std::mem::replace(&mut v.popouts.seen, (v.wb.state.dialog.is_open(), v.wb.state.tabs.len()));
    if v.popouts.open.is_empty() {
        return;
    }
    if !v.wb.settings.features.pop_out_windows {
        return close_all(v, cx);
    }
    for key in v.popouts.open.keys().copied().collect::<Vec<_>>() {
        if !v.wb.state.tabs.iter().any(|t| t.id == key.0) {
            bring_back(v, key, cx);
        }
    }
    // a dialog or a tab that something in a pop-out opened is in the main window
    let dialog = v.wb.state.dialog.is_open() && !before.0;
    let tab = v.wb.state.tabs.len() > before.1 && v.wb.state.active().is_some_and(|t| t.proposal.is_none());
    if dialog || tab {
        let front = cx.active_window().map(|h| h.window_id());
        let front = v.popouts.open.iter().find(|(_, h)| h.is_some() && h.map(|h| h.window_id()) == front).map(|(k, _)| *k);
        let clicked = v.popouts.clicked.filter(|(k, at)| at.elapsed() < Duration::from_millis(800) && v.popouts.open.contains_key(k)).map(|(k, _)| k);
        if let Some(key) = front.or(clicked) {
            if let (true, Some(i)) = (dialog, v.wb.state.tab_index(key.0)) {
                v.wb.state.active_tab = Some(i);
            }
            window.activate_window();
        }
    }
    let open: Vec<AnyWindowHandle> = v.popouts.open.values().flatten().copied().collect();
    cx.defer(move |cx| {
        for h in open {
            let _ = h.update(cx, |_, w, _| w.refresh());
        }
    });
}

/// What the view's old place says.
pub(crate) fn placeholder(tab: TabId, kind: Kind, cx: &mut Context<CobaltView>) -> AnyElement {
    v_flex()
        .flex_1()
        .items_center()
        .justify_center()
        .gap_2()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(div().id("popped-out").role(Role::Status).aria_label("In its own window").test_support().child("In its own window"))
        .child(Button::new("bring-back").small().label("Bring back").accessibility_label("bring back").on_click(cx.listener(move |v, _, _, cx| bring_back(v, (tab, kind), cx))))
        .into_any_element()
}

fn title(v: &CobaltView, tab: TabId, kind: Kind) -> String {
    let name = v.wb.state.tabs.iter().find(|t| t.id == tab).map(|t| t.title.clone()).unwrap_or_default();
    format!("{} · {name}", kind.title())
}

/// A pop-out window's root.
struct PopOut {
    app: Entity<CobaltView>,
    main: AnyWindowHandle,
    tab: TabId,
    kind: Kind,
    focus: FocusHandle,
    /// Its own text boxes: one belongs to the window that made it.
    inputs: Inputs,
    /// Its own floating windows: a column's filter, Top values, the cell viewer.
    floats: crate::floats::Floats,
    title: String,
    /// The cell last followed: the result, the set, and the place.
    seen: Option<(usize, usize, (usize, usize))>,
    _follow: Subscription,
}

impl PopOut {
    fn command(&mut self, cmd: Command, window: &mut Window, cx: &mut Context<Self>) {
        let (app, main, tab) = (self.app.clone(), self.main, self.tab);
        let zoom = |factor: f32, cx: &mut Context<Self>| app.update(cx, |v, cx| crate::plan::zoom_tab(v, tab, factor, cx));
        match cmd {
            Command::PlanZoomIn => zoom(1.2, cx),
            Command::PlanZoomOut => zoom(1.0 / 1.2, cx),
            Command::PlanZoomFit => zoom(0.0, cx),
            Command::CloseTab => self.close(window, cx),
            // a dashboard's own keys: F5 refreshes its tiles, Ctrl+S saves it
            _ if self.kind == Kind::Dashboard => match cmd {
                Command::RunQuery | Command::SaveFile | Command::SaveFileAs => {
                    let app = app.clone();
                    cx.defer(move |cx| {
                        let _ = main.update(cx, |_, window, cx| app.update(cx, |v, cx| run_on(v, tab, cmd, window, cx)));
                    });
                }
                _ => cx.propagate(),
            },
            // these run the tab's query, which belongs to the main window
            Command::RunQuery | Command::RunCurrentStatement | Command::CancelQuery | Command::EstimatedPlan | Command::ToggleActualPlan => {
                let app = app.clone();
                cx.defer(move |cx| {
                    let _ = main.update(cx, |_, window, cx| app.update(cx, |v, cx| run_on(v, tab, cmd, window, cx)));
                });
            }
            Command::Find | Command::FindInResults if self.kind == Kind::Results => app.update(cx, |v, cx| {
                let Some((i, set)) = v.wb.state.tab_index(tab).and_then(|i| Some((i, v.tabs.get(&tab)?.shown?))) else { return };
                crate::grid::results::find::open(v, i, set, window, cx);
            }),
            Command::ToggleResults | Command::FocusEditorOrResults | Command::FindInResults | Command::PopOutResults => cx.propagate(),
            // what acts on the results works from their window as it does from the main one
            _ if self.kind == Kind::Results && commands::info(cmd).category == commands::Category::Results => {
                let app = app.clone();
                cx.defer(move |cx| {
                    let _ = main.update(cx, |_, window, cx| app.update(cx, |v, cx| run_on(v, tab, cmd, window, cx)));
                });
            }
            _ => cx.propagate(),
        }
    }

    /// Escape that nothing in the window used: close its newest floating window.
    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.kind == Kind::Cell {
            self.close(window, cx);
            return true;
        }
        let app = self.app.clone();
        crate::floats::swap(&mut self.floats);
        let closed = app.update(cx, |v, cx| crate::floats::close_top(v, window, cx));
        crate::floats::swap(&mut self.floats);
        closed
    }

    /// The Results pane with its floating windows, and a line that says how the run stands and what
    /// the selected cells add up to.
    fn results(&mut self, v: &mut CobaltView, i: usize, window: &mut Window, cx: &mut Context<CobaltView>) -> AnyElement {
        // the grid's requests wait for the app's next frame; the grid shows them sooner this way
        if v.grid_waits(i) {
            v.drain_grid(i, cx);
            v.wb.host.request_repaint();
            cx.notify();
        }
        std::mem::swap(&mut v.grid_ui.inputs, &mut self.inputs);
        crate::floats::swap(&mut self.floats);
        crate::floats::begin();
        v.grid_ui.inputs.begin();
        let sets = v.render_sets(i, window, cx);
        let floats = crate::grid::results::windows::render(v, i, window, cx);
        v.grid_ui.inputs.end();
        if crate::floats::end(window, cx) {
            window.focus(&self.focus, cx);
        }
        crate::floats::swap(&mut self.floats);
        std::mem::swap(&mut v.grid_ui.inputs, &mut self.inputs);
        let theme = cx.theme().clone();
        let t = &mut v.wb.state.tabs[i];
        let mut says: Vec<String> = Vec::new();
        if let Some(r) = &t.run {
            let live = r.is_live() && r.state != RunViewState::Paused;
            let rows: u64 = r.result_sets.iter().filter(|s| !s.is_plan).map(|s| s.rs.row_count() as u64).sum();
            says.push(format!("{} · {} · {} rows", crate::app::state_word(r.state), fmt_duration(if live { r.started.elapsed() } else { r.elapsed }), fmt_count(rows)));
        }
        says.extend(cobalt_workbench::results::summary::selection_summary(t));
        let line = h_flex().h(px(24.)).px_2().gap_4().flex_none().overflow_hidden().border_t_1().border_color(theme.border).bg(theme.sidebar).text_xs().children(says.into_iter().enumerate().map(|(n, s)| div().id(("pop-out-status", n)).role(Role::Status).aria_label(s.clone()).test_support().child(s)));
        v_flex().size_full().min_h_0().child(v_flex().flex_1().min_h_0().child(sets)).child(line).children(floats).into_any_element()
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = (self.tab, self.kind);
        self.app.update(cx, |v, cx| closed(v, key, window, cx));
        window.remove_window();
    }

    /// The cell viewer shows the cell selected in the grid, whenever that changes.
    fn follow_cell(&mut self, v: &mut CobaltView, i: usize) {
        let tab = &mut v.wb.state.tabs[i];
        let shown = v.tabs.get(&tab.id).and_then(|u| u.shown);
        let Some(run) = tab.run.as_mut() else { return };
        let Some(set) = shown.filter(|s| *s < run.result_sets.len()) else { return };
        let Some(at) = run.result_sets[set].grid.anchor else { return };
        let now = (std::sync::Arc::as_ptr(&run.result_sets[set].rs) as usize, set, at);
        // a viewer that was open already keeps its cell until another is selected
        let first = self.seen.is_none() && run.result_sets.iter().any(|s| s.grid.viewer.is_some());
        if self.seen.replace(now) == Some(now) || first {
            return;
        }
        for s in &mut run.result_sets {
            s.grid.viewer = None;
        }
        run.result_sets[set].grid.viewer = Some(at);
    }
}

/// Run a command on a tab that may not be the one in front.
fn run_on(v: &mut CobaltView, tab: TabId, cmd: Command, window: &mut Window, cx: &mut Context<CobaltView>) {
    let Some(i) = v.wb.state.tab_index(tab) else { return };
    let before = v.wb.state.active_tab.replace(i);
    v.command(cmd, window, cx);
    // a question about it (a password, the read-only guard) is in the main window
    if v.wb.state.dialog.is_open() {
        window.activate_window();
    } else if v.wb.state.active_tab == Some(i) {
        v.wb.state.active_tab = before;
    }
}

impl Render for PopOut {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let app = self.app.clone();
        let (tab, kind) = (self.tab, self.kind);
        let (body, title, toasts, fallbacks) = app.update(cx, |v, cx| {
            let says = |text: &'static str, cx: &mut Context<CobaltView>| {
                v_flex().size_full().items_center().justify_center().p_4().text_sm().text_color(cx.theme().muted_foreground).child(div().id("pop-out-empty").role(Role::Status).aria_label(text).test_support().child(text)).into_any_element()
            };
            std::mem::swap(&mut v.plan_ui.inputs, &mut self.inputs);
            let body = match (v.wb.state.tab_index(tab), kind) {
                (None, _) => div().into_any_element(),
                (Some(i), Kind::Plan) if has(v, tab, kind) => v.render_plans(i, window, cx),
                (Some(i), Kind::Plan) => {
                    let live = v.wb.state.tabs[i].run.as_ref().is_some_and(|r| r.is_live());
                    says(if live { "Waiting for the plan…" } else { "The last run has no plan. Run Est. plan, or run the query with Actual plan on." }, cx)
                }
                (Some(i), Kind::Results) if v.wb.state.tabs[i].run.is_some() => self.results(v, i, window, cx),
                (Some(_), Kind::Results) => says("Run a query to see its results here.", cx),
                (Some(i), Kind::Dashboard) => crate::pages::render_dashboard(v, i, window, cx),
                (Some(i), Kind::Cell) => {
                    self.follow_cell(v, i);
                    match crate::grid::results::viewer::content(v, i, cx) {
                        Some((_, _, el)) => div().id("cell-viewer-body").size_full().overflow_y_scroll().p_3().text_sm().child(el).into_any_element(),
                        None => says("Select a cell in the results to see it here.", cx),
                    }
                }
            };
            std::mem::swap(&mut v.plan_ui.inputs, &mut self.inputs);
            (body, self::title(v, tab, kind), v.render_toasts(cx).into_any_element(), v.fonts_ui.fallbacks.clone())
        });
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }
        let theme = cx.theme().clone();
        v_flex()
            .id("pop-out")
            .key_context(crate::keymap::CONTEXT)
            .track_focus(&self.focus)
            .size_full()
            .map(|mut d| {
                d.text_style().font_fallbacks = fallbacks;
                d
            })
            .bg(theme.background)
            .text_color(theme.foreground)
            .on_action(cx.listener(|p, c: &Cmd, window, cx| p.command(c.0, window, cx)))
            .capture_any_mouse_up(cx.listener(|p, _, _, cx| {
                let key = (p.tab, p.kind);
                p.app.update(cx, |v, _| v.popouts.clicked = Some((key, Instant::now())));
            }))
            .on_action(cx.listener(|p, _: &crate::app::CopyCells, _, cx| {
                let tab = p.tab;
                p.app.update(cx, |v, cx| {
                    if let Some(ui) = v.tabs.get(&tab) {
                        ui.queue.borrow_mut().push(crate::grid::GridCmd::Copy(cobalt_workbench::copy::CopyKind::Tsv));
                    }
                    cx.notify();
                });
            }))
            .on_action(cx.listener(|p, _: &gpui_kit::component::input::Escape, window, cx| {
                if !p.escape(window, cx) {
                    cx.propagate();
                }
            }))
            .on_key_down(cx.listener(|p, e: &KeyDownEvent, window, cx| {
                if e.keystroke.key == "escape" && p.escape(window, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(div().flex_1().min_h_0().min_w_0().flex().flex_col().child(body))
            .child(toasts)
    }
}
