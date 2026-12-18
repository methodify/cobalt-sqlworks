//! Small pieces every GPUI module uses: the Phosphor icon font (the same glyphs as the egui app)
//! and a few shared building blocks.

use gpui_kit::*;

/// Every Phosphor (regular) codepoint, e.g. `ph::DATABASE`.
#[allow(dead_code)]
#[path = "../../../vendor/egui-phosphor/src/variants/codepoints.rs"]
pub mod ph;

/// The Phosphor font's family name.
pub const ICON_FONT: &str = "Phosphor";

/// Load the Phosphor font (call once at start).
pub fn load_fonts(cx: &mut App) {
    let bytes: &'static [u8] = include_bytes!("../../../vendor/egui-phosphor/res/Phosphor.ttf");
    if let Err(e) = cx.text_system().add_fonts(vec![std::borrow::Cow::Borrowed(bytes)]) {
        tracing::warn!("could not load the icon font: {e}");
    }
}

/// A Phosphor glyph as text (size and colour follow the parent unless set).
pub fn icon(glyph: &'static str) -> Div {
    div().font_family(ICON_FONT).child(glyph)
}
