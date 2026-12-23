//! Every modal dialog in `state.dialog` (Slate 6 step F; ported from `cobalt-app/src/ui/dialogs.rs`).
//! The window draws Password and Choose a connection itself; `data` has the four large dialogs
//! (Connection, Import, Export, Analysis Services endpoint), `forms` every other one.

mod data;
mod forms;
mod guard;

use crate::app::CobaltView;
use cobalt_workbench::state::Dialog;
use gpui_kit::component::{button::Button, Disableable as _};
use gpui_kit::*;

/// Widget state the dialogs keep between frames.
#[allow(dead_code)] // filled in as the dialogs land
#[derive(Default)]
pub struct State {
    pub data: data::State,
    pub forms: forms::State,
    pub guard: guard::State,
    /// The letters of the open dialog's buttons and what each runs, made again every frame.
    alt: Vec<(char, data::KeyHandler)>,
    alt_keys: Option<Subscription>,
}

/// The dialog for `state.dialog`, or `None` when it is not drawn here (the window then shows its
/// own placeholder).
pub fn render(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    v.dialogs_ui.alt.clear();
    match &v.wb.state.dialog {
        Dialog::None | Dialog::Password { .. } | Dialog::ChangeConnection { .. } => None,
        Dialog::Connection(_) | Dialog::Import(_) | Dialog::Export(_) | Dialog::TabularProfile { .. } => {
            let form = data::render(v, window, cx)?;
            guard::track(v);
            Some(guard::wrap(v, form, window, cx))
        }
        _ => {
            guard::track(v);
            forms::render(v, window, cx)
        }
    }
}

/// A label and the byte range of its key letter: `Do&n't save` is `Don't save` with the `n`.
fn mnemonic(label: &str) -> (String, Option<std::ops::Range<usize>>) {
    match label.find('&') {
        Some(i) => {
            let plain = format!("{}{}", &label[..i], &label[i + 1..]);
            let end = i + plain[i..].chars().next().map_or(0, char::len_utf8);
            (plain, Some(i..end))
        }
        None => (label.to_string(), None),
    }
}

/// A dialog button. The letter after `&` in its label is underlined, and Alt with that letter runs
/// the button from anywhere in the dialog. The letter alone does nothing, so typing that was meant
/// for the editor can't answer a dialog that opens over it. macOS types characters with Option, so
/// the letters are off there.
fn choice(v: &mut CobaltView, id: &'static str, label: &str, enabled: bool, run: impl Fn(&mut CobaltView, &mut Window, &mut Context<CobaltView>) + 'static, cx: &mut Context<CobaltView>) -> Button {
    let run: data::KeyHandler = std::rc::Rc::new(run);
    let (plain, letter) = mnemonic(label);
    let mut b = Button::new(id).disabled(!enabled).accessibility_label(plain.clone());
    match letter.filter(|_| !cfg!(target_os = "macos")) {
        Some(at) => {
            let key = plain[at.clone()].to_lowercase();
            if enabled {
                v.dialogs_ui.alt.extend(key.chars().next().map(|c| (c, run.clone())));
            }
            let underline = HighlightStyle { underline: Some(UnderlineStyle { thickness: px(1.), ..Default::default() }), ..Default::default() };
            b = b.tooltip(format!("Alt+{}", key.to_uppercase())).child(StyledText::new(plain).with_highlights([(at, underline)]));
        }
        None => b = b.label(plain),
    }
    b.on_click(cx.listener(move |v, _, window, cx| run(v, window, cx)))
}

/// Give the open dialog Alt and a letter before the shortcuts see it: Alt+C is also Cancel Query,
/// and a shortcut of your own can use any other letter.
pub fn watch_alt_keys(v: &mut CobaltView, window: &Window, cx: &mut Context<CobaltView>) {
    if v.dialogs_ui.alt_keys.is_some() {
        return;
    }
    let (host, main) = (cx.weak_entity(), window.window_handle());
    v.dialogs_ui.alt_keys = Some(cx.intercept_keystrokes(move |ev, window, cx| {
        if window.window_handle() == main && host.update(cx, |v, cx| alt_key(v, &ev.keystroke, window, cx)).unwrap_or(false) {
            cx.stop_propagation();
        }
    }));
}

/// Alt and a letter in a dialog: run the button with that letter. False when no button has it.
fn alt_key(v: &mut CobaltView, k: &Keystroke, window: &mut Window, cx: &mut Context<CobaltView>) -> bool {
    let m = &k.modifiers;
    // the window draws the last two itself, without letters
    let lettered = !matches!(v.wb.state.dialog, Dialog::None | Dialog::Password { .. } | Dialog::ChangeConnection { .. });
    if !lettered || !m.alt || m.control || m.platform || m.shift {
        return false;
    }
    let Some(run) = v.dialogs_ui.alt.iter().find(|(c, _)| k.key.chars().eq([*c])).map(|(_, r)| r.clone()) else { return false };
    run(v, window, cx);
    true
}

/// Whether the open dialog is a long form (a click outside it does nothing).
pub fn is_long_form(v: &CobaltView) -> bool {
    guard::is_long(v)
}

/// Escape that reached the window: a long form you changed asks first; any other dialog cancels.
pub fn escape(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) {
    if guard::is_long(v) {
        guard::escape(v, std::rc::Rc::new(cancel), window, cx);
    } else {
        cancel(v, window, cx);
    }
}

/// Cancel the open dialog (Escape that reached the window, the dialog's focus being elsewhere).
pub fn cancel(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) {
    forms::cancel(v, window, cx);
}

#[cfg(test)]
mod tests {
    // the standard attribute: `gpui_kit::*` brings gpui's own `test` attribute in
    #[::core::prelude::v1::test]
    fn the_letter_after_the_ampersand() {
        use super::mnemonic;
        assert_eq!(mnemonic("&Save"), ("Save".into(), Some(0..1)));
        assert_eq!(mnemonic("Do&n't save"), ("Don't save".into(), Some(2..3)));
        assert_eq!(mnemonic("Later"), ("Later".into(), None));
    }
}
