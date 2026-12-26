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
pub static COMPLETION_OPTIONS: RwLock<cobalt_sql::CompletionOptions> = RwLock::new(cobalt_sql::CompletionOptions { joins: true, values: true, fk_names: true, alias_style: cobalt_sql::AliasStyle::Initials, alias_on_table: false, uppercase_keywords: true });

/// Completion switches from the editor settings.
pub fn completion_options(e: &cobalt_core::EditorSettings) -> cobalt_sql::CompletionOptions {
    cobalt_sql::CompletionOptions { joins: e.completion_joins, values: e.completion_values, fk_names: e.completion_fk_names, alias_style: cobalt_sql::AliasStyle::parse(&e.alias_style), alias_on_table: e.alias_on_table_insert, uppercase_keywords: e.uppercase_keywords_on_complete }
}

/// A batch's time for the gutter.
#[derive(Clone, Debug, PartialEq)]
pub struct BatchLabel {
    /// The batch's first line, from 0.
    pub row: usize,
    pub text: String,
    pub failed: bool,
}

/// The finished batches of a run (`RunView::batch_times`) as gutter labels, in line order. Batches
/// on the same line (`GO 5`) show the last one's.
pub fn batch_labels(times: &[(u32, Option<std::time::Duration>, bool)]) -> Vec<BatchLabel> {
    let mut by_row = std::collections::BTreeMap::new();
    for (line, elapsed, failed) in times {
        if let Some(d) = elapsed {
            by_row.insert((*line).max(1) as usize - 1, (batch_time(*d), *failed));
        }
    }
    by_row.into_iter().map(|(row, (text, failed))| BatchLabel { row, text, failed }).collect()
}

/// "12 ms", "1.3 s", "2m 05s".
fn batch_time(d: std::time::Duration) -> String {
    let ms = d.as_millis();
    if ms < 1000 {
        format!("{ms} ms")
    } else if ms < 59_950 {
        format!("{:.1} s", d.as_secs_f64())
    } else {
        let s = d.as_secs_f64().round() as u64;
        format!("{}m {:02}s", s / 60, s % 60)
    }
}

/// The rows (from 0) that the bytes `start..end` of `text` touch.
pub fn rows_of(text: &str, start: usize, end: usize) -> std::ops::Range<usize> {
    let breaks = |s: &str| s.bytes().filter(|b| *b == b'\n').count();
    let first = breaks(&text[..start]);
    first..first + breaks(&text[start..end]) + 1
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
    /// Kusto's query language: `T | where a > 1`, `//` comments, blank lines between queries.
    Kql,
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
            Syntax::Kql => cobalt_sql::Dialect::Kql,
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
    /// Whether the tab's engine can plan a query without running it.
    pub fn has_estimated_plans(&self) -> bool {
        self.syntax() != Syntax::Kql && self.conn.capabilities().map(|c| c.estimated_plans).unwrap_or(true)
    }

    /// Whether **Parse** can check the tab's script: `SET PARSEONLY` is SQL Server's. Another engine
    /// would refuse it, or skip it and run the script.
    pub fn can_parse(&self) -> bool {
        self.spark.is_some() || self.syntax() == Syntax::Sql
    }

    /// Whether this tab's connection is to Kusto.
    pub fn is_kusto(&self) -> bool {
        self.profile.as_ref().is_some_and(|p| p.engine == cobalt_core::EngineFamily::Kusto)
    }
    pub fn syntax(&self) -> Syntax {
        if self.spark.is_some() {
            Syntax::SparkSql
        } else if self.local.is_some() {
            Syntax::Local
        } else if self.tabular.is_some() {
            Syntax::Dax
        } else if self.profile.as_ref().map(|p| p.engine == cobalt_core::EngineFamily::Postgres).unwrap_or(false) {
            Syntax::Postgres
        } else if self.profile.as_ref().map(|p| p.engine.is_duckdb()).unwrap_or(false) {
            Syntax::DuckDb
        } else if self.profile.as_ref().is_some_and(|p| p.engine == cobalt_core::EngineFamily::Kusto) {
            Syntax::Kql
        } else if self.profile.as_ref().is_some_and(|p| p.engine == cobalt_core::EngineFamily::Bacpac) {
            Syntax::Local
        } else if self.profile.as_ref().map(|p| p.is_file()).unwrap_or(false) {
            Syntax::Sqlite
        } else {
            Syntax::Sql
        }
    }

    /// Notebook cell `i`'s syntax: Spark SQL on the Spark kernel, else the connection's SQL.
    pub fn cell_syntax(&self, i: usize) -> Syntax {
        use cobalt_notebook::{CellKind, CellLanguage};
        let Some(nb) = self.notebook.as_deref() else { return Syntax::Plain };
        match nb.nb.cells.get(i) {
            Some(c) if c.kind == CellKind::Code => match nb.nb.cell_language(c) {
                CellLanguage::Sql if nb.kernel == crate::state::NotebookKernel::Spark => Syntax::SparkSql,
                CellLanguage::Sql => self.syntax(),
                CellLanguage::Python => Syntax::Python,
                _ => Syntax::Plain,
            },
            _ => Syntax::Plain,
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

#[cfg(test)]
mod mark_tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn batch_times_read_short() {
        let t = |ms| batch_time(Duration::from_millis(ms));
        assert_eq!([t(0), t(999), t(1000), t(59_900), t(59_960), t(125_000)], ["0 ms", "999 ms", "1.0 s", "59.9 s", "1m 00s", "2m 05s"]);
    }

    #[test]
    fn labels_cover_finished_batches_and_the_last_run_of_a_line() {
        let ms = Duration::from_millis;
        let l = batch_labels(&[(4, Some(ms(7)), true), (1, Some(ms(3)), false), (4, Some(ms(9)), false), (8, None, false)]);
        assert_eq!(l, [BatchLabel { row: 0, text: "3 ms".into(), failed: false }, BatchLabel { row: 3, text: "9 ms".into(), failed: false }]);
    }

    #[test]
    fn rows_of_a_statement() {
        let text = "select 1;\nselect 2\n  from t;\nselect 3";
        assert_eq!(rows_of(text, 0, 9), 0..1);
        assert_eq!(rows_of(text, 10, 28), 1..3);
        assert_eq!(rows_of(text, 29, text.len()), 3..4);
    }
}
