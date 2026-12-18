//! A result set's chart data, rebuilt when its spec or the view changes (front ends draw it).

use crate::state::ResultSetView;
use cobalt_results::chart;
use cobalt_results::CellFormatter;
use std::sync::Arc;

/// Make sure the chart's data matches its spec and the view; rebuilds when either moved.
pub fn ensure_data(view: &mut ResultSetView, fmt: &CellFormatter) {
    let rs = view.rs.clone();
    let Some(c) = view.chart.as_mut() else { return };
    let gen = rs.generation();
    if c.built_for.as_ref().map(|(s, g)| *s == c.spec && *g == gen).unwrap_or(false) {
        return;
    }
    let t0 = std::time::Instant::now();
    c.data = Some(Arc::new(chart::chart_data(&rs, &c.spec, fmt)));
    c.build_ms = t0.elapsed().as_millis() as u64;
    c.built_for = Some((c.spec.clone(), gen));
}
