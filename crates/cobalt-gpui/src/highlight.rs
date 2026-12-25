//! Colours from Cobalt's own lexer, for a language gpui-component has no grammar for (KQL).

use cobalt_sql::lexer::TokenKind;
use cobalt_sql::Dialect;
use cobalt_workbench::editor_text::Syntax;
use gpui_kit::component::input::{EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter, Rope};
use gpui_kit::*;
use std::ops::Range;
use std::rc::Rc;

/// Beyond this the text stays plain: the lexer reads all of it at every change.
const MAX_BYTES: usize = 4 << 20;

struct Lexed {
    dialect: Dialect,
    /// In order, without gaps' ranges.
    runs: Vec<(Range<usize>, &'static str)>,
}

/// The theme's name for a kind of token; `None` for plain text.
fn style_name(kind: TokenKind) -> Option<&'static str> {
    Some(match kind {
        TokenKind::Keyword => "keyword",
        TokenKind::Function => "function",
        TokenKind::Type => "type",
        TokenKind::String => "string",
        TokenKind::Number => "number",
        TokenKind::LineComment | TokenKind::BlockComment => "comment",
        TokenKind::Operator => "operator",
        TokenKind::Punct => "punctuation",
        _ => return None,
    })
}

impl InputHighlighter for Lexed {
    fn language(&self) -> SharedString {
        if self.dialect == Dialect::Kql { "kql".into() } else { "sql".into() }
    }

    fn update(&mut self, _: Option<InputEdit>, text: &Rope, _: bool, _: &mut Window, _: &mut Context<EditorState>) {
        self.runs.clear();
        if text.len() <= MAX_BYTES {
            let tokens = cobalt_sql::lexer::tokenize_dialect(&text.to_string(), self.dialect);
            self.runs.extend(tokens.iter().filter_map(|t| Some((t.start..t.end, style_name(t.kind)?))));
        }
    }

    fn styles(&self, range: &Range<usize>, theme: &dyn HighlightStyleResolver) -> Vec<(Range<usize>, HighlightStyle)> {
        cover(&self.runs, range).into_iter().map(|(r, name)| (r, name.and_then(|n| theme.style(n)).unwrap_or_default())).collect()
    }

    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        Vec::new()
    }
}

/// `range` in pieces without gaps: the runs in it, and what is between them.
fn cover(runs: &[(Range<usize>, &'static str)], range: &Range<usize>) -> Vec<(Range<usize>, Option<&'static str>)> {
    let mut out = Vec::new();
    let mut at = range.start;
    for (r, name) in &runs[runs.partition_point(|(r, _)| r.end <= range.start)..] {
        if r.start >= range.end {
            break;
        }
        let (start, end) = (r.start.max(at), r.end.min(range.end));
        if at < start {
            out.push((at..start, None));
        }
        out.push((start..end, Some(*name)));
        at = end;
    }
    if at < range.end {
        out.push((at..range.end, None));
    }
    out
}

/// Colour `editor` for `syntax` when it changes to or from KQL. The kit's own highlighter can't be
/// put back into an editor, so one that leaves KQL keeps this one, with SQL's words.
pub fn follow(editor: &Entity<EditorState>, from: Syntax, to: Syntax, cx: &mut App) {
    if (from == Syntax::Kql) == (to == Syntax::Kql) {
        return;
    }
    let dialect = if to == Syntax::Python { return } else { to.dialect() };
    editor.update(cx, |e, cx| {
        e.set_highlighter_factory(Rc::new(move |_| Some(Box::new(Lexed { dialect, runs: Vec::new() }))), cx);
        e.set_highlighter(if to == Syntax::Kql { "kql" } else { "sql" }, cx);
    });
}

#[cfg(test)]
mod tests {
    use super::cover;

    #[test]
    fn a_range_is_covered_without_gaps() {
        let runs = vec![(2..5, "keyword"), (7..9, "string")];
        assert_eq!(cover(&runs, &(0..12)), [(0..2, None), (2..5, Some("keyword")), (5..7, None), (7..9, Some("string")), (9..12, None)]);
        assert_eq!(cover(&runs, &(3..8)), [(3..5, Some("keyword")), (5..7, None), (7..8, Some("string"))]);
        assert_eq!(cover(&runs, &(9..10)), [(9..10, None)]);
    }
}
