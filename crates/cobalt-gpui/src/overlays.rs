//! Windows over the workbench that are not `state.dialog`: Settings, the command palette, and the
//! results tools that open in their own window (filter popup, filter builder, top values, column
//! profile, cell viewer). Ported from `cobalt-app/src/ui/{settings,palette}.rs` and
//! `ui/results/{filters,viewer}.rs`.

use crate::app::CobaltView;
use gpui_kit::*;

/// Widget state kept between frames.
#[derive(Default)]
pub struct State {}

/// Anything open, drawn over the window (in order); empty when nothing is open.
pub fn render(_v: &mut CobaltView, _window: &mut Window, _cx: &mut Context<CobaltView>) -> Vec<AnyElement> {
    Vec::new()
}
