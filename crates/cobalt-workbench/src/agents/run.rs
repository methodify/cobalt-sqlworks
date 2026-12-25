//! An agent's database sessions, and one reading query in them.

use super::{Allowed, Inner};
use arrow::datatypes::DataType;
use cobalt_core::*;
use cobalt_driver::{Connection, DriverError, StreamItem};
use futures_util::StreamExt;
use serde_json::Value;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

/// One per connection, locked while a call uses it: an agent runs one query on a connection at a
/// time, and the next waits.
pub(crate) type Slot = Arc<tokio::sync::Mutex<Option<Live>>>;

pub(crate) struct Live {
    pub conn: Box<dyn Connection>,
    /// The database that was asked for.
    database: Option<String>,
    last_used: Instant,
}

const IDLE: Duration = Duration::from_secs(600);
const PING_AFTER: Duration = Duration::from_secs(30);
/// How long a stopped query has to come to an end before its session is given up.
const SETTLE: Duration = Duration::from_secs(5);

/// The name of an agent's sessions on the server.
pub(crate) const SESSION_NAME: &str = "Cobalt SQL Works (agent)";

pub(crate) fn close_idle(inner: &Inner) {
    inner.sessions.lock().retain(|_, s| match s.try_lock() {
        Ok(live) => live.as_ref().is_some_and(|l| l.last_used.elapsed() < IDLE),
        Err(_) => true,
    });
}

fn connect_first(p: &ConnectionProfile) -> String {
    format!("Connect to {} in Cobalt first: ask the user to do it. An agent can't sign in.", p.display_name())
}

/// Credentials that need nothing from the user: no prompt, and no browser.
async fn credentials(inner: &Inner, a: &Allowed) -> Result<ResolvedCredentials, String> {
    let p = &a.profile;
    match &p.auth {
        AuthMethod::None => Ok(ResolvedCredentials::None),
        AuthMethod::WindowsIntegrated => Ok(ResolvedCredentials::WindowsIntegrated),
        AuthMethod::SqlLogin { user, password } => match password.as_ref().and_then(|r| inner.secrets.get(r).ok().flatten()) {
            Some(password) => Ok(ResolvedCredentials::SqlLogin { user: user.clone(), password }),
            None => a.creds.clone().ok_or_else(|| connect_first(p)),
        },
        AuthMethod::EntraInteractive { .. } | AuthMethod::EntraDeviceCode { .. } => {
            if !inner.rules.read().entra_ready {
                return Err(connect_first(p));
            }
            // an expired token to start from: the refresher renews it silently, or fails
            let expired = ResolvedCredentials::EntraToken { token: Secret::default(), expires_at: Some(chrono::DateTime::UNIX_EPOCH) };
            crate::ops::cred_refresher(inner.resolver.clone())(p.clone(), a.creds.clone().unwrap_or(expired)).await.map_err(|_| connect_first(p))
        }
        AuthMethod::AzureCli { .. } | AuthMethod::EntraServicePrincipal { .. } | AuthMethod::ManagedIdentity { .. } => {
            inner.resolver.resolve(p, &cobalt_auth::HeadlessPrompter::new()).await.map_err(|e| format!("Sign-in failed: {e}"))
        }
    }
}

/// The profile as an agent's session uses it.
pub(crate) fn session_profile(p: &ConnectionProfile, database: Option<&str>) -> ConnectionProfile {
    let mut p = p.clone();
    p.options.application_name = SESSION_NAME.into();
    p.options.agent_session = true;
    if p.is_file() {
        p.options.read_only = true;
        p.options.create_if_missing = false;
    } else if let Some(d) = database {
        p.database = Some(d.into());
    }
    p
}

/// A session for `database`: the one there is, or a new one.
async fn session(inner: &Inner, a: &Allowed, database: Option<&str>, had: Option<Live>) -> Result<Live, String> {
    if let Some(mut l) = had {
        if l.database.as_deref() == database && l.conn.is_usable() && !l.conn.needs_reconnect() {
            if l.last_used.elapsed() < PING_AFTER {
                return Ok(l);
            }
            if matches!(tokio::time::timeout(SETTLE, l.conn.ping()).await, Ok(Ok(()))) {
                return Ok(l);
            }
        }
    }
    let p = session_profile(&a.profile, database);
    if p.options.ssh.as_ref().is_some_and(|s| s.host_key.is_none()) {
        return Err(connect_first(&p));
    }
    let creds = credentials(inner, a).await?;
    let conn = inner.driver.connect(&p, &creds, ConnectionRole::Query).await.map_err(|e| match e.hint() {
        Some(h) => format!("{e}\n{h}"),
        None => e.to_string(),
    })?;
    Ok(Live { conn, database: database.map(str::to_string), last_used: Instant::now() })
}

/// What a call does with its session. `stop` resolves when the call is no longer wanted.
pub(crate) type Work<T> = Box<dyn for<'a> FnOnce(&'a mut Live, &'a mut oneshot::Receiver<()>) -> futures_util::future::BoxFuture<'a, Result<T, String>> + Send>;

/// Run `work` in the agent's session on this connection. It runs in a task of its own, so that a
/// call that is dropped still stops its query and leaves the session as it should be.
pub(crate) async fn with_session<T: Send + 'static>(inner: &Arc<Inner>, a: Allowed, database: Option<String>, work: Work<T>) -> Result<T, String> {
    let slot = Arc::clone(inner.sessions.lock().entry(a.profile.id).or_default());
    let (_wanted, mut stop) = oneshot::channel::<()>();
    let inner = Arc::clone(inner);
    let task = tokio::spawn(async move {
        let stopped = || "Stopped.".to_string();
        let mut live = tokio::select! {
            l = slot.lock() => l,
            _ = &mut stop => return Err(stopped()),
        };
        let had = live.take();
        let mut l = tokio::select! {
            l = session(&inner, &a, database.as_deref(), had) => l?,
            _ = &mut stop => return Err(stopped()),
        };
        let r = work(&mut l, &mut stop).await;
        l.last_used = Instant::now();
        // a DuckDB file opens once, so the user couldn't write to it while an agent holds it
        if l.conn.is_usable() && a.profile.engine != EngineFamily::DuckDb {
            *live = Some(l);
        }
        r
    });
    // `_wanted` is dropped with this future, and tells the task
    task.await.unwrap_or_else(|e| Err(format!("Cobalt failed: {e}")))
}

pub(crate) struct Limits {
    pub rows: usize,
    pub chars: usize,
    pub cell_chars: usize,
    pub timeout: Duration,
}

/// Rows for an agent, up to its limits.
pub(crate) struct Rows {
    /// Each row as a JSON array.
    pub rows: Vec<String>,
    /// Which limit cut them, for the agent.
    pub cut: Option<String>,
    /// Whether a cell was cut.
    pub cells_cut: bool,
    /// Characters so far.
    pub size: usize,
    max_rows: usize,
    max_chars: usize,
    max_cell: usize,
    format: cobalt_results::CellFormatter,
}

impl Rows {
    pub fn new(l: &Limits) -> Self {
        let max_cell = l.cell_chars.max(1);
        Self { rows: vec![], cut: None, cells_cut: false, size: 0, max_rows: l.rows, max_chars: l.chars, max_cell, format: cobalt_results::CellFormatter::default().with_max_chars(max_cell).with_bit_as_number(false) }
    }

    /// Take the rows of `batch`. False once a limit is reached.
    pub fn push(&mut self, batch: &arrow::array::RecordBatch, columns: &[ColumnInfo]) -> bool {
        let cols: Vec<_> = batch.columns().iter().zip(columns).map(|(a, c)| (a, self.format.format_column(a, c))).collect();
        for r in 0..batch.num_rows() {
            if self.rows.len() == self.max_rows {
                self.cut = Some(format!("Only the first {} rows.", self.max_rows));
                return false;
            }
            let mut cells = Vec::with_capacity(cols.len());
            for (a, texts) in &cols {
                let text = &texts[r];
                self.cells_cut |= text.ends_with('…') && text.len() > self.max_cell;
                cells.push(json_cell(text, a.is_null(r), a.data_type()));
            }
            let row = Value::Array(cells).to_string();
            self.size += row.len() + 2;
            if self.size > self.max_chars {
                self.cut = Some(match self.rows.len() {
                    0 => format!("The first row alone is over the limit of {} characters. Select fewer columns.", self.max_chars),
                    n => format!("Only the first {n} rows: more would pass the limit of {} characters.", self.max_chars),
                });
                return false;
            }
            self.rows.push(row);
        }
        true
    }
}

/// What a query returned.
pub(crate) struct Answer {
    pub columns: Vec<ColumnInfo>,
    pub rows: Rows,
    pub messages: Vec<ServerMessage>,
}

/// A value as JSON: numbers that JSON holds exactly as numbers, everything else as text.
fn json_cell(text: &str, null: bool, t: &DataType) -> Value {
    if null {
        return Value::Null;
    }
    match t {
        DataType::Boolean => Value::Bool(text == "true"),
        t if t.is_integer() || matches!(t, DataType::Float16 | DataType::Float32 | DataType::Float64) => serde_json::from_str::<serde_json::Number>(text).map(Value::Number).unwrap_or_else(|_| Value::String(text.into())),
        _ => Value::String(text.into()),
    }
}

/// Run one statement and collect what it returns, up to `limits`.
async fn collect(conn: &mut dyn Connection, sql: &str, opts: &ExecOptions, limits: &Limits, stop: &mut oneshot::Receiver<()>) -> Result<Answer, String> {
    let cancel = conn.cancel_handle();
    cancel.reset();
    let mut out = Answer { columns: vec![], rows: Rows::new(limits), messages: vec![] };
    let mut sets = 0;
    let mut error: Option<String> = None;
    let deadline = tokio::time::Instant::now() + limits.timeout;
    let timed_out = || format!("Stopped after {} seconds, the limit in Settings > Agents. Ask for less, or propose the script.", limits.timeout.as_secs());
    let mut stream = tokio::select! {
        s = conn.execute(sql, opts) => s.map_err(|e| e.to_string())?,
        _ = tokio::time::sleep_until(deadline) => {
            cancel.cancel();
            return Err(timed_out());
        }
        _ = &mut *stop => {
            cancel.cancel();
            return Err("Stopped.".into());
        }
    };
    loop {
        let item = tokio::select! {
            i = stream.next() => i,
            _ = tokio::time::sleep_until(deadline) => {
                error = Some(timed_out());
                break;
            }
            _ = &mut *stop => {
                error = Some("Stopped.".into());
                break;
            }
        };
        match item {
            None => return finish(out, None),
            Some(StreamItem::ResultSetStart { columns }) => {
                sets += 1;
                if sets == 1 {
                    out.columns = columns;
                }
            }
            Some(StreamItem::Rows(batch)) if sets == 1 => {
                if !out.rows.push(&batch, &out.columns) {
                    break;
                }
            }
            Some(StreamItem::Message(m)) => out.messages.push(m),
            Some(StreamItem::Done { error, .. }) => return finish(out, error.map(|m| m.headline().map(|h| format!("{h}\n{}", m.message)).unwrap_or(m.message))),
            Some(_) => {}
        }
    }
    // enough: stop the server, and read to the end so that the session can go on
    cancel.cancel();
    let _ = tokio::time::timeout(SETTLE, async { while stream.next().await.is_some_and(|i| !matches!(i, StreamItem::Done { .. })) {} }).await;
    match error {
        Some(e) => Err(e),
        None => Ok(out),
    }
}

fn finish(mut out: Answer, error: Option<String>) -> Result<Answer, String> {
    if let Some(m) = out.messages.iter().find(|m| m.is_error) {
        return Err(error.unwrap_or_else(|| m.message.clone()));
    }
    // "Changed database context" and the like say nothing about the query
    out.messages.retain(|m| !matches!(m.number, 5701 | 5703 | 15806 | 24528));
    error.map_or(Ok(out), Err)
}

/// Run a statement that must do what it says, or the session is no longer good for anything.
async fn barrier(live: &mut Live, sql: &str) -> Result<(), String> {
    let limits = Limits { rows: 1, chars: 1000, cell_chars: 100, timeout: Duration::from_secs(10) };
    let (_keep, mut never) = oneshot::channel();
    collect(live.conn.as_mut(), sql, &ExecOptions::default(), &limits, &mut never).await.map(|_| ())
}

/// Run a query that [`cobalt_sql::readonly::agent_may_run`] passed, behind the engine's barrier: a
/// transaction that only reads or that is undone. A file is already open read-only.
pub(crate) async fn read(live: &mut Live, sql: &str, plan: PlanMode, limits: &Limits, stop: &mut oneshot::Receiver<()>) -> Result<Answer, String> {
    let engine = live.conn.engine().kind;
    let (before, after) = match engine {
        EngineKind::Sqlite | EngineKind::DuckDb => (None, None),
        // no transactions; the session's requests are marked read-only, which the cluster enforces
        EngineKind::Kusto => (None, None),
        EngineKind::Postgres => (Some("BEGIN READ ONLY"), Some("ROLLBACK")),
        // showplan compiles the query and runs nothing
        _ if plan == PlanMode::Estimated => (None, None),
        _ => (Some("BEGIN TRANSACTION"), Some("IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION")),
    };
    if let Some(b) = before {
        if let Err(e) = barrier(live, b).await {
            let _ = live.conn.close().await;
            return Err(e);
        }
    }
    let opts = ExecOptions { row_cap: 0, plan, batch_rows: 256, ..Default::default() };
    let r = collect(live.conn.as_mut(), sql, &opts, limits, stop).await;
    if let Some(a) = after {
        // without it the next query would run in this one's transaction
        if !live.conn.is_usable() || barrier(live, a).await.is_err() {
            let _ = live.conn.close().await;
        }
    }
    r
}

/// Run a catalog call with the time limit. It can't be stopped halfway, so the session ends then.
pub(crate) async fn catalog<T>(live: &mut Live, limit: Duration, stop: &mut oneshot::Receiver<()>, f: impl for<'a> FnOnce(&'a mut dyn Connection) -> futures_util::future::BoxFuture<'a, Result<T, DriverError>>) -> Result<T, String> {
    let r = tokio::select! {
        r = f(live.conn.as_mut()) => return r.map_err(|e| e.to_string()),
        _ = tokio::time::sleep(limit) => Err(format!("Stopped after {} seconds.", limit.as_secs())),
        _ = stop => Err("Stopped.".into()),
    };
    let _ = tokio::time::timeout(SETTLE, live.conn.close()).await;
    r
}
