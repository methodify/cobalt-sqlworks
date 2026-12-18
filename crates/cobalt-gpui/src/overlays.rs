//! Windows over the workbench that are not `state.dialog`: Settings, the command palette,
//! Keyboard shortcuts, About, What's new (the changelog), the Spark session log, Lakehouse shadows
//! and the font suggestion card. Ported from `cobalt-app/src/ui/{settings,palette}.rs`, the About
//! and Keyboard shortcuts windows of `ui/dialogs.rs`, and `font_suggestion`, `shadows_window`,
//! `changelog_window`, `kernel_log_window` of `ui/shell.rs`.
//!
//! This module also follows the settings the window owns: the theme (`appearance.theme`), the UI
//! scale (the theme's base font size, which sets the rem size) and key bindings changed in
//! Settings › Keyboard.

mod palette;
mod settings;
mod windows;

use crate::app::CobaltView;
use cobalt_core::ThemeChoice;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex, v_flex, ActiveTheme as _, Sizable as _, Theme, ThemeMode,
};
use gpui_kit::component::input::Escape;
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;

/// Widget state kept between frames.
#[derive(Default)]
pub struct State {
    palette: palette::State,
    settings: settings::State,
    windows: windows::State,
    /// The UI scale last applied to the theme.
    applied_scale: Option<f32>,
    /// The key bindings last bound (the user's overrides).
    applied_keys: Option<std::collections::BTreeMap<String, String>>,
}

/// Anything open, drawn over the window (in order); empty when nothing is open.
pub fn render(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) -> Vec<AnyElement> {
    follow_settings(v, window, cx);
    let mut out = Vec::new();
    out.extend(windows::render(v, window, cx));
    if let Some(el) = settings::render(v, window, cx) {
        out.push(el);
    }
    if let Some(el) = palette::render(v, window, cx) {
        out.push(el);
    }
    out
}

/// The parts of the settings this front end draws with: theme, scale, key bindings.
fn follow_settings(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) {
    let s = &v.wb.settings.appearance;
    let dark = match s.theme {
        ThemeChoice::Dark => true,
        ThemeChoice::Light => false,
        ThemeChoice::System => matches!(window.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark),
    };
    if dark != cx.theme().is_dark() {
        Theme::change(if dark { ThemeMode::Dark } else { ThemeMode::Light }, Some(window), cx);
        // a theme change reloads the theme's sizes too
        v.overlays_ui.applied_scale = None;
    }
    let scale = s.ui_scale.clamp(0.5, 3.0);
    if v.overlays_ui.applied_scale.is_none_or(|a| (a - scale).abs() > 0.001) {
        v.overlays_ui.applied_scale = Some(scale);
        let size = px(16. * scale);
        if cx.theme().font_size != size {
            Theme::update(cx, |t| t.font_size = size);
        }
    }
    crate::fonts::follow(v, cx);
    let keys = &v.wb.settings.keybindings;
    match &v.overlays_ui.applied_keys {
        None => v.overlays_ui.applied_keys = Some(keys.clone()),
        Some(k) if k != keys => {
            // later bindings win, so the new keys work at once; a default the user replaced or
            // cleared stays bound until the next start (GPUI cannot unbind one key)
            crate::app::bind_keys(cx, &v.wb.settings);
            v.overlays_ui.applied_keys = Some(keys.clone());
        }
        _ => {}
    }
}

/// Focus `handle` the frame a window opens, and give the keyboard back to the editor the frame it
/// closes. `was` is the window's open flag of the last frame.
fn track_open(v: &mut CobaltView, open: bool, was: &mut bool, handle: &FocusHandle, window: &mut Window, cx: &mut Context<CobaltView>) {
    if open && !*was {
        window.focus(handle, cx);
    } else if !open && *was {
        if v.wb.state.active().is_some() {
            v.focus_editor(window, cx);
        } else {
            window.focus(&v.focus, cx);
        }
    }
    *was = open;
}

/// A lazily created focus handle.
fn handle(slot: &mut Option<FocusHandle>, cx: &mut Context<CobaltView>) -> FocusHandle {
    slot.get_or_insert_with(|| cx.focus_handle()).clone()
}

/// A floating, non-modal window: a title bar with a close button, the body below. Escape closes
/// it while it (or anything in it) has the keyboard. `slot` staggers windows that are open at once.
#[allow(clippy::too_many_arguments)]
fn floating(
    id: &'static str,
    title: impl Into<SharedString>,
    size: (f32, f32),
    slot: usize,
    focus: &FocusHandle,
    close: fn(&mut CobaltView),
    body: impl IntoElement,
    cx: &mut Context<CobaltView>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let title: SharedString = title.into();
    let offset = 24. * slot as f32;
    let card = v_flex()
        .id(id)
        .role(Role::Dialog)
        .aria_label(title.clone())
        .test_support()
        .track_focus(focus)
        .occlude()
        .w(px(size.0))
        .max_w(relative(0.94))
        .h(px(size.1))
        .max_h(relative(0.9))
        .rounded_lg()
        .bg(theme.background)
        .border_1()
        .border_color(theme.border)
        .shadow_lg()
        .capture_action(cx.listener(move |v, _: &Escape, _, cx| {
            close(v);
            cx.stop_propagation();
            cx.notify();
        }))
        .on_key_down(cx.listener(move |v, e: &KeyDownEvent, _, cx| {
            if e.keystroke.key == "escape" {
                close(v);
                cx.stop_propagation();
                cx.notify();
            }
        }))
        .child(
            h_flex()
                .px_3()
                .h(px(34.))
                .flex_shrink_0()
                .justify_between()
                .border_b_1()
                .border_color(theme.border)
                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(title))
                .child(Button::new(SharedString::from(format!("{id}-close"))).xsmall().ghost().label("×").accessibility_label("Close").tooltip("Close (Escape)").on_click(cx.listener(move |v, _, _, cx| {
                    close(v);
                    cx.notify();
                }))),
        )
        .child(v_flex().flex_1().min_h_0().p_3().gap_2().child(body));
    // centred horizontally, a little below the top; the container itself takes no clicks
    div().absolute().top_0().left_0().size_full().flex().justify_center().pt(px(56. + offset)).pl(px(offset)).child(card).into_any_element()
}

/// A section heading (the egui `section`): title and a rule.
fn section(title: &'static str, cx: &App) -> Div {
    let theme = cx.theme();
    div().w_full().mt_2().pb_1().border_b_1().border_color(theme.border).font_weight(FontWeight::SEMIBOLD).child(title)
}

/// Small muted text (the egui pages' 11 px notes).
fn note(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_xs().text_color(cx.theme().muted_foreground).child(text.into())
}
