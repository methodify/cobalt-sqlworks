//! A bacpac behind the same `Driver` and `Connection` as a server. Every connection has a
//! DataFusion session of its own; the file and the memory for queries are shared.

use super::{check, columns_for, Mounted, Names};
use crate::{conform, quote_ident, sugar};
use arrow::array::RecordBatch;
use async_trait::async_trait;
use cobalt_core::*;
use cobalt_driver::{CancelHandle, Connection, Driver, DriverError, QueryStream, Result, ScriptKind, StreamItem};
use cobalt_schema::{Index, IndexKind, ModuleKind};
use datafusion::common::DataFusionError;
use datafusion::execution::context::SQLOptions;
use datafusion::execution::memory_pool::{FairSpillPool, GreedyMemoryPool, MemoryConsumer, MemoryPool, MemoryReservation};
use datafusion::execution::runtime_env::{RuntimeEnv, RuntimeEnvBuilder};
use datafusion::prelude::{SessionConfig, SessionContext};
use futures_util::StreamExt;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::{mpsc, Notify};

/// A table with more rows than this many bytes isn't counted until a query or `CHECK FILE` has read
/// it: the tree asks for the count when the pointer rests on a table.
const COUNT_UP_TO: u64 = 1 << 30;

/// What every query shares: the memory it may have.
struct Engine {
    memory: usize,
    env: Arc<RuntimeEnv>,
    /// For a query that ran out of memory in `env`.
    careful: Arc<RuntimeEnv>,
}

/// A quarter for what can go to disk, and the rest for what can't, with a limit for each consumer. In
/// DataFusion's own pools, sorts fill all of the memory before they spill, and then can't merge what
/// they hold. A merge needs memory in proportion to that, so a sort here holds a third of what a
/// merge may have.
#[derive(Debug)]
struct SplitPool {
    spills: GreedyMemoryPool,
    stays: GreedyMemoryPool,
    /// The most that one consumer may have, of either kind.
    each: (usize, usize),
}

impl SplitPool {
    fn new(memory: usize) -> SplitPool {
        let (spills, consumers) = (memory / 4, 4 * careful_threads(memory));
        let stays = memory - spills;
        SplitPool { spills: GreedyMemoryPool::new(spills), stays: GreedyMemoryPool::new(stays), each: (spills / consumers, stays / consumers) }
    }
    fn of(&self, c: &MemoryConsumer) -> &dyn MemoryPool {
        if c.can_spill() { &self.spills } else { &self.stays }
    }
}

impl MemoryPool for SplitPool {
    fn register(&self, c: &MemoryConsumer) {
        self.of(c).register(c)
    }
    fn unregister(&self, c: &MemoryConsumer) {
        self.of(c).unregister(c)
    }
    fn grow(&self, r: &MemoryReservation, additional: usize) {
        self.of(r.consumer()).grow(r, additional)
    }
    fn shrink(&self, r: &MemoryReservation, shrink: usize) {
        self.of(r.consumer()).shrink(r, shrink)
    }
    fn try_grow(&self, r: &MemoryReservation, additional: usize) -> datafusion::common::Result<()> {
        let limit = if r.consumer().can_spill() { self.each.0 } else { self.each.1 };
        if r.size() + additional > limit {
            return Err(DataFusionError::ResourcesExhausted(format!("{} is at its limit", r.consumer().name())));
        }
        self.of(r.consumer()).try_grow(r, additional)
    }
    fn reserved(&self) -> usize {
        self.spills.reserved() + self.stays.reserved()
    }
}

enum Piece {
    Shape(arrow::datatypes::SchemaRef),
    Rows(RecordBatch),
}

/// The pieces of a result. The query stops when this goes.
struct Pieces {
    rx: mpsc::Receiver<std::result::Result<Piece, DataFusionError>>,
    /// A query has threads of its own: a join can keep one busy for a long time before it looks up,
    /// and neither the app, nor a cancel, nor the next query must wait for that.
    threads: Option<tokio::runtime::Runtime>,
}

impl Pieces {
    async fn next(&mut self) -> Option<std::result::Result<Piece, DataFusionError>> {
        self.rx.recv().await
    }
}

impl Drop for Pieces {
    fn drop(&mut self) {
        // doesn't wait for them to end
        if let Some(t) = self.threads.take() {
            t.shutdown_background();
        }
    }
}

impl Engine {
    /// Runs a query; nothing that writes gets past this.
    fn query(&self, m: &Arc<Mounted>, sql: &str, hash_joins: bool) -> Pieces {
        let (tx, rx) = mpsc::channel(2);
        let (ctx, sql) = (session(m, self, hash_joins), sql.to_string());
        let run = async move {
            let only_read = SQLOptions::new().with_allow_ddl(false).with_allow_dml(false).with_allow_statements(false);
            let all = async {
                let df = ctx.sql_with_options(&sql, only_read).await?;
                let shape = Arc::new(df.schema().as_arrow().clone());
                let mut rows = df.execute_stream().await?;
                if tx.send(Ok(Piece::Shape(shape))).await.is_err() {
                    return Ok(());
                }
                while let Some(b) = rows.next().await {
                    if tx.send(Ok(Piece::Rows(b?))).await.is_err() {
                        break;
                    }
                }
                Ok::<_, DataFusionError>(())
            };
            if let Err(e) = all.await {
                let _ = tx.send(Err(e)).await;
            }
        };
        match tokio::runtime::Builder::new_multi_thread().thread_name("bacpac").enable_all().build() {
            Ok(threads) => {
                threads.spawn(run);
                Pieces { rx, threads: Some(threads) }
            }
            Err(e) => {
                let (tx, rx) = mpsc::channel(1);
                let _ = tx.try_send(Err(DataFusionError::IoError(e)));
                Pieces { rx, threads: None }
            }
        }
    }
}

pub struct BacpacDriver {
    engine: Arc<Engine>,
}

impl BacpacDriver {
    /// `memory` is what the queries of all connections may hold at once; sorts, groups, and some
    /// joins go on in files under `spill` past it.
    pub fn new(memory: usize, spill: PathBuf) -> std::result::Result<BacpacDriver, String> {
        let _ = std::fs::create_dir_all(&spill);
        let memory = memory.max(64 << 20);
        let env = |pool: Arc<dyn MemoryPool>| RuntimeEnvBuilder::new().with_memory_pool(pool).with_temp_file_path(&spill).build_arc().map_err(|e| e.to_string());
        let careful = env(Arc::new(SplitPool::new(memory)))?;
        let env = env(Arc::new(FairSpillPool::new(memory)))?;
        Ok(BacpacDriver { engine: Arc::new(Engine { memory, env, careful }) })
    }
}

#[async_trait]
impl Driver for BacpacDriver {
    fn name(&self) -> &'static str {
        "Bacpac"
    }

    async fn connect(&self, profile: &ConnectionProfile, _: &ResolvedCredentials, role: ConnectionRole) -> Result<Box<dyn Connection>> {
        let path = PathBuf::from(profile.server.trim());
        let file = tokio::task::spawn_blocking(move || Mounted::open(&path)).await.map_err(|e| DriverError::Other(e.to_string()))?.map_err(DriverError::Connect)?;
        let read_by = file.file.reading.schema.tables.len();
        let engine = EngineInfo {
            kind: EngineKind::Bacpac,
            version: String::new(),
            product_level: String::new(),
            edition: "read-only".into(),
            server_name: profile.display_name(),
            version_text: format!("{read_by} tables, read in place by DataFusion {}", crate::ENGINE_VERSION),
            capabilities: EngineKind::Bacpac.capabilities(),
        };
        let notify = Arc::new(Notify::new());
        let signal = Arc::clone(&notify);
        Ok(Box::new(BacpacConnection { objects: objects(&file), file, queries: Arc::clone(&self.engine), engine, profile: profile.id, role, cancel: CancelHandle::new(move || signal.notify_one()), notify, usable: true }))
    }
}

struct BacpacConnection {
    file: Arc<Mounted>,
    /// Tables first, each with its place in the file's list as its id.
    objects: Vec<ObjectRef>,
    queries: Arc<Engine>,
    engine: EngineInfo,
    profile: ProfileId,
    role: ConnectionRole,
    cancel: CancelHandle,
    notify: Arc<Notify>,
    usable: bool,
}

fn objects(m: &Mounted) -> Vec<ObjectRef> {
    let s = &m.file.reading.schema;
    let tables = s.tables.iter().map(|t| (&t.name, ObjectKind::Table));
    let modules = s.modules.iter().filter_map(|x| {
        let kind = match x.kind {
            ModuleKind::View => ObjectKind::View,
            ModuleKind::Procedure => ObjectKind::Procedure,
            ModuleKind::ScalarFunction => ObjectKind::ScalarFunction,
            ModuleKind::InlineFunction | ModuleKind::TableFunction => ObjectKind::TableFunction,
            ModuleKind::Trigger | ModuleKind::DatabaseTrigger => return None,
        };
        Some((&x.name, kind))
    });
    let sequences = s.sequences.iter().map(|x| (&x.name, ObjectKind::Sequence));
    let synonyms = s.synonyms.iter().map(|x| (&x.name, ObjectKind::Synonym));
    let all = tables.chain(modules).chain(sequences).chain(synonyms);
    all.enumerate().map(|(i, (n, kind))| ObjectRef { database: m.name.clone(), schema: n.schema.clone(), name: n.name.clone(), kind, object_id: Some(i as i32) }).collect()
}

/// `"schema"."name"`
fn quoted(o: &ObjectRef) -> String {
    format!("{}.{}", quote_ident(&o.schema), quote_ident(&o.name))
}

fn error(message: impl Into<String>, line: u32) -> ServerMessage {
    ServerMessage { number: 0, state: 0, class: 16, message: message.into(), server: None, procedure: None, line, is_error: true }
}

fn info(message: impl Into<String>) -> ServerMessage {
    ServerMessage { number: 0, state: 0, class: 0, message: message.into(), server: None, procedure: None, line: 0, is_error: false }
}

/// How many threads share `memory` in a query that ran out of it. On one, the planner never picks a
/// join that sorts.
fn careful_threads(memory: usize) -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get()).min(memory / (128 << 20)).max(2)
}

/// A session over the file, whose first schema is `dbo`. Without hash joins it needs little memory:
/// other joins sort their rows, on disk where they must, and fewer threads share what there is.
fn session(m: &Arc<Mounted>, engine: &Engine, hash_joins: bool) -> SessionContext {
    let mut config = SessionConfig::new().with_batch_size(super::BATCH_ROWS).with_information_schema(true).with_create_default_catalog_and_schema(false).with_default_catalog_and_schema(m.name.as_str(), "dbo");
    // as on SQL Server, where NULL sorts before every value
    config.options_mut().sql_parser.default_null_ordering = "nulls_min".into();
    if !hash_joins {
        let threads = careful_threads(engine.memory);
        config = config.with_target_partitions(threads).with_batch_size(super::BATCH_ROWS / 8);
        config.options_mut().optimizer.prefer_hash_join = false;
        config.options_mut().execution.sort_spill_reservation_bytes = engine.memory / threads / 32;
    }
    let ctx = SessionContext::new_with_config_rt(config, Arc::clone(if hash_joins { &engine.env } else { &engine.careful }));
    ctx.register_catalog(m.name.as_str(), Arc::new(Names(Arc::clone(m))));
    ctx
}

fn out_of_memory(e: &DataFusionError) -> bool {
    matches!(e.find_root(), DataFusionError::ResourcesExhausted(_))
}

fn friendly(e: &DataFusionError) -> String {
    if out_of_memory(e) {
        return "The query needs more memory than it may have. Read fewer columns or rows, or raise the memory budget in Settings > Advanced.".into();
    }
    let text = crate::engine::friendly(e.to_string());
    // `SELECT … INTO` starts as a query does
    if ["DDL not supported", "DML not supported", "Statement not supported"].iter().any(|s| text.contains(s)) {
        return READ_ONLY.into();
    }
    text
}

const READ_ONLY: &str = "A bacpac is read-only: only queries run on it.";

/// Whether a statement starts as a query does.
fn is_query(sql: &str) -> bool {
    let tokens = cobalt_sql::lexer::tokenize_dialect(sql, cobalt_sql::Dialect::Local);
    let mut words = tokens.iter().filter(|t| !t.kind.is_trivia()).map(|t| t.text(sql).to_ascii_lowercase());
    let first = words.find(|w| w != "(").unwrap_or_default();
    matches!(first.as_str(), "select" | "with" | "values" | "explain" | "show" | "describe")
}

/// How a statement ended.
enum End {
    Done,
    /// Nobody listens any more, or the user cancelled.
    Stopped,
    Failed(String),
    /// Out of memory, with no rows sent: another kind of join may do.
    TooLarge,
}

/// One run of a script.
struct Run {
    file: Arc<Mounted>,
    engine: Arc<Engine>,
    tx: mpsc::Sender<StreamItem>,
    cancel: CancelHandle,
    notify: Arc<Notify>,
}

impl Run {
    /// `f`, unless the user cancels first.
    async fn or_cancel<T>(&self, f: impl std::future::Future<Output = T>) -> Option<T> {
        tokio::pin!(f);
        loop {
            if self.cancel.is_cancelled() {
                return None;
            }
            tokio::select! {
                r = &mut f => return Some(r),
                // the signal of an earlier run may still be there: the flag decides
                _ = self.notify.notified() => {}
            }
        }
    }

    async fn send(&self, item: StreamItem) -> bool {
        self.tx.send(item).await.is_ok()
    }

    async fn script(&self, sql: &str, plan: PlanMode) {
        let mut failed = None;
        for s in cobalt_sql::statements::statements_dialect(sql, cobalt_sql::Dialect::Local) {
            let text = s.text(sql).trim().trim_end_matches(';');
            if text.is_empty() || text.eq_ignore_ascii_case("go") {
                continue;
            }
            let end = match text {
                t if check::is_check(t) => self.check().await,
                t if is_query(t) => self.statement(t, plan).await,
                _ => End::Failed(READ_ONLY.into()),
            };
            let message = match end {
                End::Done => continue,
                End::Stopped => break,
                End::Failed(e) => e,
                End::TooLarge => friendly(&DataFusionError::ResourcesExhausted(String::new())),
            };
            let m = error(message, s.line);
            self.send(StreamItem::Message(m.clone())).await;
            failed = Some(m);
            break;
        }
        let cancelled = self.cancel.is_cancelled();
        self.send(StreamItem::Done { error: failed.filter(|_| !cancelled), cancelled }).await;
    }

    async fn statement(&self, sql: &str, plan: PlanMode) -> End {
        let (mut sql, notes) = sugar::rewrite_with(sql, &self.file.names_in(sql));
        for n in notes.into_iter().filter(|n| !n.ends_with(sugar::ANY_CASE)) {
            self.send(StreamItem::Message(info(format!("rewrote {n}")))).await;
        }
        match plan {
            PlanMode::None => {}
            PlanMode::Actual => sql = format!("EXPLAIN ANALYZE {sql}"),
            _ => sql = format!("EXPLAIN {sql}"),
        }
        match self.query(&sql, plan != PlanMode::None, true).await {
            End::TooLarge if plan == PlanMode::None => {
                self.send(StreamItem::Message(info("The query needed more memory than it may have, so it ran again with joins that can use the disk."))).await;
                self.query(&sql, false, false).await
            }
            end => end,
        }
    }

    async fn query(&self, sql: &str, plan: bool, hash_joins: bool) -> End {
        let mut rows = self.engine.query(&self.file, sql, hash_joins);
        let fail = |e: &DataFusionError, sent: bool| if !sent && hash_joins && out_of_memory(e) { End::TooLarge } else { End::Failed(friendly(e)) };
        let (mut shape, mut n, mut started) = (None, 0, false);
        loop {
            let next = match self.or_cancel(rows.next()).await {
                None => return End::Stopped,
                Some(Some(Err(e))) => return fail(&e, started),
                Some(Some(Ok(Piece::Shape(s)))) => {
                    let columns = columns_for(&s);
                    let fields: Vec<_> = columns.iter().map(|c| arrow::datatypes::Field::new(&c.name, c.sql_type.arrow_type(), true)).collect();
                    shape = Some((columns, Arc::new(arrow::datatypes::Schema::new(fields))));
                    continue;
                }
                Some(Some(Ok(Piece::Rows(b)))) => Some(b),
                Some(None) => None,
            };
            let Some((columns, schema)) = &shape else { return End::Failed("The query stopped before it gave a result.".into()) };
            // the columns wait for the first rows: a query that runs out of memory can start again
            if !started && !plan {
                if !self.send(StreamItem::ResultSetStart { columns: columns.clone() }).await {
                    return End::Stopped;
                }
                started = true;
            }
            let Some(b) = next else { break };
            n += b.num_rows() as u64;
            let item = if plan {
                StreamItem::Message(ServerMessage { procedure: Some("plan".into()), ..info(plan_text(&b)) })
            } else {
                match conform(b, schema) {
                    Ok(b) => StreamItem::Rows(b),
                    Err(e) => return End::Failed(e),
                }
            };
            if !self.send(item).await {
                return End::Stopped;
            }
        }
        if !plan {
            self.send(StreamItem::ResultSetEnd { rows: n }).await;
        }
        End::Done
    }

    /// `CHECK FILE`
    async fn check(&self) -> End {
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        if !self.send(StreamItem::ResultSetStart { columns: check::columns() }).await {
            return End::Stopped;
        }
        let (mut all, mut sent) = (Vec::new(), 0);
        let mut last = std::time::Instant::now();
        for i in check::order(&self.file) {
            let (file, cancel, tx) = (Arc::clone(&self.file), self.cancel.clone(), self.tx.clone());
            let done = tokio::task::spawn_blocking(move || check::check(&file, i, threads, &|| cancel.is_cancelled() || tx.is_closed())).await;
            match done {
                Ok(Some(c)) => all.push(c),
                Ok(None) => return End::Stopped,
                Err(e) => return End::Failed(e.to_string()),
            }
            // thousands of small tables go together
            if last.elapsed().as_millis() > 300 {
                if !self.send(StreamItem::Rows(check::batch(&self.file, &all[sent..]))).await {
                    return End::Stopped;
                }
                (sent, last) = (all.len(), std::time::Instant::now());
            }
        }
        if sent < all.len() {
            self.send(StreamItem::Rows(check::batch(&self.file, &all[sent..]))).await;
        }
        self.send(StreamItem::ResultSetEnd { rows: all.len() as u64 }).await;
        self.send(StreamItem::Message(info(check::report(&self.file, &all, threads)))).await;
        End::Done
    }
}

/// The rows of `EXPLAIN`: a kind and its text.
fn plan_text(b: &RecordBatch) -> String {
    let column = |i: usize| arrow::compute::cast(b.column(i), &arrow::datatypes::DataType::Utf8).ok();
    let (Some(kinds), Some(plans)) = (column(0), column(1)) else { return String::new() };
    let (kinds, plans) = (arrow::array::AsArray::as_string::<i32>(&kinds), arrow::array::AsArray::as_string::<i32>(&plans));
    (0..b.num_rows()).map(|i| format!("{}\n{}", kinds.value(i), plans.value(i))).collect::<Vec<_>>().join("\n")
}

fn index_info(i: &Index, primary: bool, unique: bool) -> IndexInfo {
    let columnstore = matches!(i.kind, IndexKind::Columnstore | IndexKind::ClusteredColumnstore);
    let clustered = matches!(i.kind, IndexKind::Clustered | IndexKind::ClusteredColumnstore);
    IndexInfo {
        name: i.name.clone().unwrap_or_else(|| if primary { "(primary key)" } else { "(unique)" }.into()),
        is_unique: i.unique || primary || unique,
        is_clustered: clustered,
        is_primary_key: primary,
        is_unique_constraint: unique,
        index_type: match (i.kind, columnstore) {
            (IndexKind::Hash(_), _) => "NONCLUSTERED HASH".into(),
            (_, store) => format!("{}{}", if clustered { "CLUSTERED" } else { "NONCLUSTERED" }, if store { " COLUMNSTORE" } else { "" }),
        },
        key_columns: i.columns.iter().map(|c| (c.name.clone(), c.descending)).collect(),
        included_columns: i.included.clone(),
        filter: i.filter.clone(),
    }
}

impl BacpacConnection {
    fn model(&self, obj: &ObjectRef) -> Option<(usize, &cobalt_schema::Table)> {
        let i = self.file.find(&obj.schema, &obj.name).filter(|_| obj.kind == ObjectKind::Table)?;
        Some((i, &self.file.file.reading.schema.tables[i]))
    }

    /// Every column of a table; `with_data` leaves out what the file has no values of.
    fn columns(&self, i: usize, with_data: bool) -> Vec<ColumnInfo> {
        let s = &self.file.file.reading.schema;
        let t = &s.tables[i];
        let in_key = |n: &str| t.primary_key.iter().flat_map(|k| &k.columns).any(|c| c.name == n);
        t.columns
            .iter()
            .filter(|c| !with_data || c.computed.is_none())
            .enumerate()
            .map(|(n, c)| ColumnInfo {
                is_identity: c.identity.is_some(),
                is_computed: c.computed.is_some(),
                in_primary_key: in_key(&c.name),
                default_definition: c.default.as_ref().map(|d| d.expression.clone()),
                collation: c.collation.clone(),
                ..ColumnInfo::new(c.name.clone(), if c.computed.is_some() { SqlType::Other { name: "computed".into() } } else { cobalt_bacpac::column_type(c, s) }, c.nullable, n)
            })
            .collect()
    }

    fn refer(&self, n: &cobalt_schema::Name) -> ObjectRef {
        ObjectRef { database: self.file.name.clone(), schema: n.schema.clone(), name: n.name.clone(), kind: ObjectKind::Table, object_id: self.file.find(&n.schema, &n.name).map(|i| i as i32) }
    }

    fn foreign_keys(&self, t: &cobalt_schema::Table) -> Vec<KeyInfo> {
        t.foreign_keys.iter().map(|f| KeyInfo { name: f.name.clone().unwrap_or_else(|| "(foreign key)".into()), kind: KeyKind::ForeignKey, columns: f.columns.clone(), references: Some((self.refer(&f.to), f.to_columns.clone())), definition: None }).collect()
    }

    /// The text of every value of a small query.
    async fn values(&self, sql: &str) -> Result<Vec<Vec<Option<String>>>> {
        let mut pieces = self.queries.query(&self.file, sql, true);
        let mut out = Vec::new();
        while let Some(p) = pieces.next().await {
            let Piece::Rows(b) = p.map_err(|e| DriverError::Server(error(friendly(&e), 0)))? else { continue };
            let texts: Vec<_> = b.columns().iter().map(|c| arrow::compute::cast(c, &arrow::datatypes::DataType::Utf8)).collect::<std::result::Result<_, _>>().map_err(|e| DriverError::Other(e.to_string()))?;
            for r in 0..b.num_rows() {
                out.push(texts.iter().map(|t| (!t.is_null(r)).then(|| arrow::array::AsArray::as_string::<i32>(t).value(r).to_string())).collect());
            }
        }
        Ok(out)
    }

    async fn first_column(&self, sql: &str) -> Result<Vec<String>> {
        Ok(self.values(sql).await?.into_iter().filter_map(|r| r.into_iter().next().flatten()).collect())
    }
}

#[async_trait]
impl Connection for BacpacConnection {
    fn engine(&self) -> &EngineInfo {
        &self.engine
    }
    fn spid(&self) -> Option<i32> {
        None
    }
    fn current_database(&self) -> &str {
        &self.file.name
    }
    fn profile_id(&self) -> ProfileId {
        self.profile
    }
    fn role(&self) -> ConnectionRole {
        self.role
    }

    async fn execute<'a>(&'a mut self, sql: &str, opts: &ExecOptions) -> Result<QueryStream<'a>> {
        self.cancel.reset();
        let (tx, rx) = mpsc::channel(4);
        let run = Run { file: Arc::clone(&self.file), engine: Arc::clone(&self.queries), tx, cancel: self.cancel.clone(), notify: Arc::clone(&self.notify) };
        let (sql, plan) = (sql.to_string(), opts.plan);
        tokio::spawn(async move { run.script(&sql, plan).await });
        Ok(Box::pin(futures_util::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|i| (i, rx)) })))
    }

    fn cancel_handle(&self) -> CancelHandle {
        self.cancel.clone()
    }
    async fn change_database(&mut self, database: &str) -> Result<()> {
        if database.eq_ignore_ascii_case(&self.file.name) {
            return Ok(());
        }
        Err(DriverError::Unsupported("a bacpac holds one database"))
    }
    async fn ping(&mut self) -> Result<()> {
        Ok(())
    }
    fn is_usable(&self) -> bool {
        self.usable
    }
    async fn close(&mut self) -> Result<()> {
        self.usable = false;
        Ok(())
    }

    async fn list_databases(&mut self) -> Result<Vec<DatabaseInfo>> {
        Ok(vec![DatabaseInfo { name: self.file.name.clone(), is_system: false, state: "ONLINE".into(), is_read_only: true }])
    }
    async fn list_schemas(&mut self, _: &str) -> Result<Vec<String>> {
        Ok(self.file.schemas().into_iter().map(str::to_string).collect())
    }
    async fn list_objects(&mut self, _: &str) -> Result<Vec<ObjectRef>> {
        Ok(self.objects.clone())
    }

    async fn list_columns(&mut self, obj: &ObjectRef) -> Result<Vec<ColumnInfo>> {
        if let Some((i, _)) = self.model(obj) {
            return Ok(self.columns(i, false));
        }
        // the file says what a view's columns are called, not what they hold
        let s = &self.file.file.reading.schema;
        let view = s.modules.iter().find(|m| m.name.schema == obj.schema && m.name.name == obj.name);
        Ok(view.map(|v| v.columns.iter().enumerate().map(|(i, c)| ColumnInfo::new(c.clone(), SqlType::Other { name: "unknown".into() }, true, i)).collect()).unwrap_or_default())
    }
    async fn list_parameters(&mut self, _: &ObjectRef) -> Result<Vec<ParameterInfo>> {
        Ok(Vec::new())
    }
    async fn list_indexes(&mut self, obj: &ObjectRef) -> Result<Vec<IndexInfo>> {
        let Some((_, t)) = self.model(obj) else { return Ok(Vec::new()) };
        let keys = t.primary_key.iter().map(|i| index_info(i, true, false)).chain(t.uniques.iter().map(|i| index_info(i, false, true)));
        Ok(keys.chain(t.indexes.iter().map(|i| index_info(i, false, false))).collect())
    }
    async fn list_keys(&mut self, obj: &ObjectRef) -> Result<Vec<KeyInfo>> {
        let Some((_, t)) = self.model(obj) else { return Ok(Vec::new()) };
        let key = |i: &Index, kind| {
            let n = index_info(i, kind == KeyKind::PrimaryKey, kind == KeyKind::Unique);
            KeyInfo { name: n.name, kind, columns: i.columns.iter().map(|c| c.name.clone()).collect(), references: None, definition: None }
        };
        let mut out: Vec<KeyInfo> = t.primary_key.iter().map(|i| key(i, KeyKind::PrimaryKey)).chain(t.uniques.iter().map(|i| key(i, KeyKind::Unique))).collect();
        out.extend(self.foreign_keys(t));
        out.extend(t.checks.iter().map(|c| KeyInfo { name: c.name.clone().unwrap_or_else(|| "(check)".into()), kind: KeyKind::Check, columns: Vec::new(), references: None, definition: Some(c.expression.clone()) }));
        Ok(out)
    }
    async fn list_referencing(&mut self, obj: &ObjectRef) -> Result<Vec<KeyInfo>> {
        let mut out = Vec::new();
        for t in &self.file.file.reading.schema.tables {
            for f in t.foreign_keys.iter().filter(|f| f.to.schema == obj.schema && f.to.name == obj.name) {
                out.push(KeyInfo { name: f.name.clone().unwrap_or_else(|| "(foreign key)".into()), kind: KeyKind::ForeignKey, columns: f.columns.clone(), references: Some((self.refer(&t.name), f.to_columns.clone())), definition: None });
            }
        }
        Ok(out)
    }

    async fn load_catalog(&mut self, _: &str, foreign_keys: bool) -> Result<DatabaseCatalog> {
        let tables = &self.file.file.reading.schema.tables;
        let mut c = DatabaseCatalog { database: self.file.name.clone(), schemas: self.file.schemas().into_iter().map(str::to_string).collect(), objects: self.objects.clone(), refreshed_at: Some(chrono::Utc::now()), ..Default::default() };
        // a query can't use a column without data, or a view
        c.objects.retain(|o| !matches!(o.kind, ObjectKind::View | ObjectKind::Procedure | ObjectKind::ScalarFunction | ObjectKind::TableFunction));
        c.columns = (0..tables.len()).map(|i| (i as i32, self.columns(i, true))).collect::<HashMap<_, _>>();
        if foreign_keys {
            c.foreign_keys = tables.iter().flat_map(|t| CatalogForeignKey::from_keys(&self.refer(&t.name), &self.foreign_keys(t))).collect();
        }
        Ok(c)
    }

    async fn script(&mut self, obj: &ObjectRef, kind: ScriptKind) -> Result<String> {
        let s = &self.file.file.reading.schema;
        let is = |n: &cobalt_schema::Name| n.schema == obj.schema && n.name == obj.name;
        match kind {
            ScriptKind::Select => {
                let list = self.model(obj).map(|(i, _)| self.columns(i, true).iter().map(|c| format!("    {}", quote_ident(&c.name))).collect::<Vec<_>>().join(",\n"));
                Ok(format!("SELECT\n{}\nFROM {}\nLIMIT 1000;\n", list.filter(|l| !l.is_empty()).unwrap_or_else(|| "    *".into()), quoted(obj)))
            }
            ScriptKind::Create => {
                let text = match obj.kind {
                    ObjectKind::Table => self.model(obj).map(|(_, t)| cobalt_schema::table_script(t)),
                    ObjectKind::Sequence => s.sequences.iter().find(|x| is(&x.name)).map(cobalt_schema::sequence_script),
                    ObjectKind::Synonym => s.synonyms.iter().find(|x| is(&x.name)).map(|x| format!("CREATE SYNONYM {} FOR {};\n", x.name, x.target)),
                    _ => s.modules.iter().find(|x| is(&x.name)).map(|x| x.definition.clone()),
                };
                text.ok_or(DriverError::Unsupported("the file has no definition of this"))
            }
            _ => Err(DriverError::Unsupported("a bacpac is read-only")),
        }
    }

    async fn distinct_values(&mut self, obj: &ObjectRef, column: &str, limit: usize) -> Result<Vec<String>> {
        self.first_column(&format!("SELECT DISTINCT CAST({c} AS VARCHAR) AS v FROM {t} WHERE {c} IS NOT NULL ORDER BY v LIMIT {}", limit.max(1), c = quote_ident(column), t = quoted(obj))).await
    }
    async fn sample_values(&mut self, obj: &ObjectRef, column: &str, limit: usize, scan: usize) -> Result<Vec<String>> {
        self.first_column(&format!("SELECT DISTINCT CAST({c} AS VARCHAR) AS v FROM (SELECT {c} FROM {t} LIMIT {}) s WHERE {c} IS NOT NULL ORDER BY v LIMIT {}", scan.max(1), limit.max(1), c = quote_ident(column), t = quoted(obj))).await
    }

    async fn table_stats(&mut self, obj: &ObjectRef) -> Result<TableStats> {
        let Some((i, _)) = self.model(obj) else { return Err(DriverError::Unsupported("table_stats")) };
        let size = self.file.file.tables[i].size();
        let known = self.file.rows.lock().get(&i).copied();
        let rows = match known {
            Some(n) => n,
            None if size > COUNT_UP_TO => return Err(DriverError::Unsupported("the table is large; to count its rows, run SELECT count(*)")),
            None => {
                let n = self.first_column(&format!("SELECT count(*) FROM {}", quoted(obj))).await?.first().and_then(|n| n.parse().ok()).unwrap_or(0);
                self.file.rows.lock().insert(i, n);
                n
            }
        };
        Ok(TableStats { rows, reserved_bytes: size })
    }
}
