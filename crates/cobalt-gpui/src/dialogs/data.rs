//! The large dialogs: Connection (new/edit), Import data, Export results, and the Analysis Services
//! endpoint (`Dialog::TabularProfile`). Ported from `cobalt-app/src/ui/dialogs.rs`
//! (`connection_dialog`, `import_dialog`, `export_dialog`, `tabular_profile_dialog`).
//!
//! Each dialog edits the boxed dialog struct in `v.wb.state.dialog` in place and calls the same
//! `ops::*` the egui dialog calls. Text boxes are gpui-kit `InputState` entities kept in [`State`]
//! (created when a dialog opens, dropped when another one opens) and synced both ways each frame:
//! what the user types goes into the dialog struct, and a value the workbench changes (a connection
//! string applied, a file picked, a re-read file) is pushed back into the box.

mod connection;
mod export;
mod import;
mod tabular;

use crate::app::CobaltView;
use cobalt_workbench::ops;
use cobalt_workbench::state::Dialog;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    h_flex,
    input::{Enter, Escape, Input, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
    v_flex, ActiveTheme as _, Disableable as _, Sizable as _,
};
use gpui_kit::base::Selectable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

/// Width of the label column in the dialogs' forms.
const LABEL_W: f32 = 130.;

/// Widget state of the four dialogs.
#[derive(Default)]
pub struct State {
    /// Which dialog the widgets below belong to; a different one clears them.
    key: Option<String>,
    fields: HashMap<String, Field>,
    /// Small per-dialog memories (the file last inspected, the table last looked up).
    memo: HashMap<&'static str, String>,
    /// The card's own focus: Enter and Escape reach it when no box has focus.
    focus: Option<FocusHandle>,
    /// The dialog took focus once (its first box, else the card).
    focused: bool,
}

/// One text box and the text last exchanged with the dialog struct.
struct Field {
    input: Entity<InputState>,
    last: String,
    placeholder: String,
}

impl State {
    /// Start (or keep) the widgets for the dialog identified by `key`.
    fn open(&mut self, key: String) {
        if self.key.as_deref() != Some(key.as_str()) {
            self.key = Some(key);
            self.fields.clear();
            self.memo.clear();
            self.focused = false;
        }
    }

    /// The card's focus handle (made on first use).
    pub(super) fn card_focus(&mut self, cx: &mut App) -> FocusHandle {
        self.focus.get_or_insert_with(|| cx.focus_handle()).clone()
    }

    /// The text box `name`, synced with `val` both ways.
    fn text(&mut self, name: &str, val: &mut String, placeholder: &str, masked: bool, window: &mut Window, cx: &mut Context<CobaltView>) -> Entity<InputState> {
        if !self.fields.contains_key(name) {
            let (init, ph) = (val.clone(), placeholder.to_string());
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(ph).masked(masked).default_value(init));
            self.fields.insert(name.to_string(), Field { input, last: val.clone(), placeholder: placeholder.to_string() });
        }
        let f = self.fields.get_mut(name).expect("field just inserted");
        let typed = f.input.read(cx).value().to_string();
        if typed != f.last {
            // the user typed: the box wins
            *val = typed.clone();
            f.last = typed;
        } else if *val != f.last {
            // the workbench changed the value: show it
            let nv = val.clone();
            f.input.update(cx, |s, cx| s.set_value(nv.clone(), window, cx));
            f.last = nv;
        }
        if f.placeholder != placeholder {
            let ph = placeholder.to_string();
            f.input.update(cx, |s, cx| s.set_placeholder(ph, window, cx));
            f.placeholder = placeholder.to_string();
        }
        f.input.clone()
    }

    /// A text box for an optional value (blank is `None`).
    fn opt_text(&mut self, name: &str, val: &mut Option<String>, placeholder: &str, window: &mut Window, cx: &mut Context<CobaltView>) -> Entity<InputState> {
        let last = self.fields.get(name).map(|f| f.last.clone()).unwrap_or_default();
        let mut s = match val {
            Some(v) => v.clone(),
            // keep blank-ish text the user is typing instead of resetting it to ""
            None if last.trim().is_empty() => last,
            None => String::new(),
        };
        let before = s.clone();
        let input = self.text(name, &mut s, placeholder, false, window, cx);
        if s != before {
            *val = if s.trim().is_empty() { None } else { Some(s) };
        }
        input
    }

    /// A text box for a whole number kept within `range`.
    fn number(&mut self, name: &str, val: &mut u32, range: std::ops::RangeInclusive<u32>, window: &mut Window, cx: &mut Context<CobaltView>) -> Entity<InputState> {
        let mut s = match self.fields.get(name).map(|f| f.last.clone()) {
            // half-typed text (empty, not a number yet) or the same number: leave the box alone
            Some(l) if l.trim().parse::<u32>().map_or(true, |n| n == *val) => l,
            _ => val.to_string(),
        };
        let input = self.text(name, &mut s, "", false, window, cx);
        if let Ok(n) = s.trim().parse::<u32>() {
            *val = n.clamp(*range.start(), *range.end());
        }
        input
    }

    fn focused(&self, name: &str, window: &Window, cx: &App) -> bool {
        self.fields.get(name).is_some_and(|f| f.input.read(cx).focus_handle(cx).is_focused(window))
    }
}

/// The dialog for `state.dialog` when it is one of the four drawn here.
pub fn render(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    let el = match &v.wb.state.dialog {
        Dialog::Connection(_) => connection::render(v, window, cx),
        Dialog::Import(_) => import::render(v, window, cx),
        Dialog::Export(_) => export::render(v, window, cx),
        Dialog::TabularProfile { .. } => tabular::render(v, window, cx),
        _ => return None,
    };
    // focus once when the dialog opens: the card, unless the dialog focused one of its boxes
    let st = &mut v.dialogs_ui.data;
    if !st.focused {
        st.focused = true;
        let boxed = st.fields.values().any(|f| f.input.read(cx).focus_handle(cx).is_focused(window));
        if !boxed {
            st.card_focus(cx).focus(window, cx);
        }
    }
    Some(el)
}

// ---------------------------------------------------------------------------------------------
// Shared building blocks
// ---------------------------------------------------------------------------------------------

/// Run an op without asking for another frame (for calls made while drawing); toasts are shown.
fn quiet_op<R>(v: &mut CobaltView, f: impl FnOnce(&mut cobalt_workbench::state::AppState, &ops::Ctx) -> R) -> R {
    let (r, toasts) = v.wb.with_cx(f);
    v.add_toasts(toasts);
    r
}

/// What Enter and Escape do in a dialog.
pub(super) type KeyHandler = Rc<dyn Fn(&mut CobaltView, &mut Window, &mut Context<CobaltView>)>;

/// Enter runs the dialog's primary action (when it has one that can run now); Escape its Cancel.
struct Keys {
    enter: Option<KeyHandler>,
    escape: KeyHandler,
}

impl Keys {
    fn new(escape: impl Fn(&mut CobaltView, &mut Window, &mut Context<CobaltView>) + 'static) -> Self {
        Keys { enter: None, escape: Rc::new(escape) }
    }
    fn enter(mut self, enter: impl Fn(&mut CobaltView, &mut Window, &mut Context<CobaltView>) + 'static) -> Self {
        self.enter = Some(Rc::new(enter));
        self
    }
}

/// The dialog frame: a title, a scrolling body and a footer. Enter and Escape inside it run
/// `keys` (as `dialogs/forms` does); an open drop-down menu takes Escape for itself first, since
/// key bindings reach the focused menu before the card's key listener.
#[allow(clippy::too_many_arguments)]
fn card(v: &mut CobaltView, id: &'static str, title: impl Into<SharedString>, width: f32, body: impl IntoElement, footer: impl IntoElement, keys: Keys, window: &Window, cx: &mut Context<CobaltView>) -> AnyElement {
    let focus = v.dialogs_ui.data.card_focus(cx);
    let theme = cx.theme().clone();
    let title = title.into();
    let Keys { enter, escape } = keys;
    let (enter2, escape2) = (enter.clone(), escape.clone());
    v_flex()
        .id(id)
        .role(Role::Dialog)
        .aria_label(title.clone())
        .test_support()
        .track_focus(&focus)
        .key_context("CobaltDialog")
        .w(px(width))
        // the middle scrolls, so the buttons stay in the window
        .max_h(window.viewport_size().height - px(60.))
        .p_4()
        .gap_3()
        .rounded_lg()
        .bg(theme.background)
        .border_1()
        .border_color(theme.border)
        .shadow_lg()
        .on_action(cx.listener(move |v, _: &Enter, window, cx| {
            if let Some(f) = &enter {
                f(v, window, cx);
            }
        }))
        // a form you changed asks before Escape loses it (guard.rs)
        .on_action(cx.listener(move |v, _: &Escape, window, cx| super::guard::escape(v, escape.clone(), window, cx)))
        .on_key_down(cx.listener(move |v, e: &KeyDownEvent, window, cx| {
            let m = &e.keystroke.modifiers;
            if m.control || m.alt || m.platform || m.shift {
                return;
            }
            match e.keystroke.key.as_str() {
                "enter" => match &enter2 {
                    Some(f) => f(v, window, cx),
                    None => return,
                },
                "escape" => super::guard::escape(v, escape2.clone(), window, cx),
                _ => return,
            }
            cx.stop_propagation();
        }))
        .child(div().text_lg().child(title))
        .child(v_flex().id((id, 1usize)).min_h_0().overflow_y_scroll().gap_2().child(body))
        .child(footer)
        .into_any_element()
}

/// A form row: the label, then the control.
fn row(label: impl Into<SharedString>, control: impl IntoElement) -> Div {
    h_flex().gap_3().items_center().min_h(px(28.)).child(div().w(px(LABEL_W)).flex_none().text_sm().child(label.into())).child(control)
}

/// Small grey text.
fn muted(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_xs().text_color(cx.theme().muted_foreground).child(text.into())
}

/// A note under a form row (aligned with the controls).
fn note(text: impl Into<SharedString>, cx: &App) -> Div {
    row("", muted(text, cx))
}

/// Coloured text (errors, results).
fn colored(text: impl Into<SharedString>, color: Hsla) -> Div {
    div().text_sm().text_color(color).child(text.into())
}

/// A labelled text box.
fn input(state: &Entity<InputState>, a11y: impl Into<SharedString>, width: f32) -> Div {
    input_if(state, a11y, width, true)
}

/// A labelled text box that can be greyed out.
fn input_if(state: &Entity<InputState>, a11y: impl Into<SharedString>, width: f32, enabled: bool) -> Div {
    div().w(px(width)).child(Input::new(state).small().aria_label(a11y).disabled(!enabled))
}

/// Cut long cell text for a preview grid.
fn clip(s: &str) -> String {
    if s.chars().count() > 40 { format!("{}…", s.chars().take(40).collect::<String>()) } else { s.to_string() }
}

/// A drop-down choice: a button showing `current`, with `items` (label, checked) in its menu;
/// `pick` gets the chosen index.
fn combo(
    id: impl Into<ElementId>,
    a11y: impl Into<SharedString>,
    current: impl Into<SharedString>,
    items: Vec<(String, bool)>,
    width: f32,
    pick: impl Fn(&mut CobaltView, usize, &mut Window, &mut Context<CobaltView>) + 'static,
    cx: &mut Context<CobaltView>,
) -> AnyElement {
    let weak = cx.entity().downgrade();
    let pick = Rc::new(pick);
    Button::new(id)
        .outline()
        .small()
        .w(px(width))
        .accessibility_label(a11y)
        .label(current)
        .dropdown_caret(true)
        .on_click(crate::kit::invoke_opens).dropdown_menu(move |mut menu, _, _| {
            for (i, (label, checked)) in items.iter().enumerate() {
                let (w, p) = (weak.clone(), pick.clone());
                menu = menu.item(PopupMenuItem::new(label.clone()).checked(*checked).on_click(move |_, window, cx| {
                    let _ = w.update(cx, |v, cx| {
                        p(v, i, window, cx);
                        cx.notify();
                    });
                }));
            }
            menu
        })
        .into_any_element()
}

/// A checkbox that writes into the open dialog through `set`.
fn check(id: impl Into<ElementId>, label: impl Into<SharedString>, checked: bool, enabled: bool, set: fn(&mut Dialog, bool), cx: &mut Context<CobaltView>) -> Checkbox {
    Checkbox::new(id).label(label.into()).checked(checked).disabled(!enabled).on_click(cx.listener(move |v, c: &bool, _, cx| {
        set(&mut v.wb.state.dialog, *c);
        cx.notify();
    }))
}

/// One button of a segmented choice (selected when `on`); `set` writes the choice.
fn choice(id: impl Into<ElementId>, label: impl Into<SharedString>, a11y: Option<&str>, on: bool, enabled: bool, set: impl Fn(&mut Dialog) + 'static, cx: &mut Context<CobaltView>) -> Button {
    let label = label.into();
    Button::new(id)
        .small()
        .when(on, |b| b.primary())
        .when(!on, |b| b.outline())
        .selected(on)
        .role(Role::ListBoxOption).aria_selected(on)
        .accessibility_label(a11y.map(SharedString::from).unwrap_or_else(|| label.clone()))
        .label(label)
        .disabled(!enabled)
        .on_click(cx.listener(move |v, _, _, cx| {
            set(&mut v.wb.state.dialog);
            cx.notify();
        }))
}

/// The native file picker (GPUI's; it takes no type filters). `apply` gets the first path chosen.
fn pick_path(cx: &mut Context<CobaltView>, directories: bool, apply: impl FnOnce(&mut CobaltView, PathBuf) + 'static) {
    let rx = cx.prompt_for_paths(PathPromptOptions { files: !directories, directories, multiple: false, prompt: None });
    cx.spawn(async move |this, cx| {
        if let Ok(Ok(Some(paths))) = rx.await {
            if let Some(p) = paths.into_iter().next() {
                let _ = this.update(cx, |v, cx| {
                    apply(v, p);
                    cx.notify();
                });
            }
        }
    })
    .detach();
}

/// The native save-as picker, starting in the folder of `current` with its file name suggested.
fn pick_save_path(cx: &mut Context<CobaltView>, current: &str, apply: impl FnOnce(&mut CobaltView, PathBuf) + 'static) {
    let cur = std::path::Path::new(current);
    let dir = cur.parent().filter(|p| p.is_dir()).map(|p| p.to_path_buf()).or_else(|| std::env::current_dir().ok()).unwrap_or_default();
    let name = cur.file_name().map(|s| s.to_string_lossy().to_string());
    let rx = cx.prompt_for_new_path(&dir, name.as_deref());
    cx.spawn(async move |this, cx| {
        if let Ok(Ok(Some(p))) = rx.await {
            let _ = this.update(cx, |v, cx| {
                apply(v, p);
                cx.notify();
            });
        }
    })
    .detach();
}

/// A progress bar with its text.
fn progress(id: &'static str, fraction: f32, text: String) -> Div {
    use gpui_kit::component::progress::Progress;
    v_flex().gap_1().child(Progress::new(id).value(fraction * 100.).accessibility_label(text.clone())).child(div().text_xs().child(text))
}

/// The primary/secondary button row at the bottom of a dialog.
fn buttons() -> Div {
    h_flex().gap_2().items_center()
}

/// A plain button.
fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, enabled: bool, on_click: impl Fn(&mut CobaltView, &mut Window, &mut Context<CobaltView>) + 'static, cx: &mut Context<CobaltView>) -> Button {
    Button::new(id).small().label(label).disabled(!enabled).on_click(cx.listener(move |v, _, window, cx| on_click(v, window, cx)))
}
