//! Where a statement's elapsed time went, operator by operator, and the same as a flame chart: a bar
//! per operator, as wide as the time it and everything below it took, under its parent's bar.
//!
//! Engines count differently. A row-mode operator's time includes its children's; a batch-mode one's
//! (and every DuckDB operator's) is its own. [`times`] puts both on one footing.

use crate::model::{ActualStats, Statement};

/// An operator's elapsed time in milliseconds.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct OpTime {
    /// With everything below it.
    pub total: f64,
    /// Without it.
    pub own: f64,
}

/// One bar. `start` and `width` are fractions of the chart's width; `depth` 0 is the root.
#[derive(Debug, Clone, PartialEq)]
pub struct Bar {
    pub node: usize,
    pub depth: usize,
    pub start: f64,
    pub width: f64,
    pub time: OpTime,
}

fn is_batch(a: &ActualStats) -> bool {
    a.execution_mode.as_deref().is_some_and(|m| m.eq_ignore_ascii_case("batch"))
}

/// The part of `total` the children account for. Children that add up to more than their parent
/// overlapped (parallel branches), so then it is the slowest one.
fn below(total: f64, kids: impl Iterator<Item = f64> + Clone) -> f64 {
    let sum: f64 = kids.clone().sum();
    if sum <= total { sum } else { kids.fold(0.0, f64::max).min(total) }
}

/// Each operator's time, by node index; `None` when the plan has no run times (an estimated plan, or
/// one where every operator took under a millisecond on an engine that counts whole ones).
pub fn times(stmt: &Statement) -> Option<Vec<OpTime>> {
    let mut out = vec![OpTime::default(); stmt.nodes.len()];
    // children come after their parent, so backwards they are done first
    for i in stmt.preorder().into_iter().rev() {
        let n = &stmt.nodes[i];
        let kids = n.children.iter().map(|&c| out[c].total);
        let slowest = kids.clone().fold(0.0, f64::max);
        out[i] = match &n.actual {
            Some(a) => {
                let ms = a.elapsed_exact_ms.unwrap_or(a.elapsed_ms as f64);
                if is_batch(a) {
                    OpTime { total: ms + kids.sum::<f64>(), own: ms }
                } else {
                    // rounding can put a child a little over its parent
                    let total = ms.max(slowest);
                    OpTime { total, own: total - below(total, kids) }
                }
            }
            // no counters of its own (a Compute Scalar, for one)
            None => OpTime { total: kids.sum(), own: 0.0 },
        };
    }
    out.iter().any(|t| t.total > 0.0).then_some(out)
}

/// The statement as a flame chart, parents before children, in plan order from left to right (the
/// order says nothing about when an operator ran). Operators with no time get no bar.
pub fn flame(stmt: &Statement) -> Option<Vec<Bar>> {
    let times = times(stmt)?;
    let root = stmt.root?;
    let mut bars = Vec::new();
    let mut todo = vec![(root, 0usize, 0.0f64, 1.0f64)];
    while let Some((node, depth, start, width)) = todo.pop() {
        let time = times[node];
        if time.total <= 0.0 {
            continue;
        }
        bars.push(Bar { node, depth, start, width, time });
        let kids = &stmt.nodes[node].children;
        let sum: f64 = kids.iter().map(|&c| times[c].total).sum();
        if sum <= 0.0 {
            continue;
        }
        // overlapping children share the room they took together
        let scale = width * (time.total - time.own) / time.total / sum;
        let mut at = start;
        let placed: Vec<_> = kids
            .iter()
            .map(|&c| {
                let w = times[c].total * scale;
                at += w;
                (c, depth + 1, at - w, w)
            })
            .collect();
        todo.extend(placed.into_iter().rev());
    }
    Some(bars)
}
