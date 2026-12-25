//! What the query editor shows about its SQL besides the text: a band behind the statement at the
//! caret (what Ctrl+Enter runs), and each batch's last run time in the gutter.
//!
//! The band is a line decoration. GPUI's gutter holds icons and colour strips but no text, so the
//! times are drawn over a strip reserved for them, on the rows the editor laid out in that frame.

use crate::app::CobaltView;
use cobalt_workbench::editor_text::{batch_labels, char_to_byte, rows_of, BatchLabel};
use cobalt_workbench::state::hash_text;
use gpui_kit::component::input::{EditorState, GutterDecorationCollection, LineDecoration, LineDecorationProvider};
use gpui_kit::component::{ActiveTheme as _, Theme};
use gpui_kit::*;
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

/// The room on each side of a time.
const PAD: Pixels = px(6.);

/// One editor's marks.
#[derive(Default)]
pub struct Marks {
    band: Rc<RefCell<Option<Range<usize>>>>,
    /// The text (hashed) and caret the statement was last found for.
    seen: Option<(u64, usize)>,
    /// The gutter strip the times are drawn over, while there are any.
    strip: Option<GutterDecorationCollection>,
}

/// The rows of the statement at the caret, as a band.
struct Band(Rc<RefCell<Option<Range<usize>>>>);

impl LineDecorationProvider for Band {
    fn line_decorations(&self, rows: Range<usize>, cx: &App) -> Vec<LineDecoration> {
        let Some(band) = self.0.borrow().clone() else { return Vec::new() };
        let color: Hsla = crate::themes::band(cx.theme());
        (band.start.max(rows.start)..band.end.min(rows.end)).map(|r| LineDecoration::new(r).with_background(color)).collect()
    }

    fn has_gutter_icons(&self) -> bool {
        false
    }
}

/// The current line's shade as a tint, so the band shows through it (the theme's is opaque and
/// hides the band on the caret's row, all of it for a one-line statement). Run when the theme may
/// have changed; it looks the same as the theme's outside the band.
pub fn tint_current_line(cx: &mut App) {
    let tint = crate::themes::current_line(cx.theme());
    if cx.theme().highlight_theme.style.editor_active_line != Some(tint) {
        Theme::update(cx, |t| std::sync::Arc::make_mut(&mut t.highlight_theme).style.editor_active_line = Some(tint));
    }
}

/// Marks for a new editor.
pub fn attach(editor: &Entity<EditorState>, cx: &mut App) -> Marks {
    let marks = Marks::default();
    let band = Rc::new(Band(marks.band.clone()));
    editor.update(cx, |e, cx| {
        e.create_line_decorations_collection(band, cx);
    });
    marks
}

/// Bring tab `i`'s marks up to date, before its editor is drawn. Returns the times, as a layer to
/// put over the editor.
pub fn follow(v: &mut CobaltView, i: usize, window: &mut Window, cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    let on = v.wb.settings.editor.highlight_current_statement;
    let t = &mut v.wb.state.tabs[i];
    let ui = v.tabs.get_mut(&t.id)?;
    let editor = ui.editor.clone();
    let marks = &mut ui.marks;
    let hash = hash_text(&t.text);

    // as in the egui app, only the editor with the keyboard shows its statement
    let syntax = t.syntax();
    if on && (syntax.is_sql() || syntax == cobalt_workbench::editor_text::Syntax::Kql) && editor.read(cx).focus_handle(cx).is_focused(window) {
        let caret = char_to_byte(&t.text, t.editor.cursor);
        if marks.seen != Some((hash, caret)) {
            marks.seen = Some((hash, caret));
            t.editor.statement_range = cobalt_workbench::ops::statement_at(&t.text, caret, syntax).map(|(s, e, _)| (s, e));
            *marks.band.borrow_mut() = t.editor.statement_range.map(|(s, e)| rows_of(&t.text, s, e));
        }
    } else if marks.seen.take().is_some() {
        t.editor.statement_range = None;
        *marks.band.borrow_mut() = None;
    }

    // the times belong to the text that ran: an edit takes them away
    let labels = t.run.as_ref().filter(|r| !r.batch_times.is_empty() && r.script_hash == hash).map(|r| batch_labels(&r.batch_times)).unwrap_or_default();
    if labels.is_empty() {
        if let Some(strip) = marks.strip.take() {
            strip.dispose(cx);
        }
        return None;
    }
    let size = window.rem_size() * 0.66;
    let lines: Vec<(usize, ShapedLine)> = labels.iter().map(|l| (l.row, shape(l, size, window, cx))).collect();
    let width = lines.iter().map(|(_, l)| l.width()).fold(px(0.), |a, b| a.max(b)) + PAD * 2.;
    if marks.strip.is_none() {
        marks.strip = Some(editor.update(cx, |e, cx| e.create_gutter_decorations_collection(Vec::new(), cx)));
    }
    editor.update(cx, |e, cx| e.set_gutter_decorations_width(width, cx));

    let said: Vec<String> = labels.iter().map(|l| format!("line {} {}{}", l.row + 1, l.text, if l.failed { " failed" } else { "" })).collect();
    let layer = canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| {
            let (rows, height) = {
                let e = editor.read(cx);
                let rows: Vec<(Point<Pixels>, ShapedLine)> = lines.into_iter().filter_map(|(row, l)| Some((e.row_bounds(row)?.origin, l))).collect();
                (rows, e.line_height().unwrap_or_default())
            };
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                for (at, line) in rows {
                    // right-aligned, toward the line numbers
                    let x = at.x + width - PAD - line.width();
                    let _ = line.paint(point(x, at.y), height, TextAlign::Left, None, window, cx);
                }
            });
        },
    )
    .size_full();
    Some(div().id("batch-times").role(Role::Status).aria_label(format!("batch times: {}", said.join(", "))).test_support().absolute().inset_0().child(layer).into_any_element())
}

fn shape(l: &BatchLabel, size: Pixels, window: &Window, cx: &App) -> ShapedLine {
    let color = if l.failed { cx.theme().danger } else { cx.theme().success };
    let font = window.text_style().font();
    let run = TextRun { len: l.text.len(), font, color, background_color: None, underline: None, strikethrough: None };
    window.text_system().shape_line(SharedString::from(l.text.clone()), size, &[run], None)
}
