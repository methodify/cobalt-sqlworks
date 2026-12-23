//! Plain-language findings over a statement's plan: a one-sentence verdict and ranked
//! findings, each with its share of the statement, a confidence and a fix.
//!
//! The rules read only the plan model, so they apply to every engine whose plan is converted
//! to it (showplan XML, PostgreSQL and DuckDB EXPLAIN). See `docs/design/plan_insights.md`.

use crate::icons::{icon_for, IconCategory, OpIcon};
use crate::model::{Node, PlanSource, Statement, WarningKind};
use crate::summary::fmt_thousands;
use serde::Serialize;

/// What a finding is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum FindingKind {
    WideRead,
    KeyLookup,
    Spill,
    ImplicitConversion,
    EstimateError,
    MissingIndex,
    ParallelSkew,
    NoJoinPredicate,
    MemoryGrant,
    NoStatistics,
}

impl FindingKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::WideRead => "Reads many, keeps few",
            Self::KeyLookup => "Key lookup",
            Self::Spill => "Spill to tempdb",
            Self::ImplicitConversion => "Implicit conversion",
            Self::EstimateError => "Estimate error",
            Self::MissingIndex => "Missing index",
            Self::ParallelSkew => "Parallel skew",
            Self::NoJoinPredicate => "No join predicate",
            Self::MemoryGrant => "Memory grant",
            Self::NoStatistics => "No statistics",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum Severity {
    High,
    Medium,
    Low,
}

impl Severity {
    pub fn label(self) -> &'static str {
        match self {
            Self::High => "High",
            Self::Medium => "Medium",
            Self::Low => "Low",
        }
    }
}

/// Where a finding's evidence comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Confidence {
    /// Run-time counters or a warning the server raised.
    Observed,
    /// The optimizer's estimates only.
    Estimated,
}

impl Confidence {
    pub fn label(self) -> &'static str {
        match self {
            Self::Observed => "observed",
            Self::Estimated => "estimated",
        }
    }
}

/// What a share is a share of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum ShareBasis {
    /// The operator's own elapsed time over the statement's.
    Time,
    /// The operator's own estimated cost over the statement's.
    Cost,
}

impl ShareBasis {
    pub fn label(self) -> &'static str {
        match self {
            Self::Time => "of the elapsed time",
            Self::Cost => "of the estimated cost",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Finding {
    pub kind: FindingKind,
    pub severity: Severity,
    pub confidence: Confidence,
    /// The operator (index into `Statement::nodes`), when the finding is about one.
    pub node: Option<usize>,
    /// 0–1, of `basis`.
    pub share: Option<f64>,
    pub basis: ShareBasis,
    /// One short line: "Scan of dbo.big reads 2,000,000 rows to keep 12".
    pub title: String,
    /// What happens, in a sentence or two.
    pub detail: String,
    /// What to do about it.
    pub fix: String,
    /// A statement to run, when there is a safe one to offer.
    pub sql: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Insights {
    /// One sentence.
    pub verdict: String,
    pub findings: Vec<Finding>,
    pub basis: ShareBasis,
}

/// Own elapsed time per operator (ms), when the plan has timings. Row-mode times include the
/// children's, so the slowest child is taken off; batch-mode times are the operator's own.
fn own_elapsed(stmt: &Statement) -> Option<Vec<f64>> {
    if !stmt.nodes.iter().any(|n| n.actual.as_ref().is_some_and(|a| a.elapsed_ms > 0 || a.elapsed_exact_ms.is_some_and(|e| e > 0.0))) {
        return None;
    }
    Some(
        stmt.nodes
            .iter()
            .map(|n| {
                let Some(a) = &n.actual else { return 0.0 };
                let batch = a.execution_mode.as_deref().is_some_and(|m| m.eq_ignore_ascii_case("batch"));
                let own = a.elapsed_exact_ms.unwrap_or(a.elapsed_ms as f64);
                if batch {
                    return own;
                }
                let kids = n
                    .children
                    .iter()
                    .filter_map(|&c| stmt.nodes[c].actual.as_ref())
                    .filter(|c| !c.execution_mode.as_deref().is_some_and(|m| m.eq_ignore_ascii_case("batch")))
                    .map(|c| c.elapsed_exact_ms.unwrap_or(c.elapsed_ms as f64))
                    .fold(0.0f64, f64::max);
                (own - kids).max(0.0)
            })
            .collect(),
    )
}

struct Ctx<'a> {
    stmt: &'a Statement,
    own_time: Option<Vec<f64>>,
    total_time: f64,
    basis: ShareBasis,
}

impl Ctx<'_> {
    fn share(&self, node: usize) -> f64 {
        match &self.own_time {
            Some(t) if self.total_time > 0.0 => (t[node] / self.total_time).clamp(0.0, 1.0),
            _ => (self.stmt.nodes[node].cost_pct / 100.0).clamp(0.0, 1.0),
        }
    }
    fn observed(&self, n: &Node) -> Confidence {
        if n.actual.is_some() {
            Confidence::Observed
        } else {
            Confidence::Estimated
        }
    }
}

fn is_scan(n: &Node) -> bool {
    let icon = icon_for(&n.physical_op, &n.logical_op, n.object.as_ref());
    icon.category() == IconCategory::Scan && icon != OpIcon::ColumnstoreIndexScan && icon != OpIcon::ConstantScan
}

fn is_seek(n: &Node) -> bool {
    matches!(icon_for(&n.physical_op, &n.logical_op, n.object.as_ref()), OpIcon::IndexSeek | OpIcon::ClusteredIndexSeek)
}

fn object_name(n: &Node) -> String {
    n.object.as_ref().map(|o| o.table_name()).filter(|s| !s.is_empty()).unwrap_or_else(|| n.physical_op.clone())
}

/// Rows out per execution, actual when known.
fn rows_out(n: &Node) -> f64 {
    n.actual.as_ref().map(|a| a.rows as f64).unwrap_or(n.est_rows_all_executions.unwrap_or(n.est_rows * n.est_executions.unwrap_or(1.0)))
}

fn rows_read(n: &Node) -> Option<f64> {
    n.actual
        .as_ref()
        .and_then(|a| a.rows_read)
        .map(|r| r as f64)
        .or_else(|| n.est_rows_read.map(|r| r * n.est_executions.unwrap_or(1.0)))
        .or_else(|| n.property("TableCardinality").and_then(|v| v.parse::<f64>().ok()).filter(|_| n.predicate.is_some()))
}

fn pct(f: f64) -> String {
    let p = f * 100.0;
    if p >= 10.0 || p == 0.0 {
        format!("{p:.0}%")
    } else {
        format!("{p:.1}%")
    }
}

/// The plain-language findings for one statement.
pub fn analyze(stmt: &Statement) -> Insights {
    let own_time = own_elapsed(stmt);
    let total_time = match &own_time {
        Some(t) => stmt.query_time_ms.map(|(_, e)| e as f64).filter(|e| *e > 0.0).unwrap_or_else(|| t.iter().sum()),
        None => 0.0,
    };
    let basis = if own_time.is_some() && total_time > 0.0 { ShareBasis::Time } else { ShareBasis::Cost };
    let cx = Ctx { stmt, own_time, total_time, basis };
    let mut out: Vec<Finding> = Vec::new();

    for n in &stmt.nodes {
        wide_read(&cx, n, &mut out);
        key_lookup(&cx, n, &mut out);
        estimate_error(&cx, n, &mut out);
        parallel_skew(&cx, n, &mut out);
        for w in &n.warnings {
            node_warning(&cx, n, &w.kind, &w.detail, &mut out);
        }
    }
    for w in &stmt.warnings {
        statement_warning(&cx, &w.kind, &w.detail, &mut out);
    }
    missing_indexes(&cx, &mut out);

    out.sort_by(|a, b| {
        a.severity
            .cmp(&b.severity)
            .then(b.share.unwrap_or(0.0).partial_cmp(&a.share.unwrap_or(0.0)).unwrap_or(std::cmp::Ordering::Equal))
    });
    let verdict = verdict(&cx, &out);
    Insights { verdict, findings: out, basis }
}

fn verdict(cx: &Ctx, findings: &[Finding]) -> String {
    let stmt = cx.stmt;
    if !stmt.has_plan() {
        return "This statement has no query plan.".into();
    }
    let more = |n: usize| match n {
        0 => String::new(),
        1 => " One more finding below.".into(),
        n => format!(" {n} more findings below."),
    };
    if let Some(top) = findings.first() {
        let share = top.share.filter(|s| *s >= 0.01).map(|s| format!(" ({} {})", pct(s), top.basis.label())).unwrap_or_default();
        let lead = match top.severity {
            Severity::High => "Main problem",
            Severity::Medium => "Worth a look",
            Severity::Low => "Nothing serious",
        };
        return format!("{lead}: {}{share}.{}", top.title, more(findings.len() - 1));
    }
    // no findings: name the costliest step
    let top = (0..stmt.nodes.len()).max_by(|&a, &b| cx.share(a).partial_cmp(&cx.share(b)).unwrap_or(std::cmp::Ordering::Equal));
    match top {
        Some(i) => {
            let n = &stmt.nodes[i];
            let what = match &n.object {
                Some(o) if !o.table_name().is_empty() => format!("{} on {}", n.physical_op, o.table_name()),
                _ => n.physical_op.clone(),
            };
            format!("No problems found. The costliest step is the {what} ({} {}).", pct(cx.share(i)), cx.basis.label())
        }
        None => "No problems found.".into(),
    }
}


fn wide_read(cx: &Ctx, n: &Node, out: &mut Vec<Finding>) {
    // no filter, nothing kept back: a TOP's row goal or a plain read of the table
    if !(is_scan(n) || is_seek(n)) || n.is_lookup() || n.predicate.is_none() {
        return;
    }
    let Some(read) = rows_read(n) else { return };
    let kept = rows_out(n);
    if read < 10_000.0 || kept >= read * 0.1 {
        return;
    }
    let share = cx.share(n.index);
    let severity = if share >= 0.25 { Severity::High } else if share >= 0.05 { Severity::Medium } else { Severity::Low };
    let table = object_name(n);
    let verb = if is_scan(n) { "Scan" } else { "Seek" };
    let sql = cx
        .stmt
        .missing_indexes
        .iter()
        .find(|m| n.object.as_ref().is_some_and(|o| o.table.as_deref() == Some(m.table.as_str())))
        .map(|m| m.create_index_sql());
    let filter = n.predicate.as_deref().map(|p| format!(" The filter it applies: {}.", short(p, 160))).unwrap_or_default();
    out.push(Finding {
        kind: FindingKind::WideRead,
        severity,
        confidence: if n.actual.as_ref().is_some_and(|a| a.rows_read.is_some()) { Confidence::Observed } else { Confidence::Estimated },
        node: Some(n.index),
        share: Some(share),
        basis: cx.basis,
        title: format!("{verb} of {table} reads {} rows to keep {}", fmt_thousands(read), fmt_thousands(kept)),
        detail: format!("Under {} of the rows it reads survive the filter.{filter}", pct((kept / read).max(0.0001)).replace("0.0%", "0.1%")),
        fix: if sql.is_some() {
            "An index on the filtered columns lets the server seek to the rows it needs. The server suggested one.".into()
        } else {
            "An index whose leading columns are the filtered ones lets the server seek to the rows it needs instead of reading past the rest.".into()
        },
        sql,
    });
}

fn key_lookup(cx: &Ctx, n: &Node, out: &mut Vec<Finding>) {
    if !n.is_lookup() {
        return;
    }
    let execs = n.actual.as_ref().map(|a| a.executions as f64).or(n.est_executions).unwrap_or(1.0);
    if execs < 100.0 {
        return;
    }
    let share = cx.share(n.index);
    let severity = if execs >= 10_000.0 || share >= 0.25 { Severity::High } else if execs >= 1_000.0 || share >= 0.05 { Severity::Medium } else { Severity::Low };
    // the seek that feeds it: the other child of the Nested Loops above
    let seek_index = n.parent.and_then(|p| {
        cx.stmt.nodes[p].children.iter().map(|&c| &cx.stmt.nodes[c]).find(|c| c.index != n.index && c.object.is_some()).and_then(|c| c.object.as_ref()).and_then(|o| o.index.clone())
    });
    let cols: Vec<String> = n.output_list.iter().map(|c| c.rsplit('.').next().unwrap_or(c).trim_matches(|ch| ch == '[' || ch == ']').to_string()).collect();
    let cols_text = if cols.is_empty() { "the columns it fetches".to_string() } else { cols.join(", ") };
    let ix = seek_index.map(|i| format!("the index {i}")).unwrap_or_else(|| "the index the query seeks on".into());
    out.push(Finding {
        kind: FindingKind::KeyLookup,
        severity,
        confidence: cx.observed(n),
        node: Some(n.index),
        share: Some(share),
        basis: cx.basis,
        title: format!("{} into {} runs {} times", n.physical_op, object_name(n), fmt_thousands(execs)),
        detail: "For every row the index seek finds, the server goes back to the table for columns the index lacks.".into(),
        fix: format!("Add {cols_text} to {ix} as INCLUDE columns, or select fewer columns."),
        sql: None,
    });
}

/// Per-execution rows: (estimated, actual).
fn est_vs_actual(n: &Node) -> Option<(f64, f64)> {
    let a = n.actual.as_ref()?;
    // a parallel operator counts an execution per thread, while its estimate covers them all
    let execs = if n.parallel { (a.executions as f64 / a.threads.max(1) as f64).max(1.0) } else { a.executions.max(1) as f64 };
    Some((n.est_rows, a.rows as f64 / execs))
}

fn estimate_error(cx: &Ctx, n: &Node, out: &mut Vec<Finding>) {
    // a parallel Top N keeps N rows on every thread, which reads as a 'wrong' estimate
    if n.parallel && n.logical_op.starts_with("Top") {
        return;
    }
    let Some(ratio) = cx.stmt.estimate_error(n.index) else { return };
    if ratio < 10.0 {
        return;
    }
    // report where the error starts: no child is itself off by 10×
    if n.children.iter().any(|&c| cx.stmt.estimate_error(c).is_some_and(|r| r >= 10.0)) {
        return;
    }
    let (e, a) = est_vs_actual(n).unwrap_or_default();
    let share = cx.share(n.index);
    let severity = if ratio >= 100.0 { Severity::High } else { Severity::Medium };
    // the table whose statistics drive it: this operator's, or the nearest one below
    let mut table_node = Some(n.index);
    while let Some(i) = table_node {
        let t = &cx.stmt.nodes[i];
        if t.object.as_ref().is_some_and(|o| o.table.is_some()) {
            break;
        }
        table_node = t.children.first().copied();
    }
    // a function's or a CTE's rows have no statistics to refresh
    let obj = table_node.map(|i| &cx.stmt.nodes[i]).filter(|n| !matches!(n.physical_op.as_str(), "Function Scan" | "CTE Scan")).and_then(|n| n.object.clone());
    let source = cx.stmt.source;
    let sql = obj.as_ref().filter(|o| o.table.is_some()).and_then(|o| match source {
        PlanSource::SqlServer => {
            let b = |s: &str| format!("[{}]", s.replace(']', "]]"));
            Some(match &o.schema {
                Some(s) => format!("UPDATE STATISTICS {}.{};", b(s), b(o.table.as_deref().unwrap_or_default())),
                None => format!("UPDATE STATISTICS {};", b(o.table.as_deref().unwrap_or_default())),
            })
        }
        PlanSource::Postgres => Some(format!("ANALYZE {};", o.table_name())),
        PlanSource::DuckDb => None,
    });
    let dir = if a > e { "more" } else { "fewer" };
    out.push(Finding {
        kind: FindingKind::EstimateError,
        severity,
        confidence: Confidence::Observed,
        node: Some(n.index),
        share: Some(share),
        basis: cx.basis,
        title: format!("{} returned {} rows where {} were estimated", n.physical_op, fmt_thousands(a), fmt_thousands(e)),
        detail: format!("{:.0}× {dir} rows than the optimizer planned for. Every choice above this operator (join type, memory grant, parallelism) was made for the wrong number.", ratio),
        fix: match &obj {
            Some(o) if o.table.is_some() && source == PlanSource::Postgres => format!("Run ANALYZE on {}. If that does not help, look for functions on columns, correlated columns (CREATE STATISTICS … (dependencies)), or a parameter value unlike the one the plan was made for.", o.table_name()),
            Some(o) if o.table.is_some() && source == PlanSource::DuckDb => format!("DuckDB keeps its statistics itself; look for functions on {}'s columns or filters on correlated columns.", o.table_name()),
            Some(o) if o.table.is_some() => format!("Update the statistics on {}. If that does not help, look for functions on columns, table variables, or a parameter value unlike the one the plan was compiled for.", o.table_name()),
            _ => "Look for functions on columns, table variables, or a parameter value unlike the one the plan was compiled for.".into(),
        },
        sql,
    });
}

fn parallel_skew(cx: &Ctx, n: &Node, out: &mut Vec<Finding>) {
    let Some(a) = &n.actual else { return };
    if !n.parallel || a.thread_rows.len() < 2 || a.rows < 10_000 {
        return;
    }
    let total: u64 = a.thread_rows.iter().sum();
    let max = *a.thread_rows.iter().max().unwrap_or(&0);
    let avg = total as f64 / a.thread_rows.len() as f64;
    if avg <= 0.0 || (max as f64) < avg * 2.0 {
        return;
    }
    // only the lowest skewed operator: its children are balanced
    let child_skewed = n.children.iter().any(|&c| {
        let ch = &cx.stmt.nodes[c];
        ch.actual.as_ref().is_some_and(|ca| {
            let t: u64 = ca.thread_rows.iter().sum();
            let m = *ca.thread_rows.iter().max().unwrap_or(&0);
            ch.parallel && ca.thread_rows.len() >= 2 && ca.rows >= 10_000 && (m as f64) >= 2.0 * t as f64 / ca.thread_rows.len() as f64
        })
    });
    if child_skewed {
        return;
    }
    out.push(Finding {
        kind: FindingKind::ParallelSkew,
        severity: Severity::Medium,
        confidence: Confidence::Observed,
        node: Some(n.index),
        share: Some(cx.share(n.index)),
        basis: cx.basis,
        title: format!("{} ran unevenly: one of {} threads did {} of the rows", n.physical_op, a.thread_rows.len(), pct(max as f64 / total as f64)),
        detail: "A parallel operator is only as fast as its busiest thread; the others sat idle.".into(),
        fix: "Usually skewed data (one key with most of the rows) or an estimate error below; a different join or distribution column can help.".into(),
        sql: None,
    });
}

fn short(s: &str, max: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() > max {
        format!("{}…", s.chars().take(max).collect::<String>())
    } else {
        s
    }
}

fn node_warning(cx: &Ctx, n: &Node, kind: &WarningKind, detail: &str, out: &mut Vec<Finding>) {
    match kind {
        WarningKind::SpillToTempDb | WarningKind::SortSpill | WarningKind::HashSpill | WarningKind::ExchangeSpill => {
            if out.iter().any(|f| f.kind == FindingKind::Spill && f.node == Some(n.index)) {
                return;
            }
            let what = match kind {
                WarningKind::SortSpill => "sort",
                WarningKind::HashSpill => "hash table",
                WarningKind::ExchangeSpill => "exchange",
                _ => n.physical_op.as_str(),
            };
            let writes = attr(detail, "WritesToTempDb").map(|w| format!(", writing {} pages to tempdb", fmt_thousands(w))).unwrap_or_default();
            out.push(Finding {
                kind: FindingKind::Spill,
                severity: Severity::High,
                confidence: Confidence::Observed,
                node: Some(n.index),
                share: Some(cx.share(n.index)),
                basis: cx.basis,
                title: if cx.stmt.source == PlanSource::SqlServer { format!("The {what} ran out of memory and spilled to tempdb{writes}") } else { format!("The {what} did not fit in memory and went to disk") },
                detail: if cx.stmt.source == PlanSource::Postgres {
                    format!("It needed more than work_mem ({}).", detail)
                } else {
                    "The memory granted before the query ran was too small for the rows that arrived, so the work went to disk.".into()
                },
                fix: if cx.stmt.source == PlanSource::Postgres {
                    "Raise work_mem for the session (SET work_mem = '256MB'), fix an estimate error below this operator, or sort fewer or narrower rows.".into()
                } else {
                    "The grant follows the row estimate: fix an estimate error below this operator (update statistics), or sort fewer or narrower rows.".into()
                },
                sql: None,
            });
        }
        WarningKind::NoJoinPredicate => out.push(Finding {
            kind: FindingKind::NoJoinPredicate,
            severity: Severity::High,
            confidence: Confidence::Observed,
            node: Some(n.index),
            share: Some(cx.share(n.index)),
            basis: cx.basis,
            title: format!("{} joins without a join condition", n.physical_op),
            detail: "Every row on one side meets every row on the other (a cross join).".into(),
            fix: "Check the ON clause, or the WHERE clause of an old-style join, for a missing condition.".into(),
            sql: None,
        }),
        WarningKind::ColumnsWithNoStatistics => {
            let cols = detail.to_string();
            out.push(Finding {
                kind: FindingKind::NoStatistics,
                severity: Severity::Medium,
                confidence: Confidence::Observed,
                node: Some(n.index),
                share: Some(cx.share(n.index)),
                basis: cx.basis,
                title: format!("No statistics on {}", short(&cols, 80)),
                detail: "The optimizer guessed how many rows match because it has no statistics on these columns.".into(),
                fix: "Create statistics on the columns, or turn AUTO_CREATE_STATISTICS on for the database.".into(),
                sql: None,
            });
        }
        WarningKind::PlanAffectingConvert => implicit_conversion(cx, Some(n.index), detail, out),
        WarningKind::MemoryGrant | WarningKind::WaitingForMemory => memory_grant(cx, Some(n.index), kind, detail, out),
        _ => {}
    }
}

fn statement_warning(cx: &Ctx, kind: &WarningKind, detail: &str, out: &mut Vec<Finding>) {
    match kind {
        WarningKind::PlanAffectingConvert => {
            // the operator whose predicate holds the conversion
            let expr = detail.split_once(": ").map(|(_, e)| e).unwrap_or(detail);
            let col = convert_column(expr);
            let node = col.as_ref().and_then(|c| {
                cx.stmt.nodes.iter().find(|n| n.predicate.iter().chain(n.seek_predicates.iter()).any(|p| p.contains("CONVERT_IMPLICIT") && p.contains(c.as_str()))).map(|n| n.index)
            });
            implicit_conversion(cx, node, detail, out)
        }
        WarningKind::MemoryGrant | WarningKind::WaitingForMemory => memory_grant(cx, None, kind, detail, out),
        WarningKind::NoJoinPredicate | WarningKind::ColumnsWithNoStatistics => {
            let root = cx.stmt.root.map(|r| &cx.stmt.nodes[r]);
            if let Some(r) = root {
                node_warning(cx, r, kind, detail, out);
            }
        }
        _ => {}
    }
}

/// `CONVERT_IMPLICIT(int,[db].[dbo].[big].[category],0)` → `[category]`.
fn convert_column(expr: &str) -> Option<String> {
    let start = expr.find("CONVERT_IMPLICIT(")? + "CONVERT_IMPLICIT(".len();
    let rest = &expr[start..];
    let rest = &rest[..rest.find(')').unwrap_or(rest.len())];
    let inner = rest.split_once(',')?.1;
    let col = inner.rsplit_once(',').map(|(c, _)| c).unwrap_or(inner);
    let last = col.rsplit('.').next()?.trim();
    if last.starts_with('[') {
        Some(last.to_string())
    } else {
        None
    }
}

fn implicit_conversion(cx: &Ctx, node: Option<usize>, detail: &str, out: &mut Vec<Finding>) {
    let (issue, expr) = detail.split_once(": ").unwrap_or(("", detail));
    let seek = issue.eq_ignore_ascii_case("Seek Plan");
    let col = convert_column(expr).map(|c| c.trim_matches(|ch| ch == '[' || ch == ']').to_string());
    // one finding per column: the seek-blocking one wins
    if let Some(existing) = out.iter_mut().find(|f| f.kind == FindingKind::ImplicitConversion && col.as_ref().is_some_and(|c| f.title.contains(c.as_str()))) {
        if seek && existing.severity != Severity::High {
            existing.severity = Severity::High;
            existing.detail = "The column is converted before the comparison, so an index on it cannot be used for a seek, and the row estimate is a guess.".into();
        }
        return;
    }
    let target = expr.strip_prefix("CONVERT_IMPLICIT(").and_then(|r| r.split(',').next()).unwrap_or("another type").to_string();
    let col_text = col.clone().unwrap_or_else(|| "a column".into());
    out.push(Finding {
        kind: FindingKind::ImplicitConversion,
        severity: if seek { Severity::High } else { Severity::Medium },
        confidence: Confidence::Observed,
        node,
        share: node.map(|i| cx.share(i)),
        basis: cx.basis,
        title: format!("{col_text} is converted to {target} before it is compared"),
        detail: if seek {
            "The column is converted before the comparison, so an index on it cannot be used for a seek, and the row estimate is a guess.".into()
        } else {
            "The conversion makes the row estimate a guess.".into()
        },
        fix: format!("Compare {col_text} with a value of its own type (for example a quoted string for a character column), or change the parameter's type to match."),
        sql: None,
    });
}

fn memory_grant(cx: &Ctx, node: Option<usize>, kind: &WarningKind, detail: &str, out: &mut Vec<Finding>) {
    if out.iter().any(|f| f.kind == FindingKind::MemoryGrant) {
        return;
    }
    let granted = attr(detail, "GrantedMemory");
    let used = attr(detail, "MaxUsedMemory");
    let (title, fix) = match kind {
        WarningKind::WaitingForMemory => (
            "The query waited for its memory grant".to_string(),
            "Other queries held the memory. Smaller grants (better estimates, fewer sorts and hashes) wait less.".to_string(),
        ),
        _ => match (granted, used) {
            (Some(g), Some(u)) if u * 4.0 < g => (
                format!("Granted {} KB of memory and used {} KB", fmt_thousands(g), fmt_thousands(u)),
                "An over-estimate of the rows inflates the grant and holds memory other queries could use. Fix the row estimates.".to_string(),
            ),
            (Some(g), Some(u)) => (
                format!("The memory grant was adjusted ({} KB granted, {} KB used)", fmt_thousands(g), fmt_thousands(u)),
                "The grant follows the row estimate; fix estimate errors so the first grant fits.".to_string(),
            ),
            _ => ("The server raised a memory-grant warning".to_string(), "The grant follows the row estimate; fix estimate errors.".to_string()),
        },
    };
    out.push(Finding {
        kind: FindingKind::MemoryGrant,
        severity: Severity::Low,
        confidence: Confidence::Observed,
        node,
        share: node.map(|i| cx.share(i)),
        basis: cx.basis,
        title,
        detail: detail.to_string(),
        fix,
        sql: None,
    });
}

fn missing_indexes(cx: &Ctx, out: &mut Vec<Finding>) {
    for m in &cx.stmt.missing_indexes {
        // already offered with a wide read on the same table
        let sql = m.create_index_sql();
        if out.iter().any(|f| f.sql.as_deref() == Some(sql.as_str())) {
            continue;
        }
        let node = cx.stmt.nodes.iter().filter(|n| is_scan(n) || is_seek(n)).find(|n| n.object.as_ref().is_some_and(|o| o.table.as_deref() == Some(m.table.as_str()))).map(|n| n.index);
        let cols: Vec<&String> = m.equality_columns.iter().chain(m.inequality_columns.iter()).collect();
        out.push(Finding {
            kind: FindingKind::MissingIndex,
            severity: if m.impact >= 50.0 { Severity::High } else if m.impact >= 20.0 { Severity::Medium } else { Severity::Low }, // under 20%: worth knowing, rarely worth an index
            confidence: Confidence::Estimated,
            node,
            share: node.map(|i| cx.share(i)),
            basis: cx.basis,
            title: format!("An index on {}.{} ({}) could cut the cost by {:.0}%", m.schema, m.table, cols.iter().map(|c| c.as_str()).collect::<Vec<_>>().join(", "), m.impact),
            detail: "The optimizer's own suggestion. It does not weigh the index's cost on writes or overlap with existing indexes.".into(),
            fix: "Review the suggested index against the table's existing ones before creating it.".into(),
            sql: Some(sql),
        });
    }
}

/// `Key=123` (or `Key="123"`) out of an attribute summary.
fn attr(detail: &str, key: &str) -> Option<f64> {
    detail
        .split([',', ';'])
        .map(str::trim)
        .find_map(|p| p.strip_prefix(key).and_then(|r| r.strip_prefix('=')))
        .and_then(|v| v.trim_matches('"').parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn convert_column_names() {
        assert_eq!(convert_column("CONVERT_IMPLICIT(int,[cobalt_test].[dbo].[big].[category],0)").as_deref(), Some("[category]"));
        assert_eq!(convert_column("CONVERT_IMPLICIT(int,[cobalt_test].[dbo].[big].[category],0)=CONVERT_IMPLICIT(int,[@1],0)").as_deref(), Some("[category]"));
    }

    #[test]
    fn attr_values() {
        assert_eq!(attr("GrantWarningKind=Grant Increase, RequestedMemory=3232, GrantedMemory=8352, MaxUsedMemory=8176", "GrantedMemory"), Some(8352.0));
        assert_eq!(attr("SpillLevel=8; WritesToTempDb=7358", "WritesToTempDb"), Some(7358.0));
    }

}
