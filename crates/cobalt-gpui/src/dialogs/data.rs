//! The large dialogs: Connection (new/edit), Import data, Export results, and the Analysis Services
//! endpoint (`Dialog::TabularProfile`). Ported from `cobalt-app/src/ui/dialogs.rs`
//! (`connection_dialog`, `import_dialog`, `export_dialog`, `tabular_profile_dialog`).

use crate::app::CobaltView;
use gpui_kit::*;

#[derive(Default)]
pub struct State {}

pub fn render(_v: &mut CobaltView, _window: &mut Window, _cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    None
}
