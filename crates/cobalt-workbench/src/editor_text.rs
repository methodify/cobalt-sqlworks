//! The editor's text, independent of any widget: the language of a tab, char and byte positions,
//! and the script a run takes from the selections. The editing model itself is `editor_core`.

use crate::editor_core::Sel;
use crate::state::EditorTab;

/// What the editor is editing: decides highlighting, completion and statement tracking.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Syntax {
    #[default]
    Sql,
    /// Spark SQL: backtick identifiers, `"` strings, Spark keywords and functions.
    SparkSql,
    /// DAX on a semantic model: `'Table'[Column]`, `[Measure]`, `"strings"`, `EVALUATE`.
    Dax,
    /// The local engine's SQL (DataFusion): backticks and `"` quote names.
    Local,
    /// SQLite: its keywords, functions and pragmas; `"name"`, `[name]`, `` `name` `` quote.
    Sqlite,
    DuckDb,
    Postgres,
    Python,
    /// Markdown and anything else: no highlighting.
    Plain,
}

impl Syntax {
    /// SQL of either dialect: statements, completion, the current-statement highlight.
    pub fn is_sql(self) -> bool {
        matches!(self, Syntax::Sql | Syntax::SparkSql | Syntax::Local | Syntax::Sqlite | Syntax::DuckDb | Syntax::Postgres)
    }
    pub fn dialect(self) -> cobalt_sql::Dialect {
        match self {
            Syntax::SparkSql => cobalt_sql::Dialect::Spark,
            Syntax::Local => cobalt_sql::Dialect::Local,
            Syntax::Sqlite => cobalt_sql::Dialect::Sqlite,
            Syntax::DuckDb => cobalt_sql::Dialect::DuckDb,
            Syntax::Postgres => cobalt_sql::Dialect::Postgres,
            Syntax::Dax => cobalt_sql::Dialect::Dax,
            _ => cobalt_sql::Dialect::TSql,
        }
    }
}

pub fn char_to_byte(text: &str, char_idx: usize) -> usize {
    text.char_indices().nth(char_idx).map(|(b, _)| b).unwrap_or(text.len())
}

pub fn byte_to_char(text: &str, byte_idx: usize) -> usize {
    text[..byte_idx.min(text.len())].chars().count()
}

pub fn line_col(text: &str, byte_idx: usize) -> (usize, usize) {
    let upto = &text[..byte_idx.min(text.len())];
    let line = upto.matches('\n').count() + 1;
    let col = upto.rsplit('\n').next().map(|s| s.chars().count()).unwrap_or(0) + 1;
    (line, col)
}

/// The text to run for "Run selection": every non-empty selection, in document order, joined
/// with newlines, plus the editor line the first one starts on. None when nothing is selected.
pub fn selected_script(tab: &EditorTab) -> Option<(String, u32)> {
    let sels: Vec<&Sel> = tab.editor.cursors.sels.iter().filter(|s| !s.is_empty()).collect();
    if sels.is_empty() {
        return None;
    }
    let text = &tab.text;
    let parts: Vec<String> = sels.iter().map(|s| text[char_to_byte(text, s.min())..char_to_byte(text, s.max())].to_string()).collect();
    let first = char_to_byte(text, sels[0].min());
    Some((parts.join("\n"), cobalt_sql::statements::line_of(text, first)))
}

impl EditorTab {
    /// The language of the tab's text.
    pub fn syntax(&self) -> Syntax {
        if self.spark.is_some() {
            Syntax::SparkSql
        } else if self.local.is_some() {
            Syntax::Local
        } else if self.tabular.is_some() {
            Syntax::Dax
        } else if self.profile.as_ref().map(|p| p.engine == cobalt_core::EngineFamily::Postgres).unwrap_or(false) {
            Syntax::Postgres
        } else if self.profile.as_ref().map(|p| p.engine == cobalt_core::EngineFamily::DuckDb).unwrap_or(false) {
            Syntax::DuckDb
        } else if self.profile.as_ref().map(|p| p.is_file()).unwrap_or(false) {
            Syntax::Sqlite
        } else {
            Syntax::Sql
        }
    }
}
