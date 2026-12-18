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

/// Text that may carry Phosphor glyphs (tab titles do): the glyphs (Private Use Area) in the
/// icon font, the rest in the surrounding font.
pub fn glyph_text(text: &str) -> Div {
    let is_glyph = |c: char| ('\u{E000}'..='\u{F8FF}').contains(&c);
    let mut row = div().flex().flex_row().items_center().gap(px(3.));
    let mut run = String::new();
    let mut glyphs = false;
    let flush = |row: Div, run: &mut String, glyphs: bool| {
        if run.trim().is_empty() {
            run.clear();
            return row;
        }
        let s = std::mem::take(run);
        let s = if glyphs { s } else { s.trim().to_string() };
        if glyphs {
            row.child(div().font_family(ICON_FONT).child(s))
        } else {
            row.child(div().child(s))
        }
    };
    for c in text.chars() {
        let g = is_glyph(c);
        if g != glyphs && !run.is_empty() {
            row = flush(row, &mut run, glyphs);
        }
        glyphs = g;
        run.push(c);
    }
    flush(row, &mut run, glyphs)
}
