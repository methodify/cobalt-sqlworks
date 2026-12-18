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
    // the same statement position when the other plan has one
    other.shown_statement = pv.shown_statement.min(other.parsed.as_ref().map(|p| p.all_statements().len().saturating_sub(1)).unwrap_or(0));
    ensure_parsed(&mut other);
    pv.compare = Some(Box::new(other));
    pv.compare_label = label;
    pv.zoom = 0.0;
}
