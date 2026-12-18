//! Every modal dialog in `state.dialog` (Slate 6 step F; ported from `cobalt-app/src/ui/dialogs.rs`).
//! The window draws Password and Choose a connection itself; `data` has the four large dialogs
//! (Connection, Import, Export, Analysis Services endpoint), `forms` every other one.

mod data;
mod forms;

use crate::app::CobaltView;
use cobalt_workbench::state::Dialog;
use gpui_kit::*;

/// Widget state the dialogs keep between frames.
#[allow(dead_code)] // filled in as the dialogs land
#[derive(Default)]
pub struct State {
    pub data: data::State,
    pub forms: forms::State,
}

/// The dialog for `state.dialog`, or `None` when it is not drawn here (the window then shows its
/// own placeholder).
pub fn render(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    match &v.wb.state.dialog {
        Dialog::None | Dialog::Password { .. } | Dialog::ChangeConnection { .. } => None,
        Dialog::Connection(_) | Dialog::Import(_) | Dialog::Export(_) | Dialog::TabularProfile { .. } => data::render(v, window, cx),
        _ => forms::render(v, window, cx),
    }
}

/// Cancel the open dialog (Escape that reached the window, the dialog's focus being elsewhere).
pub fn cancel(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) {
    forms::cancel(v, window, cx);
}
