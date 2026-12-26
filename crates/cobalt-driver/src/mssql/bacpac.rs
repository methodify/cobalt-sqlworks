//! Exports a database to a bacpac, and imports one into an empty database.

use super::native::{row_out, select, Load};
use super::{cell_string, schema, server_message_from_error, MssqlConnection};
use crate::bacpac::{lines, Exported, Failed, Imported, Progress, Tell};
use crate::{DriverError, Result};
use cobalt_bacpac::{Bacpac, Table, Writer, PART};
use cobalt_core::EngineKind;
use cobalt_schema::import::{reseed, stages, use_up};
use cobalt_schema::pack::{About, Platform};
use cobalt_schema::publish::Step;
use cobalt_schema::{Name, Reading, SequenceState, State};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tiberius::ReceivedToken;

/// How often progress is told.
const TELL: Duration = Duration::from_millis(150);
/// Rows go to the server in pieces of about this size.
const CHUNK: usize = 1 << 20;
/// One statement loads so much: the server keeps the log of a statement until it ends.
const STATEMENT: usize = 128 << 20;

fn platform(conn: &MssqlConnection) -> Result<Platform> {
    match conn.engine.kind {
        EngineKind::SqlServer | EngineKind::SqlEdge => Ok(Platform::SqlServer(conn.engine.major_version())),
        EngineKind::AzureSqlMi => Ok(Platform::SqlServer(16)),
        EngineKind::AzureSqlDb => Ok(Platform::AzureSql),
        EngineKind::FabricSqlDb => Ok(Platform::FabricSql),
        _ => Err(DriverError::Unsupported("a bacpac needs SQL Server, Azure SQL, or SQL database in Fabric")),
    }
}

fn broken(e: cobalt_bacpac::Error) -> DriverError {
    DriverError::Other(e.to_string())
}

impl MssqlConnection {
    /// Runs a batch that a cancel stops.
    async fn run_until_cancelled(&mut self, sql: &str) -> Result<()> {
        if self.cancel.is_requested() {
            return Err(DriverError::Cancelled);
        }
        let signal = self.cancel.clone();
        let done = tokio::select! {
            r = self.run_silent(sql) => Some(r),
            _ = signal.wait() => None,
        };
        match done {
            Some(r) => r,
            None => {
                self.cancel_in_flight().await?;
                Err(DriverError::Cancelled)
            }
        }
    }

    /// The first cell of each row, or of the columns after it: small answers only.
    async fn text_rows<const N: usize>(&mut self, sql: &str) -> Result<Vec<[String; N]>> {
        let rows = self.query_rows(sql).await?;
        Ok(rows.iter().map(|r| std::array::from_fn(|i| cell_string(r, i).unwrap_or_default())).collect())
    }
}

// ---------------------------------------------------------------------------------- export

pub(super) async fn export(conn: &mut MssqlConnection, to: &Path, version: &str, tell: Tell<'_>) -> Result<Exported> {
    conn.settle().await?;
    conn.cancel.arm();
    let platform = platform(conn)?;
    tell(Progress { doing: "Reading the schema", ..Default::default() });
    let started = conn.query_rows("SELECT CONVERT(varchar(40), SYSDATETIMEOFFSET(), 126)").await?.first().and_then(|r| cell_string(r, 0)).unwrap_or_default();
    let mut reading = schema::read(conn, "").await?;
    let tables: Vec<Table> = reading.schema.tables.iter().map(|t| Table::new(t, &reading.schema)).collect();
    if let Some(e) = tables.iter().find_map(|t| t.problem.as_ref().map(|p| format!("{}: {p}", t.name))) {
        return Err(DriverError::Other(format!("{e}. A bacpac has to have every table, so nothing was exported.")));
    }
    let mut notes = notes(conn, &reading).await?;
    reading.state = state(conn).await?;
    let counts = "SELECT SCHEMA_NAME(t.schema_id), t.name, CONVERT(varchar(30), SUM(p.rows)) FROM sys.tables t JOIN sys.partitions p ON p.object_id = t.object_id AND p.index_id IN (0, 1) GROUP BY t.schema_id, t.name";
    let of: u64 = conn.text_rows::<3>(counts).await?.iter().filter_map(|r| r[2].parse::<u64>().ok()).sum();

    let writer = Writer::create(to).map_err(|e| DriverError::Other(format!("{} could not be written: {e}", to.display())))?;
    let mut out = Out { writer, rows: 0, of, last: None, tell };
    let memory = |t: &&Table| reading.schema.table(&t.name.schema, &t.name.name).is_some_and(|x| x.memory.is_some());
    let snapshot = conn.text_rows::<1>("SELECT CONVERT(varchar(3), snapshot_isolation_state) FROM sys.databases WHERE database_id = DB_ID()").await?.first().is_some_and(|r| r[0] == "1");
    conn.tds().set_raw_variants(true);
    let read = async {
        if snapshot {
            conn.run_silent("SET TRANSACTION ISOLATION LEVEL SNAPSHOT; BEGIN TRANSACTION;").await?;
        }
        for t in tables.iter().filter(|t| !memory(t)) {
            rows_of(conn, t, "", &mut out).await?;
        }
        if snapshot {
            conn.run_silent("COMMIT; SET TRANSACTION ISOLATION LEVEL READ COMMITTED;").await?;
        }
        // such a transaction can't have a memory-optimized table in it
        for t in tables.iter().filter(memory) {
            rows_of(conn, t, " WITH (SNAPSHOT)", &mut out).await?;
        }
        Ok(())
    }
    .await;
    if conn.client.is_some() {
        conn.tds().set_raw_variants(false);
    }
    if let Err(e) = read {
        if conn.broken.is_none() {
            let _ = conn.run_silent("IF @@TRANCOUNT > 0 ROLLBACK; SET TRANSACTION ISOLATION LEVEL READ COMMITTED;").await;
        }
        return Err(e);
    }
    if !snapshot && tables.len() > 1 {
        notes.push("The tables were read one after the other. If the database changed meanwhile, they can disagree. To avoid that, set ALLOW_SNAPSHOT_ISOLATION on, or export a copy.".into());
    }
    let Out { writer, rows, tell, .. } = out;
    tell(Progress { doing: "Writing the file", done: of, of, rows, ..Default::default() });
    let about = About { name: conn.database.clone(), platform, at: started, product_version: version.into() };
    let mut left_out = lines(&reading.unread);
    let written = tokio::task::spawn_blocking(move || writer.finish(&reading.schema, &about, reading.state)).await;
    let (more, data, size) = written.map_err(|e| DriverError::Other(e.to_string()))?.map_err(|e| DriverError::Other(format!("{} could not be written: {e}", to.display())))?;
    left_out.extend(lines(&more));
    Ok(Exported { tables: tables.len(), rows, data, size, left_out, notes })
}

struct Out<'a> {
    writer: Writer,
    rows: u64,
    of: u64,
    last: Option<Instant>,
    tell: Tell<'a>,
}

impl Out<'_> {
    fn tell(&mut self, t: &Table, more: u64) {
        if self.last.is_none_or(|l| l.elapsed() >= TELL) {
            self.last = Some(Instant::now());
            let rows = self.rows + more;
            (self.tell)(Progress { doing: "Exporting rows", at: t.name.to_string(), done: rows.min(self.of), of: self.of, rows });
        }
    }
}

async fn rows_of(conn: &mut MssqlConnection, t: &Table, hint: &str, out: &mut Out<'_>) -> Result<()> {
    if t.columns.is_empty() {
        return Ok(());
    }
    out.tell(t, 0);
    conn.ensure_usable()?;
    if conn.cancel.is_requested() {
        return Err(DriverError::Cancelled);
    }
    if let Err(e) = conn.tds().simple_query_send(select(t) + hint).await {
        return Err(conn.fail(e));
    }
    let signal = conn.cancel.clone();
    let mut bytes = Vec::with_capacity(CHUNK);
    let mut rows = 0;
    let mut stopped: Option<DriverError> = None;
    loop {
        let token = tokio::select! {
            biased;
            t = conn.tds().next_token() => t,
            _ = signal.wait() => {
                stopped = Some(DriverError::Cancelled);
                break;
            }
        };
        match token {
            Ok(None) => break,
            Ok(Some(ReceivedToken::Row(row))) => {
                if let Err((c, why)) = row_out(&t.columns, row, &mut bytes) {
                    stopped = Some(DriverError::Other(format!("{}, column {}, row {}: {why}", t.name, t.columns[c].name, out.rows + rows + 1)));
                    break;
                }
                rows += 1;
                if bytes.len() >= PART {
                    let part = std::mem::replace(&mut bytes, Vec::with_capacity(PART + PART / 8));
                    if let Err(e) = out.writer.part(&t.name, part, rows) {
                        stopped = Some(broken(e));
                        break;
                    }
                    out.rows += std::mem::take(&mut rows);
                    out.tell(t, 0);
                }
                // the tokens can come without a pause that would let a cancel in
                if rows % 1024 == 0 {
                    if signal.is_requested() {
                        stopped = Some(DriverError::Cancelled);
                        break;
                    }
                    out.tell(t, rows);
                }
            }
            Ok(Some(ReceivedToken::Error(e))) => {
                stopped = Some(DriverError::Other(format!("{} could not be read: {}", t.name, e.message())));
                break;
            }
            Ok(Some(_)) => {}
            Err(e) => return Err(conn.fail(e)),
        }
    }
    if let Some(e) = stopped {
        if !conn.tds().is_response_complete() {
            conn.cancel_in_flight().await?;
        }
        return Err(e);
    }
    if rows > 0 {
        out.writer.part(&t.name, bytes, rows).map_err(broken)?;
        out.rows += rows;
    }
    Ok(())
}

/// How far the identities and the sequences have come.
async fn state(conn: &mut MssqlConnection) -> Result<State> {
    let mut s = State::default();
    let identities = "SELECT SCHEMA_NAME(t.schema_id), t.name, CONVERT(varchar(50), c.last_value) FROM sys.identity_columns c JOIN sys.tables t ON t.object_id = c.object_id WHERE t.is_ms_shipped = 0 AND c.last_value IS NOT NULL";
    for [schema, name, last] in conn.text_rows::<3>(identities).await? {
        s.identities.insert(Name { schema, name }, last);
    }
    // the last value used is a column since SQL Server 2017; naming it through APPLY keeps the query good for 2016
    let last = if conn.query_rows("SELECT 1 WHERE COL_LENGTH('sys.sequences', 'last_used_value') IS NOT NULL").await?.is_empty() { "NULL" } else { "last_used_value" };
    let sequences = format!("SELECT SCHEMA_NAME(schema_id), name, CONVERT(varchar(50), current_value), CONVERT(varchar(50), {last}) FROM sys.sequences WHERE is_ms_shipped = 0");
    for r in conn.query_rows(&sequences).await? {
        let [schema, name, current] = std::array::from_fn(|i| cell_string(&r, i).unwrap_or_default());
        s.sequences.insert(Name { schema, name }, SequenceState { current, last_used: cell_string(&r, 3) });
    }
    Ok(s)
}

/// What can keep rows or values from this sign-in, without an error.
async fn notes(conn: &mut MssqlConnection, reading: &Reading) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let masked: Vec<String> = reading.schema.tables.iter().filter(|t| t.columns.iter().any(|c| c.masked.is_some())).map(|t| t.name.to_string()).collect();
    if !masked.is_empty() && !conn.query_rows("SELECT 1 WHERE HAS_PERMS_BY_NAME(NULL, NULL, 'UNMASK') = 0 OR HAS_PERMS_BY_NAME(DB_NAME(), 'DATABASE', 'UNMASK') = 0").await?.is_empty() {
        return Err(DriverError::Other(format!("Your sign-in sees masked values in {}, and the file would have those instead of the real ones. To export, you need the UNMASK permission.", masked.join(", "))));
    }
    let vectors: Vec<String> = reading.schema.tables.iter().filter(|t| t.columns.iter().any(|c| c.data_type.schema.is_none() && c.data_type.name == "vector")).map(|t| t.name.to_string()).collect();
    if !vectors.is_empty() {
        out.push(format!("The server gives the numbers of a vector with 8 digits. In {}, some can differ from the original in the last bit.", vectors.join(", ")));
    }
    let policies = "SELECT DISTINCT QUOTENAME(OBJECT_SCHEMA_NAME(p.target_object_id)) + '.' + QUOTENAME(OBJECT_NAME(p.target_object_id)) FROM sys.security_predicates p JOIN sys.security_policies s ON s.object_id = p.object_id WHERE s.is_enabled = 1 AND p.predicate_type = 0";
    for [t] in conn.text_rows::<1>(policies).await? {
        out.push(format!("A security policy filters {t}. The file has only the rows that your sign-in can see."));
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------- import

pub(super) async fn import(conn: &mut MssqlConnection, from: Arc<Bacpac>, tell: Tell<'_>) -> Result<Imported> {
    conn.settle().await?;
    conn.cancel.arm();
    let platform = platform(conn)?;
    if let Some(t) = from.tables.iter().find(|t| t.problem.is_some() && !t.parts.is_empty()) {
        return Err(DriverError::Other(format!("{}: {}. Nothing was imported.", t.name, t.problem.as_ref().map(|p| p.to_string()).unwrap_or_default())));
    }
    tell(Progress { doing: "Making the tables", ..Default::default() });
    let target = schema::read(conn, "").await?.schema;
    if !target.tables.is_empty() || !target.modules.is_empty() {
        return Err(DriverError::Other(format!("The database {} isn't empty. An import needs a database without tables, views, and code.", conn.database)));
    }
    let source = &from.reading.schema;
    let stages = stages(source, &target, platform);
    if let Some(why) = stages.before.blocked {
        return Err(DriverError::Other(why));
    }
    let mut out = Imported { tables: from.tables.len(), notes: stages.notes, ..Default::default() };
    conn.run_silent("SET NUMERIC_ROUNDABORT OFF; SET ANSI_NULLS, QUOTED_IDENTIFIER, ANSI_PADDING, ANSI_WARNINGS, ARITHABORT, CONCAT_NULL_YIELDS_NULL ON;").await?;
    let mut settings = (true, true);
    for s in &stages.before.before {
        attempt(conn, s, &mut settings, &mut out.failed).await?;
    }
    for s in &stages.before.steps {
        run(conn, s, &mut settings).await.map_err(|(e, _)| match e {
            DriverError::Server(m) => DriverError::Other(format!("The {} {} could not be made: {}", s.kind, s.object, m.message)),
            e => e,
        })?;
    }

    let of: u64 = from.tables.iter().map(Table::size).sum();
    let mut done = 0;
    let mut last: Option<Instant> = None;
    let mut counts: BTreeMap<&Name, u64> = BTreeMap::new();
    for t in from.tables.iter().filter(|t| !t.parts.is_empty()) {
        let Some(full) = source.table(&t.name.schema, &t.name.name) else { continue };
        let (before, rows) = (done, out.rows);
        let mut heard = |more: u64, n: u64| {
            if last.is_none_or(|l| l.elapsed() >= TELL) {
                last = Some(Instant::now());
                tell(Progress { doing: "Importing rows", at: t.name.to_string(), done: (before + more).min(of), of, rows: rows + n });
            }
        };
        heard(0, 0);
        let identity = full.columns.iter().any(|c| c.identity.is_some());
        if identity {
            conn.run_silent(&format!("SET IDENTITY_INSERT {} ON;", t.name)).await?;
        }
        let n = load(conn, &from, t, full.memory.is_none(), &mut heard).await.map_err(|e| match e {
            DriverError::Server(m) => DriverError::Other(format!("The rows of {} could not be imported: {}", t.name, m.message)),
            DriverError::Other(m) => DriverError::Other(format!("The rows of {} could not be imported: {m}", t.name)),
            e => e,
        })?;
        if identity {
            conn.run_silent(&format!("SET IDENTITY_INSERT {} OFF;", t.name)).await?;
        }
        counts.insert(&t.name, n);
        out.rows += n;
        done += t.size();
    }

    let state = &from.reading.state;
    let numbers = source.tables.iter().filter_map(|t| Some((t.name.to_string(), reseed(t, state, counts.contains_key(&t.name))?)));
    let numbers: Vec<_> = numbers.chain(source.sequences.iter().filter_map(|s| Some((s.name.to_string(), use_up(s, state)?)))).collect();
    let of = (numbers.len() + stages.after.len()) as u64;
    for (what, sql) in &numbers {
        if let Err(e) = conn.run_until_cancelled(sql).await {
            fail(e, format!("the next number of {what}"), sql, &mut out.failed)?;
        }
    }
    for (n, s) in stages.after.iter().enumerate() {
        tell(Progress { doing: "Adding indexes, constraints, and code", at: format!("{} {}", s.kind, s.object), done: (numbers.len() + n) as u64, of, rows: out.rows });
        attempt(conn, s, &mut settings, &mut out.failed).await?;
    }
    Ok(out)
}

/// One step. The error says which of its batches failed.
async fn run(conn: &mut MssqlConnection, s: &Step, settings: &mut (bool, bool)) -> std::result::Result<(), (DriverError, usize)> {
    if s.settings != *settings {
        let on = |b| if b { "ON" } else { "OFF" };
        conn.run_silent(&format!("SET ANSI_NULLS {}; SET QUOTED_IDENTIFIER {};", on(s.settings.0), on(s.settings.1))).await.map_err(|e| (e, 0))?;
        *settings = s.settings;
    }
    for (n, b) in s.batches.iter().enumerate() {
        conn.run_until_cancelled(b).await.map_err(|e| (e, n))?;
    }
    Ok(())
}

/// The same, where the rest can go on without it.
async fn attempt(conn: &mut MssqlConnection, s: &Step, settings: &mut (bool, bool), failed: &mut Vec<Failed>) -> Result<()> {
    match run(conn, s, settings).await {
        Ok(()) => Ok(()),
        Err((e, n)) => fail(e, format!("{} {}", s.kind, s.object), &s.batches[n..].join("\nGO\n"), failed),
    }
}

fn fail(e: DriverError, what: String, sql: &str, failed: &mut Vec<Failed>) -> Result<()> {
    match e {
        DriverError::Server(m) if m.class < 20 => {
            failed.push(Failed { what, error: m.message, sql: sql.into() });
            Ok(())
        }
        e => Err(e),
    }
}

/// Rows as TDS has them, and how many bytes of the file they were.
struct Chunk {
    bytes: Vec<u8>,
    rows: u64,
    read: u64,
}

async fn load(conn: &mut MssqlConnection, from: &Arc<Bacpac>, t: &Table, lock: bool, heard: &mut (dyn FnMut(u64, u64) + Send)) -> Result<u64> {
    let load = Load::new(t);
    if load.is_empty() {
        return Err(DriverError::Other("the table has no column that takes a value".into()));
    }
    let (statement, head) = (load.statement(t, lock), load.head());
    let (tx, mut rx) = tokio::sync::mpsc::channel::<std::result::Result<Chunk, String>>(4);
    let (file, table) = (from.clone(), t.clone());
    let reader = tokio::task::spawn_blocking(move || {
        if let Err(e) = chunks(&file, &table, &load, &tx) {
            let _ = tx.blocking_send(Err(e));
        }
    });
    let (mut rows, mut read) = (0, 0);
    let signal = conn.cancel.clone();
    let mut next = rx.recv().await;
    let mut result = Ok(());
    while next.is_some() && result.is_ok() {
        let mut bulk = match conn.tds().bulk_load_raw(&statement).await {
            Ok(b) => b,
            Err(e) => {
                result = Err(conn.fail(e));
                break;
            }
        };
        let mut sent = bulk.send(&head).await;
        let (mut size, mut n) = (0, 0);
        while let (Some(c), true) = (next.take(), sent.is_ok()) {
            let c = match c {
                Ok(c) => c,
                Err(e) => {
                    result = Err(DriverError::Other(e));
                    break;
                }
            };
            sent = bulk.send(&c.bytes).await;
            size += c.bytes.len();
            n += c.rows;
            read += c.read;
            heard(read, rows + n);
            next = rx.recv().await;
            if size >= STATEMENT || signal.is_requested() {
                break;
            }
        }
        // ends well whatever happened, or the session would be of no more use
        if let Err(e) = match sent {
            Ok(()) => bulk.finish().await,
            Err(e) => Err(e),
        } {
            result = Err(conn.fail(e));
            break;
        }
        let answer = finish(conn).await;
        result = result.and(answer);
        if conn.cancel.is_requested() {
            result = Err(DriverError::Cancelled);
        }
        rows += n;
    }
    drop(rx);
    let _ = reader.await;
    result.map(|_| rows)
}

/// The server's answer to the rows.
async fn finish(conn: &mut MssqlConnection) -> Result<()> {
    let mut first = None;
    loop {
        match conn.tds().next_token().await {
            Ok(None) => return first.map_or(Ok(()), |m| Err(DriverError::Server(m))),
            Ok(Some(ReceivedToken::Error(e))) => {
                first.get_or_insert_with(|| server_message_from_error(&e));
            }
            Ok(Some(_)) => {}
            Err(e) => return Err(conn.fail(e)),
        }
    }
}

/// Reads every part of a table. Stops when nobody listens.
fn chunks(file: &Bacpac, t: &Table, load: &Load, tx: &tokio::sync::mpsc::Sender<std::result::Result<Chunk, String>>) -> std::result::Result<(), String> {
    let mut at = Vec::new();
    let mut c = Chunk { bytes: Vec::with_capacity(CHUNK + CHUNK / 4), rows: 0, read: 0 };
    for part in &t.parts {
        let text = |e: cobalt_bacpac::Error| format!("{}: {e}", part.name);
        let mut r = file.read(t, part, None, 1).map_err(text)?;
        let mut n = 0u64;
        while let Some(bytes) = r.next_row(&mut at).map_err(text)? {
            n += 1;
            load.row(bytes, &at, &mut c.bytes).map_err(|(i, why)| format!("{}, row {n}, column {}: {why}", part.name, t.columns[i].name))?;
            c.rows += 1;
            if c.bytes.len() >= CHUNK {
                // about as large as in the file
                c.read = c.bytes.len() as u64;
                let full = std::mem::replace(&mut c, Chunk { bytes: Vec::with_capacity(CHUNK + CHUNK / 4), rows: 0, read: 0 });
                if tx.blocking_send(Ok(full)).is_err() {
                    return Ok(());
                }
            }
        }
    }
    if c.rows > 0 {
        c.read = c.bytes.len() as u64;
        let _ = tx.blocking_send(Ok(c));
    }
    Ok(())
}
