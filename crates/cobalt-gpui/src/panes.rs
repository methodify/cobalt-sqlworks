//! The sidebar panes other than Servers: Local, History, Fabric, Files, Lakehouse.
//! (Slate 6 step E/F; ported from `cobalt-app/src/ui/{local,history,fabric,files,lakehouse}.rs`.)

use crate::app::CobaltView;
use cobalt_workbench::state::SidebarView;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;

/// Widget state the panes keep between frames (input boxes and the like).
#[derive(Default)]
pub struct State {}

/// The body of the sidebar for `pane` (never `Servers`, which `servers.rs` draws).
pub fn render(_v: &mut CobaltView, pane: SidebarView, _window: &mut Window, cx: &mut Context<CobaltView>) -> AnyElement {
    let theme = cx.theme().clone();
    div().p_2().text_sm().text_color(theme.muted_foreground).child(format!("{pane:?} is not in the GPUI build yet.")).into_any_element()
}
