//! A bacpac as a read-only database: its tables for DataFusion ([`BacpacTable`]), and a connection
//! over them ([`BacpacDriver`]). Rows are read from the file by every query, and nothing is
//! copied. Design: `docs/design/bacpac.md`.

mod check;
mod connection;

pub use connection::BacpacDriver;

use arrow::datatypes::SchemaRef;
use async_trait::async_trait;
use cobalt_bacpac::{Bacpac, Part, Table};
use cobalt_core::{diag, ColumnInfo, SqlType};
use cobalt_schema::ModuleKind;
use datafusion::catalog::{CatalogProvider, SchemaProvider, Session, TableProvider};
use datafusion::common::stats::Precision;
use datafusion::common::{DataFusionError, Result, Statistics};
use datafusion::datasource::TableType;
use datafusion::execution::{SendableRecordBatchStream, TaskContext};
use datafusion::logical_expr::Expr;
use datafusion::physical_plan::stream::RecordBatchReceiverStream;
use datafusion::physical_plan::streaming::{PartitionStream, StreamingTableExec};
use datafusion::physical_plan::metrics::MetricsSet;
use datafusion::physical_plan::{DisplayAs, DisplayFormatType, ExecutionPlan, PlanProperties};
use parking_lot::Mutex;
use std::any::Any;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant, SystemTime};

const BATCH_ROWS: usize = 8192;

/// A bacpac is a zip with a `model.xml` and rows; the name decides, since a dacpac is one too.
pub fn is_bacpac_file(path: &Path) -> bool {
    let named = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("bacpac"));
    let mut start = [0; 4];
    named && std::fs::File::open(path).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut start)).is_ok() && &start == b"PK\x03\x04"
}

/// An open bacpac, which every connection to the file shares: the model of a large database takes
/// seconds to read, and hundreds of megabytes to hold.
pub struct Mounted {
    pub file: Bacpac,
    /// The database's name: the file's, without `.bacpac`.
    pub name: String,
    /// How long opening it took.
    pub opened: Duration,
    /// Tables by lower-case name, in any schema.
    by_name: HashMap<String, Vec<usize>>,
    /// Row counts that a full read has given.
    rows: Mutex<HashMap<usize, u64>>,
}

/// When the file that is being opened was started: one at a time.
static OPENING: Mutex<Option<(&'static str, Instant)>> = Mutex::new(None);

/// What is done with the file that is being opened, and how long it has taken so far.
pub fn opening() -> Option<(&'static str, Duration)> {
    OPENING.lock().map(|(what, s)| (what, s.elapsed()))
}

/// Which file it is, and that it hasn't changed.
type Key = (PathBuf, u64, Option<SystemTime>);

impl Mounted {
    /// Opens the file, or gives the one that is open. Reads the disk: call it where that may block.
    pub fn open(path: &Path) -> std::result::Result<Arc<Mounted>, String> {
        static OPEN: Mutex<Vec<(Key, Weak<Mounted>)>> = Mutex::new(Vec::new());
        let say = |e: std::io::Error| format!("{}: {e}", path.display());
        let meta = std::fs::metadata(path).map_err(say)?;
        let key = (std::fs::canonicalize(path).map_err(say)?, meta.len(), meta.modified().ok());
        // held while the file is read, so that two tabs that open at once read it once
        let step = diag::step("bacpac.wait for another tab");
        let mut open = OPEN.lock();
        drop(step);
        open.retain(|(_, m)| m.strong_count() > 0);
        if let Some(m) = open.iter().find(|(k, _)| *k == key).and_then(|(_, m)| m.upgrade()) {
            return Ok(m);
        }
        let start = Instant::now();
        let step = diag::step("bacpac.open");
        if diag::is_on() {
            step.word("in", diag::place(path));
        }
        let file = Bacpac::open_telling(path, |what| *OPENING.lock() = Some((what, start)));
        *OPENING.lock() = None;
        let file = file.map_err(|e| {
            step.fails(e.kind(), None);
            e.to_string()
        })?;
        let mut by_name: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, t) in file.tables.iter().enumerate() {
            by_name.entry(t.name.name.to_lowercase()).or_default().push(i);
        }
        let name = path.file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let m = Arc::new(Mounted { file, name, opened: start.elapsed(), by_name, rows: Mutex::default() });
        open.push((key, Arc::downgrade(&m)));
        Ok(m)
    }

    /// A table by its name; upper and lower case matter only where two tables differ by nothing else.
    pub fn find(&self, schema: &str, name: &str) -> Option<usize> {
        let all = self.by_name.get(&name.to_lowercase())?;
        let named = |i: &&usize| &self.file.tables[**i].name;
        all.iter().find(|i| named(i).schema == schema && named(i).name == name).or_else(|| all.iter().find(|i| named(i).schema.eq_ignore_ascii_case(schema))).copied()
    }

    pub fn table(self: &Arc<Self>, index: usize) -> BacpacTable {
        BacpacTable { from: Arc::clone(self), index }
    }

    /// The columns that have data, as a result shows them.
    pub fn columns(&self, index: usize) -> Vec<ColumnInfo> {
        columns_for(&self.file.tables[index].schema)
    }

    fn schemas(&self) -> BTreeSet<&str> {
        let s = &self.file.reading.schema;
        let modules = s.modules.iter().filter(|m| !m.name.schema.is_empty()).map(|m| &m.name);
        self.file.tables.iter().map(|t| &t.name).chain(modules).map(|n| n.schema.as_str()).collect()
    }

    /// The names a query may write in any case: of each table whose name is in the text, its own, its
    /// schema's, and its columns'.
    fn names_in(&self, sql: &str) -> Vec<String> {
        let mut out = BTreeSet::new();
        let words: BTreeSet<String> = sql.split(|c: char| !c.is_alphanumeric() && !"_$#@".contains(c)).map(str::to_lowercase).collect();
        for i in words.iter().filter_map(|w| self.by_name.get(w)).flatten() {
            let t = &self.file.tables[*i];
            out.extend([&t.name.schema, &t.name.name].into_iter().chain(t.columns.iter().map(|c| &c.name)).cloned());
        }
        out.into_iter().collect()
    }
}

/// Columns of a result; one that comes straight from the file has the type it had in SQL Server.
pub fn columns_for(schema: &SchemaRef) -> Vec<ColumnInfo> {
    let mut all = crate::columns_for(schema);
    for (c, f) in all.iter_mut().zip(schema.fields()) {
        let of = f.metadata().get(cobalt_bacpac::SQL_TYPE).and_then(|t| serde_json::from_str::<SqlType>(t).ok());
        if let Some(of) = of.filter(|t| t.arrow_type() == *f.data_type()) {
            c.sql_type = of;
        }
    }
    all
}

/// One table of a bacpac, for DataFusion.
pub struct BacpacTable {
    from: Arc<Mounted>,
    index: usize,
}

impl BacpacTable {
    fn table(&self) -> &Table {
        &self.from.file.tables[self.index]
    }
}

impl std::fmt::Debug for BacpacTable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.table().name)
    }
}

/// Some of a table's parts, one after the other.
struct Lane {
    from: Arc<Mounted>,
    index: usize,
    parts: Vec<Part>,
    projection: Option<Vec<usize>>,
    batch: usize,
    schema: SchemaRef,
}

impl std::fmt::Debug for Lane {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({} parts)", self.from.file.tables[self.index].name, self.parts.len())
    }
}

impl PartitionStream for Lane {
    fn schema(&self) -> &SchemaRef {
        &self.schema
    }
    fn execute(&self, _: Arc<TaskContext>) -> SendableRecordBatchStream {
        let mut stream = RecordBatchReceiverStream::builder(self.schema.clone(), 2);
        let tx = stream.tx();
        let (from, index, parts, projection, batch) = (self.from.clone(), self.index, self.parts.clone(), self.projection.clone(), self.batch);
        stream.spawn_blocking(move || {
            let table = &from.file.tables[index];
            let bad = |e: cobalt_bacpac::Error| DataFusionError::Execution(format!("{}: {e}", table.name));
            for p in &parts {
                let mut r = from.file.read(table, p, projection.as_deref(), batch).map_err(bad)?;
                while let Some(b) = r.next_batch().map_err(bad)? {
                    // the query has what it needs, or was cancelled
                    if tx.blocking_send(Ok(b)).is_err() {
                        return Ok(());
                    }
                }
            }
            Ok(())
        });
        stream.build()
    }
}

/// Parts for each of at most `n` readers, so that they have about as much to do: the largest first,
/// each to the one that has the least.
fn spread(parts: &[Part], n: usize) -> Vec<Vec<Part>> {
    let mut lanes: Vec<(u64, Vec<Part>)> = vec![(0, Vec::new()); n.min(parts.len()).max(1)];
    let mut parts = parts.to_vec();
    parts.sort_by_key(|p| std::cmp::Reverse(p.size));
    for p in parts {
        let lane = lanes.iter_mut().min_by_key(|l| l.0).unwrap();
        lane.0 += p.size;
        lane.1.push(p);
    }
    lanes.into_iter().map(|l| l.1).collect()
}

#[async_trait]
impl TableProvider for BacpacTable {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn schema(&self) -> SchemaRef {
        self.table().schema.clone()
    }
    fn table_type(&self) -> TableType {
        TableType::Base
    }
    async fn scan(&self, state: &dyn Session, projection: Option<&Vec<usize>>, _: &[Expr], limit: Option<usize>) -> Result<Arc<dyn ExecutionPlan>> {
        let schema = match projection {
            Some(p) => Arc::new(self.table().schema.project(p)?),
            None => self.table().schema.clone(),
        };
        let lanes: Vec<Arc<dyn PartitionStream>> = spread(&self.table().parts, state.config().target_partitions())
            .into_iter()
            .map(|parts| Arc::new(Lane { from: self.from.clone(), index: self.index, parts, projection: projection.cloned(), batch: state.config().batch_size(), schema: schema.clone() }) as _)
            .collect();
        let rows = self.from.rows.lock().get(&self.index).map_or_else(|| self.table().rows_estimate(), |n| *n) as usize;
        let read = StreamingTableExec::try_new(schema, lanes, None, None, false, limit)?;
        Ok(Arc::new(Scan { read: Arc::new(read), rows }))
    }
}

/// The reading of a table, with about how many rows it gives: the planner puts the smaller side of
/// a join in memory, and can't tell which that is from the stream alone.
#[derive(Debug)]
struct Scan {
    read: Arc<dyn ExecutionPlan>,
    rows: usize,
}

impl DisplayAs for Scan {
    fn fmt_as(&self, t: DisplayFormatType, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "BacpacScan: about {} rows, ", self.rows)?;
        self.read.fmt_as(t, f)
    }
}

impl ExecutionPlan for Scan {
    fn name(&self) -> &'static str {
        "BacpacScan"
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn properties(&self) -> &Arc<PlanProperties> {
        self.read.properties()
    }
    fn children(&self) -> Vec<&Arc<dyn ExecutionPlan>> {
        Vec::new()
    }
    fn with_new_children(self: Arc<Self>, _: Vec<Arc<dyn ExecutionPlan>>) -> Result<Arc<dyn ExecutionPlan>> {
        Ok(self)
    }
    fn execute(&self, partition: usize, context: Arc<TaskContext>) -> Result<SendableRecordBatchStream> {
        self.read.execute(partition, context)
    }
    fn metrics(&self) -> Option<MetricsSet> {
        self.read.metrics()
    }
    fn fetch(&self) -> Option<usize> {
        self.read.fetch()
    }
    fn with_fetch(&self, limit: Option<usize>) -> Option<Arc<dyn ExecutionPlan>> {
        Some(Arc::new(Scan { read: self.read.with_fetch(limit)?, rows: self.rows }))
    }
    fn partition_statistics(&self, partition: Option<usize>) -> Result<Statistics> {
        let schema = self.schema();
        let mut rows = self.rows.min(self.fetch().unwrap_or(usize::MAX));
        if partition.is_some() {
            rows = rows.div_ceil(self.properties().partitioning.partition_count().max(1));
        }
        // text is about 32 bytes
        let width: usize = schema.fields().iter().map(|f| f.data_type().primitive_width().unwrap_or(32)).sum();
        Ok(Statistics { num_rows: Precision::Inexact(rows), total_byte_size: Precision::Inexact(rows * width), column_statistics: Statistics::unknown_column(&schema) })
    }
}

/// The file as DataFusion's catalog, with names in any case.
#[derive(Clone)]
struct Names(Arc<Mounted>);

impl std::fmt::Debug for Names {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0.name)
    }
}

impl CatalogProvider for Names {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn schema_names(&self) -> Vec<String> {
        self.0.schemas().into_iter().map(str::to_string).collect()
    }
    fn schema(&self, name: &str) -> Option<Arc<dyn SchemaProvider>> {
        let all = self.0.schemas();
        let own = all.get(name).or_else(|| all.iter().find(|s| s.eq_ignore_ascii_case(name)))?.to_string();
        Some(Arc::new(NamesIn { of: Arc::clone(&self.0), schema: own }))
    }
}

struct NamesIn {
    of: Arc<Mounted>,
    schema: String,
}

impl std::fmt::Debug for NamesIn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}", self.of.name, self.schema)
    }
}

#[async_trait]
impl SchemaProvider for NamesIn {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn table_names(&self) -> Vec<String> {
        self.of.file.tables.iter().filter(|t| t.name.schema == self.schema && t.problem.is_none()).map(|t| t.name.name.clone()).collect()
    }
    async fn table(&self, name: &str) -> Result<Option<Arc<dyn TableProvider>>> {
        if let Some(i) = self.of.find(&self.schema, name) {
            let t = &self.of.file.tables[i];
            return match &t.problem {
                Some(p) => Err(DataFusionError::Plan(format!("Cobalt can't read the rows of {}: {p}", t.name))),
                None => Ok(Some(Arc::new(self.of.table(i)))),
            };
        }
        let module = self.of.file.reading.schema.modules.iter().find(|m| m.name.schema == self.schema && m.name.name.eq_ignore_ascii_case(name));
        match module {
            Some(m) => {
                let what = if m.kind == ModuleKind::View { "a view" } else { "code" };
                Err(DataFusionError::Plan(format!("{} is {what}, and the file has no rows for it. To read its SQL, right-click it in the Servers tree and choose Script as.", m.name)))
            }
            None => Ok(None),
        }
    }
    fn table_exist(&self, name: &str) -> bool {
        self.of.find(&self.schema, name).is_some()
    }
}
