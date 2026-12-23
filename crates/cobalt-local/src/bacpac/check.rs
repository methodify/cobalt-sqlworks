//! `CHECK FILE`: reads every row of every table, as a grid of tables and a report. The report has
//! no name and no value from the file, so it can be shared where the file can't.

use super::{spread, Mounted};
use arrow::array::{ArrayRef, Float64Array, Int64Array, RecordBatch, StringArray};
use arrow::datatypes::{Field, Schema};
use cobalt_core::{ColumnInfo, SqlType};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(super) fn is_check(sql: &str) -> bool {
    sql.trim().trim_end_matches(';').split_whitespace().map(str::to_ascii_lowercase).eq(["check", "file"])
}

/// What reading one table gave.
pub(super) struct Checked {
    index: usize,
    rows: u64,
    time: Duration,
    /// The error, and the error without names.
    problem: Option<(String, String)>,
    /// See `PartReader::found`.
    found: (Option<bool>, Option<bool>),
}

/// The tables in the order to check them: the largest first.
pub(super) fn order(m: &Mounted) -> Vec<usize> {
    let mut all: Vec<usize> = (0..m.file.tables.len()).collect();
    all.sort_by_key(|i| std::cmp::Reverse(m.file.tables[*i].size()));
    all
}

/// Every column of every row of a table. Blocks. `None` when `stop` says so.
pub(super) fn check(m: &Mounted, index: usize, threads: usize, stop: &(dyn Fn() -> bool + Sync)) -> Option<Checked> {
    let t = &m.file.tables[index];
    let start = Instant::now();
    let rows = AtomicU64::new(0);
    let state = parking_lot::Mutex::new((None, (None, None)));
    if let Some(p) = &t.problem {
        return Some(Checked { index, rows: 0, time: Duration::ZERO, problem: Some((p.to_string(), p.without_names())), found: (None, None) });
    }
    let read = |parts: Vec<cobalt_bacpac::Part>| -> cobalt_bacpac::Result<()> {
        for p in &parts {
            let mut r = m.file.read(t, p, None, super::BATCH_ROWS)?;
            while let Some(b) = r.next_batch()? {
                rows.fetch_add(b.num_rows() as u64, Ordering::Relaxed);
                if stop() {
                    return Ok(());
                }
            }
            state.lock().1 = r.found();
        }
        Ok(())
    };
    std::thread::scope(|s| {
        for parts in spread(&t.parts, threads) {
            s.spawn(|| {
                if let Err(e) = read(parts) {
                    state.lock().0.get_or_insert((e.to_string(), e.without_names()));
                }
            });
        }
    });
    if stop() {
        return None;
    }
    let (problem, found) = state.into_inner();
    let rows = rows.into_inner();
    if problem.is_none() {
        m.rows.lock().insert(index, rows);
    }
    Some(Checked { index, rows, time: start.elapsed(), problem, found })
}

pub(super) fn columns() -> Vec<ColumnInfo> {
    let text = || SqlType::NVarChar { len: None };
    [("schema", text()), ("table", text()), ("rows", SqlType::BigInt), ("columns", SqlType::BigInt), ("parts", SqlType::BigInt), ("mb", SqlType::Float), ("mb_zipped", SqlType::Float), ("ms", SqlType::BigInt), ("problem", text())]
        .into_iter()
        .enumerate()
        .map(|(i, (n, t))| ColumnInfo::new(n, t, n == "problem", i))
        .collect()
}

pub(super) fn batch(m: &Mounted, of: &[Checked]) -> RecordBatch {
    let t = |c: &Checked| &m.file.tables[c.index];
    let mb = |n: u64| (n as f64 / 1e4).round() / 100.0;
    let ints = |f: &dyn Fn(&Checked) -> i64| -> ArrayRef { Arc::new(of.iter().map(f).collect::<Int64Array>()) };
    let floats = |f: &dyn Fn(&Checked) -> f64| -> ArrayRef { Arc::new(of.iter().map(f).collect::<Float64Array>()) };
    let texts = |f: &dyn Fn(&Checked) -> Option<String>, i: usize| -> ArrayRef { arrow::compute::cast(&of.iter().map(f).collect::<StringArray>(), &columns()[i].sql_type.arrow_type()).expect("text") };
    let arrays = vec![
        texts(&|c| Some(t(c).name.schema.clone()), 0),
        texts(&|c| Some(t(c).name.name.clone()), 1),
        ints(&|c| c.rows as i64),
        ints(&|c| t(c).schema.fields().len() as i64),
        ints(&|c| t(c).parts.len() as i64),
        floats(&|c| mb(t(c).size())),
        floats(&|c| mb(t(c).parts.iter().map(|p| p.compressed).sum())),
        ints(&|c| c.time.as_millis() as i64),
        texts(&|c| c.problem.as_ref().map(|p| p.0.clone()), 8),
    ];
    let schema = Schema::new(columns().iter().map(|c| Field::new(&c.name, c.sql_type.arrow_type(), true)).collect::<Vec<_>>());
    RecordBatch::try_new(Arc::new(schema), arrays).expect("nine columns of one length")
}

fn count(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub(super) fn report(m: &Mounted, all: &[Checked], threads: usize) -> String {
    let f = &m.file;
    let parts = || f.tables.iter().flat_map(|t| &t.parts);
    let mb = |n: u64| format!("{} MB", count(n.div_ceil(1_000_000)));
    let (raw, zipped) = (parts().map(|p| p.size).sum::<u64>(), parts().map(|p| p.compressed).sum::<u64>());
    let time: Duration = all.iter().map(|c| c.time).sum();
    let rate = |n: u64| format!("{} MB/s", count((n as f64 / 1e6 / time.as_secs_f64().max(0.001)) as u64));
    let mut out = vec![
        format!("Bacpac report · Cobalt {}", env!("CARGO_PKG_VERSION")),
        "This report has no names or data from the file.".to_string(),
        String::new(),
        format!("File: {}. Opened in {} ms.", mb(f.size), count(m.opened.as_millis() as u64)),
        format!("Tables: {}, {} with rows. Parts: {}, the largest {}.", count(f.tables.len() as u64), count(f.tables.iter().filter(|t| !t.parts.is_empty()).count() as u64), count(parts().count() as u64), mb(parts().map(|p| p.size).max().unwrap_or(0))),
        format!("Rows: {}. Size: {}, {} zipped.", count(all.iter().map(|c| c.rows).sum()), mb(raw), mb(zipped)),
        format!("Every column of every row read in {:.1} s on {threads} threads: {} of rows, {} of the file.", time.as_secs_f64(), rate(raw), rate(zipped)),
    ];
    let tally = |what: &str, of: &dyn Fn(&Checked) -> Option<bool>, yes: &str, no: &str| {
        let n = |v: bool| all.iter().filter(|c| of(c) == Some(v)).count();
        (n(true) + n(false) > 0).then(|| format!("{what}: {} tables {yes}, {} {no}.", n(true), n(false)))
    };
    out.extend(tally("rowversion", &|c| c.found.0, "have it in the data", "don't"));
    out.extend(tally("char NOT NULL", &|c| c.found.1, "have a length before it", "don't"));
    if !f.strays.is_empty() {
        out.push(format!("Folders of rows for no table: {}.", f.strays.len()));
    }
    let mut types: BTreeMap<String, usize> = BTreeMap::new();
    for c in f.tables.iter().flat_map(|t| &t.columns) {
        *types.entry(c.sql_type.to_string().split('(').next().unwrap_or_default().to_string()).or_default() += 1;
    }
    let mut types: Vec<_> = types.into_iter().collect();
    types.sort_by_key(|t| std::cmp::Reverse(t.1));
    out.push(format!("Columns: {}.", types.iter().map(|(t, n)| format!("{} {t}", count(*n as u64))).collect::<Vec<_>>().join(", ")));

    out.extend([String::new(), "Slowest tables:".to_string()]);
    let mut slow: Vec<&Checked> = all.iter().collect();
    slow.sort_by_key(|c| std::cmp::Reverse(c.time));
    for c in slow.iter().take(10) {
        let t = &f.tables[c.index];
        out.push(format!("  {} ms: {} rows, {} columns, {} parts, {}", count(c.time.as_millis() as u64), count(c.rows), t.columns.len(), t.parts.len(), mb(t.size())));
    }

    let mut problems: BTreeMap<&str, usize> = BTreeMap::new();
    for (_, p) in all.iter().filter_map(|c| c.problem.as_ref()) {
        *problems.entry(p).or_default() += 1;
    }
    out.push(String::new());
    if problems.is_empty() {
        out.push("No problems: every row could be read.".into());
    } else {
        out.push("Tables that could not be read:".into());
        out.extend(problems.iter().map(|(p, n)| format!("  {n} × {p}")));
    }
    out.join("\n")
}
