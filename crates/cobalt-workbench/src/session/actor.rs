//! Per-tab and per-profile connection actors.

use super::{Event, MetadataRequest, MetadataResponse, RunSink, Shared, SinkMsg};
use cobalt_core::*;
use cobalt_driver::{split_batches, Connection, DriverError, StreamItem};
use cobalt_results::{ResultSet, RunState};
use futures_util::StreamExt;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// A connection idle for longer than this gets a `SELECT 1` before its next command, so one the
/// server (or a NAT) dropped while the app sat open is replaced before the user's batch goes out.
/// `COBALT_IDLE_PING_SECS` overrides it (dev).
const IDLE_PING_AFTER: Duration = Duration::from_secs(60);
/// A ping that does not answer within this is a dead connection (a black-holed socket otherwise
/// waits out the whole TCP retransmission budget).
const PING_TIMEOUT: Duration = Duration::from_secs(10);

fn idle_ping_after() -> Duration {
    std::env::var("COBALT_IDLE_PING_SECS").ok().and_then(|v| v.parse().ok()).map(Duration::from_secs).unwrap_or(IDLE_PING_AFTER)
}

pub enum TabMsg {
    Run { run: RunId, script: String, opts: ExecOptions, start_line: u32, sink: Option<RunSink>, reconnect: bool },
    Cancel,
    #[cfg(feature = "agent")]
    SimulateLost,
    Import { table: String, create_sql: Option<String>, columns: Vec<ColumnInfo>, rx: std::sync::mpsc::Receiver<std::result::Result<arrow::array::RecordBatch, String>>, cancel: Arc<std::sync::atomic::AtomicBool> },
    FetchMore { rows: Option<u64> },
    ChangeDatabase { database: String },
    Close,
}

pub enum MetaMsg {
    Request { req: RequestId, kind: MetadataRequest },
    Close,
}

async fn open(shared: &Shared, profile: &ConnectionProfile, creds: &ResolvedCredentials, database: Option<&str>, role: ConnectionRole) -> Result<Box<dyn Connection>, DriverError> {
    let mut p = profile.clone();
    if let Some(db) = database {
        p.database = Some(db.to_string());
    }
    let step = diag::step("connect");
    step.word("engine", p.engine.label()).word("for", if role == ConnectionRole::Query { "a tab" } else { "browsing" });
    let r = shared.driver.connect(&p, creds, role).await;
    if let Err(e) = &r {
        let (kind, code) = e.kind();
        step.fails(kind, code);
    }
    r
}

enum Live {
    Same,
    Reconnected { idle: Duration },
    /// Dead, and the caller asked not to replace it.
    Closed { idle: Duration },
}

/// Make sure `conn` is alive before a command. A connection idle past [`IDLE_PING_AFTER`] is
/// pinged; a dead one (failed ping, poisoned by an earlier transport error, or `force_dead`) is
/// replaced in place: credentials refreshed silently when they are an expired token, then a new
/// session to the same database. `Err` = could not reconnect; the caller must give the tab up.
async fn ensure_live(
    shared: &Shared,
    profile: &ConnectionProfile,
    creds: &mut ResolvedCredentials,
    conn: &mut Box<dyn Connection>,
    role: ConnectionRole,
    last_used: Instant,
    force_dead: bool,
    reconnect: bool,
) -> Result<Live, (String, Option<String>)> {
    let idle = last_used.elapsed();
    let mut dead = force_dead || !conn.is_usable();
    if !dead && idle >= idle_ping_after() {
        match tokio::time::timeout(PING_TIMEOUT, conn.ping()).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                tracing::info!(spid = ?conn.spid(), idle_secs = idle.as_secs(), "idle connection is dead ({e})");
                dead = true;
            }
            Err(_) => {
                tracing::info!(spid = ?conn.spid(), idle_secs = idle.as_secs(), "idle connection did not answer a ping");
                dead = true;
            }
        }
    }
    if !dead && conn.needs_reconnect() {
        // nothing is lost with it, so nobody needs to hear of it
        let database = conn.current_database().to_string();
        *creds = (shared.refresh)(profile.clone(), creds.clone()).await.map_err(|e| (e, None))?;
        *conn = open(shared, profile, creds, Some(&database), role).await.map_err(|e| (e.to_string(), e.hint().map(str::to_string)))?;
        return Ok(Live::Same);
    }
    if !dead {
        return Ok(Live::Same);
    }
    if !reconnect {
        return Ok(Live::Closed { idle });
    }
    let database = conn.current_database().to_string();
    // No `close()`: the socket is dead or mid-read; dropping it is the only thing that works.
    let fresh = (shared.refresh)(profile.clone(), creds.clone()).await.map_err(|e| (e, None))?;
    *creds = fresh;
    let db = (!database.is_empty()).then_some(database.as_str());
    let new = open(shared, profile, creds, db, role).await.map_err(|e| (e.to_string(), e.hint().map(str::to_string)))?;
    *conn = new;
    Ok(Live::Reconnected { idle })
}

pub async fn tab_actor(
    tab: TabId,
    profile: ConnectionProfile,
    creds: ResolvedCredentials,
    database: Option<String>,
    mut rx: mpsc::UnboundedReceiver<TabMsg>,
    shared: Shared,
) {
    let mut creds = creds;
    // what the tab asks for while it connects waits; a close doesn't
    let mut held = std::collections::VecDeque::new();
    let opened = {
        let opening = open(&shared, &profile, &creds, database.as_deref(), ConnectionRole::Query);
        tokio::pin!(opening);
        loop {
            tokio::select! {
                r = &mut opening => break r,
                m = rx.recv() => match m {
                    // the tab may be connecting again by now, so it hears nothing from this one
                    None | Some(TabMsg::Close) => return,
                    Some(m) => held.push_back(m),
                },
            }
        }
    };
    let mut conn = match opened {
        Ok(c) => c,
        Err(e) => {
            shared.emit(Event::ConnectFailed { tab, error: e.to_string(), hint: e.hint().map(str::to_string), database });
            return;
        }
    };
    shared.emit(Event::Connected { tab, engine: conn.engine().clone(), spid: conn.spid(), database: conn.current_database().to_string() });
    let mut last_used = Instant::now();
    let mut force_dead = false;

    loop {
        let msg = match held.pop_front() {
            Some(m) => m,
            None => match rx.recv().await {
                Some(m) => m,
                None => break,
            },
        };
        let needs_conn = matches!(msg, TabMsg::Run { .. } | TabMsg::Import { .. } | TabMsg::ChangeDatabase { .. });
        if needs_conn {
            let reconnect = !matches!(msg, TabMsg::Run { reconnect: false, .. });
            match ensure_live(&shared, &profile, &mut creds, &mut conn, ConnectionRole::Query, last_used, std::mem::take(&mut force_dead), reconnect).await {
                Ok(Live::Same) => {}
                Ok(Live::Reconnected { idle }) => {
                    shared.emit(Event::Reconnected { tab, engine: conn.engine().clone(), spid: conn.spid(), database: conn.current_database().to_string(), idle });
                }
                Ok(Live::Closed { idle }) => {
                    shared.emit(Event::SessionClosed { tab, idle });
                    return;
                }
                Err((error, hint)) => {
                    let rerun = matches!(msg, TabMsg::Run { .. });
                    shared.emit(Event::ConnectionLost { tab, error, hint, idle: last_used.elapsed(), rerun });
                    return;
                }
            }
        }
        match msg {
            TabMsg::Close => break,
            #[cfg(feature = "agent")]
            TabMsg::SimulateLost => force_dead = true,
            TabMsg::ChangeDatabase { database } => match conn.change_database(&database).await {
                Ok(()) => shared.emit(Event::DatabaseChanged { tab, database: conn.current_database().to_string() }),
                Err(e) => shared.emit(Event::DatabaseChangeFailed { tab, error: e.to_string() }),
            },
            TabMsg::Cancel | TabMsg::FetchMore { .. } => { /* nothing running */ }
            TabMsg::Import { table, create_sql, columns, rx, cancel } => {
                let lost = run_import(tab, &table, create_sql.as_deref(), &columns, rx, cancel, &mut *conn, &shared).await;
                if lost {
                    break;
                }
            }
            TabMsg::Run { run, script, opts, start_line, sink, .. } => {
                let before = conn.current_database().to_string();
                let lost = run_script(tab, run, &script, &opts, start_line, sink, &mut *conn, &mut rx, &shared).await;
                if lost {
                    break;
                }
                // a `USE` inside the script moved the session; tell the tab
                let after = conn.current_database().to_string();
                if after != before {
                    shared.emit(Event::DatabaseChanged { tab, database: after });
                }
            }
        }
        // a transport failure mid-command poisons the session: say so now, not at the next run
        if !conn.is_usable() {
            tracing::info!(spid = ?conn.spid(), "connection unusable after the command; closing the tab's session");
            break;
        }
        last_used = Instant::now();
    }
    let _ = conn.close().await;
    shared.emit(Event::Disconnected { tab });
}

/// Run one statement and drain its response; a server error becomes `Err`.
pub(crate) async fn run_simple(conn: &mut dyn Connection, sql: &str) -> Result<(), DriverError> {
    let mut stream = conn.execute(sql, &ExecOptions::default()).await?;
    let mut err: Option<ServerMessage> = None;
    while let Some(item) = stream.next().await {
        if let StreamItem::Done { error: Some(e), .. } = item {
            err = Some(e);
        }
    }
    match err {
        Some(e) => Err(DriverError::Server(e)),
        None => Ok(()),
    }
}

/// Import Data: optional CREATE TABLE, then BEGIN TRAN → bulk insert → COMMIT (ROLLBACK on any
/// failure or cancel). Kusto has no transactions, and says itself what a load that stops left.
/// Returns true if the connection is unusable afterwards.
async fn run_import(
    tab: TabId,
    table: &str,
    create_sql: Option<&str>,
    columns: &[ColumnInfo],
    rx: std::sync::mpsc::Receiver<std::result::Result<arrow::array::RecordBatch, String>>,
    cancel: Arc<std::sync::atomic::AtomicBool>,
    conn: &mut dyn Connection,
    shared: &Shared,
) -> bool {
    use std::sync::atomic::Ordering;
    shared.emit(Event::ImportStarted { tab });
    let started = Instant::now();
    let mut lost = false;
    let result: Result<u64, String> = async {
        if let Some(sql) = create_sql {
            run_simple(conn, sql).await.map_err(|e| format!("CREATE TABLE failed: {e}"))?;
        }
        let transaction = conn.engine().kind != cobalt_core::EngineKind::Kusto;
        if transaction {
            run_simple(conn, "BEGIN TRANSACTION").await.map_err(|e| e.to_string())?;
        }
        let mut last = Instant::now();
        let emit = shared.clone();
        let mut progress = move |rows: u64| -> bool {
            if last.elapsed().as_millis() >= 200 {
                emit.emit(Event::ImportProgress { tab, rows });
                last = Instant::now();
            }
            !cancel.load(Ordering::Relaxed)
        };
        let loaded = conn.bulk_insert(table, columns, rx, &mut progress).await;
        match loaded {
            Ok(n) if !transaction => Ok(n),
            Ok(n) => {
                run_simple(conn, "COMMIT TRANSACTION").await.map_err(|e| format!("COMMIT failed: {e}"))?;
                Ok(n)
            }
            Err(e) => {
                if matches!(e, DriverError::Disconnected(_)) {
                    lost = true;
                } else if transaction {
                    let rollback = match conn.engine().kind {
                        cobalt_core::EngineKind::Sqlite | cobalt_core::EngineKind::DuckDb | cobalt_core::EngineKind::Postgres => "ROLLBACK",
                        _ => "IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION",
                    };
                    if let Err(rb) = run_simple(conn, rollback).await {
                        tracing::warn!(error = %rb, "rollback after failed import");
                    } else if create_sql.is_some() {
                        // the table was made for this file, and it is empty again
                        if let Err(d) = run_simple(conn, &format!("DROP TABLE {table}")).await {
                            tracing::warn!(error = %d, "dropping the table of a failed import");
                        }
                    }
                }
                Err(match e {
                    DriverError::Cancelled => "cancelled".to_string(),
                    other => other.to_string(),
                })
            }
        }
    }
    .await;
    shared.emit(Event::ImportDone { tab, result: result.map(|n| (n, started.elapsed())) });
    lost
}

/// Hand a message to the run-to-export sink, staying responsive to Cancel/Close while the writer
/// is busy. `false` means the export side is gone or the user cancelled: abort the query.
async fn sink_push(sink: &RunSink, msg: SinkMsg, rx: &mut mpsc::UnboundedReceiver<TabMsg>) -> bool {
    use std::sync::mpsc::TrySendError;
    let mut msg = msg;
    loop {
        match sink.tx.try_send(msg) {
            Ok(()) => return true,
            Err(TrySendError::Disconnected(_)) => return false,
            Err(TrySendError::Full(m)) => {
                msg = m;
                // the writer is busy: wait a moment, but let Cancel/Close through
                tokio::select! {
                    biased;
                    m = rx.recv() => match m {
                        Some(TabMsg::Cancel) | Some(TabMsg::Close) | None => return false,
                        _ => continue,
                    },
                    _ = tokio::time::sleep(std::time::Duration::from_millis(5)) => continue,
                }
            }
        }
    }
}

/// Runs every batch of `script`. Returns true if the connection is unusable afterwards.
async fn run_script(
    tab: TabId,
    run: RunId,
    script: &str,
    opts: &ExecOptions,
    start_line: u32,
    sink: Option<RunSink>,
    conn: &mut dyn Connection,
    rx: &mut mpsc::UnboundedReceiver<TabMsg>,
    shared: &Shared,
) -> bool {
    let batches = split_batches(script);
    let step = diag::step("query");
    step.word("engine", conn.engine().kind.label()).n("batches", batches.len());
    if sink.is_some() {
        step.word("to", "a file");
    }
    let mut first_row = None;
    let started = Instant::now();
    shared.emit(Event::RunStarted { tab, run, batches: batches.len() });
    let mut total_rows = 0u64;
    let mut cancelled = false;
    let mut failed = false;
    let mut rs_index = 0usize;
    let cancel = conn.cancel_handle();
    cancel.reset();

    'batches: for (bi, batch) in batches.iter().enumerate() {
        let batch_line = start_line + batch.start_line - 1;
        let text_line = start_line + batch.text_line - 1;
        shared.emit(Event::BatchStarted { tab, run, batch: bi, start_line: batch_line });
        let batch_started = Instant::now();
        let mut stream = match conn.execute(&batch.sql, opts).await {
            Ok(s) => s,
            Err(DriverError::Server(m)) => {
                shared.emit(Event::Message { tab, run, message: m.clone(), batch_start_line: text_line });
                shared.emit(Event::BatchDone { tab, run, batch: bi, error: Some(m), elapsed: batch_started.elapsed() });
                failed = true;
                if opts.continue_after_error {
                    continue;
                }
                break;
            }
            Err(e) => {
                let m = ServerMessage::error(0, e.to_string(), 0);
                shared.emit(Event::Message { tab, run, message: m.clone(), batch_start_line: text_line });
                shared.emit(Event::BatchDone { tab, run, batch: bi, error: Some(m), elapsed: batch_started.elapsed() });
                shared.emit(Event::RunDone { tab, run, cancelled: false, failed: true, elapsed: started.elapsed(), total_rows });
                return matches!(e, DriverError::Disconnected(_));
            }
        };

        let mut current: Option<Arc<ResultSet>> = None;
        let mut rows_in_set = 0u64;
        // run-to-export never pauses at the row cap: the file gets everything
        let mut cap = if sink.is_some() || opts.row_cap == 0 { u64::MAX } else { opts.row_cap };
        let mut batch_error: Option<ServerMessage> = None;
        let mut last_repaint = Instant::now();
        // rows received past the cap, appended when the user asks for more
        let mut held: Option<arrow::array::RecordBatch> = None;

        loop {
            let item = tokio::select! {
                biased;
                msg = rx.recv() => {
                    match msg {
                        Some(TabMsg::Cancel) | Some(TabMsg::Close) | None => {
                            cancel.cancel();
                            cancelled = true;
                            // Keep draining until the driver acknowledges with Done. If we were
                            // paused at the row cap the stream arm is disabled by the cap guard,
                            // so lift the cap (dropping the held remainder) or we would never
                            // poll the driver again and the run would hang in "Cancelling…".
                            held = None;
                            cap = u64::MAX;
                            continue;
                        }
                        Some(TabMsg::FetchMore { rows }) => {
                            cap = rows.map(|r| rows_in_set + r).unwrap_or(u64::MAX);
                            if let Some(rs) = &current {
                                rs.set_state(RunState::Streaming);
                                if let Some(h) = held.take() {
                                    let n = h.num_rows() as u64;
                                    let take = n.min(cap - rows_in_set);
                                    if take < n {
                                        held = Some(h.slice(take as usize, (n - take) as usize));
                                    }
                                    if take > 0 {
                                        let _ = rs.append(h.slice(0, take as usize));
                                        rows_in_set += take;
                                        total_rows += take;
                                    }
                                    if rows_in_set >= cap {
                                        rs.set_state(RunState::Paused);
                                        shared.emit(Event::Paused { tab, run, index: rs.index });
                                    }
                                }
                            }
                            continue;
                        }
                        Some(_) => continue, // ignore other messages while running
                    }
                }
                item = stream.next(), if rows_in_set < cap || current.is_none() => item,
            };
            let Some(item) = item else { break };
            match item {
                StreamItem::ResultSetStart { columns } => {
                    let rs = ResultSet::new(rs_index, columns, shared.budget.clone(), shared.spill_dir.clone());
                    rows_in_set = 0;
                    cap = if sink.is_some() || opts.row_cap == 0 { u64::MAX } else { opts.row_cap };
                    shared.emit(Event::ResultSetStarted { tab, run, rs: rs.clone() });
                    if let Some(s) = &sink {
                        if !sink_push(s, SinkMsg::SetStart { index: rs.index, columns: rs.columns.clone(), schema: rs.schema.clone() }, rx).await && !cancelled {
                            cancel.cancel();
                            cancelled = true;
                        }
                    }
                    current = Some(rs);
                }
                StreamItem::Rows(batch) => {
                    if cancelled {
                        continue; // rows still in flight after an attention signal are discarded
                    }
                    if let Some(rs) = &current {
                        let mut batch = batch;
                        let mut n = batch.num_rows() as u64;
                        if let Some(s) = &sink {
                            // run-to-export: the sink gets every row; the grid keeps a preview
                            if !sink_push(s, SinkMsg::Batch(batch.clone()), rx).await {
                                cancel.cancel();
                                cancelled = true;
                                continue;
                            }
                            let room = s.preview_rows.saturating_sub(rows_in_set);
                            if room > 0 {
                                let take = room.min(n) as usize;
                                if let Err(e) = rs.append(batch.slice(0, take)) {
                                    tracing::error!(error = %e, "preview append failed");
                                }
                            }
                            rows_in_set += n;
                            total_rows += n;
                            if last_repaint.elapsed().as_millis() >= 33 {
                                (shared.repaint)();
                                last_repaint = Instant::now();
                            }
                            continue;
                        }
                        if rows_in_set + n > cap {
                            let take = cap.saturating_sub(rows_in_set);
                            held = Some(batch.slice(take as usize, (n - take) as usize));
                            batch = batch.slice(0, take as usize);
                            n = take;
                        }
                        if n > 0 {
                            if let Err(e) = rs.append(batch) {
                                tracing::error!(error = %e, "append failed");
                            }
                        }
                        rows_in_set += n;
                        total_rows += n;
                        first_row.get_or_insert_with(|| started.elapsed());
                        if rows_in_set >= cap {
                            rs.set_state(RunState::Paused);
                            shared.emit(Event::Paused { tab, run, index: rs.index });
                        } else if last_repaint.elapsed().as_millis() >= 33 {
                            (shared.repaint)();
                            last_repaint = Instant::now();
                        }
                    }
                }
                StreamItem::ResultSetEnd { rows } => {
                    if let (Some(s), Some(_)) = (&sink, &current) {
                        if !sink_push(s, if cancelled { SinkMsg::Failed("cancelled".into()) } else { SinkMsg::SetEnd }, rx).await && !cancelled {
                            cancel.cancel();
                            cancelled = true;
                        }
                    }
                    if let Some(h) = held.take() {
                        // the server finished while we were capped: keep the remainder appended so nothing is lost
                        if let Some(rs) = &current {
                            let n = h.num_rows() as u64;
                            let _ = rs.append(h);
                            rows_in_set += n;
                            total_rows += n;
                        }
                    }
                    if let Some(rs) = current.take() {
                        rs.set_state(RunState::Complete);
                        // after a cancel the server's count includes rows we discarded; report what is shown
                        let rows = if cancelled { rows_in_set } else { rows.max(rows_in_set) };
                        shared.emit(Event::ResultSetDone { tab, run, index: rs.index, rows });
                        rs_index += 1;
                    }
                }
                StreamItem::RowsAffected(n) => shared.emit(Event::RowsAffected { tab, run, rows: n }),
                StreamItem::Message(m) => shared.emit(Event::Message { tab, run, message: m, batch_start_line: text_line }),
                StreamItem::Done { error, cancelled: c } => {
                    if let Some(rs) = current.take() {
                        if let Some(s) = &sink {
                            // the set ended without a clean ResultSetEnd: the writer must discard it
                            let why = if c || cancelled { "cancelled".to_string() } else { error.as_ref().map(|e| e.message.clone()).unwrap_or_else(|| "the query ended unexpectedly".into()) };
                            let _ = sink_push(s, SinkMsg::Failed(why), rx).await;
                        }
                        rs.set_state(if c { RunState::Cancelled } else if error.is_some() { RunState::Error { message: error.as_ref().map(|e| e.message.clone()).unwrap_or_default() } } else { RunState::Complete });
                        shared.emit(Event::ResultSetDone { tab, run, index: rs.index, rows: rows_in_set });
                        rs_index += 1;
                    }
                    if c {
                        cancelled = true;
                    }
                    // the driver already emitted the error in-stream as a Message; only record it here
                    batch_error = error;
                    break;
                }
            }
        }
        drop(stream);
        let had_error = batch_error.is_some();
        if let Some(e) = &batch_error {
            step.fails("server error", Some(e.number as i64));
        }
        shared.emit(Event::BatchDone { tab, run, batch: bi, error: batch_error, elapsed: batch_started.elapsed() });
        if cancelled {
            break 'batches;
        }
        if had_error {
            failed = true;
            if !opts.continue_after_error {
                break 'batches;
            }
        }
    }
    if let Some(s) = &sink {
        let end = if cancelled { SinkMsg::Failed("cancelled".into()) } else if failed { SinkMsg::Failed("the query failed".into()) } else { SinkMsg::RunEnd };
        let _ = sink_push(s, end, rx).await;
    }
    step.n("results", rs_index).n("rows", total_rows);
    if let Some(t) = first_row {
        step.took("first rows after", t);
    }
    if cancelled {
        step.fails("cancelled", None);
    }
    shared.emit(Event::RunDone { tab, run, cancelled, failed, elapsed: started.elapsed(), total_rows });
    false
}

/// The per-profile metadata session. Opens lazily, pings after an idle stretch, and when the
/// connection turns out dead (idle drop, transport failure) reopens it once — with silently
/// refreshed credentials — and retries the request, so the object explorer and the database list
/// recover on their own after the app sat open for hours.
pub async fn meta_actor(profile: ConnectionProfile, creds: ResolvedCredentials, mut rx: mpsc::UnboundedReceiver<MetaMsg>, shared: Shared) {
    let mut creds = creds;
    let mut conn: Option<Box<dyn Connection>> = None;
    // where a session reaches one database only, a session on the last other one that was asked about
    let mut other: Option<Box<dyn Connection>> = None;
    let mut last_used = Instant::now();
    while let Some(msg) = rx.recv().await {
        match msg {
            MetaMsg::Close => break,
            MetaMsg::Request { req, kind } => {
                let mut reopened = false;
                let result: Result<MetadataResponse, String> = loop {
                    if conn.as_ref().map(|c| !c.is_usable() || c.needs_reconnect()).unwrap_or(false) {
                        conn = None;
                    }
                    if let Some(c) = conn.as_mut() {
                        if last_used.elapsed() >= idle_ping_after() {
                            let alive = matches!(tokio::time::timeout(PING_TIMEOUT, c.ping()).await, Ok(Ok(())));
                            if !alive {
                                tracing::info!(profile = %profile.id, "idle metadata connection is dead; reopening");
                                conn = None;
                            }
                        }
                    }
                    if conn.is_none() {
                        match (shared.refresh)(profile.clone(), creds.clone()).await {
                            Ok(c) => creds = c,
                            Err(e) => break Err(e),
                        }
                        match open(&shared, &profile, &creds, None, ConnectionRole::Metadata).await {
                            Ok(c) => {
                                conn = Some(c);
                                last_used = Instant::now();
                            }
                            Err(e) => {
                                let hint = e.hint().map(|h| format!(" ({h})")).unwrap_or_default();
                                break Err(format!("{e}{hint}"));
                            }
                        }
                    }
                    let mut c = conn.as_mut().unwrap();
                    let elsewhere = kind.database().filter(|db| !db.is_empty() && c.engine().kind.one_database_per_session() && !db.eq_ignore_ascii_case(c.current_database()));
                    if let Some(db) = elsewhere {
                        let ready = other.as_ref().is_some_and(|o| o.is_usable() && !o.needs_reconnect() && o.current_database().eq_ignore_ascii_case(db) && last_used.elapsed() < idle_ping_after());
                        if !ready {
                            other = None;
                            match open(&shared, &profile, &creds, Some(db), ConnectionRole::Metadata).await {
                                Ok(o) => other = Some(o),
                                Err(e) => break Err(e.to_string()),
                            }
                        }
                        c = other.as_mut().unwrap();
                    }
                    let step = diag::step("browse");
                    step.word("what", kind.what()).word("engine", c.engine().kind.label());
                    let served = serve(c.as_mut(), kind.clone()).await;
                    match &served {
                        Ok(r) => {
                            if let Some((name, n)) = r.size() {
                                step.n(name, n);
                            }
                        }
                        Err(e) => {
                            let (kind, code) = e.kind();
                            step.fails(kind, code);
                        }
                    }
                    drop(step);
                    match served {
                        Err(DriverError::Disconnected(why)) if !reopened => {
                            tracing::info!(profile = %profile.id, "metadata connection lost ({why}); reopening once");
                            reopened = true;
                            conn = None;
                            other = None;
                        }
                        r => break r.map_err(|e| e.to_string()),
                    }
                };
                last_used = Instant::now();
                let lost = conn.as_ref().map(|c| !c.is_usable()).unwrap_or(true);
                shared.emit(Event::Metadata { req, profile: profile.id, result });
                if lost {
                    break;
                }
            }
        }
    }
    for mut c in conn.into_iter().chain(other) {
        let _ = c.close().await;
    }
}

async fn serve(conn: &mut dyn Connection, kind: MetadataRequest) -> Result<MetadataResponse, DriverError> {
    Ok(match kind {
        MetadataRequest::Probe => MetadataResponse::Probe(conn.engine().clone()),
        MetadataRequest::ListDatabases => MetadataResponse::Databases(conn.list_databases().await?),
        MetadataRequest::ListObjects { database } => MetadataResponse::Objects(conn.list_objects(&database).await?),
        MetadataRequest::ListColumns { obj } => MetadataResponse::Columns(conn.list_columns(&obj).await?),
        MetadataRequest::ListParameters { obj } => MetadataResponse::Parameters(conn.list_parameters(&obj).await?),
        MetadataRequest::ListIndexes { obj } => MetadataResponse::Indexes(conn.list_indexes(&obj).await?),
        MetadataRequest::ListKeys { obj } => MetadataResponse::Keys(conn.list_keys(&obj).await?),
        MetadataRequest::LoadCatalog { database, foreign_keys } => MetadataResponse::Catalog(conn.load_catalog(&database, foreign_keys).await?),
        MetadataRequest::Script { obj, kind } => MetadataResponse::Script(conn.script(&obj, kind).await?),
        MetadataRequest::TableStats { obj } => MetadataResponse::TableStats(conn.table_stats(&obj).await?),
        MetadataRequest::DistinctValues { obj, column, limit } => MetadataResponse::Values(conn.distinct_values(&obj, &column, limit).await?),
        MetadataRequest::SampleValues { obj, column, names, limit, scan } => {
            let named = match &names {
                Some(n) => match conn.sample_named_values(&obj, &column, n, limit, scan).await {
                    Ok(v) => Some(v),
                    // the other table may be out of reach (permissions): the values alone, then
                    Err(e) => {
                        tracing::debug!(error = %e, column, "no names for the column's values");
                        None
                    }
                },
                None => None,
            };
            MetadataResponse::NamedValues(match named {
                Some(v) => v,
                None => conn.sample_values(&obj, &column, limit, scan).await?.into_iter().map(|v| (v, None)).collect(),
            })
        }
        MetadataRequest::TableLinks { obj } => {
            let outgoing = conn.list_keys(&obj).await?.into_iter().filter(|k| k.kind == KeyKind::ForeignKey).collect();
            let incoming = conn.list_referencing(&obj).await.unwrap_or_default();
            MetadataResponse::Links { outgoing, incoming }
        }
        MetadataRequest::StoredPlans { database, ids } => MetadataResponse::StoredPlans(conn.stored_plans(&database, &ids).await?),
        MetadataRequest::ReadSchema { database } => {
            let reading = conn.read_schema(&database).await?;
            MetadataResponse::Schema { engine: conn.engine().clone(), reading: Box::new(reading) }
        }
    })
}
