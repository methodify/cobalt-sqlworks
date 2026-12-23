//! Execution plan views: parsing, layout and findings, ready for any front end to draw.

use crate::state::PlanView;
use cobalt_plan::LayoutOptions;
use std::sync::Arc;

/// Operator box size the layout spaces nodes for (logical points).
pub const NODE_W: f32 = 168.0;
pub const NODE_H: f32 = 66.0;

/// The Features switch `plan_findings` (set each frame by the app).
pub static PLAN_FINDINGS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub fn ensure_parsed(pv: &mut PlanView) {
    if pv.parsed.is_none() && pv.error.is_none() {
        match cobalt_plan::parse(&pv.xml) {
            Ok(p) => pv.parsed = Some(Arc::new(p)),
            Err(e) => pv.error = Some(e.to_string()),
        }
        pv.layout = None;
    }
    if pv.layout.is_none() {
        if let Some(p) = &pv.parsed {
            let stmts = p.all_statements();
            if let Some(s) = stmts.get(pv.shown_statement.min(stmts.len().saturating_sub(1))) {
                let l = cobalt_plan::layout(s, &LayoutOptions { node_w: NODE_W, node_h: NODE_H, h_gap: 70.0, v_gap: 18.0 });
                pv.layout = Some(Arc::new(l));
            }
        }
    }
    let shown = pv.shown_statement;
    if !PLAN_FINDINGS.load(std::sync::atomic::Ordering::Relaxed) {
        pv.insights = None;
    } else if pv.insights.as_ref().is_none_or(|(i, _)| *i != shown) {
        if let Some(p) = &pv.parsed {
            let stmts = p.all_statements();
            if let Some(s) = stmts.get(shown.min(stmts.len().saturating_sub(1))) {
                pv.insights = Some((shown, Arc::new(cobalt_plan::analyze(s))));
            }
        }
    }
}

/// Put `plan` beside this one.
pub fn set_compare(pv: &mut PlanView, plan: Arc<cobalt_plan::Plan>, label: String) {
    let mut other = PlanView::from_plan(plan);
    other.statement_index = 10_000 + pv.statement_index; // its own canvas ids
    other.show_properties = false;
    other.show_top_ops = false;
    other.show_flame = false;
    // the same statement position when the other plan has one
    other.shown_statement = pv.shown_statement.min(other.parsed.as_ref().map(|p| p.all_statements().len().saturating_sub(1)).unwrap_or(0));
    ensure_parsed(&mut other);
    pv.compare = Some(Box::new(other));
    pv.compare_label = label;
    pv.zoom = 0.0;
}

/// Ask where to save the plan, then write it: `.sqlplan` for SQL Server, the EXPLAIN JSON for the
/// others. None when the dialog was cancelled; else the path, or what went wrong.
pub fn save_as(pv: &PlanView) -> Option<Result<String, String>> {
    let ext = if pv.source == cobalt_plan::PlanSource::SqlServer { "sqlplan" } else { "json" };
    let path = rfd::FileDialog::new().add_filter("Execution plan", &[ext]).set_file_name(format!("plan.{ext}")).save_file()?;
    Some(std::fs::write(&path, &pv.xml).map(|()| path.display().to_string()).map_err(|e| e.to_string()))
}

/// Ask for a `.sqlplan` file to compare with, and read it: the plan and the file's name.
pub fn open_other() -> Option<Result<(Arc<cobalt_plan::Plan>, String), String>> {
    let path = rfd::FileDialog::new().add_filter("Execution plan", &["sqlplan", "xml"]).pick_file()?;
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let plan = std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|x| cobalt_plan::parse(&x).map_err(|e| e.to_string()));
    Some(plan.map(|p| (Arc::new(p), name.clone())).map_err(|e| format!("Could not read {name}: {e}")))
}
