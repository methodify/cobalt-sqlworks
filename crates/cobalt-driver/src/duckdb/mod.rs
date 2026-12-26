//! DuckDB behind the same `Driver` / `Connection` traits as SQL Server and SQLite, over the
//! `cobalt-duckdb` binding (the official shared library, downloaded on first use). One thread
//! per connection owns the `duckdb_connection`; `execute` streams DuckDB's Arrow chunks, cast
//! to the grid's types (nested values as text), through a bounded channel. Cancel is
//! `duckdb_interrupt`. The catalog comes from DuckDB's own `duckdb_*()` table functions.

pub mod quack;

use crate::*;
use arrow::record_batch::RecordBatch;
use async_trait::async_trait;
use cobalt_core::*;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The DuckDB driver: `root` is where the shared library lives (downloaded on first connect).
pub struct DuckDbDriver {
    pub root: PathBuf,
}

#[async_trait]
impl Driver for DuckDbDriver {
    fn name(&self) -> &'static str {
        "DuckDB"
    }

    async fn connect(&self, profile: &ConnectionProfile, creds: &ResolvedCredentials, role: ConnectionRole) -> Result<Box<dyn Connection>> {
        let root = self.root.clone();
        let profile = profile.clone();
        if profile.engine == EngineFamily::Quack {
            let token = match creds {
                ResolvedCredentials::SqlLogin { password, .. } => password.clone(),
                _ => return Err(DriverError::Connect("A DuckDB server needs its token.".into())),
            };
            let c = tokio::task::spawn_blocking(move || DuckDbConnection::open_server(&root, &profile, token, role)).await.map_err(|e| DriverError::Other(e.to_string()))??;
            return Ok(Box::new(c));
        }
        let c = tokio::task::spawn_blocking(move || DuckDbConnection::open(&root, &profile, role)).await.map_err(|e| DriverError::Other(e.to_string()))??;
        Ok(Box::new(c))
    }
}

/// Make sure the library is on disk, downloading it when it is not (the first DuckDB
/// connection on a machine; 20 to 40 MB).
pub fn ensure_library(root: &Path) -> std::result::Result<(), String> {
    if cobalt_duckdb::is_installed(root) {
        return Ok(());
    }
    tracing::info!(version = cobalt_duckdb::VERSION, "downloading the DuckDB library");
    let mut last = 0u64;
    cobalt_duckdb::install(root, &mut |done, total| {
        if done - last > 4_000_000 || Some(done) == total {
            tracing::info!(done, ?total, "DuckDB download");
            last = done;
        }
    })
    .map(|_| ())
}

type Job = Box<dyn FnOnce(&mut cobalt_duckdb::Connection) + Send>;

/// The thread that owns a client connection, and how to interrupt it.
struct Worker {
    jobs: std::sync::mpsc::Sender<Job>,
    db: Arc<cobalt_duckdb::Database>,
    interrupter: cobalt_duckdb::Interrupter,
}

impl Worker {
    fn start(conn: cobalt_duckdb::Connection) -> Result<Self> {
        let interrupter = conn.interrupter();
        let db = conn.database().clone();
        let (jobs, rx) = std::sync::mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("duckdb-conn".into())
            .spawn(move || {
                let mut conn = conn;
                while let Ok(job) = rx.recv() {
                    job(&mut conn);
                }
            })
            .map_err(|e| DriverError::Other(e.to_string()))?;
        Ok(Self { jobs, db, interrupter })
    }
}

/// A DuckDB server behind the connection, and what it takes to connect to it again.
struct Server {
    remote: quack::Remote,
    root: PathBuf,
    token: Secret,
    stops: Arc<quack::Stops>,
    /// The client's database, where another connection can ask the server to stop.
    client: Arc<std::sync::Mutex<Arc<cobalt_duckdb::Database>>>,
}

/// Ask the server to stop what the session runs. It takes a round trip, on its own thread.
fn stop_on_server(client: &Arc<std::sync::Mutex<Arc<cobalt_duckdb::Database>>>, stops: &Arc<quack::Stops>) {
    use std::sync::atomic::Ordering;
    let db = client.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let sent = stops.clone();
    stops.running.fetch_add(1, Ordering::SeqCst);
    stops.asked.store(true, Ordering::SeqCst);
    let started = std::thread::Builder::new().name("duckdb-cancel".into()).spawn(move || {
        if let Err(e) = cobalt_duckdb::Connection::new(&db).and_then(|c| quack::Remote::cancel(&c)) {
            tracing::info!(error = %e, "the DuckDB server didn't take the cancel");
        }
        sent.running.fetch_sub(1, Ordering::SeqCst);
    });
    if started.is_err() {
        stops.running.fetch_sub(1, Ordering::SeqCst);
    }
}

pub struct DuckDbConnection {
    jobs: std::sync::mpsc::Sender<Job>,
    interrupter: Arc<std::sync::Mutex<cobalt_duckdb::Interrupter>>,
    server: Option<Server>,
    engine: EngineInfo,
    profile: ProfileId,
    role: ConnectionRole,
    database: String,
    cancel: CancelHandle,
    usable: bool,
}

pub fn is_duckdb_file(path: &Path) -> bool {
    cobalt_duckdb::is_duckdb_file(path)
}

fn q(name: &str) -> String {
    cobalt_duckdb::quote(name)
}

fn lit(s: &str) -> String {
    cobalt_duckdb::lit(s)
}

/// `"schema"."name"`, or just `"name"` when the schema is empty / main.
fn qualified(obj: &ObjectRef) -> String {
    if obj.schema.is_empty() || obj.schema == "main" {
        q(&obj.name)
    } else {
        format!("{}.{}", q(&obj.schema), q(&obj.name))
    }
}

fn server_error(message: &str, interrupted: bool) -> ServerMessage {
    // DuckDB names the line in "LINE n:" after the message
    let line = message.split("LINE ").nth(1).and_then(|r| r.split(':').next()).and_then(|n| n.trim().parse::<u32>().ok()).unwrap_or(0);
    let text = if interrupted { "Query was interrupted.".to_string() } else { message.to_string() };
    ServerMessage { number: 0, state: 0, class: 0, message: text, server: None, procedure: None, line, is_error: true }
}

fn info(text: impl Into<String>) -> ServerMessage {
    ServerMessage { number: 0, state: 0, class: 0, message: text.into(), server: None, procedure: None, line: 0, is_error: false }
}

impl DuckDbConnection {
    fn open(root: &Path, profile: &ConnectionProfile, role: ConnectionRole) -> Result<Self> {
        let path = profile.server.trim().to_string();
        if path.is_empty() {
            return Err(DriverError::Connect("no database file given".into()));
        }
        let p = Path::new(&path);
        let exists = p.exists();
        if !exists && !profile.options.create_if_missing {
            return Err(DriverError::Connect(format!("{path} does not exist")));
        }
        ensure_library(root).map_err(|e| DriverError::Connect(format!("the DuckDB engine could not be installed: {e}")))?;
        let read_only = profile.options.read_only || profile.options.agent_session || (exists && std::fs::metadata(p).map(|m| m.permissions().readonly()).unwrap_or(false));
        let db = if profile.options.agent_session { cobalt_duckdb::open_alone(root, p) } else { cobalt_duckdb::open(root, p, read_only) }.map_err(DriverError::Connect)?;
        let conn = cobalt_duckdb::Connection::new(&db).map_err(DriverError::Connect)?;
        let version = conn.version().trim_start_matches('v').to_string();
        let worker = Worker::start(conn)?;
        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| path.clone());
        let mut capabilities = EngineKind::DuckDb.capabilities();
        capabilities.read_only = read_only;
        let engine = EngineInfo { kind: EngineKind::DuckDb, version: version.clone(), product_level: String::new(), edition: if read_only { "read-only".into() } else { "read-write".into() }, server_name: name, version_text: format!("DuckDB {version}"), capabilities };
        let interrupter = Arc::new(std::sync::Mutex::new(worker.interrupter));
        let i = interrupter.clone();
        let cancel = CancelHandle::new(move || i.lock().unwrap_or_else(|e| e.into_inner()).interrupt());
        // the file's own database name is the catalog DuckDB reports for it
        let mut this = Self { jobs: worker.jobs, interrupter, server: None, engine, profile: profile.id, role, database: String::new(), cancel, usable: true };
        this.database = this.current_database_blocking().unwrap_or_else(|| "main".into());
        Ok(this)
    }

    fn open_server(root: &Path, profile: &ConnectionProfile, token: Secret, role: ConnectionRole) -> Result<Self> {
        if profile.options.agent_session {
            return Err(DriverError::Connect("Coding agents can't use a DuckDB server: Cobalt can't keep it read-only.".into()));
        }
        let address = quack::Address::parse(&profile.server, profile.port).map_err(DriverError::Connect)?;
        ensure_library(root).map_err(|e| DriverError::Connect(format!("the DuckDB engine could not be installed: {e}")))?;
        let away = !address.is_local();
        let target = quack::Target {
            no_tls: away && profile.options.encrypt == Encrypt::Optional,
            fingerprint: quack::fingerprint(profile.options.certificate_fingerprint.as_deref().unwrap_or_default()).map_err(DriverError::Connect)?.filter(|_| away),
            address: address.clone(),
        };
        // browsing needs no session, and attaching reads the server's whole catalog
        let (conn, remote) = quack::Remote::open(root, &target, token.expose(), role != ConnectionRole::Metadata).map_err(DriverError::Connect)?;
        let about = conn.query(&remote.wrap("SELECT version(), current_database()")).map(|(_, b)| text_rows(&b)).map_err(|e| DriverError::Connect(quack::tidy(&e)))?;
        let about = about.first().cloned().unwrap_or_default();
        let version = cell(&about, 0).trim_start_matches('v').to_string();
        let worker = Worker::start(conn)?;
        let mut capabilities = EngineKind::DuckDb.capabilities();
        // the server's other databases would need their names on every object
        capabilities.multiple_databases = false;
        capabilities.sql_login = true;
        capabilities.transactions = remote.session;
        capabilities.temp_tables = remote.session;
        let engine = EngineInfo { kind: EngineKind::DuckDb, version: version.clone(), product_level: String::new(), edition: "server".into(), server_name: format!("{}:{}", address.host, address.port), version_text: format!("DuckDB {version}"), capabilities };
        let interrupter = Arc::new(std::sync::Mutex::new(worker.interrupter));
        let stops = Arc::new(quack::Stops::default());
        let client = Arc::new(std::sync::Mutex::new(worker.db));
        let (i, session, to_server, sent) = (interrupter.clone(), remote.session, client.clone(), stops.clone());
        // interrupting the client waits for the server's answer, so a session asks the server
        let cancel = CancelHandle::new(move || {
            if session {
                stop_on_server(&to_server, &sent);
            } else {
                i.lock().unwrap_or_else(|e| e.into_inner()).interrupt();
            }
        });
        let server = Some(Server { remote, root: root.to_path_buf(), token, stops, client });
        Ok(Self { jobs: worker.jobs, interrupter, server, engine, profile: profile.id, role, database: cell(&about, 1), cancel, usable: true })
    }

    /// Leave a query that can't be stopped to its own thread, and go on with a new connection.
    /// The old thread ends when the server answers.
    async fn replace_worker(&mut self) -> Result<()> {
        let Some(s) = &mut self.server else { return Ok(()) };
        let (root, remote, token) = (s.root.clone(), s.remote.clone(), s.token.clone());
        let opened = tokio::task::spawn_blocking(move || quack::Remote::open(&root, &remote.target, token.expose(), remote.session)).await.map_err(|e| DriverError::Other(e.to_string()))?;
        let (conn, remote) = opened.map_err(DriverError::Disconnected)?;
        let worker = Worker::start(conn)?;
        s.remote = remote;
        *s.client.lock().unwrap_or_else(|e| e.into_inner()) = worker.db;
        self.jobs = worker.jobs;
        *self.interrupter.lock().unwrap_or_else(|e| e.into_inner()) = worker.interrupter;
        Ok(())
    }

    /// The statement the client runs for `sql`: itself, or one that sends it to the server.
    fn local_sql(&self, sql: String) -> String {
        match &self.server {
            Some(s) => s.remote.wrap(&sql),
            None => sql,
        }
    }

    fn current_database_blocking(&self) -> Option<String> {
        let (rtx, rrx) = std::sync::mpsc::channel();
        self.jobs
            .send(Box::new(move |c| {
                let v = c.query("SELECT current_database()").ok().and_then(|(_, b)| b.first().and_then(|b| b.column(0).as_any().downcast_ref::<arrow::array::StringArray>().map(|a| a.value(0).to_string())));
                let _ = rtx.send(v);
            }))
            .ok()?;
        rrx.recv().ok().flatten()
    }

    async fn call<R: Send + 'static>(&self, f: impl FnOnce(&mut cobalt_duckdb::Connection) -> R + Send + 'static) -> Result<R> {
        let (rtx, rrx) = tokio::sync::oneshot::channel();
        self.jobs
            .send(Box::new(move |c| {
                let _ = rtx.send(f(c));
            }))
            .map_err(|_| DriverError::Disconnected("the DuckDB worker is gone".into()))?;
        rrx.await.map_err(|_| DriverError::Disconnected("the DuckDB worker is gone".into()))
    }

    /// Run a query and read its rows as text columns (the catalog queries).
    async fn rows(&self, sql: String) -> Result<Vec<Vec<Option<String>>>> {
        let sql = self.local_sql(sql);
        self.call(move |c| c.query(&sql).map(|(_, batches)| text_rows(&batches))).await?.map_err(|e| DriverError::Server(server_error(&if self.server.is_some() { quack::tidy(&e) } else { e }, false)))
    }
}

/// Every cell as text (None for NULL), batch by batch.
fn text_rows(batches: &[RecordBatch]) -> Vec<Vec<Option<String>>> {
    use arrow::util::display::{ArrayFormatter, FormatOptions};
    let opts = FormatOptions::default().with_display_error(true);
    let mut out = Vec::new();
    for b in batches {
        let fs: Vec<Option<ArrayFormatter<'_>>> = b.columns().iter().map(|a| ArrayFormatter::try_new(a.as_ref(), &opts).ok()).collect();
        for r in 0..b.num_rows() {
            out.push(b.columns().iter().zip(&fs).map(|(a, f)| if a.is_null(r) { None } else { f.as_ref().map(|f| f.value(r).to_string()) }).collect());
        }
    }
    out
}

fn cell(row: &[Option<String>], i: usize) -> String {
    row.get(i).cloned().flatten().unwrap_or_default()
}

/// `EXPLAIN` as each plan mode wants it.
fn plan_prefix(plan: PlanMode, text_plans: bool) -> &'static str {
    match (plan, text_plans) {
        (PlanMode::None, _) => "",
        (PlanMode::Actual, false) => "EXPLAIN (ANALYZE, FORMAT JSON) ",
        (_, false) => "EXPLAIN (FORMAT JSON) ",
        (PlanMode::Actual, true) => "EXPLAIN ANALYZE ",
        (_, true) => "EXPLAIN ",
    }
}

/// Run a script on the connection thread, streaming to the session.
fn run_script(c: &mut cobalt_duckdb::Connection, sql: &str, plan: PlanMode, text_plans: bool, tx: &tokio::sync::mpsc::Sender<StreamItem>, cancel: &CancelHandle) {
    let send = |item: StreamItem| tx.blocking_send(item).is_ok();
    // EXPLAIN [ANALYZE] in JSON in front of every statement for the plan modes; the plans go to
    // the plan viewer as `plan:duckdb` messages (the statement on the first line, the JSON after)
    let mut plan_stmts: Vec<String> = Vec::new();
    let script = match plan {
        PlanMode::None => sql.to_string(),
        _ => {
            let prefix = plan_prefix(plan, text_plans);
            let spans = cobalt_sql::statements::statements_dialect(sql, cobalt_sql::Dialect::DuckDb);
            plan_stmts = if spans.is_empty() { vec![sql.trim().to_string()] } else { spans.iter().map(|s| sql[s.start..s.end].trim().trim_end_matches(';').to_string()).collect() };
            plan_stmts.iter().map(|s| format!("{prefix}{s};")).collect::<Vec<_>>().join("\n")
        }
    };
    let r = run_items(c, &script, plan, text_plans, &plan_stmts, &mut |item| send(item));
    send(StreamItem::Done { error: r.error, cancelled: r.cancelled || cancel.is_cancelled() });
}

struct Ran {
    error: Option<ServerMessage>,
    cancelled: bool,
}

/// Run a script and hand on what the session wants of it. Plans go to the plan viewer as
/// messages, each with its statement from `plan_stmts`.
fn run_items(c: &mut cobalt_duckdb::Connection, script: &str, plan: PlanMode, text_plans: bool, plan_stmts: &[String], send: &mut dyn FnMut(StreamItem) -> bool) -> Ran {
    let mut plan_index = 0usize;
    let mut cols: Vec<ColumnInfo> = Vec::new();
    let mut is_plan_set = false;
    let mut first_error: Option<ServerMessage> = None;
    let mut cancelled = false;
    c.run(script, &mut |item| match item {
        cobalt_duckdb::Item::Start { schema } => {
            cols = cobalt_duckdb::columns_for(&schema);
            is_plan_set = plan != PlanMode::None && cols.len() == 2 && cols[0].name == "explain_key";
            (is_plan_set && !text_plans) || send(StreamItem::ResultSetStart { columns: cols.clone() })
        }
        cobalt_duckdb::Item::Batch(b) => {
            if is_plan_set && text_plans {
                // the plan text as a message too, where the Messages pane shows it whole
                for r in text_rows(std::slice::from_ref(&b)) {
                    let text = format!("{}\n{}", cell(&r, 0), cell(&r, 1));
                    if !send(StreamItem::Message(ServerMessage { procedure: Some("plan".into()), ..info(text) })) {
                        return false;
                    }
                }
            } else if is_plan_set {
                let stmt = plan_stmts.get(plan_index).map(|s| s.split_whitespace().collect::<Vec<_>>().join(" ")).unwrap_or_default();
                for r in text_rows(std::slice::from_ref(&b)) {
                    let text = format!("{stmt}\n{}", cell(&r, 1));
                    if !send(StreamItem::Message(ServerMessage { procedure: Some("plan:duckdb".into()), ..info(text) })) {
                        return false;
                    }
                }
                return true;
            }
            match cobalt_duckdb::conform_to_columns(b, &cols) {
                Ok(b) => send(StreamItem::Rows(b)),
                Err(e) => {
                    let m = server_error(&format!("could not convert the rows: {e}"), false);
                    send(StreamItem::Message(m.clone()));
                    first_error = Some(m);
                    false
                }
            }
        }
        cobalt_duckdb::Item::End { rows } => {
            if is_plan_set {
                is_plan_set = false;
                plan_index += 1;
                return true;
            }
            send(StreamItem::ResultSetEnd { rows })
        }
        cobalt_duckdb::Item::Changed(n) => send(StreamItem::RowsAffected(n)),
        cobalt_duckdb::Item::Nothing => true,
        cobalt_duckdb::Item::Error { message, interrupted } => {
            let m = server_error(&message, interrupted);
            cancelled |= interrupted;
            send(StreamItem::Message(m.clone()));
            first_error = Some(m);
            false
        }
    });
    Ran { error: first_error, cancelled }
}

/// How long a cancelled query gets to end by itself before Cobalt leaves it to its thread.
const CANCEL_GRACE: std::time::Duration = std::time::Duration::from_secs(2);
/// The same in a session, where the server is asked to stop, and asked again each second: the first
/// time can come before the server started the query.
const SESSION_GRACE: std::time::Duration = std::time::Duration::from_secs(10);

/// A server's items, until the script ends or a cancel can't reach it.
fn server_stream(conn: &mut DuckDbConnection, rx: tokio::sync::mpsc::Receiver<StreamItem>) -> impl futures_util::Stream<Item = StreamItem> + Send + '_ {
    struct At<'a> {
        conn: &'a mut DuckDbConnection,
        rx: Option<tokio::sync::mpsc::Receiver<StreamItem>>,
        cancelled: Option<std::time::Instant>,
        /// The second after the cancel when the server was last asked to stop.
        asked: u64,
        last: Option<StreamItem>,
    }
    futures_util::stream::unfold(At { conn, rx: Some(rx), cancelled: None, asked: 0, last: None }, |mut at| async move {
        loop {
            let Some(rx) = &mut at.rx else { return at.last.take().map(|i| (i, at)) };
            if let Ok(item) = tokio::time::timeout(std::time::Duration::from_millis(100), rx.recv()).await {
                return item.map(|i| (i, at));
            }
            if !at.conn.cancel.is_cancelled() {
                continue;
            }
            let had_session = at.conn.server.as_ref().is_some_and(|s| s.remote.session);
            let waited = at.cancelled.get_or_insert_with(std::time::Instant::now).elapsed();
            if waited < if had_session { SESSION_GRACE } else { CANCEL_GRACE } {
                if let Some(s) = at.conn.server.as_ref().filter(|_| had_session && waited.as_secs() > at.asked) {
                    at.asked = waited.as_secs();
                    stop_on_server(&s.client, &s.stops);
                }
                continue;
            }
            at.rx = None;
            let m = match at.conn.replace_worker().await {
                Ok(()) => quack::gave_up(had_session),
                Err(e) => {
                    at.conn.usable = false;
                    info(format!("Cobalt stopped waiting, and couldn't connect again: {e}"))
                }
            };
            at.last = Some(StreamItem::Done { error: None, cancelled: true });
            return Some((StreamItem::Message(m), at));
        }
    })
}

#[async_trait]
impl Connection for DuckDbConnection {
    fn engine(&self) -> &EngineInfo {
        &self.engine
    }
    fn spid(&self) -> Option<i32> {
        None
    }
    fn current_database(&self) -> &str {
        &self.database
    }
    fn profile_id(&self) -> ProfileId {
        self.profile
    }
    fn role(&self) -> ConnectionRole {
        self.role
    }

    async fn execute<'a>(&'a mut self, sql: &str, opts: &ExecOptions) -> Result<QueryStream<'a>> {
        let (tx, rx) = tokio::sync::mpsc::channel::<StreamItem>(4);
        let sql = sql.to_string();
        let plan = opts.plan;
        let text_plans = opts.text_plans;
        self.cancel.reset();
        let cancel = self.cancel.clone();
        let gone = |_| DriverError::Disconnected("the DuckDB worker is gone".into());
        if let Some(s) = &self.server {
            let (remote, stops) = (s.remote.clone(), s.stops.clone());
            self.jobs.send(Box::new(move |c| quack::run_script(c, &remote, &sql, plan, text_plans, &tx, &cancel, &stops))).map_err(gone)?;
            return Ok(Box::pin(server_stream(self, rx)));
        }
        self.jobs.send(Box::new(move |c| run_script(c, &sql, plan, text_plans, &tx, &cancel))).map_err(gone)?;
        Ok(Box::pin(futures_util::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|i| (i, rx)) })))
    }

    fn cancel_handle(&self) -> CancelHandle {
        self.cancel.clone()
    }

    async fn bulk_insert(&mut self, table: &str, columns: &[ColumnInfo], rx: std::sync::mpsc::Receiver<std::result::Result<RecordBatch, String>>, progress: &mut (dyn FnMut(u64) -> bool + Send)) -> Result<u64> {
        if self.server.is_some() {
            return Err(DriverError::Unsupported("loading a file into a DuckDB server"));
        }
        // the batches become an Arrow view; one INSERT … SELECT moves them, DuckDB casting to the table's types
        if !progress(0) {
            return Err(DriverError::Cancelled);
        }
        let table = table.to_string();
        let names: Vec<String> = columns.iter().map(|c| c.name.clone()).collect();
        let fields: Vec<arrow::datatypes::Field> = columns.iter().map(|c| arrow::datatypes::Field::new(&c.name, c.sql_type.arrow_type(), true)).collect();
        let schema = Arc::new(arrow::datatypes::Schema::new(fields));
        let counted = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let c2 = Arc::clone(&counted);
        let s2 = Arc::clone(&schema);
        let reader = arrow::array::RecordBatchIterator::new(
            std::iter::from_fn(move || rx.recv().ok()).map(move |b| {
                let b = b.map_err(|e| arrow::error::ArrowError::ExternalError(e.into()))?;
                c2.fetch_add(b.num_rows() as u64, std::sync::atomic::Ordering::Relaxed);
                cobalt_duckdb::conform_strict(b, &s2).map_err(|e| arrow::error::ArrowError::ExternalError(e.into()))
            }),
            schema,
        );
        let r = self
            .call(move |c| -> std::result::Result<(), String> {
                let view = c.register_arrow_view(Box::new(reader))?;
                let cols = names.iter().map(|n| q(n)).collect::<Vec<_>>().join(", ");
                let r = c.execute(&format!("INSERT INTO {table} ({cols}) SELECT {cols} FROM {view}")).map(|_| ());
                c.drop_arrow_view(&view);
                r
            })
            .await?;
        r.map_err(|e| if e.contains("INTERRUPT") { DriverError::Cancelled } else { DriverError::Server(server_error(&e, false)) })?;
        let rows = counted.load(std::sync::atomic::Ordering::Relaxed);
        if !progress(rows) {
            return Err(DriverError::Cancelled);
        }
        Ok(rows)
    }

    async fn change_database(&mut self, database: &str) -> Result<()> {
        if self.server.is_some() {
            return if database == self.database { Ok(()) } else { Err(DriverError::Unsupported("changing the database on a DuckDB server")) };
        }
        let db = database.to_string();
        let sql = format!("USE {}", q(&db));
        self.call(move |c| c.execute(&sql)).await?.map_err(|e| DriverError::Server(server_error(&e, false)))?;
        self.database = db;
        Ok(())
    }

    async fn ping(&mut self) -> Result<()> {
        let sql = self.local_sql("SELECT 1".into());
        self.call(move |c| c.query(&sql).map(|_| ())).await?.map_err(DriverError::Disconnected)
    }

    fn is_usable(&self) -> bool {
        self.usable
    }

    async fn close(&mut self) -> Result<()> {
        self.usable = false;
        Ok(())
    }

    async fn list_databases(&mut self) -> Result<Vec<DatabaseInfo>> {
        let ro = self.engine.capabilities.read_only;
        let only = if self.server.is_some() { " AND database_name = current_database()" } else { "" };
        let rows = self.rows(format!("SELECT database_name, readonly FROM duckdb_databases() WHERE NOT internal AND NOT starts_with(database_name, '{}'){only} ORDER BY database_name", cobalt_duckdb::ARROW_DATABASE)).await?;
        Ok(rows.into_iter().map(|r| DatabaseInfo { name: cell(&r, 0), is_system: false, state: "online".into(), is_read_only: ro || cell(&r, 1) == "true" }).collect())
    }

    async fn list_schemas(&mut self, database: &str) -> Result<Vec<String>> {
        let rows = self.rows(format!("SELECT schema_name FROM duckdb_schemas() WHERE database_name = {} AND NOT internal ORDER BY schema_name", lit(database))).await?;
        Ok(rows.into_iter().map(|r| cell(&r, 0)).collect())
    }

    async fn list_objects(&mut self, database: &str) -> Result<Vec<ObjectRef>> {
        let sql = format!(
            "SELECT schema_name, table_name, 'table', table_oid FROM duckdb_tables() WHERE database_name = {d} AND NOT internal UNION ALL SELECT schema_name, view_name, 'view', view_oid FROM duckdb_views() WHERE database_name = {d} AND NOT internal ORDER BY 1, 3, 2",
            d = lit(database)
        );
        let rows = self.rows(sql).await?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let kind = if cell(&r, 2) == "view" { ObjectKind::View } else { ObjectKind::Table };
                let schema = cell(&r, 0);
                ObjectRef { database: database.to_string(), schema: if schema == "main" { String::new() } else { schema }, name: cell(&r, 1), kind, object_id: cell(&r, 3).parse::<i64>().ok().map(|v| v as i32) }
            })
            .collect())
    }

    async fn list_columns(&mut self, obj: &ObjectRef) -> Result<Vec<ColumnInfo>> {
        let schema = if obj.schema.is_empty() { "main".to_string() } else { obj.schema.clone() };
        let sql = format!(
            "SELECT column_name, data_type, is_nullable, column_default, column_index FROM duckdb_columns() WHERE schema_name = {} AND table_name = {} ORDER BY column_index",
            lit(&schema),
            lit(&obj.name)
        );
        let rows = self.rows(sql).await?;
        let mut cols: Vec<ColumnInfo> = rows
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let mut c = ColumnInfo::new(cell(r, 0), cobalt_duckdb::sql_type_from_duckdb(&cell(r, 1)), cell(r, 2) != "false", i);
                c.default_definition = r.get(3).cloned().flatten();
                c
            })
            .collect();
        let pk = self.rows(format!("SELECT unnest(constraint_column_names) FROM duckdb_constraints() WHERE schema_name = {} AND table_name = {} AND constraint_type = 'PRIMARY KEY'", lit(&schema), lit(&obj.name))).await.unwrap_or_default();
        for r in pk {
            let n = cell(&r, 0);
            if let Some(c) = cols.iter_mut().find(|c| c.name.eq_ignore_ascii_case(&n)) {
                c.in_primary_key = true;
            }
        }
        Ok(cols)
    }

    async fn list_parameters(&mut self, _obj: &ObjectRef) -> Result<Vec<ParameterInfo>> {
        Ok(Vec::new())
    }

    async fn list_indexes(&mut self, obj: &ObjectRef) -> Result<Vec<IndexInfo>> {
        let schema = if obj.schema.is_empty() { "main".to_string() } else { obj.schema.clone() };
        let rows = self.rows(format!("SELECT index_name, is_unique, is_primary, expressions, sql FROM duckdb_indexes() WHERE schema_name = {} AND table_name = {} ORDER BY index_name", lit(&schema), lit(&obj.name))).await?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let exprs = cell(&r, 3);
                let cols: Vec<(String, bool)> = exprs.trim_matches(['[', ']']).split(',').map(|s| (s.trim().trim_matches(['\'', '"']).to_string(), false)).filter(|(s, _)| !s.is_empty()).collect();
                IndexInfo { name: cell(&r, 0), is_unique: cell(&r, 1) == "true", is_clustered: false, is_primary_key: cell(&r, 2) == "true", is_unique_constraint: false, index_type: "art".into(), key_columns: cols, included_columns: Vec::new(), filter: None }
            })
            .collect())
    }

    async fn list_keys(&mut self, obj: &ObjectRef) -> Result<Vec<KeyInfo>> {
        let schema = if obj.schema.is_empty() { "main".to_string() } else { obj.schema.clone() };
        let rows = self.rows(format!("SELECT constraint_type, constraint_column_names, referenced_table, referenced_column_names, constraint_text FROM duckdb_constraints() WHERE schema_name = {} AND table_name = {} AND constraint_type IN ('PRIMARY KEY', 'FOREIGN KEY', 'UNIQUE')", lit(&schema), lit(&obj.name))).await?;
        let list = |s: String| -> Vec<String> { s.trim_matches(['[', ']']).split(',').map(|x| x.trim().trim_matches(['\'', '"']).to_string()).filter(|x| !x.is_empty()).collect() };
        let mut out = Vec::new();
        for (i, r) in rows.into_iter().enumerate() {
            let kind = match cell(&r, 0).as_str() {
                "PRIMARY KEY" => KeyKind::PrimaryKey,
                "FOREIGN KEY" => KeyKind::ForeignKey,
                _ => KeyKind::Unique,
            };
            let columns = list(cell(&r, 1));
            let references = if kind == KeyKind::ForeignKey {
                Some((ObjectRef { database: obj.database.clone(), schema: obj.schema.clone(), name: cell(&r, 2), kind: ObjectKind::Table, object_id: None }, list(cell(&r, 3))))
            } else {
                None
            };
            out.push(KeyInfo { name: format!("{}_{}", cell(&r, 0).replace(' ', "_"), i + 1), kind, columns, references, definition: Some(cell(&r, 4)) });
        }
        Ok(out)
    }

    async fn load_catalog(&mut self, database: &str, load_fks: bool) -> Result<DatabaseCatalog> {
        let objects = self.list_objects(database).await?;
        let schemas = self.list_schemas(database).await.unwrap_or_default();
        let mut cat = DatabaseCatalog { database: database.to_string(), schemas: schemas.into_iter().filter(|s| s != "main").collect(), objects: objects.clone(), columns: Default::default(), refreshed_at: Some(chrono::Utc::now()), foreign_keys: Vec::new(), format: 0 };
        for o in objects.iter().filter(|o| load_fks && o.kind == ObjectKind::Table) {
            if let Ok(keys) = self.list_keys(o).await {
                cat.foreign_keys.extend(cobalt_core::CatalogForeignKey::from_keys(o, &keys));
            }
        }
        // one pass over duckdb_columns for every object
        let rows = self.rows(format!("SELECT schema_name, table_name, column_name, data_type, is_nullable FROM duckdb_columns() WHERE database_name = {} AND NOT internal ORDER BY schema_name, table_name, column_index", lit(database))).await.unwrap_or_default();
        for r in rows {
            let schema = cell(&r, 0);
            let schema_key = if schema == "main" { String::new() } else { schema };
            let name = cell(&r, 1);
            if let Some(o) = objects.iter().find(|o| o.name == name && o.schema == schema_key) {
                if let Some(id) = o.object_id {
                    let cols = cat.columns.entry(id).or_default();
                    let ord = cols.len();
                    cols.push(ColumnInfo::new(cell(&r, 2), cobalt_duckdb::sql_type_from_duckdb(&cell(&r, 3)), cell(&r, 4) != "false", ord));
                }
            }
        }
        Ok(cat)
    }

    async fn script(&mut self, obj: &ObjectRef, kind: ScriptKind) -> Result<String> {
        let schema = if obj.schema.is_empty() { "main".to_string() } else { obj.schema.clone() };
        match kind {
            ScriptKind::Create => {
                let sql = if obj.kind == ObjectKind::View {
                    format!("SELECT sql FROM duckdb_views() WHERE schema_name = {} AND view_name = {}", lit(&schema), lit(&obj.name))
                } else {
                    format!("SELECT sql FROM duckdb_tables() WHERE schema_name = {} AND table_name = {}", lit(&schema), lit(&obj.name))
                };
                let rows = self.rows(sql).await?;
                let text = rows.first().map(|r| cell(r, 0)).unwrap_or_default();
                Ok(if text.is_empty() { format!("-- no definition for {}\n", qualified(obj)) } else { format!("{};\n", text.trim_end_matches(';')) })
            }
            ScriptKind::Drop => Ok(format!("DROP {} {};\n", if obj.kind == ObjectKind::View { "VIEW" } else { "TABLE" }, qualified(obj))),
            ScriptKind::Select => {
                let cols = self.list_columns(obj).await?;
                let list = if cols.is_empty() { "*".to_string() } else { cols.iter().map(|c| format!("    {}", q(&c.name))).collect::<Vec<_>>().join(",\n") };
                Ok(format!("SELECT\n{list}\nFROM {}\nLIMIT 1000;\n", qualified(obj)))
            }
            _ => Err(DriverError::Unsupported("script kind")),
        }
    }

    async fn table_stats(&mut self, obj: &ObjectRef) -> Result<TableStats> {
        let rows = self.rows(format!("SELECT count(*) FROM {}", qualified(obj))).await?;
        let schema = if obj.schema.is_empty() { "main".to_string() } else { obj.schema.clone() };
        let size = self.rows(format!("SELECT estimated_size FROM duckdb_tables() WHERE schema_name = {} AND table_name = {}", lit(&schema), lit(&obj.name))).await.unwrap_or_default();
        let _ = size;
        Ok(TableStats { rows: rows.first().map(|r| cell(r, 0)).and_then(|s| s.parse().ok()).unwrap_or(0), reserved_bytes: 0 })
    }

    async fn distinct_values(&mut self, obj: &ObjectRef, column: &str, limit: usize) -> Result<Vec<String>> {
        let rows = self.rows(format!("SELECT DISTINCT CAST({c} AS VARCHAR) FROM {t} WHERE {c} IS NOT NULL ORDER BY 1 LIMIT {}", limit.max(1), c = q(column), t = qualified(obj))).await?;
        Ok(rows.into_iter().map(|r| cell(&r, 0)).collect())
    }

    async fn sample_values(&mut self, obj: &ObjectRef, column: &str, limit: usize, scan: usize) -> Result<Vec<String>> {
        let rows = self.rows(format!("SELECT DISTINCT CAST({c} AS VARCHAR) FROM (SELECT {c} FROM {t} LIMIT {}) s WHERE {c} IS NOT NULL ORDER BY 1 LIMIT {}", scan.max(1), limit.max(1), c = q(column), t = qualified(obj))).await?;
        Ok(rows.into_iter().map(|r| cell(&r, 0)).collect())
    }

    async fn sample_named_values(&mut self, obj: &ObjectRef, column: &str, names: &NameLookup, limit: usize, scan: usize) -> Result<Vec<NamedValue>> {
        let sql = format!("SELECT CAST(d.k AS VARCHAR), (SELECT left(CAST(r.{n} AS VARCHAR), 200) FROM {r} r WHERE r.{id} = d.k LIMIT 1) FROM (SELECT DISTINCT {c} AS k FROM (SELECT {c} FROM {t} LIMIT {}) s WHERE {c} IS NOT NULL ORDER BY 1 LIMIT {}) d ORDER BY d.k", scan.max(1), limit.max(1), c = q(column), t = qualified(obj), r = qualified(&names.object), id = q(&names.id_column), n = q(&names.name_column));
        let rows = self.rows(sql).await?;
        // a missing name comes back as the empty text
        Ok(rows.into_iter().map(|r| (cell(&r, 0), Some(cell(&r, 1)).filter(|n| !n.is_empty()))).collect())
    }
}
