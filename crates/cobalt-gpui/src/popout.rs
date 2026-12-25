//! Pop-out windows (docs/design/pop_out_windows.md): a tab's plan or cell viewer in a window of its
//! own. The window draws the view from the app's state, so nothing is copied: closing it puts the
//! view back where it was.

use crate::app::CobaltView;
use crate::grid::results::Inputs;
use crate::keymap::Cmd;
use cobalt_core::TabId;
use cobalt_workbench::commands::Command;
use cobalt_workbench::state::{ResultsTab, ToastKind};
use gpui_kit::component::button::Button;
use gpui_kit::component::{v_flex, ActiveTheme as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Kind {
    Plan,
    Cell,
}

impl Kind {
    fn title(self) -> &'static str {
        match self {
            Kind::Plan => "Plan",
            Kind::Cell => "Cell value",
        }
    }

    /// Where its place is kept in the store.
    fn key(self) -> &'static str {
        match self {
            Kind::Plan => "window.plan",
            Kind::Cell => "window.cell",
        }
    }

    fn size(self) -> Size<Pixels> {
        match self {
            Kind::Plan => size(px(1100.), px(720.)),
            Kind::Cell => size(px(640.), px(560.)),
        }
    }
}

/// The windows open now. A window that is still opening has no handle yet.
#[derive(Default)]
pub(crate) struct State {
    open: HashMap<(TabId, Kind), Option<AnyWindowHandle>>,
}

pub(crate) fn is_out(v: &CobaltView, tab: TabId, kind: Kind) -> bool {
    v.popouts.open.contains_key(&(tab, kind))
}

/// Whether the view shows its **Pop out** button.
pub(crate) fn offered(v: &CobaltView, tab: TabId, kind: Kind) -> bool {
    v.wb.settings.features.pop_out_windows && !is_out(v, tab, kind)
}

/// The window `name` (`plan` or `cell`), for the agent channel.
#[cfg(feature = "agent")]
pub(crate) fn handle(v: &CobaltView, name: &str) -> Option<AnyWindowHandle> {
    let kind = if name == "plan" { Kind::Plan } else { Kind::Cell };
    v.popouts.open.iter().find(|((_, k), _)| *k == kind).and_then(|(_, h)| *h)
}

/// Whether tab `tab` has something of this kind to show.
fn has(v: &CobaltView, tab: TabId, kind: Kind) -> bool {
    let Some(run) = v.wb.state.tabs.iter().find(|t| t.id == tab).and_then(|t| t.run.as_ref()) else { return false };
    match kind {
        Kind::Plan => !run.plans.is_empty() || run.text_plan.is_some(),
        Kind::Cell => run.result_sets.iter().any(|s| s.grid.viewer.is_some() || s.grid.anchor.is_some()),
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
            },
        )]);
        cx.notify();
        return;
    }
    let others = v.popouts.open.keys().filter(|(_, k)| *k == kind).count();
    v.popouts.open.insert((tab, kind), None);
    let (bounds, maximized) = crate::saved_window(&v.wb.store, kind.key(), cx).unwrap_or_else(|| (Bounds::centered_at(window.bounds().center(), kind.size()), false));
    // a second one of its kind doesn't cover the first
    let off = px(28. * others as f32);
    let bounds = Bounds::new(bounds.origin + point(off, off), bounds.size);
    let title = title(v, tab, kind);
    let (app, main) = (cx.entity(), window.window_handle());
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
                window.focus(&focus, cx);
                let follow = cx.observe(&view, |_, _, cx| cx.notify());
                PopOut { app: view, main, tab, kind, focus, inputs: Inputs::default(), title, seen: None, _follow: follow }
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
    if let (Kind::Plan, Some(t)) = (key.1, v.wb.state.tab_mut(key.0)) {
        t.results_tab = ResultsTab::Plan;
    }
    cx.notify();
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
        close(v, key.1, h, cx);
    }
    cx.notify();
}

pub(crate) fn close_all(v: &mut CobaltView, cx: &mut Context<CobaltView>) {
    for key in v.popouts.open.keys().copied().collect::<Vec<_>>() {
        bring_back(v, key, cx);
    }
}

/// Once per frame of the app: close the windows whose tab is gone, and redraw the others.
pub(crate) fn follow(v: &mut CobaltView, cx: &mut Context<CobaltView>) {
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
            // these run the tab's query, which belongs to the main window
            Command::RunQuery | Command::RunCurrentStatement | Command::CancelQuery | Command::EstimatedPlan | Command::ToggleActualPlan => {
                let app = app.clone();
                cx.defer(move |cx| {
                    let _ = main.update(cx, |_, window, cx| app.update(cx, |v, cx| run_on(v, tab, cmd, window, cx)));
                });
            }
            _ => cx.propagate(),
        }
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
            .when(kind == Kind::Cell, |d| {
                d.on_key_down(cx.listener(|p, e: &KeyDownEvent, window, cx| {
                    if e.keystroke.key == "escape" {
                        p.close(window, cx);
                        cx.stop_propagation();
                    }
                }))
            })
            .child(div().flex_1().min_h_0().min_w_0().flex().flex_col().child(body))
            .child(toasts)
    }
}
