//! Every modal dialog in `state.dialog` (Slate 6 step F; ported from `cobalt-app/src/ui/dialogs.rs`).
//! The window draws Password and Choose a connection itself; `data` has the four large dialogs
//! (Connection, Import, Export, Analysis Services endpoint), `forms` every other one.

mod data;
mod forms;
mod guard;

use crate::app::CobaltView;
use cobalt_workbench::state::Dialog;
use gpui_kit::*;

/// Widget state the dialogs keep between frames.
#[allow(dead_code)] // filled in as the dialogs land
#[derive(Default)]
pub struct State {
    pub data: data::State,
    pub forms: forms::State,
    pub guard: guard::State,
}

/// The dialog for `state.dialog`, or `None` when it is not drawn here (the window then shows its
/// own placeholder).
pub fn render(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) -> Option<AnyElement> {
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
