//! The first pivot for a result set (the pivot view itself is in each front end).

use crate::state::{PivotView, ResultSetView};
use cobalt_core::chart::Agg;

/// A first pivot for a set: the first text column down, the first numeric one summed.
pub fn default_pivot(view: &ResultSetView) -> PivotView {
    let cols = &view.rs.columns;
    let numeric = |c: &cobalt_core::ColumnInfo| cobalt_results::chart::is_numeric(&c.sql_type);
    let rows: Vec<String> = cols.iter().find(|c| !numeric(c)).map(|c| vec![c.name.clone()]).unwrap_or_default();
    let values: Vec<String> = cols.iter().find(|c| numeric(c) && !rows.contains(&c.name)).map(|c| vec![c.name.clone()]).unwrap_or_default();
    PivotView::new(rows, Vec::new(), values, if values_empty(&view.rs) { Agg::Count } else { Agg::Sum })
}

fn values_empty(rs: &cobalt_results::ResultSet) -> bool {
    !rs.columns.iter().any(|c| cobalt_results::chart::is_numeric(&c.sql_type))
}
