//! The editor's text, independent of any widget: the language of a tab, char and byte positions,
//! and the script a run takes from the selections. The editing model itself is `editor_core`.

use crate::editor_core::Sel;
use crate::state::EditorTab;
use cobalt_sql::snippets::UserSnippet;
use std::sync::RwLock;

/// The user's snippets (`snippets.toml` in the config folder), loaded by the app and reloaded
/// when the file changes. Global because completion runs deep inside the editor widget.
pub static USER_SNIPPETS: RwLock<Vec<UserSnippet>> = RwLock::new(Vec::new());
/// The completion switches from Settings (set each frame by the app).
pub static COMPLETION_OPTIONS: RwLock<cobalt_sql::CompletionOptions> = RwLock::new(cobalt_sql::CompletionOptions { joins: true, values: true, alias_style: cobalt_sql::AliasStyle::Initials, alias_on_table: false });

/// Completion switches from the editor settings.
pub fn completion_options(e: &cobalt_core::EditorSettings) -> cobalt_sql::CompletionOptions {
    cobalt_sql::CompletionOptions { joins: e.completion_joins, values: e.completion_values, alias_style: cobalt_sql::AliasStyle::parse(&e.alias_style), alias_on_table: e.alias_on_table_insert }
}

/// Where completion test cases go (`<data dir>/completion-reports`); set by the app at start-up.
pub static REPORT_DIR: RwLock<Option<std::path::PathBuf>> = RwLock::new(None);

/// A completion list as it was offered, for a test case the user saves when it was wrong.
#[derive(Clone, Debug, Default)]
pub struct CompletionReport {
    pub syntax: Syntax,
    pub database: Option<String>,
    pub text: String,
    /// The caret and the replaced span, in bytes of `text`.
    pub cursor: usize,
    pub replace: (usize, usize),
    /// Label, inserted text, detail.
    pub items: Vec<(String, String, Option<String>)>,
}

impl CompletionReport {
    /// Write the report as JSON into `dir`; it maps onto a `completion.rs` unit test, with
    /// `expected` left to fill in. Returns the file.
    pub fn save(&self, dir: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
        let items: Vec<serde_json::Value> = self.items.iter().map(|(label, insert, detail)| serde_json::json!({"label": label, "insert": insert, "detail": detail})).collect();
        let dialect = if self.syntax == Syntax::Dax { "Dax".to_string() } else { format!("{:?}", self.syntax.dialect()) };
        let doc = serde_json::json!({
            "cobalt": crate::update::CURRENT_VERSION,
            "dialect": dialect,
            "database": self.database,
            "text": self.text,
            "cursor": self.cursor,
            "replace": [self.replace.0, self.replace.1],
            "items": items,
            "expected": "describe what you expected here",
        });
        std::fs::create_dir_all(dir)?;
        let path = dir.join(format!("completion-{}.json", chrono::Local::now().format("%Y%m%d-%H%M%S-%3f")));
        std::fs::write(&path, serde_json::to_string_pretty(&doc).unwrap_or_default())?;
        Ok(path)
    }
}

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

#[cfg(test)]
mod report_tests {
    use super::*;

    #[test]
    fn a_completion_report_is_a_json_test_case() {
        let dir = std::env::temp_dir().join(format!("cobalt-report-{}", std::process::id()));
        let r = CompletionReport { syntax: Syntax::Postgres, database: Some("shop".into()), text: "select é, cus".into(), cursor: 14, replace: (11, 14), items: vec![("customers".into(), "customers".into(), None)] };
        let path = r.save(&dir).unwrap();
        let doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(doc["text"], "select é, cus");
        assert_eq!((doc["cursor"].as_u64(), doc["replace"][0].as_u64()), (Some(14), Some(11)));
        assert_eq!(doc["items"][0]["label"], "customers");
        assert_eq!(doc["database"], "shop");
        assert!(doc["expected"].is_string());
    }
}
