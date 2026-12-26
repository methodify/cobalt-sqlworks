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

/// Text being dragged (an object's name from a tree); dropped on an editor, it is inserted at
/// the caret.
#[derive(Clone)]
pub struct DragText(pub SharedString);

impl Render for DragText {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::component::ActiveTheme as _;
        let theme = cx.theme();
        div().px_2().py_1().rounded_md().bg(theme.popover).border_1().border_color(theme.border).text_sm().text_color(theme.foreground).child(self.0.clone())
    }
}

/// A file being dragged from the Files pane; dropped on an editor group, it opens there.
#[derive(Clone)]
pub struct DragFile(pub std::path::PathBuf);

impl Render for DragFile {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::component::ActiveTheme as _;
        let theme = cx.theme();
        let name = self.0.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        div().flex().gap_1().px_2().py_1().rounded_md().bg(theme.popover).border_1().border_color(theme.primary).text_sm().text_color(theme.foreground).child(icon(ph::FILE)).child(name)
    }
}

/// A Phosphor glyph as a gpui-kit `Icon`, for menu items (which take an `Icon`, not text): the
/// glyph's outline from the icon font, as a small SVG, made once per glyph.
pub fn menu_icon(glyph: &str) -> gpui_kit::component::Icon {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<String, std::sync::Arc<[u8]>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let svg = {
        let mut map = cache.lock().unwrap_or_else(|e| e.into_inner());
        map.entry(glyph.to_string()).or_insert_with(|| glyph_svg(glyph).into_bytes().into()).clone()
    };
    gpui_kit::component::Icon::default().data(&svg)
}

/// The SVG of one glyph of the icon font (an empty SVG when the font has no such glyph).
fn glyph_svg(glyph: &str) -> String {
    struct Path(String);
    impl ttf_parser::OutlineBuilder for Path {
        fn move_to(&mut self, x: f32, y: f32) {
            self.0.push_str(&format!("M{x} {y}"));
        }
        fn line_to(&mut self, x: f32, y: f32) {
            self.0.push_str(&format!("L{x} {y}"));
        }
        fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
            self.0.push_str(&format!("Q{x1} {y1} {x} {y}"));
        }
        fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
            self.0.push_str(&format!("C{x1} {y1} {x2} {y2} {x} {y}"));
        }
        fn close(&mut self) {
            self.0.push('Z');
        }
    }
    let bytes: &[u8] = include_bytes!("../../../vendor/egui-phosphor/res/Phosphor.ttf");
    let empty = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"></svg>"#.to_string();
    let (Ok(face), Some(c)) = (ttf_parser::Face::parse(bytes, 0), glyph.chars().next()) else { return empty };
    let Some(id) = face.glyph_index(c) else { return empty };
    let mut path = Path(String::new());
    if face.outline_glyph(id, &mut path).is_none() {
        return empty;
    }
    // font units grow upward; SVG's y grows downward, so flip about the em box
    let em = face.units_per_em() as f32;
    let ascent = face.ascender() as f32;
    format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {em} {em}"><path transform="matrix(1 0 0 -1 0 {ascent})" fill="currentColor" d="{}"/></svg>"#, path.0)
}

/// The glyph egui shows before a tree or pane menu entry, by the entry's label.
pub fn menu_glyph(label: &str) -> Option<&'static str> {
    Some(match label {
        "A Delta folder…" => ph::FOLDER_OPEN,
        "A file (Parquet, CSV, JSON lines, Arrow)…" => ph::FILE,
        "Add a connection" => ph::PLUS,
        "Add an endpoint…" => ph::PLUS,
        "Choose a lakehouse…" => ph::DOTS_THREE,
        "Copy to DuckDB file…" => ph::FILE_SQL,
        "Copy to SQLite file…" => ph::FILE_SQL,
        "Dashboard" => ph::SQUARES_FOUR,
        "Delete the scratch table" => ph::TRASH,
        "Diff with…" => ph::ARROWS_LEFT_RIGHT,
        "Edit Data" => ph::PENCIL_SIMPLE,
        "Edit…" => ph::PENCIL_SIMPLE,
        "Explore" => ph::TABLE,
        "Explore (pivot builder)" => ph::ROWS,
        "Explore (pivot builder, no SQL)" => ph::ROWS,
        "Import data from file…" => ph::UPLOAD_SIMPLE,
        "Import into a table…" => ph::DATABASE,
        "Insert name into editor" => ph::PENCIL_SIMPLE,
        "Interrupt the running statement" => ph::HAND_PALM,
        "Inventory" => ph::LIST_BULLETS,
        "Lakehouse pane" => ph::SIDEBAR_SIMPLE,
        "Lineage" => ph::FLOW_ARROW,
        "Capacity usage" => ph::GAUGE,
        "New DAX query" => ph::CUBE,
        "New DAX query{}" => ph::CUBE,
        "New Query" => ph::FILE_PLUS,
        "New Spark SQL query" => ph::FIRE,
        "New Spark SQL query{}" => ph::FIRE,
        "New local query" => ph::LIGHTNING,
        "New local query{}" => ph::LIGHTNING,
        "New notebook{}" => ph::NOTEBOOK,
        "New query{}" => ph::DATABASE,
        "Open as a PySpark notebook" => ph::NOTEBOOK,
        "Open as a connection" => ph::DATABASE,
        "Open as the root" => ph::FOLDER_OPEN,
        "Open folder…" => ph::FOLDER_OPEN,
        "Open in Fabric portal" => ph::ARROW_SQUARE_OUT,
        "Open the notebook" => ph::NOTEBOOK,
        "Open the plan" => ph::TREE_STRUCTURE,
        "Query (SELECT * … LIMIT 100)" => ph::LIGHTNING,
        "Query (new Local tab)" => ph::LIGHTNING,
        "Query Insights" => ph::GAUGE,
        "Query as a local table" => ph::LIGHTNING,
        "Query locally" => ph::LIGHTNING,
        "Query locally (no Spark)" => ph::LIGHTNING,
        "Refresh" => ph::ARROWS_CLOCKWISE,
        "Remove" => ph::TRASH,
        "Rename…" => ph::PENCIL_SIMPLE,
        "Reveal the tab" => ph::ARROW_SQUARE_OUT,
        "Save as scratch table… (kept across sessions)" => ph::ARCHIVE,
        "Split down" => ph::ROWS,
        "Split right" => ph::COLUMNS,
        "Start session" => ph::PLAY,
        "Stop session" => ph::STOP,
        "Restart session" => ph::ARROWS_CLOCKWISE,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    // the standard attribute: `gpui_kit::*` brings gpui's own `test` attribute in
    #[::core::prelude::v1::test]
    fn glyphs_become_svg_paths() {
        let svg = super::glyph_svg(super::ph::PLAY);
        assert!(svg.contains(r#"d="M"#), "no outline for PLAY: {svg}");
        assert!(super::menu_glyph("Start session").is_some());
    }
}

/// A click handler for a button that opens a dropdown menu. The menu opens on the mouse press,
/// and GPUI offers assistive tech (UI Automation's Invoke) a click only on elements that handle
/// one; with this, an Invoke sends the same press a mouse does.
pub(crate) fn invoke_opens(_: &ClickEvent, _: &mut Window, _: &mut App) {}

/// A tooltip for a sentence or two: wrapped, so a long one doesn't run across the window.
pub(crate) fn tip(text: impl Into<SharedString>, window: &mut Window, cx: &mut App) -> AnyView {
    let text: SharedString = text.into();
    gpui_kit::component::tooltip::Tooltip::new(text).max_w(px(420.)).build(window, cx)
}

/// A menu entry with a tooltip that says what it does (gpui-kit's plain entries have none). Its
/// accessible name is its label. `danger` colours it as a destructive command.
pub(crate) fn tip_item(label: impl Into<SharedString>, text: impl Into<SharedString>, danger: bool) -> gpui_kit::component::menu::PopupMenuItem {
    let (label, text): (SharedString, SharedString) = (label.into(), text.into());
    let name = label.clone();
    gpui_kit::component::menu::PopupMenuItem::element(move |_, cx| {
        let text = text.clone();
        let color = danger.then(|| gpui_kit::component::ActiveTheme::theme(cx).danger);
        let mut d = div().id("menu-tip").w_full().whitespace_nowrap().child(label.clone()).tooltip(move |window, cx| tip(text.clone(), window, cx));
        if let Some(c) = color {
            d = d.text_color(c);
        }
        d
    })
    .accessibility_label(name)
}
