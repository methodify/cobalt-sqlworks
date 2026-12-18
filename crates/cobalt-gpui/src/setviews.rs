//! What a result set shows instead of the grid: a chart, a pivot, Edit Data's staged grid
//! (Slate 6 step D; ported from `cobalt-app/src/ui/results/{chart,matrix,pivotview}.rs`).

use crate::app::CobaltView;
use gpui_kit::*;

/// Widget state kept between frames.
#[derive(Default)]
pub struct State {}

/// The view for set `set` of tab `idx` when it is not the plain grid; `None` shows the grid.
pub fn render(_v: &mut CobaltView, _idx: usize, _set: usize, _window: &mut Window, _cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    None
}
