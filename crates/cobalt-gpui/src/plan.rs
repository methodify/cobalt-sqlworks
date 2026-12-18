//! The plan viewer: the operator tree as boxes laid out by `cobalt-plan` (root on the left, data
//! flowing right to left), edges as elbow lines whose width follows the rows they carry, the
//! findings above, and the selected operator's properties beside.

use crate::app::CobaltView;
use cobalt_plan::summary::{fmt_cost, fmt_thousands, node_label};
use cobalt_workbench::state::PlanView;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Theme};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;

/// Where a plan lives: tab index, plan index in `run.plans`.
#[derive(Clone, Copy)]
pub struct PlanAt {
    pub tab: usize,
    pub plan: usize,
}

fn with_plan(v: &mut CobaltView, at: PlanAt, f: impl FnOnce(&mut PlanView)) {
    if let Some(pv) = v.wb.state.tabs.get_mut(at.tab).and_then(|t| t.run.as_mut()).and_then(|r| r.plans.get_mut(at.plan)) {
        f(pv);
    }
}

pub fn render(pv: &PlanView, at: PlanAt, cx: &mut Context<CobaltView>) -> AnyElement {
    let theme = cx.theme().clone();
    if let Some(e) = &pv.error {
        return div().p_4().text_sm().text_color(theme.danger).child(format!("The plan could not be read: {e}")).into_any_element();
    }
    let (Some(plan), Some(layout)) = (pv.parsed.clone(), pv.layout.clone()) else {
        return div().p_4().text_sm().text_color(theme.muted_foreground).child("Reading the plan…").into_any_element();
    };
    let stmts = plan.all_statements();
    let shown = pv.shown_statement.min(stmts.len().saturating_sub(1));
    let Some(stmt) = stmts.get(shown).copied() else { return div().into_any_element() };
    let total = stmt.root.map(|r| stmt.nodes[r].est_subtree_cost).unwrap_or(0.0).max(f64::EPSILON);

    // statements, when the plan has several
    let mut header = h_flex().gap_2().px_2().py_1().text_xs().flex_wrap();
    if stmts.len() > 1 {
        for (i, s) in stmts.iter().enumerate() {
            let selected = i == shown;
            let label = format!("Statement {}  ·  {}", i + 1, s.statement_type);
            header = header.child(
                div()
                    .id(("plan-stmt", i))
                    .role(Role::Tab)
                    .aria_label(format!("plan statement {}", i + 1))
                    .aria_selected(selected)
                    .test_support()
                    .px_2()
                    .py_0p5()
                    .rounded_sm()
                    .when(selected, |d| d.bg(theme.accent).text_color(theme.accent_foreground))
                    .when(!selected, |d| d.text_color(theme.muted_foreground).hover(|s| s.bg(theme.list_hover)))
                    .child(label)
                    .on_click(cx.listener(move |v, _, _, cx| {
                        with_plan(v, at, |pv| {
                            pv.shown_statement = i;
                            pv.layout = None;
                            pv.selected_node = None;
                        });
                        cx.notify();
                    })),
            );
        }
    }
    let summary = cobalt_plan::summary::statement_summary(stmt);

    // findings
    let findings = pv.insights.as_ref().filter(|(i, _)| *i == shown).map(|(_, ins)| ins.clone());
    let findings_el = findings.map(|ins| {
        v_flex()
            .id("plan-findings")
            .role(Role::List)
            .aria_label("plan findings")
            .test_support()
            .px_2()
            .py_1()
            .gap_0p5()
            .text_sm()
            .border_b_1()
            .border_color(theme.border)
            .child(div().child(ins.verdict.clone()))
            .children(ins.findings.iter().take(6).enumerate().map(|(i, f)| {
                let node = f.node;
                h_flex()
                    .id(("finding", i))
                    .role(Role::Button)
                    .aria_label(format!("finding {}", f.title))
                    .test_support()
                    .gap_2()
                    .px_1()
                    .rounded_sm()
                    .hover(|s| s.bg(theme.list_hover))
                    .child(div().text_xs().text_color(theme.warning).w(px(60.)).child(f.severity.label()))
                    .child(div().child(f.title.clone()))
                    .on_click(cx.listener(move |v, _, _, cx| {
                        with_plan(v, at, |pv| pv.selected_node = node);
                        cx.notify();
                    }))
            }))
    });

    // the canvas
    let pad = 16.;
    let (w, h) = layout.size;
    let mut canvas = div().relative().w(px(w + 2. * pad)).h(px(h + 2. * pad));
    for e in &layout.edges {
        let thick = (1.0 + (e.rows.max(1.0)).log10() * 0.8).clamp(1.0, 7.0) as f32;
        let (x1, y1) = (e.from_pt.0 + pad, e.from_pt.1 + pad);
        let (x2, y2) = (e.to_pt.0 + pad, e.to_pt.1 + pad);
        let mid = (x1 + x2) / 2.;
        let color = theme.muted_foreground.opacity(0.6);
        canvas = canvas
            .child(div().absolute().left(px(x1)).top(px(y1 - thick / 2.)).w(px(mid - x1)).h(px(thick)).bg(color))
            .child(div().absolute().left(px(mid - thick / 2.)).top(px(y1.min(y2) - thick / 2.)).w(px(thick)).h(px((y2 - y1).abs() + thick)).bg(color))
            .child(div().absolute().left(px(mid)).top(px(y2 - thick / 2.)).w(px(x2 - mid)).h(px(thick)).bg(color));
    }
    for &(n, r) in &layout.rects {
        let node = &stmt.nodes[n];
        let pct = stmt.own_cost(n) / total * 100.0;
        let selected = pv.selected_node == Some(n);
        let warn = !node.warnings.is_empty();
        let object = node.object.as_ref().map(|o| o.display()).unwrap_or_default();
        let rows = match &node.actual {
            // actual of estimated, as egui put it (with "rows" it overran the card)
            Some(a) => format!("{} of {}", fmt_thousands(a.rows as f64), fmt_thousands(node.display_rows())),
            None => format!("{} rows", fmt_thousands(node.display_rows())),
        };
        let hot = pct >= 25.0;
        canvas = canvas.child(
            v_flex()
                .id(("plan-node", n))
                .role(Role::TreeItem)
                .aria_label(format!("plan node {}", node_label(stmt, n)))
                .aria_selected(selected)
                .test_support()
                .absolute()
                .left(px(r.x + pad))
                .top(px(r.y + pad))
                .w(px(r.w))
                .h(px(r.h))
                .px_2()
                .py_1()
                .rounded_md()
                .border_1()
                .border_color(if selected { theme.primary } else if warn { theme.warning } else { theme.border })
                .when(selected, |d| d.border_2())
                .bg(theme.background)
                .text_xs()
                .overflow_hidden()
                .child(div().font_weight(FontWeight::SEMIBOLD).text_ellipsis().child(format!("{}{}", if warn { "⚠ " } else { "" }, node.physical_op)))
                .when(!object.is_empty(), |d| d.child(div().text_color(theme.muted_foreground).text_ellipsis().child(object)))
                .child(div().whitespace_nowrap().text_ellipsis().text_color(if hot { theme.danger } else { theme.muted_foreground }).child(format!("Cost {pct:.0}%  ·  {rows}")))
                .on_click(cx.listener(move |v, _, _, cx| {
                    with_plan(v, at, |pv| pv.selected_node = if pv.selected_node == Some(n) { None } else { Some(n) });
                    cx.notify();
                })),
        );
    }

    let props = pv.selected_node.filter(|n| *n < stmt.nodes.len()).map(|n| properties(stmt, n, total, &theme));
    v_flex()
        .flex_1()
        .min_h_0()
        .child(header)
        .child(div().px_2().pb_1().text_xs().text_color(theme.muted_foreground).child(summary))
        .children(findings_el)
        .child(
            h_flex()
                .flex_1()
                .min_h_0()
                .child(div().id("plan-canvas").flex_1().min_w_0().h_full().overflow_scroll().child(canvas))
                .children(props),
        )
        .into_any_element()
}

fn properties(stmt: &cobalt_plan::Statement, n: usize, total: f64, theme: &Theme) -> AnyElement {
    let node = &stmt.nodes[n];
    let mut rows: Vec<(String, String)> = vec![
        ("Physical operation".into(), node.physical_op.clone()),
        ("Logical operation".into(), node.logical_op.clone()),
        ("Estimated rows".into(), fmt_thousands(node.display_rows())),
        ("Estimated operator cost".into(), format!("{} ({:.1}%)", fmt_cost(stmt.own_cost(n)), stmt.own_cost(n) / total * 100.0)),
        ("Estimated subtree cost".into(), fmt_cost(node.est_subtree_cost)),
        ("Estimated CPU cost".into(), fmt_cost(node.est_cpu)),
        ("Estimated I/O cost".into(), fmt_cost(node.est_io)),
    ];
    if let Some(o) = &node.object {
        rows.push(("Object".into(), o.display()));
    }
    if let Some(a) = &node.actual {
        rows.push(("Actual rows".into(), fmt_thousands(a.rows as f64)));
        rows.push(("Executions".into(), fmt_thousands(a.executions as f64)));
        rows.push(("Elapsed".into(), format!("{} ms", a.elapsed_ms)));
        rows.push(("CPU".into(), format!("{} ms", a.cpu_ms)));
        if let Some(r) = a.logical_reads {
            rows.push(("Logical reads".into(), fmt_thousands(r as f64)));
        }
    }
    if let Some(p) = &node.seek_predicates {
        rows.push(("Seek predicates".into(), p.clone()));
    }
    if let Some(p) = &node.predicate {
        rows.push(("Predicate".into(), p.clone()));
    }
    for w in &node.warnings {
        rows.push(("Warning".into(), if w.detail.is_empty() { w.kind.label() } else { format!("{}: {}", w.kind.label(), w.detail) }));
    }
    v_flex()
        .id("plan-properties")
        .role(Role::Group)
        .aria_label(format!("properties {}", node.physical_op))
        .test_support()
        .w(px(320.))
        .h_full()
        .overflow_y_scroll()
        .border_l_1()
        .border_color(theme.border)
        .p_2()
        .gap_1()
        .text_xs()
        .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(node_label(stmt, n)))
        .children(rows.into_iter().map(|(k, v)| v_flex().child(div().text_color(theme.muted_foreground).child(k)).child(div().child(v))))
        .into_any_element()
}
