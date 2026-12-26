use cobalt_core::*;
use cobalt_driver::ScriptKind;
use cobalt_results::ResultSet;
use std::sync::Arc;
use std::time::Duration;

/// Run-to-export: every result set's batches go to this channel (a blocking export thread on the
/// other end) instead of the grid, which keeps only the first `preview_rows` of each set. The
/// channel is bounded, so a slow writer back-pressures the query; a dropped receiver cancels it.
/// A std channel on purpose: the writer pulls from inside its own tokio runtime (delta-rs), where
/// tokio's blocking receive would panic.
#[derive(Debug)]
pub struct RunSink {
    pub tx: std::sync::mpsc::SyncSender<SinkMsg>,
    pub preview_rows: u64,
}

pub enum SinkMsg {
    SetStart { index: usize, columns: Vec<ColumnInfo>, schema: arrow::datatypes::SchemaRef },
    Batch(arrow::array::RecordBatch),
    SetEnd,
    /// The run failed or was cancelled; anything written for the current set is discarded.
    Failed(String),
    RunEnd,
}

/// How a tabular run signs in: the resolver and the Entra profile whose refresh token serves
/// Power BI / Azure AS tokens (the Fabric panel's slot), or basic credentials for an HTTP
/// endpoint; `force_xmla` picks the XMLA transport for a Power BI target.
#[derive(Clone)]
pub struct TabularAuth {
    pub resolver: Arc<cobalt_auth::CredentialResolver>,
    pub slot: Option<ProfileId>,
    pub tenant: Option<String>,
    pub basic: Option<(String, String)>,
    pub anonymous: bool,
    pub force_xmla: bool,
}

impl std::fmt::Debug for TabularAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TabularAuth").field("slot", &self.slot).field("tenant", &self.tenant).finish()
    }
}

/// UI → session runtime.
#[derive(Debug)]
pub enum Command {
    /// Open (or replace) the connection behind an editor tab. Credentials are already resolved
    /// by the UI (password from keychain / prompt, Entra token from the auth flow).
    Connect { tab: TabId, profile: ConnectionProfile, creds: ResolvedCredentials, database: Option<String> },
    Disconnect { tab: TabId },
    /// Execute a whole script (split into GO batches by the actor).
    /// `start_line` maps batch line numbers back to the editor (1-based line of the selection start).
    /// `reconnect`: when the session turns out to have been closed while idle, open a new one and
    /// run there; otherwise stop with [`Event::SessionClosed`].
    Run { tab: TabId, run: RunId, script: String, opts: ExecOptions, start_line: u32, sink: Option<RunSink>, reconnect: bool },
    Cancel { tab: TabId },
    /// Import Data: bulk-load Arrow batches (arriving on `rx` from a reader thread) into `table` on
    /// the tab's connection, creating it first when `create_sql` is given. One transaction.
    Import { tab: TabId, table: String, create_sql: Option<String>, columns: Vec<ColumnInfo>, rx: std::sync::mpsc::Receiver<std::result::Result<arrow::array::RecordBatch, String>>, cancel: Arc<std::sync::atomic::AtomicBool> },
    /// Resume a paused (row-capped) result set. `None` = fetch everything.
    FetchMore { tab: TabId, rows: Option<u64> },
    ChangeDatabase { tab: TabId, database: String },
    /// Dev/agent: make the tab's actor treat its connection as dead before the next command, so the
    /// idle-reconnect path can be exercised without waiting for a gateway to drop the session.
    #[cfg(feature = "agent")]
    SimulateLost { tab: TabId },
    /// A DAX query against a semantic model (`session/tabular.rs`): one HTTPS request per run,
    /// the token minted inside the task from `auth`, results as the usual run events.
    /// `Cancel { tab }` stops it.
    RunTabular { tab: TabId, run: RunId, target: cobalt_core::tabular::TabularTarget, auth: TabularAuth, text: String, opts: cobalt_tabular::DaxOptions, sink: Option<RunSink> },
    /// Object explorer / completion reads on the per-profile metadata connection.
    Metadata { req: RequestId, profile: ConnectionProfile, creds: ResolvedCredentials, kind: MetadataRequest },
    CloseMetadata { profile: ProfileId },
    Shutdown,
}

#[derive(Debug, Clone)]
pub enum MetadataRequest {
    Probe,
    ListDatabases,
    ListObjects { database: String },
    ListColumns { obj: ObjectRef },
    ListParameters { obj: ObjectRef },
    ListIndexes { obj: ObjectRef },
    ListKeys { obj: ObjectRef },
    /// `foreign_keys`: the Features switch `catalog_foreign_keys`.
    LoadCatalog { database: String, foreign_keys: bool },
    Script { obj: ObjectRef, kind: ScriptKind },
    TableStats { obj: ObjectRef },
    /// Distinct values of a column (the Explore filter picker).
    DistinctValues { obj: ObjectRef, column: String, limit: usize },
    /// Distinct values among the first `scan` rows (completion's values; bounded cost).
    /// `names`: where the names behind a foreign key's values are.
    SampleValues { obj: ObjectRef, column: String, names: Option<NameLookup>, limit: usize, scan: usize },
    /// A table's foreign keys both ways (the grid's referenced and related rows).
    TableLinks { obj: ObjectRef },
    /// The whole schema (a dacpac).
    ReadSchema { database: String },
    /// Plans in the database's Query Store.
    StoredPlans { database: String, ids: Vec<i64> },
}

impl MetadataRequest {
    /// The database it asks about.
    pub fn database(&self) -> Option<&str> {
        match self {
            Self::Probe | Self::ListDatabases => None,
            Self::ListObjects { database } | Self::LoadCatalog { database, .. } | Self::ReadSchema { database } | Self::StoredPlans { database, .. } => Some(database),
            Self::ListColumns { obj }
            | Self::ListParameters { obj }
            | Self::ListIndexes { obj }
            | Self::ListKeys { obj }
            | Self::Script { obj, .. }
            | Self::TableStats { obj }
            | Self::DistinctValues { obj, .. }
            | Self::SampleValues { obj, .. }
            | Self::TableLinks { obj } => Some(&obj.database),
        }
    }

    /// For the diagnostics.
    pub fn what(&self) -> &'static str {
        match self {
            Self::Probe => "server version",
            Self::ListDatabases => "databases",
            Self::ListObjects { .. } => "objects",
            Self::ListColumns { .. } => "columns",
            Self::ListParameters { .. } => "parameters",
            Self::ListIndexes { .. } => "indexes",
            Self::ListKeys { .. } => "keys",
            Self::LoadCatalog { .. } => "names for completion",
            Self::Script { .. } => "script",
            Self::TableStats { .. } => "table size",
            Self::DistinctValues { .. } | Self::SampleValues { .. } => "values of a column",
            Self::TableLinks { .. } => "foreign keys",
            Self::ReadSchema { .. } => "whole schema",
            Self::StoredPlans { .. } => "plans in Query Store",
        }
    }
}

/// Session runtime → UI.
#[derive(Debug)]
pub enum Event {
    Connected { tab: TabId, engine: EngineInfo, spid: Option<i32>, database: String },
    /// `database`: the database the attempt asked for (None = the profile's default).
    ConnectFailed { tab: TabId, error: String, hint: Option<String>, database: Option<String> },
    Disconnected { tab: TabId },
    /// The tab's connection had died while idle (the server, a gateway or a NAT closed it) and the
    /// actor replaced it with a new one to the same database before running the command.
    Reconnected { tab: TabId, engine: EngineInfo, spid: Option<i32>, database: String, idle: Duration },
    /// The connection had died and could not be replaced (sign-in expired, server unreachable).
    /// `rerun`: the command that found it dead was a Run, worth repeating once reconnected.
    ConnectionLost { tab: TabId, error: String, hint: Option<String>, idle: Duration, rerun: bool },
    /// A run found its session closed while idle, and Settings says not to open another.
    SessionClosed { tab: TabId, idle: Duration },
    NotConnected { tab: TabId },
    RunStarted { tab: TabId, run: RunId, batches: usize },
    BatchStarted { tab: TabId, run: RunId, batch: usize, start_line: u32 },
    /// A new result set; the UI keeps the Arc and reads rows from it directly.
    ResultSetStarted { tab: TabId, run: RunId, rs: Arc<ResultSet> },
    ResultSetDone { tab: TabId, run: RunId, index: usize, rows: u64 },
    /// Row cap reached on result set `index`; waiting for `FetchMore` or `Cancel`.
    Paused { tab: TabId, run: RunId, index: usize },
    Message { tab: TabId, run: RunId, message: ServerMessage, batch_start_line: u32 },
    RowsAffected { tab: TabId, run: RunId, rows: u64 },
    BatchDone { tab: TabId, run: RunId, batch: usize, error: Option<ServerMessage>, elapsed: Duration },
    RunDone { tab: TabId, run: RunId, cancelled: bool, failed: bool, elapsed: Duration, total_rows: u64 },
    DatabaseChanged { tab: TabId, database: String },
    DatabaseChangeFailed { tab: TabId, error: String },
    ImportStarted { tab: TabId },
    ImportProgress { tab: TabId, rows: u64 },
    /// Rows loaded and elapsed, or the error (after ROLLBACK).
    ImportDone { tab: TabId, result: Result<(u64, Duration), String> },
    Metadata { req: RequestId, profile: ProfileId, result: Result<MetadataResponse, String> },
}

#[derive(Debug)]
pub enum MetadataResponse {
    Probe(EngineInfo),
    Databases(Vec<DatabaseInfo>),
    Objects(Vec<ObjectRef>),
    Columns(Vec<ColumnInfo>),
    Parameters(Vec<ParameterInfo>),
    Indexes(Vec<IndexInfo>),
    Keys(Vec<KeyInfo>),
    Catalog(DatabaseCatalog),
    Script(String),
    TableStats(TableStats),
    Values(Vec<String>),
    NamedValues(Vec<NamedValue>),
    /// `outgoing`: the table's foreign keys; `incoming`: other tables' keys pointing at it.
    Links { outgoing: Vec<KeyInfo>, incoming: Vec<KeyInfo> },
    Schema { engine: EngineInfo, reading: Box<cobalt_schema::Reading> },
    StoredPlans(Vec<StoredPlan>),
}

impl MetadataResponse {
    /// How many of what came back, for the diagnostics.
    pub fn size(&self) -> Option<(&'static str, usize)> {
        Some(match self {
            Self::Databases(v) => ("databases", v.len()),
            Self::Objects(v) => ("objects", v.len()),
            Self::Columns(v) => ("columns", v.len()),
            Self::Parameters(v) => ("parameters", v.len()),
            Self::Indexes(v) => ("indexes", v.len()),
            Self::Keys(v) => ("keys", v.len()),
            Self::Values(v) => ("values", v.len()),
            Self::NamedValues(v) => ("values", v.len()),
            Self::Links { outgoing, incoming } => ("foreign keys", outgoing.len() + incoming.len()),
            Self::Schema { reading, .. } => ("tables", reading.schema.tables.len()),
            Self::StoredPlans(v) => ("plans", v.len()),
            Self::Probe(_) | Self::Catalog(_) | Self::Script(_) | Self::TableStats(_) => return None,
        })
    }
}
