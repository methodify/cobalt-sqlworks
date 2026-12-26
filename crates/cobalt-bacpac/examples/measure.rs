//! What reading a bacpac costs: the measurements in `docs/research/bacpac_spike.md`.
//!
//!     measure read <file> <schema.table> [column]
//!     measure query <file> <sql>            a table is "schema.table"
//!     measure parquet <file> <schema.table> <out>
//!     measure cached <folder> <sql>         over that Parquet, as the table t
//!     measure open <file>
//!     measure grow <file> <out> <copies>    every part that many times, for a large file
//!     measure wide <out> <columns> <rows>   one wide table, most of it empty text and zeros
//!     measure model <out> <tables> <columns> [parts]   that many parts of 20 KB, without real rows

use cobalt_bacpac::{Bacpac, Part, Table};
use cobalt_schema::pack::{write_package, About, Platform};
use cobalt_schema::{Column, DataType, Length, Name, Schema};
use datafusion::arrow::datatypes::SchemaRef;
use datafusion::catalog::{Session, TableProvider};
use datafusion::common::{DataFusionError, Result as DfResult};
use datafusion::datasource::TableType;
use datafusion::execution::{SendableRecordBatchStream, TaskContext};
use datafusion::logical_expr::Expr;
use datafusion::physical_plan::stream::RecordBatchReceiverStream;
use datafusion::physical_plan::streaming::{PartitionStream, StreamingTableExec};
use datafusion::physical_plan::ExecutionPlan;
use datafusion::prelude::SessionContext;
use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

const BATCH: usize = 8192;

/// The most memory this process has had, in MB.
fn peak() -> u64 {
    #[cfg(windows)]
    {
        #[repr(C)]
        #[derive(Default)]
        struct Counters {
            size: u32,
            faults: u32,
            sizes: [usize; 8],
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentProcess() -> isize;
            fn K32GetProcessMemoryInfo(process: isize, counters: *mut Counters, size: u32) -> i32;
        }
        let mut c = Counters { size: size_of::<Counters>() as u32, ..Default::default() };
        // SAFETY: the struct is PROCESS_MEMORY_COUNTERS, and its size is given
        unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.size) };
        c.sizes[0] as u64 / 1_000_000
    }
    #[cfg(not(windows))]
    0
}

/// Runs `f` for every part, on so many threads. Gives the sum of what it gives.
fn each(parts: &[Part], threads: usize, f: impl Fn(&Part) -> u64 + Sync) -> u64 {
    let (next, sum) = (AtomicUsize::new(0), Mutex::new(0));
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                while let Some(p) = parts.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let n = f(p);
                    *sum.lock().unwrap() += n;
                }
            });
        }
    });
    sum.into_inner().unwrap()
}

fn open(path: &str) -> Arc<Bacpac> {
    let t = Instant::now();
    let b = Bacpac::open(path.as_ref()).unwrap();
    println!("opened in {:.0?}: {} tables, {} parts; peak {} MB", t.elapsed(), b.tables.len(), b.tables.iter().map(|t| t.parts.len()).sum::<usize>(), peak());
    Arc::new(b)
}

fn table<'a>(b: &'a Bacpac, name: &str) -> &'a Table {
    let (s, n) = name.split_once('.').unwrap();
    b.table(s, n).expect("no such table")
}

fn read(path: &str, name: &str, column: Option<&str>) {
    let b = open(path);
    let t = table(&b, name);
    let one = column.map(|c| t.columns.iter().position(|x| x.name == c).expect("no such column")).unwrap_or(0);
    let mb = t.size() as f64 / 1e6;
    println!("{name}: {} columns, {} parts, {mb:.0} MB, {:.0} MB compressed", t.columns.len(), t.parts.len(), t.parts.iter().map(|p| p.compressed).sum::<u64>() as f64 / 1e6);
    let rows = |p: &Part, projection: Option<&[usize]>| {
        let mut r = b.read(t, p, projection, BATCH).unwrap();
        let mut n = 0;
        while let Some(x) = r.next_batch().unwrap() {
            n += x.num_rows() as u64;
        }
        n
    };
    let first = Instant::now();
    b.read(t, &t.parts[0], None, 100).unwrap().next_batch().unwrap();
    println!("first 100 rows: {:.1?}", first.elapsed());
    for threads in [1, 8, 16] {
        let say = |what: &str, f: &(dyn Fn(&Part) -> u64 + Sync)| {
            // the best of three: the first also reads the disk
            let best = (0..3).map(|_| { let s = Instant::now(); let n = each(&t.parts, threads, f); (s.elapsed(), n) }).min().unwrap();
            println!("{threads:>2} threads, {what:<12} {:>7.0} MB/s  {:>6.2} s  {}", mb / best.0.as_secs_f64(), best.0.as_secs_f64(), best.1);
        };
        say("inflate", &|p| b.inflate(p).unwrap());
        say("no columns", &|p| rows(p, Some(&[])));
        say("one column", &|p| rows(p, Some(&[one])));
        say("all columns", &|p| rows(p, None));
    }
    println!("peak {} MB", peak());
}

// ---- as a table of the local engine ----

struct Provider {
    file: Arc<Bacpac>,
    table: Table,
}

impl std::fmt::Debug for Provider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.table.name)
    }
}

/// Some of a table's parts, one after the other.
struct Lane {
    file: Arc<Bacpac>,
    table: Table,
    parts: Vec<Part>,
    projection: Option<Vec<usize>>,
    schema: SchemaRef,
}

impl std::fmt::Debug for Lane {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({} parts)", self.table.name, self.parts.len())
    }
}

impl PartitionStream for Lane {
    fn schema(&self) -> &SchemaRef {
        &self.schema
    }
    fn execute(&self, _: Arc<TaskContext>) -> SendableRecordBatchStream {
        let mut stream = RecordBatchReceiverStream::builder(self.schema.clone(), 2);
        let tx = stream.tx();
        let (file, table, parts, projection) = (self.file.clone(), self.table.clone(), self.parts.clone(), self.projection.clone());
        stream.spawn_blocking(move || {
            let bad = |e: cobalt_bacpac::Error| DataFusionError::External(Box::new(e));
            for p in &parts {
                let mut r = file.read(&table, p, projection.as_deref(), BATCH).map_err(bad)?;
                while let Some(b) = r.next_batch().map_err(bad)? {
                    // the query has what it needs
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

#[async_trait::async_trait]
impl TableProvider for Provider {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn schema(&self) -> SchemaRef {
        self.table.schema.clone()
    }
    fn table_type(&self) -> TableType {
        TableType::Base
    }
    async fn scan(&self, state: &dyn Session, projection: Option<&Vec<usize>>, _: &[Expr], limit: Option<usize>) -> DfResult<Arc<dyn ExecutionPlan>> {
        let schema = match projection {
            Some(p) => Arc::new(self.table.schema.project(p)?),
            None => self.table.schema.clone(),
        };
        // the largest first, each to the lane that has the least
        let n = state.config().target_partitions().min(self.table.parts.len()).max(1);
        let mut lanes: Vec<(u64, Vec<Part>)> = vec![(0, Vec::new()); n];
        let mut parts = self.table.parts.clone();
        parts.sort_by_key(|p| std::cmp::Reverse(p.size));
        for p in parts {
            let lane = lanes.iter_mut().min_by_key(|l| l.0).unwrap();
            lane.0 += p.size;
            lane.1.push(p);
        }
        let lanes: Vec<Arc<dyn PartitionStream>> =
            lanes.into_iter().map(|(_, parts)| Arc::new(Lane { file: self.file.clone(), table: self.table.clone(), parts, projection: projection.cloned(), schema: schema.clone() }) as _).collect();
        Ok(Arc::new(StreamingTableExec::try_new(schema, lanes, None, None, false, limit)?))
    }
}

async fn query(path: &str, sql: &str) {
    let b = open(path);
    let ctx = SessionContext::new();
    for t in &b.tables {
        ctx.register_table(datafusion::common::TableReference::bare(format!("{}.{}", t.name.schema, t.name.name)), Arc::new(Provider { file: b.clone(), table: t.clone() })).unwrap();
    }
    run(&ctx, sql).await;
}

/// The same over a folder of Parquet, as the table `t`.
async fn cached(folder: &str, sql: &str) {
    let ctx = SessionContext::new();
    ctx.register_parquet("t", folder, Default::default()).await.unwrap();
    run(&ctx, sql).await;
}

async fn run(ctx: &SessionContext, sql: &str) {
    for _ in 0..2 {
        let s = Instant::now();
        let out = ctx.sql(sql).await.unwrap().collect().await.unwrap();
        println!("{:.2?}, {} rows, peak {} MB", s.elapsed(), out.iter().map(|b| b.num_rows()).sum::<usize>(), peak());
        if out.iter().map(|b| b.num_rows()).sum::<usize>() < 6 {
            println!("{}", arrow::util::pretty::pretty_format_batches(&out).unwrap());
        }
    }
}

fn to_parquet(path: &str, name: &str, out: &str) {
    let b = open(path);
    let t = table(&b, name);
    let s = Instant::now();
    std::fs::create_dir_all(out).unwrap();
    let bytes = each(&t.parts, 8, |p| {
        let file = format!("{out}/{}.parquet", p.name);
        let properties = parquet::file::properties::WriterProperties::builder().set_compression(parquet::basic::Compression::ZSTD(Default::default())).build();
        let mut w = parquet::arrow::ArrowWriter::try_new(std::fs::File::create(&file).unwrap(), t.schema.clone(), Some(properties)).unwrap();
        let mut r = b.read(t, p, None, BATCH).unwrap();
        while let Some(x) = r.next_batch().unwrap() {
            w.write(&x).unwrap();
        }
        w.close().unwrap();
        std::fs::metadata(&file).unwrap().len()
    });
    println!("{name}: {:.0} MB of rows to {:.0} MB of Parquet in {:.2?} on 8 threads; peak {} MB", t.size() as f64 / 1e6, bytes as f64 / 1e6, s.elapsed(), peak());
}

// ---- large files ----

fn grow(path: &str, out: &str, copies: usize) {
    let mut from = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let mut to = zip::ZipWriter::new(std::io::BufWriter::new(std::fs::File::create(out).unwrap()));
    for i in 0..from.len() {
        let name = from.by_index_raw(i).unwrap().name().to_string();
        let n = if name.starts_with("Data/") { copies } else { 1 };
        for k in 0..n {
            let name = if k == 0 { name.clone() } else { name.replace("/TableData-", &format!("/TableData-{k}-")) };
            to.raw_copy_file_rename(from.by_index_raw(i).unwrap(), name).unwrap();
        }
    }
    to.finish().unwrap().flush().unwrap();
}

fn column(name: String, t: DataType, nullable: bool) -> Column {
    Column { name, data_type: t, nullable, ..Default::default() }
}

/// Like a table of a business system: text that is mostly empty, numbers that are mostly zero.
fn wide_table(name: &str, columns: usize) -> cobalt_schema::Table {
    let kind = |i: usize| match i % 5 {
        0 => column(format!("Text{i}"), DataType::built_in("nvarchar", Some(Length::Of(60)), None, None), false),
        1 => column(format!("Number{i}"), DataType::built_in("int", None, None, None), false),
        2 => column(format!("Amount{i}"), DataType::built_in("numeric", None, Some(32), Some(6)), false),
        3 => column(format!("Id{i}"), DataType::built_in("bigint", None, None, None), false),
        _ => column(format!("At{i}"), DataType::built_in("datetime", None, None, None), false),
    };
    cobalt_schema::Table { name: Name::new("dbo", name), ansi_nulls: true, columns: (0..columns).map(kind).collect(), ..Default::default() }
}

fn package(schema: &Schema, out: &str) -> zip::ZipWriter<std::fs::File> {
    let about = About { name: "made".into(), platform: Platform::SqlServer(16), at: "2026-12-23T00:00:00Z".into(), product_version: "0".into() };
    write_package(schema, &about, std::fs::File::create(out).unwrap()).unwrap();
    zip::ZipWriter::new_append(std::fs::OpenOptions::new().read(true).write(true).open(out).unwrap()).unwrap()
}

fn wide(out: &str, columns: usize, rows: usize) {
    let t = wide_table("WIDE", columns);
    let mut zip = package(&Schema { tables: vec![t], ..Default::default() }, out);
    let parts = 32;
    let mut x = 88172645463325252u64;
    let mut random = move || { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x };
    for p in 0..parts {
        zip.start_file(format!("Data/dbo.WIDE/TableData-{p:03}-00000.BCP"), zip::write::SimpleFileOptions::default()).unwrap();
        let mut b = Vec::new();
        for _ in 0..rows / parts {
            for i in 0..columns {
                let r = random();
                let set = r % 4 == 0;
                match i % 5 {
                    0 => {
                        let s = if set { format!("{:X}", r % 100_000_000) } else { String::new() };
                        b.extend((s.len() as u16 * 2).to_le_bytes());
                        b.extend(s.encode_utf16().flat_map(u16::to_le_bytes));
                    }
                    1 => b.extend((if set { r as i32 % 1000 } else { 0 }).to_le_bytes()),
                    2 => {
                        b.extend([19, 32, 6, 1]);
                        b.extend((if set { r as u128 % 100_000_000 } else { 0 }).to_le_bytes());
                    }
                    3 => b.extend((if set { 5_637_144_576 + (r % 1_000_000) as i64 } else { 0 }).to_le_bytes()),
                    _ => {
                        b.extend((if set { 44_000 + (r % 2000) as i32 } else { 0 }).to_le_bytes());
                        b.extend(0u32.to_le_bytes());
                    }
                }
            }
            if b.len() > 1 << 20 {
                zip.write_all(&b).unwrap();
                b.clear();
            }
        }
        zip.write_all(&b).unwrap();
    }
    zip.finish().unwrap();
}

#[tokio::main]
async fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let a: Vec<&str> = a.iter().map(String::as_str).collect();
    match a[..] {
        ["read", file, table] => read(file, table, None),
        ["read", file, table, column] => read(file, table, Some(column)),
        ["query", file, sql] => query(file, sql).await,
        ["cached", folder, sql] => cached(folder, sql).await,
        ["parquet", file, table, out] => to_parquet(file, table, out),
        ["open", file] => {
            cobalt_core::diag::start();
            drop(open(file));
            println!("{}", cobalt_core::diag::report(&[]));
        }
        ["grow", file, out, copies] => grow(file, out, copies.parse().unwrap()),
        ["wide", out, columns, rows] => wide(out, columns.parse().unwrap(), rows.parse().unwrap()),
        ["model", out, tables, columns, ref parts @ ..] => {
            let tables: usize = tables.parse().unwrap();
            let schema = (0..tables).map(|n: usize| wide_table(&format!("TABLE{n}"), columns.parse().unwrap())).collect();
            let mut zip = package(&Schema { tables: schema, ..Default::default() }, out);
            let filler: Vec<u8> = (0..20_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
            let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            for i in 0..parts.first().map_or(0, |p| p.parse::<usize>().unwrap()) {
                zip.start_file(format!("Data/dbo.TABLE{}/TableData-{:03}-00000.BCP", i % tables, i / tables), stored).unwrap();
                zip.write_all(&filler).unwrap();
            }
            zip.finish().unwrap();
        }
        _ => println!("see the top of this file"),
    }
}
