//! `SET STATISTICS IO` and `SET STATISTICS TIME` messages as a table.
//!
//! SQL Server prints them as informational messages:
//!
//! ```text
//! Table 'big'. Scan count 1, logical reads 8504, physical reads 0, page server reads 0, read-ahead reads 0, …
//!  SQL Server parse and compile time:
//!    CPU time = 0 ms, elapsed time = 3 ms.
//!  SQL Server Execution Times:
//!    CPU time = 15 ms,  elapsed time = 20 ms.
//! ```
//!
//! The IO lines of a statement come before its execution times, so each "Execution Times"
//! message closes a statement.

use serde::Serialize;

/// One `Table '…'.` line.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct TableIo {
    pub table: String,
    pub scan_count: u64,
    pub logical_reads: u64,
    pub physical_reads: u64,
    pub read_ahead_reads: u64,
    pub lob_logical_reads: u64,
    pub lob_physical_reads: u64,
    pub lob_read_ahead_reads: u64,
    /// Every counter on the line, as printed (`page server reads`, `segment reads`, …).
    pub counters: Vec<(String, u64)>,
}

/// The IO and times of one statement.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct StatementStats {
    pub tables: Vec<TableIo>,
    pub cpu_ms: Option<u64>,
    pub elapsed_ms: Option<u64>,
    pub compile_cpu_ms: Option<u64>,
    pub compile_elapsed_ms: Option<u64>,
}

impl StatementStats {
    fn is_empty(&self) -> bool {
        self.tables.is_empty() && self.cpu_ms.is_none() && self.compile_cpu_ms.is_none()
    }
    pub fn logical_reads(&self) -> u64 {
        self.tables.iter().map(|t| t.logical_reads).sum()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Statistics {
    pub statements: Vec<StatementStats>,
}

impl Statistics {
    pub fn is_empty(&self) -> bool {
        self.statements.is_empty()
    }
    /// Totals per table over every statement, most logical reads first.
    pub fn by_table(&self) -> Vec<TableIo> {
        let mut out: Vec<TableIo> = Vec::new();
        for t in self.statements.iter().flat_map(|s| &s.tables) {
            match out.iter_mut().find(|o| o.table == t.table) {
                Some(o) => {
                    o.scan_count += t.scan_count;
                    o.logical_reads += t.logical_reads;
                    o.physical_reads += t.physical_reads;
                    o.read_ahead_reads += t.read_ahead_reads;
                    o.lob_logical_reads += t.lob_logical_reads;
                    o.lob_physical_reads += t.lob_physical_reads;
                    o.lob_read_ahead_reads += t.lob_read_ahead_reads;
                }
                None => out.push(TableIo { counters: Vec::new(), ..t.clone() }),
            }
        }
        out.sort_by(|a, b| b.logical_reads.cmp(&a.logical_reads));
        out
    }
    pub fn total_cpu_ms(&self) -> u64 {
        self.statements.iter().filter_map(|s| s.cpu_ms).sum()
    }
    pub fn total_elapsed_ms(&self) -> u64 {
        self.statements.iter().filter_map(|s| s.elapsed_ms).sum()
    }
}

/// `Table 'big'. Scan count 1, logical reads 8504, …` → the table's counters.
pub fn parse_table_io(line: &str) -> Option<TableIo> {
    let line = line.trim();
    let rest = line.strip_prefix("Table '")?;
    let (table, rest) = rest.split_once("'.")?;
    let mut t = TableIo { table: table.to_string(), ..Default::default() };
    for part in rest.trim().trim_end_matches('.').split(',') {
        let part = part.trim();
        let Some((name, num)) = part.rsplit_once(' ') else { continue };
        let Ok(v) = num.trim().parse::<u64>() else { continue };
        let name = name.trim().to_ascii_lowercase();
        match name.as_str() {
            "scan count" => t.scan_count = v,
            "logical reads" => t.logical_reads = v,
            "physical reads" => t.physical_reads = v,
            "read-ahead reads" => t.read_ahead_reads = v,
            "lob logical reads" => t.lob_logical_reads = v,
            "lob physical reads" => t.lob_physical_reads = v,
            "lob read-ahead reads" => t.lob_read_ahead_reads = v,
            _ => {}
        }
        t.counters.push((name, v));
    }
    Some(t)
}

/// `CPU time = 15 ms,  elapsed time = 20 ms.` anywhere in the text.
fn parse_times(text: &str) -> Option<(u64, u64)> {
    let num_after = |key: &str| -> Option<u64> {
        let i = text.find(key)? + key.len();
        let rest = text[i..].trim_start().trim_start_matches('=').trim_start();
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        digits.parse().ok()
    };
    Some((num_after("CPU time")?, num_after("elapsed time")?))
}

/// The statistics in a run's messages (each item one message, which may span lines).
pub fn parse_statistics<'a>(messages: impl IntoIterator<Item = &'a str>) -> Statistics {
    let mut out = Statistics::default();
    let mut cur = StatementStats::default();
    let mut pending: Option<&'static str> = None; // a header whose times are on a later message
    for m in messages {
        for line in m.lines() {
            let l = line.trim();
            if l.is_empty() {
                continue;
            }
            if let Some(t) = parse_table_io(l) {
                cur.tables.push(t);
                continue;
            }
            let lower = l.to_ascii_lowercase();
            let kind = if lower.starts_with("sql server parse and compile time") {
                Some("compile")
            } else if lower.starts_with("sql server execution times") {
                Some("exec")
            } else {
                None
            };
            if kind.is_some() {
                pending = kind;
            }
            if let (Some(k), Some((cpu, el))) = (pending, parse_times(l)) {
                pending = None;
                if k == "compile" {
                    cur.compile_cpu_ms = Some(cur.compile_cpu_ms.unwrap_or(0) + cpu);
                    cur.compile_elapsed_ms = Some(cur.compile_elapsed_ms.unwrap_or(0) + el);
                } else {
                    cur.cpu_ms = Some(cpu);
                    cur.elapsed_ms = Some(el);
                    out.statements.push(std::mem::take(&mut cur));
                }
            }
        }
    }
    if !cur.is_empty() {
        out.statements.push(cur);
    }
    // a compile-only entry (SET statements, the batch's own compile) folds into the next statement
    let mut merged: Vec<StatementStats> = Vec::new();
    let mut carry: Option<(u64, u64)> = None;
    for mut s in out.statements {
        if s.tables.is_empty() && s.cpu_ms.is_none() {
            if let (Some(c), Some(e)) = (s.compile_cpu_ms, s.compile_elapsed_ms) {
                let (pc, pe) = carry.unwrap_or((0, 0));
                carry = Some((pc + c, pe + e));
            }
            continue;
        }
        if let Some((c, e)) = carry.take() {
            s.compile_cpu_ms = Some(s.compile_cpu_ms.unwrap_or(0) + c);
            s.compile_elapsed_ms = Some(s.compile_elapsed_ms.unwrap_or(0) + e);
        }
        // a statement that only reports zero times and no IO (SET, DECLARE) is noise
        if s.tables.is_empty() && s.cpu_ms == Some(0) && s.elapsed_ms == Some(0) {
            continue;
        }
        merged.push(s);
    }
    Statistics { statements: merged }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IO: &str = "Table 'big'. Scan count 17, logical reads 8504, physical reads 1063, page server reads 0, read-ahead reads 45600, page server read-ahead reads 0, lob logical reads 0, lob physical reads 0, lob page server reads 0, lob read-ahead reads 0, lob page server read-ahead reads 0.";

    #[test]
    fn table_line() {
        let t = parse_table_io(IO).unwrap();
        assert_eq!(t.table, "big");
        assert_eq!((t.scan_count, t.logical_reads, t.physical_reads, t.read_ahead_reads), (17, 8504, 1063, 45600));
        assert_eq!(t.counters.len(), 11);
        assert!(parse_table_io("Table 'Worktable'. Scan count 0, logical reads 0.").is_some());
        assert!(parse_table_io("(5 rows affected)").is_none());
    }

    #[test]
    fn statements_close_on_execution_times() {
        let msgs = [
            " SQL Server parse and compile time: \n   CPU time = 2 ms, elapsed time = 3 ms.",
            IO,
            "Table 'Worktable'. Scan count 0, logical reads 0, physical reads 0.",
            " SQL Server Execution Times:\n   CPU time = 1559 ms,  elapsed time = 7644 ms.",
            "Table 'child'. Scan count 1, logical reads 2, physical reads 0.",
            "\n SQL Server Execution Times:",
            "   CPU time = 0 ms,  elapsed time = 1 ms.",
            " SQL Server Execution Times:\n   CPU time = 0 ms,  elapsed time = 0 ms.",
        ];
        let s = parse_statistics(msgs);
        assert_eq!(s.statements.len(), 2, "{s:#?}");
        assert_eq!(s.statements[0].tables.len(), 2);
        assert_eq!(s.statements[0].cpu_ms, Some(1559));
        assert_eq!(s.statements[0].elapsed_ms, Some(7644));
        assert_eq!(s.statements[0].compile_elapsed_ms, Some(3));
        assert_eq!(s.statements[1].tables[0].table, "child");
        assert_eq!(s.statements[1].elapsed_ms, Some(1));
        assert_eq!(s.total_elapsed_ms(), 7645);
        let t = s.by_table();
        assert_eq!(t[0].table, "big");
        assert_eq!(t.len(), 3);
    }

    #[test]
    fn nothing_in_ordinary_messages() {
        assert!(parse_statistics(["(1 row affected)", "Commands completed successfully."]).is_empty());
    }
}
