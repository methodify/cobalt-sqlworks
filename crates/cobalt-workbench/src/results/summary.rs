//! The status bar's aggregates over a grid selection (Count, Sum, Avg, Min, Max, Distinct).

use crate::state::{fmt_count, EditorTab, Selection};

/// Excel-style aggregates for the focused result set's selection, cached on the grid.
pub fn selection_summary(t: &mut EditorTab) -> Option<String> {
    let run = t.run.as_mut()?;
    let pos = run.result_sets.iter().position(|s| !s.is_plan && s.grid.focused).or_else(|| run.result_sets.iter().position(|s| !s.is_plan))?;
    let v = &mut run.result_sets[pos];
    let sel = v.grid.selection.clone();
    if matches!(sel, Selection::None) {
        return None;
    }
    let rows = v.rs.visible_count();
    let (r, c) = sel.resolve(rows, v.rs.column_count())?;
    let cells = (r.end() - r.start() + 1) * (c.end() - c.start() + 1);
    if cells < 2 {
        return None;
    }
    let generation = v.grid.view_generation;
    let fresh = match &v.grid.summary {
        Some((s, g, n, _)) => *s == sel && *g == generation && *n == rows,
        None => false,
    };
    if !fresh {
        let (r2, c2) = (r.clone(), c.clone());
        let summary = cobalt_results::summary::summarize(&v.rs, r2.flat_map(move |row| c2.clone().map(move |col| (row, col))), 200_000);
        v.grid.summary = Some((sel.clone(), generation, rows, summary));
    }
    let s = &v.grid.summary.as_ref()?.3;
    Some(summary_text(s))
}

/// The summary already computed for the focused set (read-only; for the agent's `state`).
pub fn cached_summary(t: &EditorTab) -> Option<String> {
    let run = t.run.as_ref()?;
    let v = run.result_sets.iter().find(|s| !s.is_plan && s.grid.focused).or_else(|| run.result_sets.iter().find(|s| !s.is_plan))?;
    let (sel, _, _, s) = v.grid.summary.as_ref()?;
    if *sel != v.grid.selection {
        return None;
    }
    Some(summary_text(s))
}

fn summary_text(s: &cobalt_results::summary::Summary) -> String {
    let mut parts = vec![format!("Count {}", fmt_count(s.count as u64))];
    if let (Some(sum), Some(avg), Some(min), Some(max)) = (s.sum, s.avg, s.min, s.max) {
        parts.push(format!("Sum {}", fmt_num(sum)));
        parts.push(format!("Avg {}", fmt_num(avg)));
        parts.push(format!("Min {}", fmt_num(min)));
        parts.push(format!("Max {}", fmt_num(max)));
    }
    parts.push(format!("Distinct {}", fmt_count(s.distinct as u64)));
    if s.nulls > 0 {
        parts.push(format!("Null {}", fmt_count(s.nulls as u64)));
    }
    parts.join("  ·  ")
}

pub fn fmt_num(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        fmt_count(v.abs() as u64).pipe(|s| if v < 0.0 { format!("-{s}") } else { s })
    } else {
        format!("{v:.4}").trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

trait Pipe: Sized {
    fn pipe<R>(self, f: impl FnOnce(Self) -> R) -> R {
        f(self)
    }
}
impl<T> Pipe for T {}
