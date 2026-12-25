//! The plan viewer: the operator tree as cards laid out by `cobalt-plan` (root on the left, data
//! flowing right to left) on a canvas that zooms and pans, or as indented text; the findings above;
//! the selected operator's properties beside; the operators as a sortable table below; and a second
//! plan beside the first to compare with. SQL Server, PostgreSQL and DuckDB plans share the model,
//! so all of it works on each (design: docs/design/plan_insights.md).
//!
//! The view's state is `state::PlanView`; this module keeps only what drawing needs (`State`).
//! The cards are elements, so each has a name for UI Automation and a tooltip; the edges and the
//! minimap are painted.

mod compare;
mod side;

use crate::app::CobaltView;
use crate::kit::{icon, ph};
use crate::grid::results::chart::{Align, GpuiPainter, Painter};
use crate::grid::results::windows::choice;
use crate::grid::results::{icon_button, Inputs};
use cobalt_core::TabId;
use cobalt_plan::summary::node_label;
use cobalt_plan::{fmt_cost, fmt_thousands, ActualStats, Confidence, IconCategory, Layout, Node, OpIcon, Plan, PlanSource, Severity, Statement, WarningKind};
use cobalt_workbench::plan::{ensure_parsed, set_compare};
use cobalt_workbench::state::{PlanView, ToastKind};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Selectable as _, Sizable as _, Theme};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

type Cx<'a> = Context<'a, CobaltView>;

const MIN_ZOOM: f32 = 0.15;
const MAX_ZOOM: f32 = 4.0;
/// A plan opens at least this large, so its cards can be read; the minimap shows the rest.
const OPEN_ZOOM: f32 = 0.8;
/// Below this the cards are too small for text.
const TEXT_ZOOM: f32 = 0.35;

/// What colours the cards ("Colour by"), by `PlanView::metric`.
const METRICS: &[&str] = &["Cost %", "Est. rows", "Actual rows", "Elapsed ms", "Logical reads", "Estimate error"];

/// Where a plan is: the tab, the index in `run.plans`, and whether it is the one compared with.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct PlanAt {
    tab: TabId,
    plan: usize,
    other: bool,
}

/// What drawing keeps between frames.
#[derive(Default)]
pub struct State {
    /// The text boxes of the window that is drawing (a pop-out window swaps its own in).
    pub(crate) inputs: Inputs,
    /// The properties filter, per tab.
    filter: HashMap<TabId, String>,
    canvases: HashMap<(TabId, bool), CanvasUi>,
    press: Option<Press>,
}

#[derive(Default)]
struct CanvasUi {
    /// Where the canvas was last laid out.
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The zoom and pan "fit" chose, and the size it was for: fitted again when the pane changes
    /// size, until the user zooms or pans.
    fit: Option<(f32, f32, f32, Size<Pixels>)>,
}

/// A held mouse button on a canvas.
struct Press {
    at: PlanAt,
    start: Point<Pixels>,
    last: Point<Pixels>,
    /// It became a pan, so letting go is not a click.
    moved: bool,
}

/// One plan's statement, shared with the closures that draw it.
#[derive(Clone)]
struct Shown {
    plan: Arc<Plan>,
    index: usize,
    layout: Arc<Layout>,
}

impl Shown {
    fn of(pv: &PlanView) -> Option<Self> {
        let plan = pv.parsed.clone()?;
        let n = plan.all_statements().len();
        (n > 0).then_some(())?;
        Some(Shown { index: pv.shown_statement.min(n - 1), layout: pv.layout.clone()?, plan })
    }
    fn stmt(&self) -> &Statement {
        self.plan.all_statements()[self.index]
    }
}

fn view(v: &CobaltView, at: PlanAt) -> Option<&PlanView> {
    let pv = v.wb.state.tabs.iter().find(|t| t.id == at.tab)?.run.as_ref()?.plans.get(at.plan)?;
    if at.other { pv.compare.as_deref() } else { Some(pv) }
}

fn view_mut(v: &mut CobaltView, at: PlanAt) -> Option<&mut PlanView> {
    let pv = v.wb.state.tabs.iter_mut().find(|t| t.id == at.tab)?.run.as_mut()?.plans.get_mut(at.plan)?;
    if at.other { pv.compare.as_deref_mut() } else { Some(pv) }
}

/// A listener that edits the plan view at `at`.
fn edit<F: Fn(&mut PlanView) + 'static>(at: PlanAt, f: F, cx: &mut Cx) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static + use<F> {
    let host = cx.weak_entity();
    move |_, _, cx| {
        let _ = host.update(cx, |v, cx| {
            if let Some(pv) = view_mut(v, at) {
                f(pv);
            }
            cx.notify();
        });
    }
}

/// Select an operator and centre it.
fn go_to(pv: &mut PlanView, node: usize) {
    pv.selected_node = Some(node);
    pv.focus_node = Some(node);
}

fn copy(v: &mut CobaltView, what: &str, text: String, cx: &mut Cx) {
    cx.write_to_clipboard(ClipboardItem::new_string(text));
    v.wb.state.flash(format!("Copied {what}"));
    cx.notify();
}

/// The estimate to hold against the actual rows: over all executions when the plan says so.
fn est_rows(n: &Node) -> f64 {
    n.est_rows_all_executions.unwrap_or(n.est_rows)
}

/// An operator's elapsed time: PostgreSQL and DuckDB time in fractions of a millisecond.
fn elapsed(a: &ActualStats) -> String {
    match a.elapsed_exact_ms {
        Some(ms) if ms < 100.0 => format!("{ms:.2}"),
        _ => a.elapsed_ms.to_string(),
    }
}

fn node_metric(stmt: &Statement, i: usize, metric: usize) -> f64 {
    let n = &stmt.nodes[i];
    let actual = |f: &dyn Fn(&ActualStats) -> f64| n.actual.as_ref().map(f).unwrap_or(0.0);
    match metric {
        0 => n.cost_pct,
        1 => n.est_rows,
        2 => actual(&|a| a.rows as f64),
        3 => actual(&|a| a.elapsed_exact_ms.unwrap_or(a.elapsed_ms as f64)),
        // orders of magnitude off (10× = 1, 100× = 2), capped so 1,000× is full colour
        5 => stmt.estimate_error(i).map(|r| r.log10().min(3.0)).unwrap_or(0.0),
        _ => actual(&|a| a.logical_reads.unwrap_or(0) as f64),
    }
}

/// Each operator's share of the metric's full colour, 0–1.
fn heat(stmt: &Statement, metric: usize) -> Vec<f32> {
    let vals: Vec<f64> = (0..stmt.nodes.len()).map(|i| node_metric(stmt, i, metric)).collect();
    let full = match metric {
        0 => 100.0,
        5 => 3.0,
        _ => vals.iter().copied().fold(1e-9, f64::max),
    };
    vals.into_iter().map(|x| (x / full).clamp(0.0, 1.0) as f32).collect()
}

/// The scale's colour, by theme.
fn heat_color(t: f32, theme: &Theme) -> Hsla {
    let [low, mid, high] = crate::themes::heat(theme).map(rgb);
    let t = t.clamp(0.0, 1.0).powf(0.6);
    let (a, b, t) = if t < 0.5 { (low, mid, t * 2.0) } else { (mid, high, (t - 0.5) * 2.0) };
    let mix = |x: f32, y: f32| x + (y - x) * t;
    Rgba { r: mix(a.r, b.r), g: mix(a.g, b.g), b: mix(a.b, b.b), a: 1.0 }.into()
}

fn severity_color(s: Severity, theme: &Theme) -> Hsla {
    match s {
        Severity::High => theme.danger,
        Severity::Medium => theme.warning,
        Severity::Low => theme.muted_foreground,
    }
}

fn op_glyph(icon: OpIcon) -> &'static str {
    use OpIcon::*;
    match icon {
        TableScan => ph::TABLE,
        ClusteredIndexScan | IndexScan | ColumnstoreIndexScan => ph::LIST_MAGNIFYING_GLASS,
        ClusteredIndexSeek | IndexSeek => ph::CROSSHAIR,
        KeyLookup | RidLookup => ph::KEY,
        NestedLoops => ph::ARROWS_CLOCKWISE,
        HashMatch => ph::HASH,
        MergeJoin => ph::GIT_MERGE,
        AdaptiveJoin => ph::SHUFFLE,
        Sort => ph::SORT_ASCENDING,
        Filter => ph::FUNNEL,
        ComputeScalar | TableValuedFunction => ph::FUNCTION,
        StreamAggregate | HashAggregate | WindowAggregate => ph::SIGMA,
        Top => ph::ARROW_LINE_UP,
        Concatenation => ph::ROWS,
        Parallelism => ph::ARROWS_SPLIT,
        TableSpool | IndexSpool | RowCountSpool => ph::SPIRAL,
        Insert | Update | Delete | Merge => ph::PENCIL_SIMPLE,
        Assert => ph::WARNING_CIRCLE,
        SequenceProject | Segment => ph::LIST_NUMBERS,
        ConstantScan => ph::DOT,
        RemoteQuery => ph::CLOUD,
        Collapse | Split | Switch | UdxOp => ph::GIT_BRANCH,
        Result => ph::FLAG_CHECKERED,
        Cursor => ph::CURSOR,
        Other => ph::CIRCLE,
    }
}

/// The viewer for plan `plan` of tab `tab`'s run.
pub fn render(v: &mut CobaltView, tab: usize, plan: usize, window: &mut Window, cx: &mut Cx) -> AnyElement {
    let theme = cx.theme().clone();
    let id = v.wb.state.tabs[tab].id;
    let at = PlanAt { tab: id, plan, other: false };
    let open: Vec<TabId> = v.wb.state.tabs.iter().map(|t| t.id).collect();
    v.plan_ui.canvases.retain(|(t, _), _| open.contains(t));
    v.plan_ui.filter.retain(|t, _| open.contains(t));
    let Some(pv) = view_mut(v, at) else { return div().into_any_element() };
    ensure_parsed(pv);
    if let Some(other) = pv.compare.as_deref_mut() {
        ensure_parsed(other);
    }
    // before the toolbar, which shows the zoom
    for at in [at, PlanAt { other: true, ..at }] {
        if let Some(s) = view(v, at).and_then(Shown::of) {
            place(v, at, &s);
        }
    }
    let bar = toolbar(v, at, window, cx);
    let page = v_flex().id("plan-view").flex_1().min_h_0().min_w_0().child(bar);
    let Some(pv) = view(v, at) else { return page.into_any_element() };
    if let Some(e) = &pv.error {
        return page.child(div().p_4().text_sm().text_color(theme.danger).child(format!("The plan could not be read: {e}"))).into_any_element();
    }
    let Some(shown) = Shown::of(pv) else {
        return page.child(div().p_4().text_sm().text_color(theme.muted_foreground).child("This plan has no statements.")).into_any_element();
    };
    let page = page.child(header(shown.stmt(), &theme));
    if pv.compare.is_some() {
        // the verdicts of both are with the figures
        return page.child(compare::render(v, at, &shown, cx)).into_any_element();
    }
    let (text, props, ops) = (pv.text_view, pv.show_properties, pv.show_top_ops);
    let flame = pv.show_flame && v.wb.settings.features.plan_flame_chart;
    let page = page.children(findings(pv, at, cx));
    let main = if text { side::tree(pv, at, &shown, cx) } else { canvas_of(v, at, &shown, cx) };
    let props = props.then(|| side::properties(v, at, &shown, window, cx));
    let ops = ops.then(|| view(v, at).map(|pv| side::operations(pv, at, &shown, cx))).flatten();
    let flame = flame.then(|| view(v, at).map(|pv| side::flame(pv, at, &shown, cx))).flatten();
    page.child(h_flex().flex_1().min_h(px(60.)).items_stretch().child(main).children(props)).children(flame).children(ops).into_any_element()
}

/// A plan to compare with, found again when it is picked (parsing one can take a while).
#[derive(Clone)]
enum Pick {
    Stop,
    /// A plan of an earlier run of the tab, by run id.
    Past(cobalt_core::RunId, usize),
    Sibling(usize),
    Tab(TabId, usize),
    File,
}

fn picks(v: &CobaltView, at: PlanAt) -> Vec<(String, Pick, bool)> {
    let mut out = Vec::new();
    if view(v, at).is_some_and(|pv| pv.compare.is_some()) {
        out.push(("Stop comparing".to_string(), Pick::Stop, false));
    }
    let numbered = |k: usize, n: usize| if n > 1 { format!(" · plan {}", k + 1) } else { String::new() };
    let Some(t) = v.wb.state.tabs.iter().find(|t| t.id == at.tab) else { return out };
    for p in &t.past_runs {
        let n = p.run.plans.len();
        out.extend((0..n).map(|k| (format!("Earlier run {}{}", p.run.started_at.format("%H:%M:%S"), numbered(k, n)), Pick::Past(p.run.id, k), false)));
    }
    let n = t.run.as_ref().map(|r| r.plans.len()).unwrap_or(0);
    out.extend((0..n).filter(|k| *k != at.plan).map(|k| (format!("Plan {} of this run", k + 1), Pick::Sibling(k), false)));
    for o in v.wb.state.tabs.iter().filter(|o| o.id != at.tab) {
        let n = o.run.as_ref().map(|r| r.plans.len()).unwrap_or(0);
        out.extend((0..n).map(|k| (format!("Tab {}{}", o.title, numbered(k, n)), Pick::Tab(o.id, k), false)));
    }
    out.push(("Open a .sqlplan file…".to_string(), Pick::File, false));
    out
}

fn compare_with(v: &mut CobaltView, at: PlanAt, pick: Pick, label: String) {
    let state = &v.wb.state;
    let tab = |id: TabId| state.tabs.iter().find(|t| t.id == id);
    let plan = match pick {
        Pick::Stop => {
            if let Some(pv) = view_mut(v, at) {
                pv.compare = None;
                pv.zoom = 0.0;
            }
            return;
        }
        Pick::Past(run, k) => tab(at.tab).and_then(|t| t.past_runs.iter().find(|p| p.run.id == run)).and_then(|p| p.run.plans.get(k)?.plan()),
        Pick::Sibling(k) => tab(at.tab).and_then(|t| t.run.as_ref()?.plans.get(k)?.plan()),
        Pick::Tab(id, k) => tab(id).and_then(|t| t.run.as_ref()?.plans.get(k)?.plan()),
        Pick::File => {
            match cobalt_workbench::plan::open_other() {
                Some(Ok((p, name))) => {
                    if let Some(pv) = view_mut(v, at) {
                        set_compare(pv, p, name);
                    }
                }
                Some(Err(e)) => v.add_toasts(vec![(ToastKind::Error, e)]),
                None => {}
            }
            return;
        }
    };
    match (plan, view_mut(v, at)) {
        (Some(p), Some(pv)) => set_compare(pv, p, label),
        _ => v.add_toasts(vec![(ToastKind::Error, "That plan could not be read.".to_string())]),
    }
}

fn toolbar(v: &mut CobaltView, at: PlanAt, window: &mut Window, cx: &mut Cx) -> AnyElement {
    let theme = cx.theme().clone();
    let flame_on = v.wb.settings.features.plan_flame_chart;
    let compare_list = picks(v, at);
    let can_pop = crate::popout::offered(v, at.tab, crate::popout::Kind::Plan);
    let ui = &mut v.plan_ui;
    let Some(run) = v.wb.state.tabs.iter_mut().find(|t| t.id == at.tab).and_then(|t| t.run.as_mut()) else { return div().into_any_element() };
    let plans = run.plans.len();
    let Some(pv) = run.plans.get_mut(at.plan) else { return div().into_any_element() };
    let find = ui.inputs.bind(&format!("{}:find", at.tab), &mut pv.find, "Find an operator", window, cx);
    let pv = &*pv;
    let sep = || div().w(px(1.)).h(px(16.)).bg(theme.border);
    let clip = |s: &str, n: usize| crate::grid::results::clip(&s.split_whitespace().collect::<Vec<_>>().join(" "), n);

    let mut bar = h_flex().id("plan-toolbar").flex_wrap().gap_1().px_2().py_1().border_b_1().border_color(theme.border).bg(theme.sidebar).text_xs();
    if plans > 1 {
        let options = (0..plans).map(|i| (format!("Plan {}", i + 1), i, i == at.plan)).collect();
        bar = bar.child(choice("plan-pick", format!("Plan {} of {plans}", at.plan + 1), "plan shown", options, move |v, i| {
            if let Some(r) = v.wb.state.tabs.iter_mut().find(|t| t.id == at.tab).and_then(|t| t.run.as_mut()) {
                r.shown_plan = i;
            }
        }, cx));
    }
    if let Some(p) = &pv.parsed {
        let stmts = p.all_statements();
        if stmts.len() > 1 {
            let cur = pv.shown_statement.min(stmts.len() - 1);
            let name = |i: usize, n: usize| format!("{}: {}", i + 1, clip(&stmts[i].text, n));
            let options = (0..stmts.len()).map(|i| (format!("{}  ({})", name(i, 80), fmt_cost(stmts[i].subtree_cost)), i, i == cur)).collect();
            bar = bar.child(choice("plan-statement", format!("Statement {}", name(cur, 40)), "plan statement", options, move |v, i| {
                if let Some(pv) = view_mut(v, at) {
                    pv.shown_statement = i;
                    pv.layout = None;
                    pv.selected_node = None;
                    pv.zoom = 0.0;
                }
            }, cx));
        }
    }
    if !pv.text_view || pv.compare.is_some() {
        bar = bar
            .child(icon_button("plan-zoom-out", ph::MAGNIFYING_GLASS_MINUS, "Zoom out (Ctrl+wheel)", "plan zoom out").on_click(cx.listener(move |v, _, _, cx| zoom(v, at, 1.0 / 1.2, cx))))
            .child(div().id("plan-zoom").role(Role::Status).aria_label(format!("plan zoom {:.0}%", pv.zoom * 100.0)).test_support().w(px(34.)).text_center().text_color(theme.muted_foreground).child(format!("{:.0}%", pv.zoom * 100.0)))
            .child(icon_button("plan-zoom-in", ph::MAGNIFYING_GLASS_PLUS, "Zoom in (Ctrl+wheel)", "plan zoom in").on_click(cx.listener(move |v, _, _, cx| zoom(v, at, 1.2, cx))))
            .child(icon_button("plan-zoom-fit", ph::ARROWS_IN, "Zoom to fit", "plan zoom to fit").on_click(cx.listener(move |v, _, _, cx| zoom(v, at, 0.0, cx))));
    }
    bar = bar.child(sep()).child(div().w(px(160.)).child(Input::new(&find).xsmall().aria_label("find an operator")));
    if !pv.find.trim().is_empty() {
        let n = Shown::of(pv).map(|s| s.stmt().find_nodes(&pv.find).len()).unwrap_or(0);
        bar = bar.child(Button::new("plan-find-next").xsmall().ghost().label(format!("{n} found")).accessibility_label(format!("plan find next, {n} found")).tooltip("Go to the next one").on_click(edit(at, |pv| {
            let Some(s) = Shown::of(pv) else { return };
            let hits = s.stmt().find_nodes(&pv.find);
            let next = hits.iter().find(|n| pv.selected_node.is_none_or(|s| **n > s)).or(hits.first());
            if let Some(n) = next {
                go_to(pv, *n);
            }
        }, cx)));
    }
    let metric = pv.metric.min(METRICS.len() - 1);
    let metrics = METRICS.iter().enumerate().map(|(i, m)| (m.to_string(), i, i == metric)).collect();
    let toggle = |id: &'static str, glyph: &'static str, label: &'static str, tip: &'static str, on: bool| {
        Button::new(id).xsmall().ghost().selected(on).accessibility_label(format!("plan {}", label.to_lowercase())).tooltip(tip).child(h_flex().gap_1().child(icon(glyph)).child(label))
    };
    bar = bar
        .child(sep())
        .child(choice("plan-metric", format!("Colour by {}", METRICS[metric]), "plan colour by", metrics, move |v, m| {
            if let Some(pv) = view_mut(v, at) {
                pv.metric = m;
                if let Some(o) = pv.compare.as_deref_mut() {
                    o.metric = m;
                }
            }
        }, cx))
        .child(toggle("plan-heaviest", ph::PATH, "Heaviest path", "Highlight the path from the result to the leaf with the most work below each step", pv.heaviest_path).on_click(edit(at, |pv| {
            pv.heaviest_path = !pv.heaviest_path;
            let on = pv.heaviest_path;
            if let Some(o) = pv.compare.as_deref_mut() {
                o.heaviest_path = on;
            }
        }, cx)));
    if pv.compare.is_none() {
        bar = bar.child(toggle("plan-tree", ph::TEXT_INDENT, "Tree", "The operators as indented text", pv.text_view).on_click(edit(at, |pv| pv.text_view = !pv.text_view, cx)));
    }
    let labels: Vec<(String, (Pick, String), bool)> = compare_list.into_iter().map(|(l, p, on)| (l.clone(), (p, l), on)).collect();
    let what = if pv.source == PlanSource::SqlServer { "plan XML" } else { "EXPLAIN JSON" };
    bar = bar
        .child(sep())
        .child(choice("plan-compare", if pv.compare.is_some() { "Comparing" } else { "Compare" }, "compare plans", labels, move |v, (pick, label)| compare_with(v, at, pick, label), cx))
        .child(icon_button("plan-save", ph::FLOPPY_DISK, if pv.source == PlanSource::SqlServer { "Save the plan as .sqlplan" } else { "Save the EXPLAIN JSON" }, "save plan").on_click(cx.listener(move |v, _, _, cx| {
            match view(v, at).and_then(cobalt_workbench::plan::save_as) {
                Some(Ok(path)) => v.wb.state.flash(format!("Saved {path}")),
                Some(Err(e)) => v.add_toasts(vec![(ToastKind::Error, e)]),
                None => {}
            }
            cx.notify();
        })))
        .child(icon_button("plan-copy", ph::CODE, format!("Copy the {what}"), format!("copy {what}")).on_click(cx.listener(move |v, _, _, cx| {
            if let Some(text) = view(v, at).map(|pv| pv.xml.clone()) {
                copy(v, what, text, cx);
            }
        })))
        .child(div().flex_1());
    if can_pop {
        bar = bar.child(icon_button("plan-pop-out", ph::ARROW_SQUARE_OUT, "Pop out: move the plan to its own window", "pop out plan").on_click(cx.listener(move |v, _, window, cx| crate::popout::open(v, at.tab, crate::popout::Kind::Plan, window, cx))));
    }
    if pv.compare.is_none() {
        if flame_on {
            bar = bar.child(toggle("plan-flame", ph::FIRE, "Flame chart", "Where the time went: a bar per operator, as wide as the time it and everything below it took", pv.show_flame).on_click(edit(at, |pv| pv.show_flame = !pv.show_flame, cx)));
        }
        bar = bar
            .child(toggle("plan-ops", ph::LIST_NUMBERS, "Top operations", "The operators as a table you can sort", pv.show_top_ops).on_click(edit(at, |pv| pv.show_top_ops = !pv.show_top_ops, cx)))
            .child(toggle("plan-props", ph::SIDEBAR_SIMPLE, "Properties", "The selected operator's properties", pv.show_properties).on_click(edit(at, |pv| pv.show_properties = !pv.show_properties, cx)));
    }
    bar.into_any_element()
}

/// The statement's figures and text, and the warnings the findings don't cover.
fn header(stmt: &Statement, theme: &Theme) -> AnyElement {
    let mut parts = vec![format!("Cost {}", fmt_cost(stmt.subtree_cost))];
    parts.extend(stmt.degree_of_parallelism.map(|d| format!("DOP {d}")));
    parts.extend(stmt.query_time_ms.map(|(cpu, el)| format!("CPU {cpu} ms · elapsed {el} ms")));
    parts.extend(stmt.memory_grant_kb.map(|m| format!("memory grant {} KB", fmt_thousands(m as f64))));
    parts.extend(stmt.compile_time_ms.map(|c| format!("compile {c} ms")));
    parts.push(if stmt.is_actual { "actual".into() } else { "estimated".into() });
    let figures = parts.join(" · ");
    let text = crate::grid::results::clip(&stmt.text.split_whitespace().collect::<Vec<_>>().join(" "), 200);
    let full = SharedString::from(crate::grid::results::clip(&stmt.text, 2000));
    v_flex()
        .px_2()
        .pt_1()
        .text_xs()
        .child(
            h_flex()
                .gap_3()
                .child(div().id("plan-figures").role(Role::Status).aria_label(format!("plan figures {figures}")).test_support().flex_shrink_0().text_color(theme.muted_foreground).child(figures))
                .child(div().id("plan-text").min_w_0().flex_1().whitespace_nowrap().text_ellipsis().font_family(crate::fonts::mono()).child(text).tooltip(move |w, cx| Tooltip::new(full.clone()).build(w, cx))),
        )
        .children(
            stmt.warnings
                .iter()
                .filter(|w| matches!(w.kind, WarningKind::Other(_) | WarningKind::UnmatchedIndexes))
                .map(|w| h_flex().gap_1().text_color(theme.warning).child(icon(ph::WARNING)).child(if w.detail.is_empty() { w.kind.label() } else { w.detail.clone() })),
        )
        .into_any_element()
}

/// The verdict and the ranked findings. A click on a finding selects and centres its operator.
fn findings(pv: &PlanView, at: PlanAt, cx: &mut Cx) -> Option<AnyElement> {
    let theme = cx.theme().clone();
    let (_, ins) = pv.insights.clone()?;
    let (glyph, color) = match ins.findings.first().map(|f| f.severity) {
        Some(Severity::Low) => (ph::INFO, theme.muted_foreground),
        Some(s) => (ph::WARNING_CIRCLE, severity_color(s, &theme)),
        None => (ph::CHECK_CIRCLE, theme.success),
    };
    let any = !ins.findings.is_empty();
    let verdict = h_flex()
        .id("plan-verdict")
        .role(Role::Button)
        .aria_label(format!("plan verdict {}", ins.verdict))
        .test_support()
        .gap_2()
        .text_sm()
        .child(icon(glyph).text_color(color))
        .child(div().flex_1().min_w_0().child(ins.verdict.clone()))
        .when(any, |d| {
            d.child(icon(if pv.show_insights { ph::CARET_DOWN } else { ph::CARET_RIGHT }).text_color(theme.muted_foreground))
                .on_click(edit(at, |pv| pv.show_insights = !pv.show_insights, cx))
        });
    let rows: Vec<AnyElement> = if pv.show_insights { ins.findings.iter().enumerate().map(|(i, f)| finding(i, f, at, &theme, cx)).collect() } else { Vec::new() };
    Some(
        v_flex()
            .id("plan-findings")
            .role(Role::List)
            .aria_label("plan findings")
            .test_support()
            .min_h(px(34.))
            .max_h(px(118.))
            .overflow_y_scroll()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(theme.border)
            .child(verdict)
            .children(rows)
            .into_any_element(),
    )
}

fn finding(i: usize, f: &cobalt_plan::Finding, at: PlanAt, theme: &Theme, cx: &mut Cx) -> AnyElement {
    let share = f.share.filter(|s| *s >= 0.005).map(|s| format!("{:.0}% {}", s * 100.0, f.basis.label()));
    let mut facts = vec![f.kind.label().to_string(), f.confidence.label().to_string()];
    facts.extend(share.clone());
    let facts = facts.join(" · ");
    let node = f.node;
    let tip = (facts.clone(), f.detail.clone(), f.fix.clone(), f.sql.clone().unwrap_or_default());
    let evidence = match f.confidence {
        Confidence::Observed => "From run-time counters or a warning the server raised",
        Confidence::Estimated => "From the optimizer's estimates only; run with the actual plan to confirm",
    };
    let mut row = h_flex()
        .gap_2()
        .h(px(22.))
        .flex_shrink_0()
        .text_xs()
        .child(
            h_flex()
                .id(("finding", i))
                .role(Role::Button)
                .aria_label(format!("finding {} · {facts} · Fix: {}", f.title, f.fix))
                .test_support()
                .flex_1()
                .min_w_0()
                .gap_2()
                .px_1()
                .rounded_sm()
                .hover(|s| s.bg(theme.list_hover))
                .child(div().flex_shrink_0().w(px(52.)).rounded_sm().text_center().text_color(crate::themes::readable_on(severity_color(f.severity, &theme))).bg(severity_color(f.severity, theme)).child(f.severity.label()))
                .child(div().flex_shrink_0().max_w(relative(0.6)).whitespace_nowrap().text_ellipsis().child(f.title.clone()))
                .children(share.map(|s| div().flex_shrink_0().text_color(theme.muted_foreground).child(s)))
                .child(div().flex_1().min_w_0().whitespace_nowrap().text_ellipsis().text_color(theme.primary).child(format!("Fix: {}", f.fix)))
                .tooltip(move |w, cx| {
                    let (facts, detail, fix, sql) = tip.clone();
                    Tooltip::element(move |_, cx| {
                        let theme = cx.theme();
                        v_flex()
                            .max_w(px(460.))
                            .gap_1()
                            .text_xs()
                            .child(div().text_color(theme.muted_foreground).child(facts.clone()))
                            .child(detail.clone())
                            .child(div().text_color(theme.primary).child(format!("Fix: {fix}")))
                            .when(!sql.is_empty(), |d| d.child(div().font_family(crate::fonts::mono()).child(sql.clone())))
                    })
                    .build(w, cx)
                })
                .on_click(edit(at, move |pv| {
                    if let Some(n) = node {
                        go_to(pv, n);
                        pv.show_properties = true;
                    }
                }, cx)),
        )
        .child(div().id(("finding-evidence", i)).flex_shrink_0().text_color(theme.muted_foreground).child(f.confidence.label()).tooltip(move |w, cx| Tooltip::new(evidence).build(w, cx)));
    if let Some(sql) = f.sql.clone() {
        let insert = sql.clone();
        row = row
            .child(icon_button(("finding-copy", i), ph::COPY, format!("Copy: {sql}"), format!("copy fix {}", i + 1)).on_click(cx.listener(move |v, _, _, cx| copy(v, "the statement", sql.clone(), cx))))
            .child(icon_button(("finding-insert", i), ph::ARROW_LINE_DOWN, "Insert the statement into the editor at the cursor", format!("insert fix {}", i + 1)).on_click(cx.listener(move |v, _, window, cx| {
                crate::tabbody::insert_at_caret(v, at.tab, insert.clone(), window, cx);
            })));
    }
    row.into_any_element()
}

/// The Plan: Zoom In, Zoom Out and Zoom to Fit commands, on the active tab's plan.
pub fn zoom_active(v: &mut CobaltView, factor: f32, cx: &mut Cx) {
    if let Some(tab) = v.wb.state.active().map(|t| t.id) {
        zoom_tab(v, tab, factor, cx);
    }
}

/// Zoom the plan tab `tab` shows.
pub(crate) fn zoom_tab(v: &mut CobaltView, tab: TabId, factor: f32, cx: &mut Cx) {
    let at = v.wb.state.tabs.iter().find(|t| t.id == tab).and_then(|t| Some(PlanAt { tab: t.id, plan: t.run.as_ref()?.shown_plan, other: false }));
    if let Some(at) = at {
        zoom(v, at, factor, cx);
    }
}

/// Zoom about the middle by `factor` (0 = fit), with the compared plan if there is one.
fn zoom(v: &mut CobaltView, at: PlanAt, factor: f32, cx: &mut Cx) {
    for at in [at, PlanAt { other: true, ..at }] {
        let centre = v.plan_ui.canvases.get(&(at.tab, at.other)).and_then(|c| c.bounds.get()).map(|b| b.center());
        match (view_mut(v, at), centre) {
            (Some(pv), _) if factor <= 0.0 => pv.zoom = -1.0,
            (Some(_), Some(c)) => zoom_about(v, at, factor, c),
            _ => {}
        }
    }
    cx.notify();
}

/// Zoom, keeping what is under `p` (window coordinates) in place.
fn zoom_about(v: &mut CobaltView, at: PlanAt, factor: f32, p: Point<Pixels>) {
    let Some(b) = v.plan_ui.canvases.get(&(at.tab, at.other)).and_then(|c| c.bounds.get()) else { return };
    let Some(pv) = view_mut(v, at).filter(|pv| pv.zoom > 0.0) else { return };
    let z = (pv.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
    let (x, y) = (f32::from(p.x - b.origin.x), f32::from(p.y - b.origin.y));
    pv.pan.x = x - (x - pv.pan.x) / pv.zoom * z;
    pv.pan.y = y - (y - pv.pan.y) / pv.zoom * z;
    pv.zoom = z;
}

/// Settle the zoom and pan before drawing: fit the plan when asked to, and centre on an operator a
/// finding or a table pointed at.
fn place(v: &mut CobaltView, at: PlanAt, shown: &Shown) {
    let layout = &shown.layout;
    let Some(b) = v.plan_ui.canvases.entry((at.tab, at.other)).or_default().bounds.get() else { return };
    let last = v.plan_ui.canvases.get(&(at.tab, at.other)).and_then(|c| c.fit);
    let Some(pv) = view_mut(v, at) else { return };
    let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
    let still = last.is_some_and(|(z, x, y, size)| (z, x, y) == (pv.zoom, pv.pan.x, pv.pan.y) && size != b.size);
    let mut fit = last;
    if pv.zoom <= 0.0 || still {
        let (lw, lh) = layout.size;
        let least = if pv.zoom < 0.0 || (still && pv.zoom < OPEN_ZOOM) { MIN_ZOOM } else { OPEN_ZOOM };
        pv.zoom = ((w - 32.0) / lw.max(1.0)).min((h - 24.0) / lh.max(1.0)).clamp(least, 1.0);
        pv.pan.x = 16.0;
        // too tall: the result, where reading starts, in the middle
        let root = shown.stmt().root.and_then(|r| layout.rect_of(r)).map(|r| r.y + r.h / 2.0).unwrap_or(0.0);
        pv.pan.y = if lh * pv.zoom <= h { (h - lh * pv.zoom) / 2.0 } else { (h / 2.0 - root * pv.zoom).clamp(h - lh * pv.zoom - 12.0, 12.0) };
        fit = Some((pv.zoom, pv.pan.x, pv.pan.y, b.size));
    }
    if let Some(r) = pv.focus_node.take().and_then(|n| layout.rect_of(n)) {
        // one that is in full view stays where it is
        let (x0, y0) = (pv.pan.x + r.x * pv.zoom, pv.pan.y + r.y * pv.zoom);
        if x0 < 0.0 || y0 < 0.0 || x0 + r.w * pv.zoom > w || y0 + r.h * pv.zoom > h {
            pv.pan.x = w / 2.0 - (r.x + r.w / 2.0) * pv.zoom;
            pv.pan.y = h / 2.0 - (r.y + r.h / 2.0) * pv.zoom;
        }
    }
    if let Some(c) = v.plan_ui.canvases.get_mut(&(at.tab, at.other)) {
        c.fit = fit;
    }
}

/// The plan as a graph.
fn canvas_of(v: &mut CobaltView, at: PlanAt, shown: &Shown, cx: &mut Cx) -> AnyElement {
    let theme = cx.theme().clone();
    let cell = v.plan_ui.canvases.entry((at.tab, at.other)).or_default().bounds.clone();
    let minimap_on = v.wb.settings.features.plan_minimap;
    let Some(pv) = view(v, at) else { return div().into_any_element() };
    let (stmt, layout) = (shown.stmt(), &shown.layout);
    let (z, pan) = (pv.zoom, (pv.pan.x, pv.pan.y));
    let heavy: Vec<usize> = if pv.heaviest_path { stmt.heaviest_path() } else { Vec::new() };
    let find = view(v, PlanAt { other: false, ..at }).map(|p| p.find.trim().to_string()).unwrap_or_default();
    let matches = stmt.find_nodes(&find);
    let heats = heat(stmt, pv.metric);
    let size = cell.get().map(|b| (f32::from(b.size.width), f32::from(b.size.height)));

    // the edges, and where the canvas is (the first frame has to draw again once it knows)
    let edges = {
        let (shown, heavy, cell, host) = (shown.clone(), heavy.clone(), cell.clone(), cx.weak_entity());
        let (line, strong, faint) = (theme.muted_foreground.opacity(0.55), theme.primary, theme.muted_foreground);
        canvas(
            |_, _, _| (),
            move |b, _, window, cx| {
                if cell.replace(Some(b)).map(|old| old.size) != Some(b.size) {
                    let host = host.clone();
                    window.defer(cx, move |_, cx| {
                        let _ = host.update(cx, |_, cx| cx.notify());
                    });
                }
                if z > 0.0 {
                    let origin = (f32::from(b.origin.x) + pan.0, f32::from(b.origin.y) + pan.1);
                    let mut p = GpuiPainter { window, cx, mask: Some(ContentMask { bounds: b }) };
                    paint_edges(&mut p, b, &shown.layout, origin, z, &heavy, [line, strong, faint]);
                }
            },
        )
        .absolute()
        .size_full()
    };

    let mut cards: Vec<AnyElement> = Vec::new();
    if let Some((w, h)) = size.filter(|_| z > 0.0) {
        for &(n, r) in &layout.rects {
            let (x, y) = (pan.0 + r.x * z, pan.1 + r.y * z);
            if x > w || y > h || x + r.w * z < 0.0 || y + r.h * z < 0.0 {
                continue;
            }
            let border = if pv.selected_node == Some(n) { Some(theme.primary) } else if matches.contains(&n) { Some(theme.warning) } else if heavy.contains(&n) { Some(theme.primary) } else { None };
            let selected = pv.selected_node == Some(n);
            let card = card(stmt, n, z, heats[n], &theme)
                .id(SharedString::from(format!("plan-node-{}-{n}", at.other)))
                .role(Role::TreeItem)
                .aria_label(format!("plan node {}", node_label(stmt, n)))
                .aria_selected(selected)
                .test_support()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(r.w * z))
                .h(px(r.h * z))
                .border_color(border.unwrap_or(theme.border))
                .map(|d| if selected { d.border_3() } else if border.is_some() { d.border_2() } else { d.border_1() })
                .tooltip({
                    let shown = shown.clone();
                    move |w, cx| {
                        let shown = shown.clone();
                        Tooltip::element(move |_, cx| node_tip(shown.stmt(), n, cx.theme())).build(w, cx)
                    }
                })
                .on_click(cx.listener(move |v, _, _, cx| {
                    cx.stop_propagation();
                    if v.plan_ui.press.take().is_some_and(|p| p.moved) {
                        return;
                    }
                    if let Some(pv) = view_mut(v, at) {
                        pv.selected_node = if pv.selected_node == Some(n) { None } else { Some(n) };
                    }
                    cx.notify();
                }));
            cards.push(card.into_any_element());
        }
    }
    let map = (minimap_on && pv.minimap && z > 0.0).then(|| size.and_then(|s| minimap(shown, at, z, pan, s, heats, &theme, cx))).flatten();
    div()
        .id(if at.other { "plan-canvas-b" } else { "plan-canvas" })
        .role(Role::Tree)
        .aria_label(if at.other { "compared plan graph" } else { "plan graph" })
        .relative()
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_hidden()
        .bg(theme.background)
        .child(edges)
        .children(cards)
        .children(map)
        .on_mouse_down(MouseButton::Left, cx.listener(move |v, e: &MouseDownEvent, _, _| {
            v.plan_ui.press = Some(Press { at, start: e.position, last: e.position, moved: false });
        }))
        .on_mouse_move(cx.listener(move |v, e: &MouseMoveEvent, _, cx| {
            let Some(p) = v.plan_ui.press.as_mut().filter(|p| p.at == at) else { return };
            if e.pressed_button != Some(MouseButton::Left) {
                v.plan_ui.press = None;
                return;
            }
            let far = e.position - p.start;
            p.moved |= f32::from(far.x).abs() + f32::from(far.y).abs() > 4.0;
            if p.moved {
                let d = e.position - p.last;
                p.last = e.position;
                if let Some(pv) = view_mut(v, at) {
                    pv.pan.x += f32::from(d.x);
                    pv.pan.y += f32::from(d.y);
                }
                cx.notify();
            }
        }))
        // a click beside the cards clears the selection
        .on_click(cx.listener(move |v, _, _, cx| {
            if v.plan_ui.press.take().is_some_and(|p| p.moved) {
                return;
            }
            if let Some(pv) = view_mut(v, at) {
                pv.selected_node = None;
            }
            cx.notify();
        }))
        .on_scroll(cx.listener(move |v, e: &ScrollEvent, _, cx| {
            let d = e.delta.pixel_delta(px(20.));
            if e.modifiers.control || e.modifiers.platform {
                zoom_about(v, at, (f32::from(d.y) * 0.0025).exp().clamp(0.5, 2.0), e.position);
            } else if let Some(pv) = view_mut(v, at) {
                // Shift turns a plain wheel sideways
                let (x, y) = (f32::from(d.x), f32::from(d.y));
                let (x, y) = if e.modifiers.shift && x == 0.0 { (y, 0.0) } else { (x, y) };
                pv.pan.x += x;
                pv.pan.y += y;
            }
            cx.stop_propagation();
            cx.notify();
        }))
        .into_any_element()
}

fn paint_edges(p: &mut impl Painter, b: Bounds<Pixels>, layout: &Layout, origin: (f32, f32), z: f32, heavy: &[usize], [line, strong, faint]: [Hsla; 3]) {
    let at = |(x, y): (f32, f32)| (origin.0 + x * z, origin.1 + y * z);
    let (left, top, right, bottom) = (f32::from(b.left()), f32::from(b.top()), f32::from(b.right()), f32::from(b.bottom()));
    let k = z.clamp(0.5, 1.5);
    for e in &layout.edges {
        // the parent (from) is on the left, the child (to) on the right
        let (a, c) = (at(e.from_pt), at(e.to_pt));
        if a.0 > right || c.0 < left || a.1.min(c.1) > bottom || a.1.max(c.1) < top {
            continue;
        }
        let rows = e.actual_rows.unwrap_or(e.est_rows).max(0.0);
        let on_path = heavy.contains(&e.from) && heavy.contains(&e.to);
        let color = if on_path { strong } else { line };
        let width = (1.0 + (rows + 1.0).log10() * 1.2).clamp(1.0, 9.0) as f32 * k + if on_path { 1.5 } else { 0.0 };
        let mid = (a.0 + c.0) / 2.0;
        let pt = |x: f32, y: f32| point(px(x), px(y));
        let head = 5.0 * k + width / 2.0;
        p.line(&[pt(a.0 + head, a.1), pt(mid, a.1), pt(mid, c.1), pt(c.0, c.1)], width, color);
        p.polygon(&[pt(a.0, a.1), pt(a.0 + head * 1.4, a.1 - head), pt(a.0 + head * 1.4, a.1 + head)], color);
        if z > 0.5 {
            p.text(&fmt_thousands(rows), (mid + c.0) / 2.0, c.1 - width / 2.0 - 7.0 * k, Align::Center, faint, 10.0 * k);
        }
    }
}

/// An operator's card: its icon and name, its object, its cost and rows.
fn card(stmt: &Statement, n: usize, z: f32, heat: f32, theme: &Theme) -> Div {
    let node = &stmt.nodes[n];
    let base = v_flex().rounded(px(6. * z)).bg(heat_color(heat, theme)).overflow_hidden();
    if z < TEXT_ZOOM {
        return base;
    }
    let op = cobalt_plan::icon_for(&node.physical_op, &node.logical_op, node.object.as_ref());
    let name = if node.logical_op.is_empty() || node.logical_op == node.physical_op { node.physical_op.clone() } else { format!("{} ({})", node.physical_op, node.logical_op) };
    let object = node.object.as_ref().map(|o| o.display()).unwrap_or_default();
    let rows = match &node.actual {
        Some(a) => format!("{} of {}", fmt_thousands(a.rows as f64), fmt_thousands(est_rows(node))),
        None => format!("{} rows", fmt_thousands(est_rows(node))),
    };
    let off = stmt.estimate_error(n).is_some_and(|r| r >= 10.0);
    let fs = 11.5 * z;
    let line = |d: Div| d.min_w_0().whitespace_nowrap().text_ellipsis();
    base.px(px(6. * z))
        .py(px(4. * z))
        .justify_between()
        .text_size(px(fs))
        .line_height(px(fs * 1.4))
        .text_color(theme.foreground)
        .child(
            h_flex()
                .gap(px(5. * z))
                .child(icon(op_glyph(op)).text_size(px(16. * z)).text_color(crate::themes::category(op.category(), theme)))
                .child(line(div().flex_1().font_weight(FontWeight::SEMIBOLD)).child(name))
                .when(node.parallel, |d| d.child(icon(ph::ARROWS_SPLIT).text_color(crate::themes::category(IconCategory::Parallel, theme))))
                .when(!node.warnings.is_empty(), |d| d.child(icon(ph::WARNING).text_color(if theme.is_dark() { theme.warning } else { theme.danger }))),
        )
        .child(line(div()).opacity(0.75).child(object))
        .child(
            h_flex()
                .justify_between()
                .gap(px(4. * z))
                .child(div().flex_shrink_0().child(format!("Cost {:.0}%", node.cost_pct)))
                .child(line(div()).when(off, |d| d.font_weight(FontWeight::BOLD)).child(rows)),
        )
}

fn node_tip(stmt: &Statement, n: usize, theme: &Theme) -> Div {
    let node = &stmt.nodes[n];
    let mut rows = vec![("Estimated rows", fmt_thousands(est_rows(node)))];
    if let Some(a) = &node.actual {
        rows.push(("Actual rows", fmt_thousands(a.rows as f64)));
        rows.push(("Executions", fmt_thousands(a.executions as f64)));
        rows.push(("Elapsed", format!("{} ms", elapsed(a))));
        if a.cpu_ms > 0 || stmt.query_time_ms.is_some() {
            rows.push(("CPU", format!("{} ms", a.cpu_ms)));
        }
        rows.extend(a.logical_reads.map(|r| ("Logical reads", fmt_thousands(r as f64))));
    }
    rows.push(("Operator cost", format!("{} ({:.0}%)", fmt_cost(stmt.own_cost(n)), node.cost_pct)));
    rows.push(("Subtree cost", fmt_cost(node.est_subtree_cost)));
    rows.extend(node.execution_mode.clone().map(|m| ("Mode", m)));
    let mut long = Vec::new();
    long.extend(node.seek_predicates.as_ref().map(|p| format!("Seek: {}", crate::grid::results::clip(p, 300))));
    long.extend(node.predicate.as_ref().map(|p| format!("Predicate: {}", crate::grid::results::clip(p, 300))));
    v_flex()
        .max_w(px(420.))
        .text_xs()
        .child(div().font_weight(FontWeight::SEMIBOLD).child(node_label(stmt, n)))
        .children(rows.into_iter().map(|(k, v)| h_flex().gap_3().child(div().w(px(96.)).text_color(theme.muted_foreground).child(k)).child(v)))
        .children(long.into_iter().map(|t| div().text_color(theme.muted_foreground).child(t)))
        .children(node.warnings.iter().map(|w| div().text_color(theme.warning).child(side::warning(w))))
}

/// The overview in the corner when the plan does not fit: the operators, the part in view, and a
/// click or a drag to move there.
#[allow(clippy::too_many_arguments)]
fn minimap(shown: &Shown, at: PlanAt, z: f32, pan: (f32, f32), (w, h): (f32, f32), heats: Vec<f32>, theme: &Theme, cx: &mut Cx) -> Option<AnyElement> {
    let (lw, lh) = shown.layout.size;
    let (x0, y0, x1, y1) = (-pan.0 / z, -pan.1 / z, (w - pan.0) / z, (h - pan.1) / z);
    if lw <= 0.0 || lh <= 0.0 || (x0 <= 0.0 && y0 <= 0.0 && x1 >= lw && y1 >= lh) {
        return None;
    }
    // at most a third of the canvas, and none on a canvas too short to hold one
    let (mw, mh) = (180f32.min(w * 0.3), 110f32.min(h * 0.4));
    if mh < 36.0 || mw < 60.0 {
        return None;
    }
    let scale = (mw / lw).min(mh / lh);
    let place: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::default();
    let move_to = move |v: &mut CobaltView, b: Option<Bounds<Pixels>>, p: Point<Pixels>, cx: &mut Cx| {
        cx.stop_propagation();
        let (Some(b), Some(pv)) = (b, view_mut(v, at)) else { return };
        pv.pan.x = w / 2.0 - f32::from(p.x - b.origin.x) / scale * z;
        pv.pan.y = h / 2.0 - f32::from(p.y - b.origin.y) / scale * z;
        cx.notify();
    };
    let fills: Vec<Hsla> = heats.iter().map(|h| heat_color(*h, theme)).collect();
    let (layout, frame, paint_place) = (shown.layout.clone(), theme.primary, place.clone());
    let drawn = canvas(
        |_, _, _| (),
        move |b, _, window, cx| {
            paint_place.set(Some(b));
            let mut p = GpuiPainter { window, cx, mask: Some(ContentMask { bounds: b }) };
            let (ox, oy) = (f32::from(b.origin.x), f32::from(b.origin.y));
            for (n, r) in &layout.rects {
                p.rect(ox + r.x * scale, oy + r.y * scale, ox + r.right() * scale, oy + r.bottom() * scale, fills[*n]);
            }
            let (l, t) = (ox + x0.max(0.0) * scale, oy + y0.max(0.0) * scale);
            let (r, d) = (ox + x1.min(lw) * scale - 1.0, oy + y1.min(lh) * scale - 1.0);
            let pt = |x: f32, y: f32| point(px(x), px(y));
            p.line(&[pt(l, t), pt(r, t), pt(r, d), pt(l, d), pt(l, t)], 1.5, frame);
        },
    )
    .size_full();
    let (down, drag) = (place.clone(), place);
    Some(
        div()
            .id("plan-minimap")
            .role(Role::Image)
            .aria_label("plan minimap")
            .test_support()
            .occlude()
            .absolute()
            .right(px(8.))
            .bottom(px(8.))
            .p(px(4.))
            .rounded_sm()
            .border_1()
            .border_color(theme.border)
            .bg(theme.background.opacity(0.92))
            .child(div().w(px(lw * scale)).h(px(lh * scale)).child(drawn))
            .on_mouse_down(MouseButton::Left, cx.listener(move |v, e: &MouseDownEvent, _, cx| move_to(v, down.get(), e.position, cx)))
            .on_mouse_move(cx.listener(move |v, e: &MouseMoveEvent, _, cx| {
                if e.pressed_button == Some(MouseButton::Left) {
                    move_to(v, drag.get(), e.position, cx);
                }
            }))
            .on_click(|_, _, cx| cx.stop_propagation())
            .into_any_element(),
    )
}
