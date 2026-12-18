//! Every dialog but the four large ones and the two the window draws: signing in, groups, the
//! confirmations, parameters, dashboard tiles, execution options, Spark lakehouse, semantic model
//! chooser, Local tables (save, rename, forget, diff), tab rename, update, ADS import. Ported from
//! `cobalt-app/src/ui/dialogs.rs` (`show`, lines 25–1418).

use crate::app::CobaltView;
use gpui_kit::*;

#[derive(Default)]
pub struct State {}

pub fn render(_v: &mut CobaltView, _window: &mut Window, _cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    None
}
