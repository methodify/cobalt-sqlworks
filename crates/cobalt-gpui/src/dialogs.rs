//! Every modal dialog in `state.dialog` (Slate 6 step F; ported from `cobalt-app/src/ui/dialogs.rs`).

use crate::app::CobaltView;
use gpui_kit::*;

/// Widget state the dialogs keep between frames (input boxes and the like).
#[derive(Default)]
pub struct State {}

/// The dialog for `state.dialog`, or `None` when this module does not draw it (the window then
/// shows its own placeholder).
pub fn render(_v: &mut CobaltView, _window: &mut Window, _cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    None
}
