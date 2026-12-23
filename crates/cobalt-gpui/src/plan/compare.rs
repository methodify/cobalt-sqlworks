//! Two plans side by side: both graphs above; below, the statements' figures and the operators
//! matched by kind and object.

use super::*;
use cobalt_plan::{compare_figures, compare_operators, Figure, OpAgg};

pub(super) fn render(v: &mut CobaltView, at: PlanAt, a: &Shown, cx: &mut Cx) -> AnyElement {
    let theme = cx.theme().clone();
    let bt = PlanAt { other: true, ..at };
    let label = view(v, at).map(|pv| pv.compare_label.clone()).unwrap_or_default();
    let error = view(v, bt).and_then(|pv| pv.error.clone());
    let Some(b) = view(v, bt).and_then(Shown::of) else {
        let why = error.unwrap_or_else(|| "it has no statements".into());
        return div().p_4().text_sm().text_color(theme.danger).child(format!("The other plan could not be read: {why}")).into_any_element();
    };
    let graphs = [canvas_of(v, at, a, cx), canvas_of(v, bt, &b, cx)];
    let titles = ["A · this plan".to_string(), format!("B · {label}")];
    let graphs = graphs.into_iter().zip(titles).enumerate().map(|(i, (graph, title))| {
        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .when(i == 1, |d| d.border_l_1().border_color(theme.border))
            .child(div().flex_shrink_0().px_2().py_0p5().text_xs().bg(theme.sidebar).text_color(theme.muted_foreground).whitespace_nowrap().text_ellipsis().child(title))
            .child(h_flex().flex_1().min_h_0().items_stretch().child(graph))
    });
    let verdict = |v: &CobaltView, at| view(v, at).and_then(|pv| pv.insights.as_ref()).map(|(_, i)| i.verdict.clone());
    let verdicts: Vec<String> = [("A", verdict(v, at)), ("B", verdict(v, bt))].into_iter().filter_map(|(k, t)| Some(format!("{k}: {}", t?))).collect();
    v_flex()
        .flex_1()
        .min_h_0()
        .child(h_flex().flex_1().min_h(px(80.)).items_stretch().children(graphs))
        .child(
            v_flex()
                .id("plan-compare-tables")
                .role(Role::Group)
                .aria_label("plan comparison")
                .test_support()
                .flex_1()
                .min_h_0()
                .overflow_scroll()
                .border_t_1()
                .border_color(theme.border)
                .p_2()
                .gap_2()
                .text_xs()
                .child(figures(a.stmt(), b.stmt(), &theme))
                .children(verdicts)
                .child(operators(at, a.stmt(), b.stmt(), &theme, cx)),
        )
        .into_any_element()
}

fn cell(w: f32, text: impl Into<SharedString>) -> Div {
    div().w(px(w)).flex_shrink_0().px_1().whitespace_nowrap().text_ellipsis().child(text.into())
}

fn head(cols: &[(&'static str, f32, bool)], theme: &Theme) -> Div {
    h_flex().font_weight(FontWeight::SEMIBOLD).text_color(theme.muted_foreground).children(cols.iter().map(|(t, w, right)| cell(*w, *t).when(*right, |d| d.text_right())))
}

/// B against A: "same", "−30%", "+12%", "4.0×"; and whether that is better (`None`: neither).
fn change(f: &Figure) -> (String, Option<bool>) {
    match f.ratio() {
        None => (String::new(), None),
        Some(r) if (r - 1.0).abs() < 0.005 => ("same".into(), None),
        Some(r) => {
            let text = if r < 1.0 { format!("−{:.0}%", (1.0 - r) * 100.0) } else if r < 2.0 { format!("+{:.0}%", (r - 1.0) * 100.0) } else { format!("{r:.1}×") };
            (text, f.lower_is_better.then_some(r < 1.0))
        }
    }
}

fn figures(a: &Statement, b: &Statement, theme: &Theme) -> Div {
    let value = |label: &str, v: Option<f64>| match v {
        None => "–".to_string(),
        Some(v) if label == "Estimated cost" => fmt_cost(v),
        Some(v) => fmt_thousands(v),
    };
    v_flex().child(head(&[("", 150., false), ("A", 100., true), ("B", 100., true), ("B against A", 100., true)], theme)).children(
        compare_figures(a, b).into_iter().filter(|f| f.a.is_some() || f.b.is_some()).enumerate().map(|(i, f)| {
            let (text, better) = change(&f);
            let color = match better {
                Some(true) => theme.success,
                Some(false) => theme.danger,
                None => theme.muted_foreground,
            };
            let (va, vb) = (value(f.label, f.a), value(f.label, f.b));
            h_flex()
                .id(("plan-figure", i))
                .role(Role::Row)
                .aria_label(format!("figure {}: A {va}, B {vb} {text}", f.label))
                .test_support()
                .child(cell(150., f.label))
                .child(cell(100., va).text_right())
                .child(cell(100., vb).text_right())
                .child(cell(100., text).text_right().text_color(color))
        }),
    )
}

/// The operators of both; a click selects one in its graph.
fn operators(at: PlanAt, a: &Statement, b: &Statement, theme: &Theme, cx: &mut Cx) -> Div {
    let rows = |x: &Option<OpAgg>| x.as_ref().map(|g| fmt_thousands(g.actual_rows.map(|r| r as f64).unwrap_or(g.est_rows))).unwrap_or_default();
    let cost = |x: &Option<OpAgg>| x.as_ref().map(|g| format!("{:.1}", g.cost_pct)).unwrap_or_default();
    let cols = [("Operation", 180., false), ("Object", 240., false), ("A rows", 80., true), ("B rows", 80., true), ("A cost %", 70., true), ("B cost %", 70., true), ("Change", 200., false)];
    v_flex().child(head(&cols, theme)).children(compare_operators(a, b).into_iter().enumerate().map(|(i, r)| {
        let status = r.status();
        let color = if r.a.is_none() || r.b.is_none() { theme.warning } else if status.is_empty() { theme.foreground } else { theme.primary };
        let (na, nb) = (r.a.as_ref().map(|g| g.first_node), r.b.as_ref().map(|g| g.first_node));
        h_flex()
            .id(("plan-compare-op", i))
            .role(Role::Button)
            .aria_label(format!("compared operation {} {} {status}", r.op, r.object))
            .test_support()
            .hover(|s| s.bg(theme.list_hover))
            .child(cell(180., r.op.clone()).text_color(color))
            .child(cell(240., r.object.clone()).text_color(theme.muted_foreground))
            .child(cell(80., rows(&r.a)).text_right())
            .child(cell(80., rows(&r.b)).text_right())
            .child(cell(70., cost(&r.a)).text_right())
            .child(cell(70., cost(&r.b)).text_right())
            .child(cell(200., status).text_color(color))
            .on_click(edit(at, move |pv| {
                if let Some(n) = na {
                    go_to(pv, n);
                }
                if let (Some(n), Some(o)) = (nb, pv.compare.as_deref_mut()) {
                    go_to(o, n);
                }
            }, cx))
    }))
}
