//! Driver abstraction: everything the app needs from a database, engine-agnostic.
//!
//! The UI never sees driver-specific types. A `Connection` yields Arrow `RecordBatch`es and
//! `ServerMessage`s through a `QueryStream`; catalog reads return `cobalt_core` types.

pub mod bacpac;
pub mod error;
#[cfg(feature = "mssql")]
pub mod mssql;
pub mod sqlite;
pub mod ssh;
pub mod duckdb;
pub mod postgres;
pub mod kusto;

pub use error::DriverError;

use arrow::array::RecordBatch;
use async_trait::async_trait;
use cobalt_core::*;
use futures_util::stream::BoxStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub type Result<T> = std::result::Result<T, DriverError>;

/// Items produced while a batch executes. Order for one batch:
/// `(ResultSetStart, Rows*, ResultSetEnd | RowsAffected)* , Message* , Done`.
/// Messages (PRINT, RAISERROR ≤ 10, rows-affected DONE tokens) can appear anywhere between.
#[derive(Debug, Clone)]
pub enum StreamItem {
    ResultSetStart { columns: Vec<ColumnInfo> },
    Rows(RecordBatch),
    ResultSetEnd { rows: u64 },
    /// DML/DDL statement completed without a result set.
    RowsAffected(u64),
    /// PRINT / RAISERROR ≤ 10 / STATISTICS output (`is_error: false`) and server errors
    /// (`is_error: true`), in the order the server sent them.
    Message(ServerMessage),
    /// The batch finished. `error` is set when the batch was aborted by a server error
    /// (severity > 10); prior items are still valid. `error` repeats the *first* error that was
    /// already delivered as a `Message` (so the run can be marked failed) — do not append it to
    /// the messages pane a second time. A command timeout also ends here with an error and
    /// `cancelled: false`; a user cancel ends with `cancelled: true` and no error.
    Done { error: Option<ServerMessage>, cancelled: bool },
}

/// A stream of [`StreamItem`] that borrows the connection for the duration of the batch.
pub type QueryStream<'a> = BoxStream<'a, StreamItem>;

/// Signals cancellation of the in-flight batch on a connection. Cloneable and usable from another task.
#[derive(Clone)]
pub struct CancelHandle {
    flag: Arc<AtomicBool>,
    signal: Arc<dyn Fn() + Send + Sync>,
}

impl CancelHandle {
    pub fn new(signal: impl Fn() + Send + Sync + 'static) -> Self {
        Self { flag: Arc::new(AtomicBool::new(false)), signal: Arc::new(signal) }
    }
    pub fn noop() -> Self {
        Self::new(|| {})
    }
    pub fn cancel(&self) {
        if !self.flag.swap(true, Ordering::SeqCst) {
            (self.signal)();
        }
    }
    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }
    pub fn reset(&self) {
        self.flag.store(false, Ordering::SeqCst);
    }
}

impl std::fmt::Debug for CancelHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "CancelHandle(cancelled={})", self.is_cancelled())
    }
}

/// Object-scripting requests.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScriptKind {
    Create,
    Alter,
    Drop,
    Select,
    Execute,
}

#[async_trait]
pub trait Driver: Send + Sync {
    /// Human name, e.g. "SQL Server".
    fn name(&self) -> &'static str;

    async fn connect(
        &self,
        profile: &ConnectionProfile,
        creds: &ResolvedCredentials,
        role: ConnectionRole,
    ) -> Result<Box<dyn Connection>>;
}

/// One live session. All methods take `&mut self`; a session runs one thing at a time
/// (exactly SQL Server's semantics without MARS).
#[async_trait]
pub trait Connection: Send {
    fn engine(&self) -> &EngineInfo;
    fn spid(&self) -> Option<i32>;
    fn current_database(&self) -> &str;
    fn profile_id(&self) -> ProfileId;
    fn role(&self) -> ConnectionRole;

    /// Execute one batch (no `GO` inside). Applies `opts.plan`, `opts.isolation`, `opts.nocount`,
    /// etc. as SET statements before the text when they differ from the session's current state.
    /// The returned stream borrows the connection until it is dropped or yields `Done`.
    async fn execute<'a>(&'a mut self, sql: &str, opts: &ExecOptions) -> Result<QueryStream<'a>>;

    /// Obtain before calling `execute` if you may need to cancel from another task.
    fn cancel_handle(&self) -> CancelHandle;

    async fn change_database(&mut self, database: &str) -> Result<()>;
    async fn ping(&mut self) -> Result<()>;
    async fn close(&mut self) -> Result<()>;
    /// False once a transport or protocol failure has poisoned the session (every further call
    /// would fail with `Disconnected`), or after `close()`.
    fn is_usable(&self) -> bool {
        true
    }

    /// The sign-in has run out, or is about to: replace the connection before the next request. It
    /// holds nothing that would be lost (an engine that keeps no session).
    fn needs_reconnect(&self) -> bool {
        false
    }

    // ----- catalog -----
    async fn list_databases(&mut self) -> Result<Vec<DatabaseInfo>>;
    async fn list_schemas(&mut self, database: &str) -> Result<Vec<String>>;
    /// Tables, views, procedures, functions, synonyms, sequences, table types of one database.
    async fn list_objects(&mut self, database: &str) -> Result<Vec<ObjectRef>>;
    async fn list_columns(&mut self, obj: &ObjectRef) -> Result<Vec<ColumnInfo>>;
    async fn list_parameters(&mut self, obj: &ObjectRef) -> Result<Vec<ParameterInfo>>;
    async fn list_indexes(&mut self, obj: &ObjectRef) -> Result<Vec<IndexInfo>>;
    async fn list_keys(&mut self, obj: &ObjectRef) -> Result<Vec<KeyInfo>>;
    /// Foreign keys of other tables that point at `obj` (its "related rows"). In each result,
    /// `columns` are the referencing table's columns and `references` holds that referencing
    /// table with the columns of `obj` it points at. Empty where the engine cannot tell.
    async fn list_referencing(&mut self, obj: &ObjectRef) -> Result<Vec<KeyInfo>> {
        let _ = obj;
        Ok(Vec::new())
    }
    /// Full catalog snapshot for completion (objects + columns for tables/views).
    /// `foreign_keys`: also load every foreign key (`DatabaseCatalog::foreign_keys`).
    async fn load_catalog(&mut self, database: &str, foreign_keys: bool) -> Result<DatabaseCatalog>;
    /// T-SQL for "Script as ...".
    async fn script(&mut self, obj: &ObjectRef, kind: ScriptKind) -> Result<String>;

    /// The whole schema of `database`, as a dacpac would hold it.
    async fn read_schema(&mut self, _database: &str) -> Result<cobalt_schema::Reading> {
        Err(DriverError::Unsupported("reading a whole schema needs SQL Server"))
    }
    /// Writes the session's database to a bacpac at `to`: its schema and every row. `version` is
    /// Cobalt's. The [`CancelHandle`] stops it, and then there is no file.
    async fn export_bacpac(&mut self, _to: &std::path::Path, _version: &str, _tell: bacpac::Tell<'_>) -> Result<bacpac::Exported> {
        Err(DriverError::Unsupported("exporting a bacpac needs SQL Server"))
    }
    /// Makes the session's database, which has to be empty, what the bacpac has. If it fails or is
    /// cancelled, what it made so far stays.
    async fn import_bacpac(&mut self, _from: std::sync::Arc<cobalt_bacpac::Bacpac>, _tell: bacpac::Tell<'_>) -> Result<bacpac::Imported> {
        Err(DriverError::Unsupported("importing a bacpac needs SQL Server"))
    }
    /// Up to `limit` distinct non-null values of a column, as text, sorted (the Explore filter
    /// picker). May be unsupported on an engine.
    async fn distinct_values(&mut self, obj: &ObjectRef, column: &str, limit: usize) -> Result<Vec<String>> {
        let _ = (obj, column, limit);
        Err(DriverError::Unsupported("distinct_values"))
    }

    /// Like [`Connection::distinct_values`], but reading only the first `scan` rows of the table,
    /// so the cost is bounded on a large table (completion asks for these on its own).
    async fn sample_values(&mut self, obj: &ObjectRef, column: &str, limit: usize, scan: usize) -> Result<Vec<String>> {
        let _ = scan;
        self.distinct_values(obj, column, limit).await
    }

    /// [`Connection::sample_values`] with the name of the row each value refers to, found by key,
    /// so at most `limit` rows of the other table are looked up.
    async fn sample_named_values(&mut self, obj: &ObjectRef, column: &str, names: &NameLookup, limit: usize, scan: usize) -> Result<Vec<NamedValue>> {
        let _ = (obj, column, names, limit, scan);
        Err(DriverError::Unsupported("sample_named_values"))
    }
    /// Plans in a database's Query Store, by id. May be unsupported on an engine.
    async fn stored_plans(&mut self, database: &str, ids: &[i64]) -> Result<Vec<StoredPlan>> {
        let _ = (database, ids);
        Err(DriverError::Unsupported("Query Store"))
    }
    /// Row count and reserved size of a table. May be unsupported on an engine.
    async fn table_stats(&mut self, obj: &ObjectRef) -> Result<TableStats> {
        let _ = obj;
        Err(DriverError::Unsupported("table_stats"))
    }
    /// Fetch the full value of one cell by primary key (for values the driver truncated). May be unsupported.
    async fn fetch_cell(&mut self, obj: &ObjectRef, key: &[(String, String)], column: &str) -> Result<Option<String>> {
        let _ = (obj, key, column);
        Err(DriverError::Unsupported("fetch_cell"))
    }
    /// Bulk-load Arrow batches into `table` (`columns` in batch order; batches are cast to each
    /// column's SQL type). Batches arrive on `rx` until it closes. `progress(rows_so_far)`
    /// returning false stops the load with `Cancelled`. Wrap the call in a transaction: rows already
    /// sent are otherwise committed by the server.
    async fn bulk_insert(
        &mut self,
        table: &str,
        columns: &[ColumnInfo],
        rx: std::sync::mpsc::Receiver<std::result::Result<RecordBatch, String>>,
        progress: &mut (dyn FnMut(u64) -> bool + Send),
    ) -> Result<u64> {
        let _ = (table, columns, rx, progress);
        Err(DriverError::Unsupported("bulk_insert"))
    }
}

/// Cast every column to the Arrow type the target SQL type expects. A value that doesn't fit its
/// type is an error, never a silent NULL.
pub(crate) fn cast_batch(batch: &RecordBatch, columns: &[ColumnInfo]) -> Result<RecordBatch> {
    use arrow::datatypes::DataType;
    let options = arrow::compute::CastOptions { safe: false, ..Default::default() };
    let mut arrays = Vec::with_capacity(columns.len());
    for (i, col) in columns.iter().enumerate() {
        let src = batch.column(i);
        let target = col.sql_type.arrow_type();
        let target = match (&target, src.data_type()) {
            // strings: keep whatever width the source has
            (DataType::Utf8 | DataType::LargeUtf8, DataType::Utf8 | DataType::LargeUtf8 | DataType::Utf8View) => src.data_type().clone(),
            (DataType::Binary | DataType::LargeBinary, DataType::Binary | DataType::LargeBinary | DataType::BinaryView) => src.data_type().clone(),
            _ => target,
        };
        let arr = if src.data_type() == &target {
            src.clone()
        } else {
            arrow::compute::cast_with_options(src, &target, &options).map_err(|e| DriverError::Conversion { column: col.name.clone(), detail: format!("cannot convert {:?} to {}: {e}", src.data_type(), col.sql_type) })?
        };
        arrays.push(arr);
    }
    let schema = std::sync::Arc::new(arrow::datatypes::Schema::new(columns.iter().zip(arrays.iter()).map(|(c, a)| arrow::datatypes::Field::new(c.name.clone(), a.data_type().clone(), true)).collect::<Vec<_>>()));
    RecordBatch::try_new(schema, arrays).map_err(|e| DriverError::Other(e.to_string()))
}

/// Split a script into batches on `GO` lines (`GO`, `go`, `GO 3`), ignoring `GO` inside
/// strings/comments is *not* attempted (matches SSMS/ADS behavior: GO must be alone on a line).
pub fn split_batches(script: &str) -> Vec<Batch> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut start_line = 1u32;
    let mut text_line = 1u32;
    for (line_no, line) in (1u32..).zip(script.split_inclusive('\n')) {
        let trimmed = line.trim();
        let upper = trimmed.to_ascii_uppercase();
        let is_go = upper == "GO" || upper.starts_with("GO ") && upper[3..].trim().parse::<u32>().is_ok() || upper == "GO;";
        if is_go {
            let repeat = upper.strip_prefix("GO").map(|r| r.trim().trim_end_matches(';').parse::<u32>().unwrap_or(1)).unwrap_or(1).max(1);
            if !current.trim().is_empty() {
                for _ in 0..repeat {
                    out.push(Batch { sql: current.clone(), start_line, text_line });
                }
            }
            current.clear();
            start_line = line_no + 1;
            text_line = line_no + 1;
        } else {
            if current.trim().is_empty() && !trimmed.is_empty() {
                start_line = line_no;
            }
            current.push_str(line);
        }
    }
    if !current.trim().is_empty() {
        out.push(Batch { sql: current, start_line, text_line });
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Batch {
    pub sql: String,
    /// 1-based line in the original script of the batch's first line that is not blank.
    pub start_line: u32,
    /// 1-based line in the original script where `sql` begins, blank lines included: the line the
    /// server counts a message's line from.
    pub text_line: u32,
}

/// Column name SQL Server uses for showplan result sets.
pub const SHOWPLAN_COLUMN: &str = "Microsoft SQL Server 2005 XML Showplan";

pub fn is_showplan_result(columns: &[ColumnInfo]) -> bool {
    columns.len() == 1 && columns[0].name == SHOWPLAN_COLUMN
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn values_that_do_not_fit_are_errors() {
        use arrow::array::{Array, ArrayRef, Int32Array, StringArray};
        let batch = |v: Vec<Option<&str>>| RecordBatch::try_from_iter_with_nullable([("qty", std::sync::Arc::new(StringArray::from(v)) as ArrayRef, true)]).unwrap();
        let cols = [ColumnInfo::new("qty", cobalt_core::SqlType::Int, true, 0)];
        let ok = cast_batch(&batch(vec![Some("10"), None]), &cols).unwrap();
        let qty = ok.column(0).as_any().downcast_ref::<Int32Array>().unwrap();
        assert!(qty.value(0) == 10 && qty.is_null(1));
        let e = cast_batch(&batch(vec![Some("10"), Some("ten")]), &cols).unwrap_err().to_string();
        assert!(e.contains("qty") && e.contains("ten"), "{e}");
    }
    #[test]
    fn go_splitting() {
        let b = split_batches("select 1\nGO\nselect 2\ngo 2\n\nselect 3");
        assert_eq!(b.len(), 4);
        assert_eq!(b[0].sql.trim(), "select 1");
        assert_eq!(b[1].sql.trim(), "select 2");
        assert_eq!(b[2].sql.trim(), "select 2");
        assert_eq!(b[3].sql.trim(), "select 3");
        assert_eq!((b[3].start_line, b[3].text_line), (6, 5));
    }
    #[test]
    fn no_go() {
        let b = split_batches("select 1;\nselect 2;");
        assert_eq!(b.len(), 1);
    }
}

/// The driver the app hands the session runtime: picks the engine by the profile's family.
pub struct MultiDriver {
    pub tds: std::sync::Arc<dyn Driver>,
    pub sqlite: std::sync::Arc<dyn Driver>,
    pub duckdb: std::sync::Arc<dyn Driver>,
    pub postgres: std::sync::Arc<dyn Driver>,
    pub kusto: std::sync::Arc<dyn Driver>,
    /// `cobalt_local::bacpac`: it needs the local engine.
    pub bacpac: std::sync::Arc<dyn Driver>,
    /// Reads the keychain, for the SSH password or passphrase a profile refers to.
    pub secrets: SecretLookup,
}

pub type SecretLookup = Arc<dyn Fn(&cobalt_core::SecretRef) -> Option<cobalt_core::Secret> + Send + Sync>;

#[async_trait]
impl Driver for MultiDriver {
    fn name(&self) -> &'static str {
        "Cobalt"
    }

    async fn connect(&self, profile: &ConnectionProfile, creds: &ResolvedCredentials, role: ConnectionRole) -> Result<Box<dyn Connection>> {
        let mut with_secret;
        let mut profile = profile;
        if let Some(cobalt_core::SshOptions { typed: None, secret: Some(r), .. }) = &profile.options.ssh {
            with_secret = profile.clone();
            if let Some(ssh) = &mut with_secret.options.ssh {
                ssh.typed = (self.secrets)(r);
            }
            profile = &with_secret;
        }
        match profile.engine {
            cobalt_core::EngineFamily::Tds => self.tds.connect(profile, creds, role).await,
            cobalt_core::EngineFamily::Sqlite => self.sqlite.connect(profile, creds, role).await,
            cobalt_core::EngineFamily::DuckDb | cobalt_core::EngineFamily::Quack => self.duckdb.connect(profile, creds, role).await,
            cobalt_core::EngineFamily::Postgres => self.postgres.connect(profile, creds, role).await,
            cobalt_core::EngineFamily::Kusto => self.kusto.connect(profile, creds, role).await,
            cobalt_core::EngineFamily::Bacpac => self.bacpac.connect(profile, creds, role).await,
        }
    }
}
