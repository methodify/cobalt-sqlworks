//! Two statements' plans side by side: their headline figures and their operators matched by
//! kind and object.

use crate::model::Statement;
use serde::Serialize;

/// One headline figure of both plans.
#[derive(Debug, Clone, Serialize)]
pub struct Figure {
    pub label: &'static str,
    pub a: Option<f64>,
    pub b: Option<f64>,
    /// A smaller value is the better one (cost, time, reads).
    pub lower_is_better: bool,
}

impl Figure {
    /// B relative to A: `0.5` is half, `2.0` twice.
    pub fn ratio(&self) -> Option<f64> {
        match (self.a, self.b) {
            (Some(a), Some(b)) if a > 0.0 => Some(b / a),
            _ => None,
        }
    }
}

fn total_reads(s: &Statement) -> Option<f64> {
    let reads: Vec<u64> = s.nodes.iter().filter_map(|n| n.actual.as_ref().and_then(|a| a.logical_reads)).collect();
    (!reads.is_empty()).then(|| reads.iter().sum::<u64>() as f64)
}

/// The figures both plans are judged on.
pub fn compare_figures(a: &Statement, b: &Statement) -> Vec<Figure> {
    let f = |label, fa: &dyn Fn(&Statement) -> Option<f64>, lower_is_better| Figure { label, a: fa(a), b: fa(b), lower_is_better };
    vec![
        f("Estimated cost", &|s| Some(s.subtree_cost), true),
        f("Estimated rows", &|s| s.est_rows.or(s.root.map(|r| s.nodes[r].est_rows)), false),
        f("Actual rows", &|s| s.total_actual_rows().map(|r| r as f64), false),
        f("Elapsed ms", &|s| s.query_time_ms.map(|(_, e)| e as f64), true),
        f("CPU ms", &|s| s.query_time_ms.map(|(c, _)| c as f64), true),
        f("Logical reads", &total_reads, true),
        f("Memory grant KB", &|s| s.memory_grant_kb.map(|m| m as f64), true),
        f("Degree of parallelism", &|s| s.degree_of_parallelism.map(|d| d as f64), false),
        f("Compile ms", &|s| s.compile_time_ms.map(|c| c as f64), true),
        f("Operators", &|s| Some(s.nodes.len() as f64), false),
        f("Warnings", &|s| Some(s.all_warnings().len() as f64), true),
    ]
}

/// Operators of one kind on one object, summed.
#[derive(Debug, Clone, Default, Serialize)]
pub struct OpAgg {
    pub count: usize,
    pub est_rows: f64,
    pub actual_rows: Option<u64>,
    /// Share of the statement's estimated cost (0–100).
    pub cost_pct: f64,
    /// First operator of the group (for selecting it).
    pub first_node: usize,
}

/// One operator kind on one object in either plan.
#[derive(Debug, Clone, Serialize)]
pub struct OpRow {
    pub op: String,
    pub object: String,
    pub a: Option<OpAgg>,
    pub b: Option<OpAgg>,
}

impl OpRow {
    /// `only in A`, `only in B`, or the larger change between them.
    pub fn status(&self) -> String {
        match (&self.a, &self.b) {
            (Some(_), None) => "only in A".into(),
            (None, Some(_)) => "only in B".into(),
            (Some(a), Some(b)) => {
                let rows = |x: &OpAgg| x.actual_rows.map(|r| r as f64).unwrap_or(x.est_rows);
                let (ra, rb) = (rows(a), rows(b));
                let (lo, hi) = if ra < rb { (ra, rb) } else { (rb, ra) };
                if a.count != b.count {
                    format!("{} → {} operators", a.count, b.count)
                } else if hi >= 2.0 * lo.max(1.0) && hi - lo >= 100.0 {
                    format!("rows {:.0}×{}", hi / lo.max(1.0), if rb > ra { " more" } else { " fewer" })
                } else if (a.cost_pct - b.cost_pct).abs() >= 10.0 {
                    format!("cost {:.0}% → {:.0}%", a.cost_pct, b.cost_pct)
                } else {
                    String::new()
                }
            }
            (None, None) => String::new(),
        }
    }
}

fn groups(s: &Statement) -> Vec<(String, String, OpAgg)> {
    let mut out: Vec<(String, String, OpAgg)> = Vec::new();
    for i in s.preorder() {
        let n = &s.nodes[i];
        let object = n.object.as_ref().map(|o| o.display()).unwrap_or_default();
        // aliases differ between runs of the same query; leave them out of the key
        let object = object.split(" [").next().unwrap_or("").to_string();
        let entry = match out.iter_mut().find(|(op, obj, _)| *op == n.physical_op && *obj == object) {
            Some(e) => e,
            None => {
                out.push((n.physical_op.clone(), object, OpAgg { first_node: i, ..Default::default() }));
                out.last_mut().expect("just pushed")
            }
        };
        let g = &mut entry.2;
        g.count += 1;
        g.est_rows += n.est_rows_all_executions.unwrap_or(n.est_rows);
        if let Some(a) = &n.actual {
            g.actual_rows = Some(g.actual_rows.unwrap_or(0) + a.rows);
        }
        g.cost_pct += n.cost_pct;
    }
    out
}

/// The operators of both plans matched by kind and object, the costliest first.
pub fn compare_operators(a: &Statement, b: &Statement) -> Vec<OpRow> {
    let ga = groups(a);
    let mut gb = groups(b);
    let mut rows: Vec<OpRow> = Vec::new();
    for (op, object, agg) in ga {
        let other = gb.iter().position(|(o, ob, _)| *o == op && *ob == object).map(|p| gb.remove(p).2);
        rows.push(OpRow { op, object, a: Some(agg), b: other });
    }
    for (op, object, agg) in gb {
        rows.push(OpRow { op, object, a: None, b: Some(agg) });
    }
    let weight = |r: &OpRow| r.a.as_ref().map(|x| x.cost_pct).unwrap_or(0.0).max(r.b.as_ref().map(|x| x.cost_pct).unwrap_or(0.0));
    rows.sort_by(|x, y| weight(y).partial_cmp(&weight(x)).unwrap_or(std::cmp::Ordering::Equal));
    rows
}
