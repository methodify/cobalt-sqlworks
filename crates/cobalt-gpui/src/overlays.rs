//! Windows over the workbench that are not `state.dialog`: Settings, the command palette,
//! Keyboard shortcuts, About, What's new (the changelog), the Spark session log, Lakehouse shadows
//! and the font suggestion card. Ported from `cobalt-app/src/ui/{settings,palette}.rs`, the About
//! and Keyboard shortcuts windows of `ui/dialogs.rs`, and `font_suggestion`, `shadows_window`,
//! `changelog_window`, `kernel_log_window` of `ui/shell.rs`.
//!
//! This module also follows the settings the window owns: the theme (`appearance.theme`), the UI
//! scale (the theme's base font size, which sets the rem size) and key bindings changed in
//! Settings › Keyboard.

pub(crate) mod feedback;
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
    feedback: feedback::State,
    palette: palette::State,
    settings: settings::State,
    windows: windows::State,
    /// The UI scale last applied to the theme.
    applied_scale: Option<f32>,
    /// The key bindings last bound (the user's overrides).
    applied_keys: Option<(std::collections::BTreeMap<String, String>, Vec<cobalt_core::QueryShortcut>)>,
    /// The editor settings the open editors have (tab size, spaces, wrap, closing brackets).
    applied_editor: Option<(u8, bool, bool, bool)>,
    /// The title bar's dark mode last set, and the system appearance it was set under.
    applied_titlebar: Option<(bool, WindowAppearance)>,
}

/// Draw the window's OS title bar dark or light (Windows; elsewhere the system decides).
#[cfg(windows)]
fn title_bar_dark(window: &Window, dark: bool) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmSetWindowAttribute(hwnd: isize, attr: u32, value: *const std::ffi::c_void, size: u32) -> i32;
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn SetWindowPos(hwnd: isize, after: isize, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
    }
    /// SWP_NOSIZE | SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED: redraw the
    /// frame only (the caption keeps its old colours until the frame changes).
    const REDRAW_FRAME: u32 = 0x0001 | 0x0002 | 0x0004 | 0x0010 | 0x0020;
    /// DWMWA_USE_IMMERSIVE_DARK_MODE (Windows 10 20H1 and later).
    const DARK_MODE: u32 = 20;
    let Ok(handle) = HasWindowHandle::window_handle(window) else { return };
    if let RawWindowHandle::Win32(h) = handle.as_raw() {
        let value: i32 = dark as i32;
        // SAFETY: a live window's HWND and a BOOL-sized value
        unsafe {
            DwmSetWindowAttribute(h.hwnd.get(), DARK_MODE, &value as *const i32 as *const _, 4);
            SetWindowPos(h.hwnd.get(), 0, 0, 0, 0, 0, REDRAW_FRAME);
        }
    }
}

#[cfg(not(windows))]
fn title_bar_dark(_: &Window, _: bool) {}

/// Anything open, drawn over the window (in order); empty when nothing is open.
pub fn render(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) -> Vec<AnyElement> {
    follow_settings(v, window, cx);
    let mut out = Vec::new();
    out.extend(windows::render(v, window, cx));
    out.extend(feedback::render(v, window, cx));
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
    crate::marks::tint_current_line(cx);
    // the OS title bar follows the app's theme (GPUI sets it from the system's appearance, and
    // sets it again when that changes)
    let titlebar = (dark, window.appearance());
    if v.overlays_ui.applied_titlebar != Some(titlebar) {
        v.overlays_ui.applied_titlebar = Some(titlebar);
        title_bar_dark(window, dark);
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
    let es = &v.wb.settings.editor;
    let editor = (es.tab_size, es.insert_spaces, es.word_wrap, es.auto_close_brackets);
    if v.overlays_ui.applied_editor.is_some_and(|a| a != editor) {
        let es = es.clone();
        for ui in v.tabs.values() {
            ui.editor.update(cx, |e, cx| crate::editkeys::apply(e, &es, es.word_wrap, window, cx));
        }
        for (editor, markdown) in v.pages_ui.cell_editors() {
            editor.update(cx, |e, cx| crate::editkeys::apply(e, &es, markdown, window, cx));
        }
    }
    v.overlays_ui.applied_editor = Some(editor);
    let keys = (v.wb.settings.keybindings.clone(), v.wb.settings.execution.query_shortcuts.clone());
    match &v.overlays_ui.applied_keys {
        None => v.overlays_ui.applied_keys = Some(keys),
        Some(k) if *k != keys => {
            // later bindings win, so the new keys work at once; a default the user replaced or
            // cleared stays bound until the next start (GPUI cannot unbind one key)
            crate::app::bind_keys(cx, &v.wb.settings);
            v.overlays_ui.applied_keys = Some(keys);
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

/// A window over the workbench: a title bar with a close button, the body below. Escape closes
/// it. A `modal` one (About, Keyboard shortcuts, What's new) sits over a dimmed window that takes
/// no pointer input, and a click outside closes it; the others float beside the work, staggered
/// by `slot`.
#[allow(clippy::too_many_arguments)]
fn floating(
    modal: bool,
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
    crate::floats::register(SharedString::from(id), focus.clone(), std::rc::Rc::new(move |v: &mut CobaltView, _: &mut Window, _: &mut Context<CobaltView>| close(v)));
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
    if modal {
        return crate::app::modal(card.into_any_element(), cx);
    }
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
