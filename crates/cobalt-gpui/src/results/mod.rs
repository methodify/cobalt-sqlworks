//! The results area's pieces around the grid (Slate 6 step D), ported from
//! `cobalt-app/src/ui/results/`: the context menu, the find bar, the tools and run history, Edit
//! Data's strip and inline editor, the floating windows (filter popup, filter builder, top values,
//! column profile, row form, conditional formatting, cell viewer) and the chart and pivot views.
//!
//! Logic lives in the workbench (`cobalt_workbench::results::*`, `ops::results_action`); these
//! modules draw and turn clicks into the same `ResultsAction`s the egui app raises.

pub(crate) mod chart;
pub(crate) mod edit;
pub(crate) mod find;
pub(crate) mod keys;
pub(crate) mod matrix;
pub(crate) mod menu;
pub(crate) mod tools;
pub(crate) mod viewer;
pub(crate) mod windows;

use crate::app::CobaltView;
use cobalt_core::TabId;
use cobalt_results::CellFormatter;
use cobalt_workbench::actions::ResultsAction;
use cobalt_workbench::ops;
use cobalt_workbench::state::ResultSetView;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::*;
use std::collections::HashMap;

/// The tab index of a tab id (tabs move when others close).
pub(crate) fn tab_index(v: &CobaltView, tab: TabId) -> Option<usize> {
    v.wb.state.tabs.iter().position(|t| t.id == tab)
}

pub(crate) fn view(v: &CobaltView, idx: usize, set: usize) -> Option<&ResultSetView> {
    v.wb.state.tabs.get(idx)?.run.as_ref()?.result_sets.get(set)
}

pub(crate) fn view_mut(v: &mut CobaltView, idx: usize, set: usize) -> Option<&mut ResultSetView> {
    v.wb.state.tabs.get_mut(idx)?.run.as_mut()?.result_sets.get_mut(set)
}

/// Run a results action on tab `idx` (its toasts are shown).
pub(crate) fn act(v: &mut CobaltView, idx: usize, action: ResultsAction, cx: &mut Context<CobaltView>) {
    v.op(|s, c| ops::results_action(s, c, idx, action), cx);
}

/// The formatter a set's cells are shown with: the app's, plus the set's number formats (and
/// Explore's or a model's value formats).
pub(crate) fn view_fmt(v: &CobaltView, idx: usize, set: usize) -> CellFormatter {
    let base = &v.wb.state.formatter;
    let Some(t) = v.wb.state.tabs.get(idx) else { return base.clone() };
    let Some(view) = view(v, idx, set) else { return base.clone() };
    cobalt_workbench::exploreq::view_formatter(base, t.explore.as_deref(), t.model_catalog.as_deref(), &view.grid).unwrap_or_else(|| base.clone())
}

/// The formatter Edit Data compares and writes values with (full text, ISO dates).
// TODO(shared): `cobalt_export::export_formatter`; cobalt-gpui has no cobalt-export dependency.
pub(crate) fn plain_fmt(fmt: &CellFormatter) -> CellFormatter {
    fmt.clone().with_max_chars(0).with_datetime_format("%Y-%m-%d %H:%M:%S%.f")
}

/// A small ghost button with a Phosphor glyph, named for UI Automation.
pub(crate) fn icon_button(id: impl Into<ElementId>, glyph: &'static str, tip: impl Into<SharedString>, a11y: impl Into<SharedString>) -> Button {
    Button::new(id).xsmall().ghost().accessibility_label(a11y).tooltip(tip).child(crate::kit::icon(glyph))
}

/// Text inputs the results windows use, keyed by purpose. Each input is copied into the state it
/// edits every frame, and the state is pushed back into the input only when it changed elsewhere.
#[derive(Default)]
pub(crate) struct Inputs {
    map: HashMap<String, Bound>,
}

struct Bound {
    state: Entity<InputState>,
    /// The value last synced both ways.
    last: String,
    _sub: Subscription,
    /// Seen this frame (inputs of closed windows are dropped).
    used: bool,
}

impl Inputs {
    /// The input for `key`, two-way bound to `value`.
    pub(crate) fn bind(&mut self, key: &str, value: &mut String, placeholder: &str, window: &mut Window, cx: &mut Context<CobaltView>) -> Entity<InputState> {
        if !self.map.contains_key(key) {
            let init = value.clone();
            let placeholder = SharedString::from(placeholder.to_string());
            let state = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).default_value(init));
            // each keystroke redraws the window, so the state follows the text at once
            let sub = cx.subscribe(&state, |_, _, _: &InputEvent, cx| cx.notify());
            self.map.insert(key.to_string(), Bound { state, last: value.clone(), _sub: sub, used: true });
        }
        let b = self.map.get_mut(key).expect("inserted above");
        b.used = true;
        let cur = b.state.read(cx).value().to_string();
        if *value != b.last {
            let v = value.clone();
            b.state.update(cx, |s, cx| s.set_value(v, window, cx));
            b.last = value.clone();
        } else if cur != b.last {
            *value = cur.clone();
            b.last = cur;
        }
        b.state.clone()
    }

    /// Start a frame: inputs not bound again by its end are dropped.
    pub(crate) fn begin(&mut self) {
        for b in self.map.values_mut() {
            b.used = false;
        }
    }

    pub(crate) fn end(&mut self) {
        self.map.retain(|_, b| b.used);
    }
}

/// A floating window over the app (the egui app's `chrome::Window`): a title bar with a close
/// button and a scrolling body. `slot` staggers windows open at the same time.
pub(crate) fn float_window(id: SharedString, title: impl Into<SharedString>, slot: usize, width: f32, body: AnyElement, on_close: impl Fn(&mut CobaltView, &mut Window, &mut Context<CobaltView>) + 'static, cx: &mut Context<CobaltView>) -> AnyElement {
    window_frame(id, title, slot, width, body, false, on_close, cx)
}

/// A small popup in the same frame (a column's filter): it also closes on a click outside it.
pub(crate) fn popup_window(id: SharedString, title: impl Into<SharedString>, slot: usize, width: f32, body: AnyElement, on_close: impl Fn(&mut CobaltView, &mut Window, &mut Context<CobaltView>) + 'static, cx: &mut Context<CobaltView>) -> AnyElement {
    window_frame(id, title, slot, width, body, true, on_close, cx)
}

#[allow(clippy::too_many_arguments)]
fn window_frame(id: SharedString, title: impl Into<SharedString>, slot: usize, width: f32, body: AnyElement, close_outside: bool, on_close: impl Fn(&mut CobaltView, &mut Window, &mut Context<CobaltView>) + 'static, cx: &mut Context<CobaltView>) -> AnyElement {
    let theme = cx.theme().clone();
    let title: SharedString = title.into();
    let off = 26.0 * slot as f32;
    // the window takes the keyboard when it opens; Escape closes it (crate::floats)
    let close: crate::floats::Close = std::rc::Rc::new(on_close);
    let focus = crate::floats::handle(&id, cx);
    crate::floats::register(id.clone(), focus.clone(), close.clone());
    let (c1, c2, c3) = (close.clone(), close.clone(), close.clone());
    let card = v_flex_full(
        div()
            .id(id.clone())
            .role(Role::Dialog)
            .aria_label(title.clone())
            .track_focus(&focus)
            .absolute()
            .top(px(64. + off))
            .right(px(24. + off))
            .w(px(width))
            .max_h(px(600.))
            .occlude()
            .rounded_lg()
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .border_1()
            .border_color(theme.border)
            .shadow_lg()
            .on_action(cx.listener(move |v, _: &gpui_kit::component::input::Escape, window, cx| {
                c1(v, window, cx);
                cx.notify();
            }))
            .on_key_down(cx.listener(move |v, e: &KeyDownEvent, window, cx| {
                if e.keystroke.key == "escape" {
                    c2(v, window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .child(
                h_flex_full(div().px_3().py_1p5().border_b_1().border_color(theme.border).gap_2())
                    .child(div().flex_1().text_sm().font_weight(FontWeight::SEMIBOLD).child(title.clone()))
                    .child(icon_button(SharedString::from(format!("{id}-close")), crate::kit::ph::X, "Close (Escape)", format!("close {title}")).on_click(cx.listener(move |v, _, window, cx| {
                        close(v, window, cx);
                        cx.notify();
                    }))),
            )
            .child(div().id(SharedString::from(format!("{id}-body"))).flex_1().min_h_0().overflow_y_scroll().p_3().text_sm().child(body)),
    );
    if !close_outside {
        return card.into_any_element();
    }
    // a clear backdrop over the window: a click on it (outside the popup) closes the popup and
    // reaches nothing else; menus opened from the popup draw above it and keep their clicks
    div()
        .id(SharedString::from(format!("{id}-outside")))
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .occlude()
        .on_mouse_down(MouseButton::Left, cx.listener(move |v, _, window, cx| {
            c3(v, window, cx);
            cx.notify();
        }))
        .child(card)
        .into_any_element()
}

fn v_flex_full(d: Stateful<Div>) -> Stateful<Div> {
    d.flex().flex_col()
}

fn h_flex_full(d: Div) -> Div {
    d.flex().flex_row().items_center()
}

/// A colour from a conditional-formatting RGB.
pub(crate) fn rgb(c: cobalt_core::condfmt::Rgb, alpha: f32) -> Hsla {
    Rgba { r: c.0 as f32 / 255., g: c.1 as f32 / 255., b: c.2 as f32 / 255., a: alpha }.into()
}

/// `n` with thousands separators.
pub(crate) fn count(n: u64) -> String {
    cobalt_workbench::state::fmt_count(n)
}

/// Shorten to `max` characters with an ellipsis.
pub(crate) fn clip(s: &str, max: usize) -> String {
    if s.chars().count() > max {
        format!("{}…", s.chars().take(max.saturating_sub(1)).collect::<String>())
    } else {
        s.to_string()
    }
}
