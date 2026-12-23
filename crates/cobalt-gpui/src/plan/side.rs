//! What goes around the graph: the properties, the operators as a table, the operators as text.

use super::*;
use std::ops::Range;

pub(super) fn warning(w: &cobalt_plan::Warning) -> String {
    if w.detail.is_empty() { w.kind.label() } else { format!("{}: {}", w.kind.label(), w.detail) }
}

/// The selected operator's properties, else the statement's. A click copies a value.
pub(super) fn properties(v: &mut CobaltView, at: PlanAt, shown: &Shown, window: &mut Window, cx: &mut Cx) -> AnyElement {
    let theme = cx.theme().clone();
    let ui = &mut v.plan_ui;
    let filter = ui.filter.entry(at.tab).or_default();
    let input = ui.inputs.bind(&format!("{}:props", at.tab), filter, "Filter properties", window, cx);
    let f = filter.trim().to_lowercase();
    let stmt = shown.stmt();
    let node = view(v, at).and_then(|pv| pv.selected_node).filter(|n| *n < stmt.nodes.len());
    let (title, props) = match node {
        Some(n) => (node_label(stmt, n), node_props(stmt, n)),
        None => ("Statement".to_string(), statement_props(stmt)),
    };
    let rows = props.into_iter().filter(|(k, v)| f.is_empty() || k.to_lowercase().contains(&f) || v.to_lowercase().contains(&f));
    let rows: Vec<AnyElement> = rows
        .enumerate()
        .map(|(i, (k, val))| {
            let (what, tip) = (k.clone(), SharedString::from(format!("{}\n\nClick to copy", crate::grid::results::clip(&val, 1500))));
            h_flex()
                .id(("plan-prop", i))
                .role(Role::Button)
                .aria_label(format!("property {k}: {}", crate::grid::results::clip(&val, 200)))
                .test_support()
                .items_start()
                .gap_2()
                .px_1()
                .py_0p5()
                .rounded_sm()
                .hover(|s| s.bg(theme.list_hover))
                .child(div().w(px(120.)).flex_shrink_0().text_color(theme.muted_foreground).child(k))
                .child(div().flex_1().min_w_0().child(crate::grid::results::clip(&val, 200)))
                .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                .on_click(cx.listener(move |v, _, _, cx| copy(v, &what, val.clone(), cx)))
                .into_any_element()
        })
        .collect();
    v_flex()
        .id("plan-properties")
        .role(Role::Group)
        .aria_label(format!("properties {title}"))
        .test_support()
        .w(px(320.))
        .max_w(relative(0.4))
        .flex_shrink_0()
        .h_full()
        .min_h_0()
        .border_l_1()
        .border_color(theme.border)
        .p_2()
        .gap_1()
        .text_xs()
        .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(title))
        .child(Input::new(&input).xsmall().aria_label("filter properties"))
        .child(v_flex().id("plan-property-list").flex_1().min_h_0().overflow_y_scroll().children(rows))
        .into_any_element()
}

fn node_props(stmt: &Statement, n: usize) -> Vec<(String, String)> {
    let node = &stmt.nodes[n];
    let mut out: Vec<(String, String)> = Vec::new();
    let mut add = |k: &str, v: Option<String>| out.extend(v.filter(|v| !v.is_empty()).map(|v| (k.to_string(), v)));
    let num = |x: u64| fmt_thousands(x as f64);
    let a = node.actual.as_ref();
    add("Physical operation", Some(node.physical_op.clone()));
    add("Logical operation", Some(node.logical_op.clone()));
    add("Object", node.object.as_ref().map(|o| o.display()));
    add("Actual rows", a.map(|a| num(a.rows)));
    add("Estimated rows", Some(fmt_thousands(est_rows(node))));
    add("Estimated rows per execution", node.est_rows_all_executions.map(|_| fmt_thousands(node.est_rows)));
    add("Estimate error", stmt.estimate_error(n).filter(|r| *r >= 1.5).map(|r| format!("{r:.0}×")));
    add("Rows read", a.and_then(|a| a.rows_read).map(num));
    add("Estimated rows read", node.est_rows_read.map(fmt_thousands));
    add("Executions", a.map(|a| num(a.executions)));
    add("Estimated executions", node.est_executions.map(fmt_thousands));
    add("Elapsed", a.map(|a| format!("{} ms", elapsed(a))));
    add("CPU", a.filter(|a| a.cpu_ms > 0 || a.elapsed_exact_ms.is_none()).map(|a| format!("{} ms", a.cpu_ms)));
    add("Logical reads", a.and_then(|a| a.logical_reads).map(num));
    add("Physical reads", a.and_then(|a| a.physical_reads).map(num));
    add("Read-ahead reads", a.and_then(|a| a.read_aheads).map(num));
    add("Threads", a.filter(|a| a.threads > 0).map(|a| a.threads.to_string()));
    add("Execution mode", a.and_then(|a| a.execution_mode.clone()).or(node.execution_mode.clone()));
    add("Parallel", Some(if node.parallel { "Yes" } else { "No" }.into()));
    add("Estimated operator cost", Some(format!("{} ({:.1}%)", fmt_cost(stmt.own_cost(n)), node.cost_pct)));
    add("Estimated subtree cost", Some(fmt_cost(node.est_subtree_cost)));
    // PostgreSQL and DuckDB don't split a cost into CPU and I/O
    let split = node.est_cpu > 0.0 || node.est_io > 0.0;
    add("Estimated CPU cost", split.then(|| format!("{:.6}", node.est_cpu)));
    add("Estimated I/O cost", split.then(|| format!("{:.6}", node.est_io)));
    add("Average row size", node.avg_row_size.map(|b| format!("{b} bytes")));
    add("Seek predicates", node.seek_predicates.clone());
    add("Predicate", node.predicate.clone());
    add("Output list", Some(node.output_list.join(", ")));
    add("Defined values", Some(node.defined_values.join(", ")));
    for w in &node.warnings {
        add("Warning", Some(warning(w)));
    }
    rest(out, &node.properties)
}

fn statement_props(stmt: &Statement) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut add = |k: &str, v: Option<String>| out.extend(v.filter(|v| !v.is_empty()).map(|v| (k.to_string(), v)));
    add("Statement type", Some(stmt.statement_type.clone()));
    add("Estimated cost", Some(fmt_cost(stmt.subtree_cost)));
    add("Estimated rows", stmt.est_rows.map(fmt_thousands));
    add("Actual rows", stmt.total_actual_rows().map(|r| fmt_thousands(r as f64)));
    add("Degree of parallelism", stmt.degree_of_parallelism.map(|d| d.to_string()));
    add("Not parallel because", stmt.non_parallel_reason.clone());
    add("Memory grant", stmt.memory_grant_kb.map(|m| format!("{} KB", fmt_thousands(m as f64))));
    add("Compile time", stmt.compile_time_ms.map(|c| format!("{c} ms")));
    add("Compile CPU", stmt.compile_cpu_ms.map(|c| format!("{c} ms")));
    add("Cached plan size", stmt.cached_plan_size_kb.map(|k| format!("{k} KB")));
    add("Optimization level", stmt.optimization_level.clone());
    add("Optimizer stopped early", stmt.early_abort_reason.clone());
    add("Cardinality estimator", stmt.cardinality_estimation_model.clone());
    for p in &stmt.parameters {
        let value = |v: &Option<String>| v.clone().unwrap_or_else(|| "?".into());
        add(&format!("Parameter {}", p.name), Some(format!("{} compiled {}, run with {}", p.data_type, value(&p.compiled_value), value(&p.runtime_value))));
    }
    for w in &stmt.wait_stats {
        add(&format!("Wait {}", w.wait_type), Some(format!("{} ms in {} waits", fmt_thousands(w.wait_time_ms as f64), fmt_thousands(w.wait_count as f64))));
    }
    for m in &stmt.missing_indexes {
        add(&format!("Missing index ({:.0}%)", m.impact), Some(m.create_index_sql()));
    }
    for w in &stmt.warnings {
        add("Warning", Some(warning(w)));
    }
    add("Query hash", stmt.query_hash.clone());
    add("Plan hash", stmt.plan_hash.clone());
    rest(out, &stmt.properties)
}

/// Then whatever else the plan carries.
fn rest(mut out: Vec<(String, String)>, more: &[(String, String)]) -> Vec<(String, String)> {
    let named: Vec<String> = out.iter().map(|(k, _)| k.to_lowercase()).collect();
    out.extend(more.iter().filter(|(k, v)| !v.is_empty() && !named.contains(&k.to_lowercase())).cloned());
    out
}

const COLUMNS: &[(&str, f32)] = &[("Operation", 200.), ("Object", 260.), ("Est. rows", 84.), ("Actual rows", 84.), ("Est. error", 74.), ("Cost %", 64.), ("Subtree cost", 90.), ("Elapsed ms", 84.), ("Reads", 84.)];

fn object(n: &Node) -> String {
    n.object.as_ref().map(|o| o.display()).unwrap_or_default()
}

/// The operators in the table's order.
fn sorted(stmt: &Statement, (col, desc): (usize, bool)) -> Vec<usize> {
    let key = |i: usize| -> f64 {
        let n = &stmt.nodes[i];
        let actual = |f: &dyn Fn(&ActualStats) -> Option<f64>| n.actual.as_ref().and_then(f).unwrap_or(-1.0);
        match col {
            2 => est_rows(n),
            3 => actual(&|a| Some(a.rows as f64)),
            4 => stmt.estimate_error(i).unwrap_or(-1.0),
            5 => n.cost_pct,
            6 => n.est_subtree_cost,
            7 => actual(&|a| Some(a.elapsed_exact_ms.unwrap_or(a.elapsed_ms as f64))),
            _ => actual(&|a| a.logical_reads.map(|r| r as f64)),
        }
    };
    let mut nodes: Vec<usize> = (0..stmt.nodes.len()).collect();
    nodes.sort_by(|&a, &b| {
        let (na, nb) = (&stmt.nodes[a], &stmt.nodes[b]);
        let o = match col {
            0 => na.physical_op.cmp(&nb.physical_op),
            1 => object(na).cmp(&object(nb)),
            _ => key(a).total_cmp(&key(b)),
        };
        if desc { o.reverse() } else { o }
    });
    nodes
}

/// Top operations: every operator, sorted by the column clicked.
pub(super) fn operations(pv: &PlanView, at: PlanAt, shown: &Shown, cx: &mut Cx) -> AnyElement {
    let theme = cx.theme().clone();
    let (col, desc) = pv.top_ops_sort;
    let nodes = Rc::new(sorted(shown.stmt(), pv.top_ops_sort));
    let head = h_flex().h(px(22.)).flex_shrink_0().border_b_1().border_color(theme.border).children(COLUMNS.iter().enumerate().map(|(i, (name, w))| {
        h_flex()
            .id(("plan-op-col", i))
            .role(Role::Button)
            .aria_label(format!("sort operations by {name}"))
            .test_support()
            .w(px(*w))
            .px_1()
            .gap_1()
            .when(i >= 2, |d| d.justify_end())
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.muted_foreground)
            .hover(|s| s.text_color(theme.foreground))
            .child(*name)
            .when(col == i, |d| d.child(icon(if desc { ph::CARET_DOWN } else { ph::CARET_UP })))
            .on_click(edit(at, move |pv| pv.top_ops_sort = if pv.top_ops_sort.0 == i { (i, !pv.top_ops_sort.1) } else { (i, i >= 2) }, cx))
    }));
    let (list_shown, count) = (shown.clone(), nodes.len());
    let list = uniform_list("plan-ops-list", count, cx.processor(move |v: &mut CobaltView, range: Range<usize>, _, cx| {
        let theme = cx.theme().clone();
        let selected = view(v, at).and_then(|pv| pv.selected_node);
        let stmt = list_shown.stmt();
        range
            .map(|row| {
                let i = nodes[row];
                let n = &stmt.nodes[i];
                let a = n.actual.as_ref();
                let cells = [
                    n.physical_op.clone(),
                    object(n),
                    fmt_thousands(est_rows(n)),
                    a.map(|a| fmt_thousands(a.rows as f64)).unwrap_or_default(),
                    stmt.estimate_error(i).filter(|r| *r >= 1.5).map(|r| format!("{r:.0}×")).unwrap_or_default(),
                    format!("{:.1}", n.cost_pct),
                    fmt_cost(n.est_subtree_cost),
                    a.map(elapsed).unwrap_or_default(),
                    a.and_then(|a| a.logical_reads).map(|r| fmt_thousands(r as f64)).unwrap_or_default(),
                ];
                h_flex()
                    .id(("plan-op", row))
                    .role(Role::Button)
                    .aria_label(format!("operation {}", node_label(stmt, i)))
                    .test_support()
                    .h(px(20.))
                    .when(selected == Some(i), |d| d.bg(theme.list_active))
                    .when(selected != Some(i), |d| d.hover(|s| s.bg(theme.list_hover)))
                    .children(cells.into_iter().zip(COLUMNS).enumerate().map(|(c, (text, (_, w)))| div().w(px(*w)).px_1().whitespace_nowrap().text_ellipsis().when(c >= 2, |d| d.text_right()).child(text)))
                    .on_click(edit(at, move |pv| {
                        go_to(pv, i);
                        pv.show_properties = true;
                    }, cx))
                    .into_any_element()
            })
            .collect::<Vec<_>>()
    }))
    .flex_1()
    .min_h_0();
    let width: f32 = COLUMNS.iter().map(|c| c.1).sum();
    div()
        .id("plan-operations")
        .role(Role::Table)
        .aria_label("top operations")
        .h(px(170.))
        .min_h(px(64.))
        .max_h(relative(0.4))
        .border_t_1()
        .border_color(theme.border)
        .text_xs()
        .overflow_x_scroll()
        .child(v_flex().w(px(width)).h_full().child(head).child(list))
        .into_any_element()
}

/// Operator times as a flame chart, the root on top: a click selects the operator.
pub(super) fn flame(pv: &PlanView, at: PlanAt, shown: &Shown, cx: &mut Cx) -> AnyElement {
    const ROW: f32 = 20.0;
    let theme = cx.theme().clone();
    let stmt = shown.stmt();
    let panel = v_flex()
        .id("plan-flame-chart")
        .role(Role::Group)
        .aria_label("flame chart")
        .test_support()
        .border_t_1()
        .border_color(theme.border)
        .text_xs();
    let Some(bars) = cobalt_plan::flame(stmt) else {
        let why = if stmt.nodes.iter().any(|n| n.actual.is_some()) {
            "This plan has no run times above 0 ms, so there is nothing to chart."
        } else {
            "This plan has no run times, because it is an estimate. To see them, run the query with its actual plan."
        };
        return panel.p_2().text_color(theme.muted_foreground).child(div().id("plan-flame-none").role(Role::Status).aria_label(why).test_support().child(why)).into_any_element();
    };
    let whole = bars[0].time.total;
    let rows = bars.iter().map(|b| b.depth + 1).max().unwrap_or(1);
    let height = rows as f32 * ROW;
    let ms = |t: f64| if t < 100.0 && t.fract() != 0.0 { format!("{t:.2} ms") } else { format!("{} ms", fmt_thousands(t.round())) };
    let bars = bars.into_iter().map(|b| {
        let (i, name) = (b.node, node_label(stmt, b.node));
        let (on, own) = (pv.selected_node == Some(i), b.time.own / whole);
        let label = format!("{name}: {} ({:.0}%), {} of it its own", ms(b.time.total), b.time.total / whole * 100.0, ms(b.time.own));
        let tip = SharedString::from(format!("{name}\n{} with everything below it ({:.1}%)\n{} its own ({:.1}%)", ms(b.time.total), b.time.total / whole * 100.0, ms(b.time.own), own * 100.0));
        div()
            .id(("plan-bar", i))
            .role(Role::Button)
            .aria_label(format!("flame bar {label}"))
            .aria_selected(on)
            .test_support()
            .absolute()
            .top(px(b.depth as f32 * ROW))
            .left(relative(b.start as f32))
            .w(relative(b.width as f32))
            .min_w(px(2.))
            .h(px(ROW - 1.0))
            .px(px(if b.width > 0.02 { 4.0 } else { 0.0 }))
            .overflow_hidden()
            .whitespace_nowrap()
            .bg(heat_color(own as f32, theme.is_dark()))
            .border_1()
            .border_color(if on { theme.primary } else { theme.background })
            .hover(|s| s.border_color(theme.foreground))
            .child(format!("{name}  {}", ms(b.time.total)))
            .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
            .on_click(edit(at, move |pv| {
                go_to(pv, i);
                pv.show_properties = true;
            }, cx))
    });
    panel
        .h(px((height + 9.0).min(190.0)))
        // a short pane: scroll, rather than run off its end
        .min_h(px(50.))
        .max_h(relative(0.4))
        .overflow_y_scroll()
        .p_1()
        .child(div().relative().w_full().h(px(height)).flex_shrink_0().children(bars.collect::<Vec<_>>()))
        .into_any_element()
}

/// The operators as indented text, in the style of `SET SHOWPLAN_TEXT`.
pub(super) fn tree(pv: &PlanView, at: PlanAt, shown: &Shown, cx: &mut Cx) -> AnyElement {
    let theme = cx.theme().clone();
    let stmt = shown.stmt();
    let matches = stmt.find_nodes(&pv.find);
    let heats = heat(stmt, pv.metric);
    let heavy = if pv.heaviest_path { stmt.heaviest_path() } else { Vec::new() };
    let lines: Vec<(usize, String, Hsla)> = stmt
        .preorder()
        .into_iter()
        .map(|i| {
            let color = if matches.contains(&i) || (heats[i] > 0.2 && heats[i] <= 0.5) { theme.warning } else if heavy.contains(&i) { theme.primary } else if heats[i] > 0.5 { theme.danger } else { theme.foreground };
            (i, tree_line(stmt, i), color)
        })
        .collect();
    let width = lines.iter().map(|l| l.1.chars().count()).max().unwrap_or(0) as f32 * 7.6 + 24.0;
    let (shown, count) = (shown.clone(), lines.len());
    let list = uniform_list("plan-tree-list", count, cx.processor(move |v: &mut CobaltView, range: Range<usize>, _, cx| {
        let theme = cx.theme().clone();
        let selected = view(v, at).and_then(|pv| pv.selected_node);
        range
            .map(|row| {
                let (i, text, color) = lines[row].clone();
                let on = selected == Some(i);
                div()
                    .id(("plan-line", row))
                    .role(Role::TreeItem)
                    .aria_label(format!("plan node {}", node_label(shown.stmt(), i)))
                    .aria_selected(on)
                    .test_support()
                    .h(px(20.))
                    .px_2()
                    .whitespace_nowrap()
                    .text_color(color)
                    .when(on, |d| d.bg(theme.list_active))
                    .when(!on, |d| d.hover(|s| s.bg(theme.list_hover)))
                    .child(text)
                    .on_click(edit(at, move |pv| pv.selected_node = Some(i), cx))
                    .into_any_element()
            })
            .collect::<Vec<_>>()
    }))
    .size_full();
    div()
        .id("plan-tree-view")
        .role(Role::Tree)
        .aria_label("plan tree")
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_x_scroll()
        .font_family(crate::fonts::mono())
        .text_size(px(12.))
        .bg(theme.background)
        .child(div().min_w_full().w(px(width)).h_full().child(list))
        .into_any_element()
}

fn tree_line(stmt: &Statement, i: usize) -> String {
    let n = &stmt.nodes[i];
    let mut s = "    ".repeat(stmt.depth(i));
    s.push_str(&n.physical_op);
    if !n.logical_op.is_empty() && n.logical_op != n.physical_op {
        s.push_str(&format!(" ({})", n.logical_op));
    }
    if let Some(o) = &n.object {
        s.push_str(&format!(" [{}{}]", o.table_name(), o.index.as_ref().map(|i| format!(".{i}")).unwrap_or_default()));
    }
    s.push_str(&format!("    cost {:.0}%  est {}", n.cost_pct, fmt_thousands(est_rows(n))));
    if let Some(a) = &n.actual {
        s.push_str(&format!("  act {}  {} ms", fmt_thousands(a.rows as f64), elapsed(a)));
        if let Some(r) = a.logical_reads {
            s.push_str(&format!("  reads {}", fmt_thousands(r as f64)));
        }
    }
    s
}
