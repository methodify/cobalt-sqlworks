//! Tabs that are not a query editor: notebooks, Explore, dashboards (Slate 6 step F; ported from
//! `cobalt-app/src/ui/{notebook,explore,dashboard}.rs`).

use crate::app::CobaltView;
use gpui_kit::*;

/// Widget state kept between frames, per tab where needed.
#[derive(Default)]
pub struct State {}

/// The whole body of tab `idx` when it is a notebook, Explore or dashboard tab; `None` for a
/// query tab (the window draws the editor and results).
pub fn render(_v: &mut CobaltView, _idx: usize, _window: &mut Window, _cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    None
}
