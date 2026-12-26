//! Kusto (Azure Data Explorer, a Fabric Eventhouse, the emulator) behind the same `Driver` /
//! `Connection` traits, over its REST API (docs/design/kusto.md).
//!
//! There is no session: each request names its database and carries the token. Queries go to the
//! v2 endpoint, whose answer arrives as frames, one per line, so rows show while the rest is on
//! its way; commands (`.show tables`) go to v1, the only one that takes them. A script runs block
//! by block (`cobalt_sql::kql::blocks`: blank lines separate them). Cancel stops reading and tells
//! the cluster to stop too.

mod address;
mod rows;

pub use address::Address;

use crate::*;
use arrow::record_batch::RecordBatch;
use async_trait::async_trait;
use cobalt_core::*;
use cobalt_sql::kql;
use rows::*;
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, Notify};

pub struct KustoDriver;

#[async_trait]
impl Driver for KustoDriver {
    fn name(&self) -> &'static str {
        "Kusto"
    }

    async fn connect(&self, profile: &ConnectionProfile, creds: &ResolvedCredentials, role: ConnectionRole) -> Result<Box<dyn Connection>> {
        Ok(Box::new(KustoConnection::open(profile, creds, role).await?))
    }
}

/// The longest the service lets a request run.
const LONGEST_SECS: u32 = 3600;
/// A token this close to its end is replaced before the next request.
const TOKEN_MARGIN_SECS: i64 = 120;
/// Rows are handed over at least this often while a result arrives.
const HAND_OVER: Duration = Duration::from_millis(100);

const QUERY: &str = "/v2/rest/query";
const COMMAND: &str = "/v1/rest/mgmt";

/// What a request needs, shared with the task that runs a script and with cancel.
struct Client {
    http: reqwest::Client,
    base: String,
    token: Option<Secret>,
    app: String,
    read_only: bool,
    /// Also refuse what reaches out of the cluster (a session of a coding agent).
    hardline: bool,
    /// The cluster turned the token down.
    refused: AtomicBool,
}

/// Why a request failed.
enum Failure {
    /// The cluster's own words.
    Server(ServerMessage),
    /// The token was turned down.
    SignIn(String),
    /// No answer, or half of one.
    Network(String),
}

impl From<Failure> for DriverError {
    fn from(f: Failure) -> Self {
        match f {
            Failure::Server(m) => DriverError::Server(m),
            Failure::SignIn(m) => DriverError::Login(m),
            Failure::Network(m) => DriverError::Connect(m),
        }
    }
}

impl Failure {
    fn message(self) -> ServerMessage {
        match self {
            Failure::Server(m) => m,
            Failure::SignIn(m) => error(format!("{m} Run it again to use a new sign-in.")),
            Failure::Network(m) => error(m),
        }
    }
}

fn info(text: impl Into<String>) -> ServerMessage {
    ServerMessage { state: 0, ..ServerMessage::info(text) }
}

fn error(text: impl Into<String>) -> ServerMessage {
    ServerMessage { is_error: true, ..info(text) }
}

/// An error and what caused it (`reqwest` says only "error sending request" by itself).
fn reasons(e: &reqwest::Error) -> String {
    let mut out = String::new();
    let mut at: Option<&dyn std::error::Error> = Some(e);
    while let Some(e) = at {
        let t = e.to_string();
        if !out.contains(&t) {
            if !out.is_empty() {
                out.push_str(": ");
            }
            out.push_str(&t);
        }
        at = e.source();
    }
    out
}

/// The line an error names, when it does: `[line:position=3:5]` or `on line [3,5]`.
fn line_of(text: &str) -> u32 {
    ["line:position=", "line ["].iter().find_map(|k| text.split_once(k)).map(|(_, r)| r.chars().take_while(char::is_ascii_digit).collect::<String>()).and_then(|d| d.parse().ok()).unwrap_or(0)
}

/// The message in a Kusto error object, with what lifts the limit it names.
fn error_text(e: &serde_json::Value) -> String {
    let e = e.get("error").unwrap_or(e);
    let s = |k: &str| e.get(k).and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty());
    let mut text = s("@message").or(s("message")).or(s("code")).unwrap_or("The cluster reported an error without a message.").to_string();
    if text.contains("exceed the set limit") || text.contains("E_QUERY_RESULT_SET_TOO_LARGE") {
        text.push_str("\nTo get every row, start the query with `set notruncation;`.");
    }
    text
}

fn server_error(e: &serde_json::Value) -> ServerMessage {
    let text = error_text(e);
    ServerMessage { line: line_of(&text), ..error(text) }
}

impl Client {
    async fn post(&self, path: &str, database: Option<&str>, csl: &str, mut options: serde_json::Map<String, serde_json::Value>, id: &str) -> std::result::Result<reqwest::Response, Failure> {
        // stopping a request isn't a write, but a read-only request may not ask for it
        let cancel = csl.starts_with(".cancel ") && path == COMMAND && options.is_empty();
        if self.read_only && !cancel {
            options.insert("request_readonly".into(), true.into());
        }
        if self.hardline && !cancel {
            options.insert("request_readonly_hardline".into(), true.into());
        }
        let mut body = json!({ "csl": csl, "properties": { "Options": options } });
        if let Some(db) = database.filter(|d| !d.is_empty()) {
            body["db"] = db.into();
        }
        let mut req = self.http.post(format!("{}{path}", self.base)).header("Accept", "application/json").header("x-ms-client-request-id", id).header("x-ms-app", &self.app).json(&body);
        if let Some(t) = &self.token {
            req = req.bearer_auth(t.expose());
        }
        let res = req.send().await.map_err(|e| Failure::Network(reasons(&e.without_url())))?;
        let status = res.status();
        if status.is_success() {
            return Ok(res);
        }
        if status == reqwest::StatusCode::UNAUTHORIZED {
            self.refused.store(true, Ordering::SeqCst);
            return Err(Failure::SignIn("The cluster didn't accept the sign-in.".into()));
        }
        if status.is_redirection() {
            return Err(Failure::Network("The cluster answered with another address. Enter that cluster's own address in the connection.".into()));
        }
        let text = res.text().await.unwrap_or_default();
        // some refusals put the object after a sentence
        let object = text.find('{').and_then(|i| serde_json::Deserializer::from_str(&text[i..]).into_iter::<serde_json::Value>().next()?.ok());
        Err(Failure::Server(match object {
            Some(v) if v.get("error").is_some() => server_error(&v),
            // a gateway's own page says nothing about the query
            _ if text.trim_start().starts_with('<') || text.trim().is_empty() => error(format!("The cluster answered {status}.")),
            _ => error(format!("{}\n(The cluster answered {status}.)", text.trim().chars().take(2000).collect::<String>())),
        }))
    }

    /// The whole answer to a command.
    async fn command(&self, database: Option<&str>, csl: &str) -> std::result::Result<String, Failure> {
        let res = self.post(COMMAND, database, csl, Default::default(), &request_id()).await?;
        res.text().await.map_err(|e| Failure::Network(reasons(&e.without_url())))
    }

    /// The first table of a command's answer, as text.
    async fn texts(&self, database: Option<&str>, csl: &str, columns: &[&str]) -> Result<Vec<Vec<String>>> {
        let answer = self.command(database, csl).await?;
        let v: V1 = serde_json::from_str(&answer).map_err(not_understood)?;
        if let Some(m) = v.failure() {
            return Err(DriverError::Server(error(m)));
        }
        Ok(v.tables.first().map(|t| t.texts(columns)).unwrap_or_default())
    }
}

fn not_understood(e: serde_json::Error) -> DriverError {
    DriverError::Connect(format!("The answer isn't what a Kusto cluster sends ({e}). Check the address."))
}

fn request_id() -> String {
    format!("Cobalt.Query;{}", uuid::Uuid::new_v4())
}

/// What the running script and cancel share.
#[derive(Default)]
struct Running {
    cancelled: AtomicBool,
    stop: Notify,
    /// The request the cluster is working on, and its database.
    request: parking_lot::Mutex<Option<(String, String)>>,
}

pub struct KustoConnection {
    client: Arc<Client>,
    engine: EngineInfo,
    profile: ProfileId,
    role: ConnectionRole,
    database: String,
    expires_at: Option<chrono::DateTime<chrono::Utc>>,
    /// The latest run, which is the one a cancel means: the handle is taken before the run starts.
    running: Arc<parking_lot::Mutex<Arc<Running>>>,
    cancel: CancelHandle,
    closed: bool,
    /// The last schema read, for the tree: it asks for each table's columns by themselves.
    schema: Option<(String, Instant, Arc<DbSchema>)>,
}

/// How much text one ingest command carries.
const INGEST_BYTES: usize = 4 * 1024 * 1024;

/// An ingest command up to its data. The mapping puts each value in its column by name, whatever the
/// table's order.
fn ingest_head(table: &str, columns: &[ColumnInfo]) -> String {
    let mapping: Vec<_> = columns.iter().enumerate().map(|(i, c)| json!({ "Column": c.name, "Properties": { "Ordinal": i.to_string() } })).collect();
    format!(".ingest inline into table {table} with (format='csv', ingestionMapping={}) <|\n", kql::quote_text(&serde_json::Value::from(mapping).to_string()))
}

/// Add a row to `out` as CSV. A null is an empty field.
fn csv_row(batch: &RecordBatch, row: usize, out: &mut String) -> Result<()> {
    use arrow::array::{Array, AsArray};
    use arrow::datatypes::DataType;
    use std::fmt::Write;
    for (i, a) in batch.columns().iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        if a.is_null(row) {
            // a line with nothing on it isn't a row
            if batch.num_columns() == 1 {
                out.push_str("\"\"");
            }
            continue;
        }
        let bytes = match a.data_type() {
            DataType::Binary => Some(a.as_binary::<i32>().value(row)),
            DataType::LargeBinary => Some(a.as_binary::<i64>().value(row)),
            DataType::BinaryView => Some(a.as_binary_view().value(row)),
            _ => None,
        };
        out.push('"');
        if let Some(bytes) = bytes {
            out.push_str("0x");
            for b in bytes {
                let _ = write!(out, "{b:02X}");
            }
        } else {
            let text = arrow::util::display::array_value_to_string(a, row).map_err(|e| DriverError::Other(e.to_string()))?;
            out.push_str(&text.replace('"', "\"\""));
        }
        out.push('"');
    }
    out.push('\n');
    Ok(())
}

impl KustoConnection {
    /// Send every batch in parts, and count the rows that are in.
    async fn load(&self, head: &str, columns: &[ColumnInfo], rx: std::sync::mpsc::Receiver<std::result::Result<RecordBatch, String>>, loaded: &mut u64, progress: &mut (dyn FnMut(u64) -> bool + Send)) -> Result<()> {
        let (mut part, mut pending) = (String::new(), 0u64);
        if !progress(0) {
            return Err(DriverError::Cancelled);
        }
        while let Ok(batch) = rx.recv() {
            let batch = cast_batch(&batch.map_err(DriverError::Other)?, columns, true)?;
            for r in 0..batch.num_rows() {
                csv_row(&batch, r, &mut part)?;
                pending += 1;
                if part.len() >= INGEST_BYTES {
                    self.ingest(head, &mut part).await?;
                    *loaded += std::mem::take(&mut pending);
                    if !progress(*loaded) {
                        return Err(DriverError::Cancelled);
                    }
                }
            }
            if !progress(*loaded) {
                return Err(DriverError::Cancelled);
            }
        }
        // the sender stops early when the load is cancelled
        if !progress(*loaded) {
            return Err(DriverError::Cancelled);
        }
        if pending > 0 {
            self.ingest(head, &mut part).await?;
            *loaded += pending;
        }
        Ok(())
    }

    /// Send the rows in `part`, and empty it.
    async fn ingest(&self, head: &str, part: &mut String) -> Result<()> {
        let csl = format!("{head}{part}");
        part.clear();
        let answer = self.client.command(Some(&self.database), &csl).await?;
        let v: V1 = serde_json::from_str(&answer).map_err(not_understood)?;
        match v.failure() {
            Some(m) => Err(DriverError::Server(error(m))),
            None => Ok(()),
        }
    }

    async fn open(profile: &ConnectionProfile, creds: &ResolvedCredentials, role: ConnectionRole) -> Result<Self> {
        let address = Address::parse(&profile.server)?;
        let (token, expires_at) = match creds {
            ResolvedCredentials::EntraToken { token, expires_at } => {
                if !address.takes_token() {
                    return Err(DriverError::Connect(format!("{} isn't an Azure Data Explorer, Synapse, or Fabric address, so Cobalt doesn't send your sign-in there.", address.host)));
                }
                (Some(token.clone()), *expires_at)
            }
            ResolvedCredentials::None if address.loopback => (None, None),
            _ => return Err(DriverError::Login("Kusto connections sign in with Microsoft Entra.".into())),
        };
        let mut http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(profile.options.connect_timeout_secs.max(5) as u64))
            .tcp_keepalive(Duration::from_secs(30))
            .user_agent(concat!("Cobalt/", env!("CARGO_PKG_VERSION")))
            // the token must not follow a redirect to another host
            .redirect(reqwest::redirect::Policy::none());
        if address.loopback {
            http = http.no_proxy();
        }
        let app: String = profile.options.application_name.chars().filter(|c| c.is_ascii_graphic() || *c == ' ').collect();
        let client = Arc::new(Client {
            http: http.build().map_err(|e| DriverError::Tls(reasons(&e)))?,
            base: address.base.clone(),
            token,
            app: if app.trim().is_empty() { "Cobalt SQL Works".into() } else { app },
            read_only: profile.options.read_only || profile.options.agent_session,
            hardline: profile.options.agent_session,
            refused: AtomicBool::new(false),
        });
        let first = async {
            let databases = databases(&client).await?;
            // not every account may ask for the version
            let version = client.texts(None, ".show version", &["BuildVersion", "ServiceOffering"]).await.unwrap_or_default();
            Ok::<_, DriverError>((databases, version))
        };
        let secs = profile.options.connect_timeout_secs.max(15);
        let (databases, version) = tokio::time::timeout(Duration::from_secs(secs as u64), first).await.map_err(|_| DriverError::Timeout(secs))??;
        let wanted = profile.database.clone().filter(|d| !d.trim().is_empty()).or(address.database);
        let database = match wanted {
            Some(w) => find_database(&databases, &w)?,
            None => databases.first().map(|d| d.info.name.clone()).ok_or_else(|| DriverError::Connect("This account can't see any database on the cluster. Ask its administrator for access to one.".into()))?,
        };
        let version = version.into_iter().next().unwrap_or_default();
        let number = version.first().cloned().unwrap_or_default();
        let edition = version.get(1).and_then(|o| serde_json::from_str::<serde_json::Value>(o).ok()).and_then(|o| o["Type"].as_str().map(str::to_string)).unwrap_or_default();
        let mut capabilities = EngineKind::Kusto.capabilities();
        capabilities.read_only = client.read_only;
        let engine = EngineInfo {
            kind: EngineKind::Kusto,
            version_text: format!("{} {number}", if edition.is_empty() { "Kusto" } else { &edition }).trim().to_string(),
            version: number,
            product_level: String::new(),
            edition,
            server_name: address.host,
            capabilities,
        };
        let running: Arc<parking_lot::Mutex<Arc<Running>>> = Default::default();
        let cancel = {
            let (client, running) = (Arc::clone(&client), Arc::clone(&running));
            CancelHandle::new(move || {
                let running = Arc::clone(&running.lock());
                running.cancelled.store(true, Ordering::SeqCst);
                running.stop.notify_one();
                stop_on_cluster(&client, &running);
            })
        };
        Ok(Self { client, engine, profile: profile.id, role, database, expires_at, running, cancel, closed: false, schema: None })
    }

    /// The schema of a database: read again when `fresh`, or when it was read more than a moment ago.
    async fn schema(&mut self, database: &str, fresh: bool) -> Result<Arc<DbSchema>> {
        if let Some((db, at, s)) = &self.schema {
            if !fresh && db == database && at.elapsed() < Duration::from_secs(5) {
                return Ok(Arc::clone(s));
            }
        }
        let rows = self.client.texts(Some(database), &format!(".show database {} schema as json", kql::quote_name(database)), &["DatabaseSchema"]).await?;
        let text = rows.into_iter().next().and_then(|r| r.into_iter().next()).unwrap_or_default();
        let all: Schemas = serde_json::from_str(&text).map_err(|e| DriverError::Other(format!("The database's schema couldn't be read: {e}")))?;
        let s = Arc::new(all.databases.into_values().next().unwrap_or_default());
        self.schema = Some((database.to_string(), Instant::now(), Arc::clone(&s)));
        Ok(s)
    }

    /// The rows of a short query, as text.
    async fn query_texts(&self, database: &str, csl: &str) -> Result<Vec<Vec<Option<String>>>> {
        let res = self.client.post(QUERY, Some(database), csl, query_options(30), &request_id()).await?;
        let answer = res.text().await.map_err(|e| DriverError::Connect(reasons(&e.without_url())))?;
        let mut out = Vec::new();
        for v in values(&answer).map_err(not_understood)? {
            let f: Frame = serde_json::from_str(v.get()).map_err(not_understood)?;
            if let Some(e) = f.one_api_errors.first() {
                return Err(DriverError::Server(server_error(e)));
            }
            if f.frame_type == "TableFragment" || f.table_kind.as_deref() == Some("PrimaryResult") {
                out.extend(f.rows.iter().filter_map(|r| cells(r)).map(|r| r.iter().map(|v| text(v).map(|t| t.into_owned())).collect()));
            }
        }
        Ok(out)
    }

    /// The database an object is in; the connection's own when it doesn't say.
    fn database_of(&self, obj: &ObjectRef) -> String {
        if obj.database.is_empty() { self.database.clone() } else { obj.database.clone() }
    }
}

/// Tell the cluster to stop the request it is working on; what it holds is freed at once instead
/// of when it next tries to send.
fn stop_on_cluster(client: &Arc<Client>, running: &Running) {
    let Some((id, database)) = running.request.lock().take() else { return };
    let client = Arc::clone(client);
    tokio::spawn(async move {
        if let Err(e) = client.command(Some(&database), &format!(".cancel query {}", kql::quote_text(&id))).await {
            tracing::info!(error = %e.message().message, "kusto cancel");
        }
    });
}

struct Database {
    info: DatabaseInfo,
    /// The name in requests, when `info.name` is the one people gave it (Fabric).
    real_name: String,
}

async fn databases(client: &Client) -> Result<Vec<Database>> {
    let rows = client.texts(None, ".show databases", &["DatabaseName", "PrettyName", "DatabaseAccessMode"]).await?;
    let mut all: Vec<Database> = rows
        .into_iter()
        .map(|mut r| {
            let (mode, pretty, name) = (r.pop().unwrap_or_default(), r.pop().unwrap_or_default(), r.pop().unwrap_or_default());
            let shown = if pretty.is_empty() { name.clone() } else { pretty };
            Database { info: DatabaseInfo { name: shown, is_system: false, state: "online".into(), is_read_only: mode.starts_with("ReadOnly") }, real_name: name }
        })
        .collect();
    all.sort_by_key(|d| d.info.name.to_lowercase());
    Ok(all)
}

fn find_database(all: &[Database], wanted: &str) -> Result<String> {
    let wanted = wanted.trim();
    let by = |f: &dyn Fn(&Database) -> bool| all.iter().find(|d| f(d)).map(|d| d.info.name.clone());
    by(&|d| d.info.name == wanted || d.real_name == wanted)
        .or_else(|| by(&|d| d.info.name.eq_ignore_ascii_case(wanted)))
        .ok_or_else(|| DriverError::Connect(format!("The cluster has no database {wanted}, or this account can't see it.")))
}

fn query_options(timeout_secs: u32) -> serde_json::Map<String, serde_json::Value> {
    let secs = if timeout_secs == 0 { LONGEST_SECS } else { timeout_secs.min(LONGEST_SECS) };
    let mut o = serde_json::Map::new();
    o.insert("servertimeout".into(), format!("{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60).into());
    o.insert("results_v2_newlines_between_frames".into(), true.into());
    o.insert("results_v2_fragment_primary_tables".into(), true.into());
    o.insert("results_progressive_enabled".into(), false.into());
    o
}

// ---------------------------------------------------------------------------------------------
// Running a script
// ---------------------------------------------------------------------------------------------

struct Run {
    client: Arc<Client>,
    running: Arc<Running>,
    database: String,
    script: String,
    timeout_secs: u32,
    batch_rows: usize,
    go_on: bool,
    tx: mpsc::Sender<StreamItem>,
}

/// How a block ended, short of finishing.
enum Stop {
    Failed(ServerMessage),
    Cancelled,
    /// Nobody reads the results any more.
    Gone,
}

impl From<Failure> for Stop {
    fn from(f: Failure) -> Self {
        Stop::Failed(f.message())
    }
}

type Step<T> = std::result::Result<T, Stop>;

/// The result set being read.
struct Set {
    columns: Vec<ColumnInfo>,
    batches: Batches,
    total: u64,
    sent: Instant,
}

impl Run {
    async fn drive(self) {
        let mut first: Option<ServerMessage> = None;
        for b in kql::blocks(&self.script) {
            let text = &self.script[b.start..b.end];
            let ran = if kql::is_command(text) { self.command(text).await } else { self.query(text).await };
            match ran {
                Ok(()) => {}
                Err(Stop::Failed(mut m)) => {
                    if m.line > 0 {
                        m.line += b.line - 1;
                    }
                    let _ = self.tx.send(StreamItem::Message(m.clone())).await;
                    first.get_or_insert(m);
                    if !self.go_on {
                        break;
                    }
                }
                Err(Stop::Cancelled) => break,
                Err(Stop::Gone) => {
                    stop_on_cluster(&self.client, &self.running);
                    return;
                }
            }
        }
        self.running.request.lock().take();
        let cancelled = self.running.cancelled.load(Ordering::SeqCst);
        let _ = self.tx.send(StreamItem::Done { error: if cancelled { None } else { first }, cancelled }).await;
    }

    async fn send(&self, item: StreamItem) -> Step<()> {
        self.tx.send(item).await.map_err(|_| Stop::Gone)
    }

    /// Wait for the cluster, a cancel, or the reader going away.
    async fn or_stop<T>(&self, f: impl std::future::Future<Output = T>) -> Step<T> {
        if self.running.cancelled.load(Ordering::SeqCst) {
            return Err(Stop::Cancelled);
        }
        tokio::select! {
            biased;
            _ = self.running.stop.notified() => Err(Stop::Cancelled),
            _ = self.tx.closed() => Err(Stop::Gone),
            v = f => Ok(v),
        }
    }

    fn begin(&self) -> String {
        let id = request_id();
        *self.running.request.lock() = Some((id.clone(), self.database.clone()));
        id
    }

    async fn command(&self, csl: &str) -> Step<()> {
        let id = self.begin();
        let mut options = serde_json::Map::new();
        if self.timeout_secs > 0 {
            options.insert("servertimeout".into(), query_options(self.timeout_secs)["servertimeout"].clone());
        }
        let whole = async {
            let res = self.client.post(COMMAND, Some(&self.database), csl, options, &id).await?;
            res.text().await.map_err(|e| Failure::Network(reasons(&e.without_url())))
        };
        let answer = self.or_stop(whole).await??;
        let v: V1 = serde_json::from_str(&answer).map_err(|e| Stop::Failed(error(not_understood(e).to_string())))?;
        for i in v.results() {
            let t = &v.tables[i];
            let mut set = self.start(column_infos(&t.columns)).await?;
            self.rows(&mut set, &t.rows).await?;
            self.end(set).await?;
        }
        match v.failure() {
            Some(m) => Err(Stop::Failed(ServerMessage { line: line_of(&m), ..error(m) })),
            None => Ok(()),
        }
    }

    async fn query(&self, csl: &str) -> Step<()> {
        let id = self.begin();
        let mut res = self.or_stop(self.client.post(QUERY, Some(&self.database), csl, query_options(self.timeout_secs), &id)).await??;
        let mut set: Option<Set> = None;
        let mut failed: Option<ServerMessage> = None;
        let mut buf: Vec<u8> = Vec::new();
        // where the search for the end of the line goes on
        let mut seen = 0;
        let mut complete = false;
        let read = async {
            loop {
                let chunk = self.or_stop(res.chunk()).await?.map_err(|e| Stop::Failed(error(format!("The connection to the cluster was lost: {}", reasons(&e.without_url())))))?;
                let last = chunk.is_none();
                if let Some(c) = chunk {
                    buf.extend_from_slice(&c);
                }
                let mut from = 0;
                loop {
                    let end = match buf[seen..].iter().position(|b| *b == b'\n') {
                        Some(p) => seen + p,
                        None if last && from < buf.len() => buf.len(),
                        None => break,
                    };
                    let line = std::str::from_utf8(&buf[from..end]).unwrap_or_default();
                    let found = match values(line) {
                        Ok(v) => v,
                        // an error in the middle of the rows breaks its frame over two lines
                        Err(e) if e.is_eof() && end < buf.len() => {
                            seen = end + 1;
                            continue;
                        }
                        Err(e) => return Err(Stop::Failed(error(format!("The cluster's answer ended early or can't be read: {e}")))),
                    };
                    for v in found {
                        complete |= self.frame(v.get(), &mut set, &mut failed).await?;
                    }
                    from = (end + 1).min(buf.len());
                    seen = from;
                }
                buf.drain(..from);
                seen = buf.len();
                if last {
                    return Ok(());
                }
            }
        }
        .await;
        // what arrived before a failure stays in the grid
        if let Some(s) = set.take() {
            if !matches!(read, Err(Stop::Gone)) {
                self.end(s).await?;
            }
        }
        read?;
        match failed {
            Some(m) => Err(Stop::Failed(m)),
            None if !complete => Err(Stop::Failed(error("The cluster's answer ended early, so rows may be missing."))),
            None => Ok(()),
        }
    }

    /// Take in one frame. True for the one that ends the answer.
    async fn frame(&self, json: &str, set: &mut Option<Set>, failed: &mut Option<ServerMessage>) -> Step<bool> {
        let f: Frame = serde_json::from_str(json).map_err(|e| Stop::Failed(error(format!("The cluster's answer can't be read: {e}"))))?;
        let primary = f.table_kind.as_deref() == Some("PrimaryResult");
        match &*f.frame_type {
            "TableHeader" if primary => *set = Some(self.start(column_infos(&f.columns)).await?),
            "TableFragment" => {
                if let Some(s) = set {
                    self.rows(s, &f.rows).await?;
                }
            }
            "TableCompletion" => {
                if let Some(s) = set.take() {
                    self.end(s).await?;
                }
            }
            "DataTable" if primary => {
                let mut s = self.start(column_infos(&f.columns)).await?;
                self.rows(&mut s, &f.rows).await?;
                self.end(s).await?;
            }
            "DataSetCompletion" => {
                if let Some(e) = f.one_api_errors.first() {
                    *failed = Some(server_error(e));
                } else if f.cancelled && !self.running.cancelled.load(Ordering::SeqCst) {
                    *failed = Some(error("The query was cancelled on the cluster."));
                }
                return Ok(true);
            }
            _ => {}
        }
        Ok(false)
    }

    async fn start(&self, columns: Vec<ColumnInfo>) -> Step<Set> {
        self.send(StreamItem::ResultSetStart { columns: columns.clone() }).await?;
        Ok(Set { batches: Batches::new(&columns), columns, total: 0, sent: Instant::now() })
    }

    async fn rows(&self, set: &mut Set, rows: &[&serde_json::value::RawValue]) -> Step<()> {
        for r in rows {
            // an error in place of a row comes again at the end of the answer
            let Some(r) = cells(r) else { continue };
            set.batches.push(&r);
            set.total += 1;
            if set.batches.rows >= self.batch_rows {
                self.hand_over(set).await?;
            }
        }
        if set.sent.elapsed() >= HAND_OVER || set.total <= rows.len() as u64 {
            self.hand_over(set).await?;
        }
        Ok(())
    }

    async fn hand_over(&self, set: &mut Set) -> Step<()> {
        set.sent = Instant::now();
        let batch: Option<RecordBatch> = set.batches.take();
        match batch {
            Some(b) => self.send(StreamItem::Rows(b)).await,
            None => Ok(()),
        }
    }

    async fn end(&self, mut set: Set) -> Step<()> {
        self.hand_over(&mut set).await?;
        for (c, n) in set.columns.iter().zip(&set.batches.misfits).filter(|(_, n)| **n > 0) {
            self.send(StreamItem::Message(info(format!("{n} value{} in column {} did not parse as {} and show as NULL", if *n == 1 { "" } else { "s" }, c.name, kql::type_name(&c.sql_type))))).await?;
        }
        self.send(StreamItem::ResultSetEnd { rows: set.total }).await
    }
}

// ---------------------------------------------------------------------------------------------
// The schema
// ---------------------------------------------------------------------------------------------

#[derive(serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Schemas {
    databases: BTreeMap<String, DbSchema>,
}

#[derive(Default, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct DbSchema {
    tables: BTreeMap<String, Entity>,
    materialized_views: BTreeMap<String, Entity>,
    external_tables: BTreeMap<String, Entity>,
    functions: BTreeMap<String, Function>,
}

#[derive(Default, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct Entity {
    ordered_columns: Vec<Field>,
    folder: Option<String>,
    doc_string: Option<String>,
}

#[derive(Default, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct Function {
    input_parameters: Vec<Field>,
    body: String,
    folder: Option<String>,
    doc_string: Option<String>,
    output_columns: Vec<Field>,
}

#[derive(Default, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct Field {
    name: String,
    #[serde(rename = "Type")]
    net_type: Option<String>,
    csl_type: Option<String>,
    csl_default_value: Option<String>,
    /// A parameter that is a table.
    columns: Option<Vec<Field>>,
}

impl Field {
    fn type_name(&self) -> &str {
        self.csl_type.as_deref().or(self.net_type.as_deref()).unwrap_or("string")
    }
    fn info(&self, i: usize) -> ColumnInfo {
        ColumnInfo::new(&self.name, sql_type_named(self.type_name()), true, i)
    }
    /// `name:type`, or `name:(a:int, b:string)` for a table; `(*)` when it takes any.
    fn declared(&self) -> String {
        let name = kql::quote_name(&self.name);
        match &self.columns {
            Some(c) if c.is_empty() => format!("{name}:(*)"),
            Some(c) => format!("{name}:({})", c.iter().map(Field::declared).collect::<Vec<_>>().join(", ")),
            None => format!("{name}:{}{}", self.type_name(), self.csl_default_value.as_deref().filter(|d| !d.is_empty()).map(|d| format!("={d}")).unwrap_or_default()),
        }
    }
}

fn infos(fields: &[Field]) -> Vec<ColumnInfo> {
    fields.iter().enumerate().map(|(i, f)| f.info(i)).collect()
}

impl DbSchema {
    fn entity(&self, obj: &ObjectRef) -> Option<&Entity> {
        match obj.kind {
            ObjectKind::View => self.materialized_views.get(&obj.name),
            ObjectKind::Synonym => self.external_tables.get(&obj.name),
            _ => self.tables.get(&obj.name),
        }
    }
    fn columns(&self, obj: &ObjectRef) -> Vec<ColumnInfo> {
        match self.functions.get(&obj.name) {
            Some(f) if obj.kind == ObjectKind::TableFunction => infos(&f.output_columns),
            _ => self.entity(obj).map(|e| infos(&e.ordered_columns)).unwrap_or_default(),
        }
    }
    /// Tables, materialized views (as views), external tables (as synonyms), and functions.
    fn objects(&self, database: &str) -> Vec<ObjectRef> {
        let of = |kind: ObjectKind, name: &String| ObjectRef { database: database.into(), schema: String::new(), name: name.clone(), kind, object_id: Some(object_id(kind, name)) };
        let mut all: Vec<ObjectRef> = self.tables.keys().map(|n| of(ObjectKind::Table, n)).collect();
        all.extend(self.materialized_views.keys().map(|n| of(ObjectKind::View, n)));
        all.extend(self.external_tables.keys().map(|n| of(ObjectKind::Synonym, n)));
        all.extend(self.functions.keys().map(|n| of(ObjectKind::TableFunction, n)));
        all
    }
}

/// Kusto has no numbers for its objects: one from the name, so it is the same at every reading.
fn object_id(kind: ObjectKind, name: &str) -> i32 {
    let mut h: u32 = 0x811c_9dc5;
    for b in [kind as u8].iter().chain(name.as_bytes()) {
        h = (h ^ *b as u32).wrapping_mul(0x0100_0193);
    }
    (h & 0x7fff_ffff) as i32
}

/// ` with (docstring = "…", folder = "…")`, or nothing.
fn with(doc: &Option<String>, folder: &Option<String>) -> String {
    let parts: Vec<String> = [("docstring", doc), ("folder", folder)].iter().filter_map(|(k, v)| v.as_deref().filter(|v| !v.is_empty()).map(|v| format!("{k} = {}", kql::quote_text(v)))).collect();
    if parts.is_empty() { String::new() } else { format!("with ({})", parts.join(", ")) }
}

#[async_trait]
impl Connection for KustoConnection {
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
        // a plan is asked for to not run the script, so running it is no answer
        if opts.plan == PlanMode::Estimated {
            return Err(DriverError::Unsupported("estimated plans for Kusto"));
        }
        let (tx, rx) = mpsc::channel::<StreamItem>(4);
        self.cancel.reset();
        // its own flags for each run: one that is still winding down must not see the next one's
        let running: Arc<Running> = Default::default();
        *self.running.lock() = Arc::clone(&running);
        let run = Run {
            client: Arc::clone(&self.client),
            running,
            database: self.database.clone(),
            script: sql.to_string(),
            timeout_secs: opts.timeout_secs,
            batch_rows: opts.batch_rows.clamp(256, 65_536),
            go_on: opts.continue_after_error,
            tx,
        };
        tokio::spawn(run.drive());
        Ok(Box::pin(futures_util::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|i| (i, rx)) })))
    }

    /// The rows go in as text, a part at a time. Kusto has no transactions: a part that is in stays
    /// in, so a load that stops says how many rows it left.
    async fn bulk_insert(&mut self, table: &str, columns: &[ColumnInfo], rx: std::sync::mpsc::Receiver<std::result::Result<RecordBatch, String>>, progress: &mut (dyn FnMut(u64) -> bool + Send)) -> Result<u64> {
        if self.client.read_only {
            return Err(DriverError::Other("This connection is read-only.".into()));
        }
        let mut loaded = 0u64;
        let outcome = self.load(&ingest_head(table, columns), columns, rx, &mut loaded, progress).await;
        match outcome {
            Ok(()) => Ok(loaded),
            Err(e) if loaded == 0 => Err(e),
            Err(e) => {
                let why = if matches!(e, DriverError::Cancelled) { "Cancelled.".into() } else { e.to_string() };
                Err(DriverError::Other(format!("{why} The table keeps the {loaded} rows that were loaded before that.")))
            }
        }
    }

    fn cancel_handle(&self) -> CancelHandle {
        self.cancel.clone()
    }

    async fn change_database(&mut self, database: &str) -> Result<()> {
        if database != self.database {
            self.database = find_database(&databases(&self.client).await?, database)?;
        }
        Ok(())
    }

    async fn ping(&mut self) -> Result<()> {
        // nothing is held open; the next request finds out by itself
        Ok(())
    }

    fn is_usable(&self) -> bool {
        !self.closed
    }

    fn needs_reconnect(&self) -> bool {
        self.client.refused.load(Ordering::SeqCst) || self.expires_at.is_some_and(|t| t - chrono::Utc::now() < chrono::Duration::seconds(TOKEN_MARGIN_SECS))
    }

    async fn close(&mut self) -> Result<()> {
        self.closed = true;
        Ok(())
    }

    async fn list_databases(&mut self) -> Result<Vec<DatabaseInfo>> {
        Ok(databases(&self.client).await?.into_iter().map(|d| d.info).collect())
    }

    async fn list_schemas(&mut self, _database: &str) -> Result<Vec<String>> {
        Ok(Vec::new())
    }

    async fn list_objects(&mut self, database: &str) -> Result<Vec<ObjectRef>> {
        Ok(self.schema(database, true).await?.objects(database))
    }

    async fn list_columns(&mut self, obj: &ObjectRef) -> Result<Vec<ColumnInfo>> {
        let db = self.database_of(obj);
        Ok(self.schema(&db, false).await?.columns(obj))
    }

    async fn list_parameters(&mut self, obj: &ObjectRef) -> Result<Vec<ParameterInfo>> {
        let db = self.database_of(obj);
        let schema = self.schema(&db, false).await?;
        let Some(f) = schema.functions.get(&obj.name) else { return Ok(Vec::new()) };
        Ok(f.input_parameters
            .iter()
            .enumerate()
            .map(|(i, p)| ParameterInfo {
                name: p.name.clone(),
                sql_type: if p.columns.is_some() { SqlType::Other { name: "table".into() } } else { sql_type_named(p.type_name()) },
                is_output: false,
                has_default: p.csl_default_value.as_deref().is_some_and(|d| !d.is_empty()),
                ordinal: i,
            })
            .collect())
    }

    async fn list_indexes(&mut self, _obj: &ObjectRef) -> Result<Vec<IndexInfo>> {
        Ok(Vec::new())
    }

    async fn list_keys(&mut self, _obj: &ObjectRef) -> Result<Vec<KeyInfo>> {
        Ok(Vec::new())
    }

    async fn load_catalog(&mut self, database: &str, _foreign_keys: bool) -> Result<DatabaseCatalog> {
        let schema = self.schema(database, true).await?;
        let objects = schema.objects(database);
        let columns = objects.iter().filter_map(|o| Some((o.object_id?, schema.columns(o)))).filter(|(_, c)| !c.is_empty()).collect();
        Ok(DatabaseCatalog { database: database.to_string(), objects, columns, refreshed_at: Some(chrono::Utc::now()), ..Default::default() })
    }

    async fn script(&mut self, obj: &ObjectRef, kind: ScriptKind) -> Result<String> {
        let db = self.database_of(obj);
        let schema = self.schema(&db, false).await?;
        let name = kql::quote_name(&obj.name);
        let gone = || DriverError::Other(format!("{} isn't in the database any more. Refresh the tree.", obj.name));
        match (kind, obj.kind) {
            (ScriptKind::Create | ScriptKind::Alter, ObjectKind::TableFunction) => {
                let f = schema.functions.get(&obj.name).ok_or_else(gone)?;
                let params = f.input_parameters.iter().map(Field::declared).collect::<Vec<_>>().join(", ");
                let with = with(&f.doc_string, &f.folder);
                let sep = if with.is_empty() { "" } else { " " };
                Ok(format!(".create-or-alter function{sep}{with} {name}({params}) {}\n", f.body.trim()))
            }
            (ScriptKind::Create | ScriptKind::Alter, ObjectKind::View) => {
                let rows = self.client.texts(Some(&db), &format!(".show materialized-view {name}"), &["SourceTable", "Query"]).await?;
                let r = rows.into_iter().next().ok_or_else(gone)?;
                let verb = if kind == ScriptKind::Create { ".create" } else { ".alter" };
                Ok(format!("{verb} materialized-view {name} on table {}\n{{\n{}\n}}\n", kql::quote_name(&r[0]), r[1].trim()))
            }
            (ScriptKind::Create, ObjectKind::Table) => {
                let t = schema.tables.get(&obj.name).ok_or_else(gone)?;
                let cols = t.ordered_columns.iter().map(|c| format!("    {}", c.declared())).collect::<Vec<_>>().join(",\n");
                let with = with(&t.doc_string, &t.folder);
                let sep = if with.is_empty() { "" } else { " " };
                Ok(format!(".create table {name} (\n{cols}\n){sep}{with}\n"))
            }
            (ScriptKind::Drop, k) => Ok(match k {
                ObjectKind::View => format!(".drop materialized-view {name}\n"),
                ObjectKind::Synonym => format!(".drop external table {name}\n"),
                ObjectKind::TableFunction => format!(".drop function {name} ifexists\n"),
                _ => format!(".drop table {name} ifexists\n"),
            }),
            (ScriptKind::Select, _) => {
                let cols = schema.columns(obj);
                let project = if cols.is_empty() { String::new() } else { format!("| project\n{}\n", cols.iter().map(|c| format!("    {}", kql::quote_name(&c.name))).collect::<Vec<_>>().join(",\n")) };
                Ok(format!("{}\n{project}| take 1000\n", kql::object_source(obj)))
            }
            (ScriptKind::Execute, ObjectKind::TableFunction) => {
                let f = schema.functions.get(&obj.name).ok_or_else(gone)?;
                let args = f.input_parameters.iter().map(|p| format!("<{}>", p.name)).collect::<Vec<_>>().join(", ");
                Ok(format!("{name}({args})\n"))
            }
            _ => Err(DriverError::Unsupported("this script for a Kusto object")),
        }
    }

    async fn table_stats(&mut self, obj: &ObjectRef) -> Result<TableStats> {
        if obj.kind != ObjectKind::Table {
            return Err(DriverError::Unsupported("table_stats"));
        }
        let rows = self.client.texts(Some(&self.database_of(obj)), &format!(".show table {} details", kql::quote_name(&obj.name)), &["TotalRowCount", "TotalExtentSize"]).await?;
        let n = |i: usize| rows.first().and_then(|r| r.get(i)).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0) as u64;
        Ok(TableStats { rows: n(0), reserved_bytes: n(1) })
    }

    async fn distinct_values(&mut self, obj: &ObjectRef, column: &str, limit: usize) -> Result<Vec<String>> {
        self.sample_values(obj, column, limit, 0).await
    }

    async fn sample_values(&mut self, obj: &ObjectRef, column: &str, limit: usize, scan: usize) -> Result<Vec<String>> {
        let first = if scan > 0 { format!(" | take {scan}") } else { String::new() };
        let csl = format!("{}{first} | project v = tostring({}) | where isnotempty(v) | distinct v | top {} by v asc", kql::object_source(obj), kql::quote_name(column), limit.max(1));
        let rows = self.query_texts(&self.database_of(obj), &csl).await?;
        Ok(rows.into_iter().filter_map(|r| r.into_iter().next().flatten()).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_say_what_the_cluster_said() {
        let e = json!({"error": {"code": "BadRequest_SyntaxError", "message": "Request is invalid and cannot be executed.", "@message": "Syntax error: Query could not be parsed at '|' on line [3,12]"}});
        let m = server_error(&e);
        assert_eq!((m.line, m.is_error, m.message.starts_with("Syntax error")), (3, true, true));
        assert_eq!(line_of("A recognition error occurred. [line:position=2:5]"), 2);
        assert_eq!(line_of("Semantic error: Unknown function: 'nofn'."), 0);
        assert!(error_text(&json!({"error": {"message": "The results of this query exceed the set limit of 500000 records"}})).contains("set notruncation;"));
    }

    #[test]
    fn a_schema_becomes_objects() {
        let s: Schemas = serde_json::from_str(
            r#"{"Databases":{"d":{"Name":"d","Tables":{"my t":{"Name":"my t","OrderedColumns":[{"Name":"id","Type":"System.Int64","CslType":"long"},{"Name":"x y","Type":"System.Object","CslType":"dynamic"}]}},
               "MaterializedViews":{"v":{"OrderedColumns":[]}},"ExternalTables":{"e":{}},"Graphs":{},
               "Functions":{"f":{"InputParameters":[{"Name":"k","CslType":"string","CslDefaultValue":"\"a\""},{"Name":"t","Columns":[{"Name":"a","CslType":"int"}]},{"Name":"u","Columns":[]}],"Body":"{ T }","DocString":null}}}}}"#,
        )
        .unwrap();
        let d = &s.databases["d"];
        let o = d.objects("d");
        assert_eq!(o.iter().map(|o| (o.kind, o.name.as_str())).collect::<Vec<_>>(), [(ObjectKind::Table, "my t"), (ObjectKind::View, "v"), (ObjectKind::Synonym, "e"), (ObjectKind::TableFunction, "f")]);
        let c = d.columns(&o[0]);
        assert_eq!((c[0].sql_type.clone(), c[1].sql_type.clone()), (SqlType::BigInt, SqlType::Json));
        assert_eq!(d.functions["f"].input_parameters.iter().map(Field::declared).collect::<Vec<_>>(), ["k:string=\"a\"", "t:(a:int)", "u:(*)"]);
        assert_eq!(object_id(ObjectKind::Table, "a"), object_id(ObjectKind::Table, "a"));
        assert_ne!(object_id(ObjectKind::Table, "a"), object_id(ObjectKind::View, "a"));
    }

    #[test]
    fn a_timeout_as_kusto_writes_it() {
        let t = |s| query_options(s)["servertimeout"].as_str().unwrap().to_string();
        assert_eq!((t(0), t(90), t(9999)), ("01:00:00".into(), "00:01:30".into(), "01:00:00".into()));
    }
}
