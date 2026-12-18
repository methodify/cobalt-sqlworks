//! A chart in place of a result set's grid: the strip (kind, X, Y, aggregation, bins, top-N,
//! stacked, horizontal) and the chart painted on a canvas (bars grouped, stacked or horizontal,
//! lines, areas, scatters, histograms, and a pie as a donut with a legend). A click on a bar,
//! point or sector selects its rows in the grid. Ported from `cobalt-app/src/ui/results/chart.rs`,
//! which draws through egui_plot; here the axes are painted directly (no zoom or pan).

use super::windows::choice;
use super::{count, view, view_fmt, view_mut};
use crate::app::CobaltView;
use crate::kit::ph;
use cobalt_core::{Agg, ChartKind, ChartSpec, TabId};
use cobalt_results::chart::{self, ChartData, XKind};
use cobalt_workbench::state::Selection;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

/// Where each chart was painted and where the pointer is over it, by tab and set.
#[derive(Default)]
pub(crate) struct Charts {
    bounds: HashMap<(TabId, usize), PlotCell>,
    hover: HashMap<(TabId, usize), Point<Pixels>>,
}

/// Where a plot was last painted (the canvas writes it; clicks read it).
type PlotCell = Rc<Cell<Option<Bounds<Pixels>>>>;

/// Eight categorical colours that read on both themes (Vega's category10 minus the greys).
// TODO(shared): the egui chart's `PALETTE` / `series_color`, which return egui colours.
const PALETTE: [u32; 8] = [0x4C78A8, 0xF58518, 0x54A24B, 0xE45756, 0x72B7B2, 0xEECA3B, 0xB279A2, 0xFF9DA6];

fn series_color(i: usize) -> Hsla {
    let base = rgb(PALETTE[i % PALETTE.len()]);
    if i < PALETTE.len() {
        return base.into();
    }
    // later series: lighter tints of the same eight
    let t = 0.35;
    Rgba { r: base.r + (1.0 - base.r) * t, g: base.g + (1.0 - base.g) * t, b: base.b + (1.0 - base.b) * t, a: 1.0 }.into()
}

/// The strip and the chart for set `set` of tab `idx`.
pub(crate) fn render(v: &mut CobaltView, idx: usize, set: usize, window: &mut Window, cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    let fmt = view_fmt(v, idx, set);
    cobalt_workbench::results::chart::ensure_data(view_mut(v, idx, set)?, &fmt);
    let tab = v.wb.state.tabs[idx].id;
    let strip = strip(v, idx, set, cx)?;
    let vw = view(v, idx, set)?;
    let c = vw.chart.as_ref()?;
    let theme = cx.theme().clone();
    let body: AnyElement = match c.data.clone() {
        None => div().into_any_element(),
        Some(d) if d.error.is_some() => div().p_6().flex().justify_center().text_color(theme.muted_foreground).child(d.error.clone().unwrap_or_default()).into_any_element(),
        Some(d) if d.points() == 0 => div().p_6().flex().justify_center().text_color(theme.muted_foreground).child("No rows to chart.").into_any_element(),
        Some(d) => {
            let spec = c.spec.clone();
            let cell = v.setviews_ui.charts.bounds.entry((tab, set)).or_default().clone();
            let hover = v.setviews_ui.charts.hover.get(&(tab, set)).copied();
            plot(tab, set, d, spec, cell, hover, window, cx)
        }
    };
    Some(v_flex().size_full().child(strip).child(div().flex_1().min_h_0().child(body)).into_any_element())
}

// ---------------------------------------------------------------------------------------------
// The strip
// ---------------------------------------------------------------------------------------------

fn edit_spec(v: &mut CobaltView, idx: usize, set: usize, f: impl FnOnce(&mut ChartSpec)) {
    if let Some(c) = view_mut(v, idx, set).and_then(|vw| vw.chart.as_mut()) {
        f(&mut c.spec);
    }
}

fn strip(v: &mut CobaltView, idx: usize, set: usize, cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    let theme = cx.theme().clone();
    let vw = view(v, idx, set)?;
    let columns: Vec<(String, bool)> = vw.rs.columns.iter().map(|c| (c.name.clone(), chart::is_numeric(&c.sql_type))).collect();
    let c = vw.chart.as_ref()?;
    let spec = c.spec.clone();
    let data = c.data.clone();
    let build_ms = c.build_ms;
    let mut row = h_flex().flex_wrap().gap_1p5().text_xs();
    for (i, k) in ChartKind::ALL.into_iter().enumerate() {
        row = row.child(Button::new(("chart-kind", i)).xsmall().ghost().label(k.label()).selected(spec.kind == k).accessibility_label(format!("chart kind {}", k.key())).on_click(cx.listener(move |v, _, _, cx| {
            edit_spec(v, idx, set, |s| {
                s.kind = k;
                if k == ChartKind::Scatter && s.agg != Agg::None {
                    s.agg = Agg::None;
                }
                if k == ChartKind::Pie && s.agg == Agg::None {
                    s.agg = Agg::Sum;
                }
                if k == ChartKind::Histogram && s.agg == Agg::None {
                    s.agg = if s.y.is_empty() { Agg::Count } else { Agg::Sum };
                }
            });
            cx.notify();
        })));
    }
    row = row.child(div().w(px(1.)).h(px(16.)).bg(theme.border));
    // X
    let mut x_opts: Vec<(String, Option<String>, bool)> = vec![("row number".into(), None, spec.x.is_none())];
    x_opts.extend(columns.iter().map(|(n, _)| (n.clone(), Some(n.clone()), spec.x.as_deref() == Some(n.as_str()))));
    row = row
        .child(div().text_color(theme.muted_foreground).child(if spec.kind == ChartKind::Histogram { "Bin" } else { "X" }))
        .child(choice(("chart-x", set), spec.x.clone().unwrap_or_else(|| "row number".into()), "chart x", x_opts, move |v, x| edit_spec(v, idx, set, |s| s.x = x), cx));
    // Y: numeric columns, one series each
    let host = cx.weak_entity();
    let y_label = if spec.y.is_empty() { "count of rows".to_string() } else { spec.y.join(", ") };
    let numeric: Vec<String> = columns.iter().filter(|(_, n)| *n).map(|(n, _)| n.clone()).collect();
    let picked = spec.y.clone();
    row = row.child(div().text_color(theme.muted_foreground).child("Y")).child(Button::new(("chart-y", set)).xsmall().outline().label(y_label).accessibility_label("chart y").dropdown_menu(move |mut menu, _, _| {
        menu = menu.label("Numeric columns (one series each)");
        if numeric.is_empty() {
            menu = menu.label("No numeric columns: the chart counts rows per X");
        }
        for name in &numeric {
            let on = picked.iter().any(|y| y == name);
            let (host, name) = (host.clone(), name.clone());
            menu = menu.item(PopupMenuItem::new(name.clone()).checked(on).accessibility_label(format!("chart y {name}")).on_click(move |_, _, cx| {
                let name = name.clone();
                let _ = host.update(cx, |v, cx| {
                    edit_spec(v, idx, set, |s| {
                        if s.y.contains(&name) {
                            s.y.retain(|y| *y != name);
                        } else if s.y.len() < 12 {
                            s.y.push(name);
                        }
                        if s.y.is_empty() {
                            s.agg = Agg::Count;
                        } else if s.agg == Agg::Count {
                            s.agg = Agg::Sum;
                        }
                    });
                    cx.notify();
                });
            }));
        }
        if picked.len() >= 12 {
            menu = menu.label("12 series at most");
        }
        menu.scrollable(true).max_h(px(360.))
    }));
    if spec.kind != ChartKind::Scatter {
        let opts: Vec<(String, Agg, bool)> = Agg::ALL.iter().map(|a| (a.label().to_string(), *a, *a == spec.agg)).collect();
        row = row.child(choice(("chart-agg", set), spec.agg.label(), "chart agg", opts, move |v, a| edit_spec(v, idx, set, |s| s.agg = a), cx));
    }
    if spec.kind == ChartKind::Histogram {
        let auto = spec.bins.is_none();
        let points = data.as_ref().map(|d| d.points()).filter(|n| *n > 0).unwrap_or(20);
        row = row.child(Checkbox::new(("chart-auto-bins", set)).label("Auto bins").accessibility_label("chart auto bins").tooltip("Bin count from the data (Freedman–Diaconis, else Sturges), 5 to 200.").checked(auto).on_click(cx.listener(move |v, on: &bool, _, cx| {
            let on = *on;
            edit_spec(v, idx, set, |s| s.bins = if on { None } else { Some(points) });
            cx.notify();
        })));
        match spec.bins {
            Some(b) => {
                let opts: Vec<(String, usize, bool)> = [5, 10, 15, 20, 30, 50, 75, 100, 150, 200].iter().map(|n| (n.to_string(), *n, *n == b)).collect();
                row = row.child(choice(("chart-bins", set), format!("{b} bins"), "chart bins", opts, move |v, n| edit_spec(v, idx, set, |s| s.bins = Some(n)), cx));
            }
            None => {
                if let Some(d) = &data {
                    row = row.child(div().text_color(theme.muted_foreground).child(format!("{} bins", d.points())));
                }
            }
        }
    }
    if data.as_ref().map(|d| d.x_kind == XKind::Category).unwrap_or(false) {
        let pie = spec.kind == ChartKind::Pie;
        row = row.child(Checkbox::new(("chart-top", set)).label("Top").accessibility_label("chart top").checked(spec.top_n.is_some()).on_click(cx.listener(move |v, on: &bool, _, cx| {
            let on = *on;
            edit_spec(v, idx, set, |s| s.top_n = if on { Some(if pie { 12 } else { 50 }) } else { None });
            cx.notify();
        })));
        if let Some(n) = spec.top_n {
            let opts: Vec<(String, usize, bool)> = [5, 10, 12, 20, 25, 50, 100, 250, 500, 1000].iter().map(|k| (k.to_string(), *k, *k == n)).collect();
            row = row.child(choice(("chart-top-n", set), n.to_string(), "chart top n", opts, move |v, k| edit_spec(v, idx, set, |s| s.top_n = Some(k)), cx)).child(div().text_color(theme.muted_foreground).child("+ other"));
        }
    }
    if matches!(spec.kind, ChartKind::Bar | ChartKind::Area) && spec.y.len() > 1 {
        row = row.child(Checkbox::new(("chart-stacked", set)).label("Stacked").accessibility_label("chart stacked").checked(spec.stacked).on_click(cx.listener(move |v, on: &bool, _, cx| {
            let on = *on;
            edit_spec(v, idx, set, |s| s.stacked = on);
            cx.notify();
        })));
    }
    if spec.kind == ChartKind::Bar {
        row = row.child(Checkbox::new(("chart-horizontal", set)).label("Horizontal").accessibility_label("chart horizontal").checked(spec.horizontal).on_click(cx.listener(move |v, on: &bool, _, cx| {
            let on = *on;
            edit_spec(v, idx, set, |s| s.horizontal = on);
            cx.notify();
        })));
    }
    let status = data.as_ref().map(|d| match &d.error {
        Some(e) => (e.clone(), true),
        None => {
            let mut s = format!("{} point{} · {} rows", count(d.points() as u64), if d.points() == 1 { "" } else { "s" }, count(d.total_rows as u64));
            if d.has_other {
                s.push_str(&format!(" · top {} of {} + other", d.points() - 1, d.distinct_x));
            }
            if d.x_kind == XKind::Bin {
                s.push_str(&format!(" · {} bins{}", d.points(), if d.bins_auto { " (auto)" } else { "" }));
            }
            if build_ms >= 100 {
                s.push_str(&format!(" · built in {:.1} s", build_ms as f64 / 1000.0));
            }
            (s, false)
        }
    });
    let second = h_flex()
        .gap_2()
        .child(div().flex_1())
        .when_some(status, |d, (s, err)| d.child(div().id(("chart-status", set)).role(Role::Status).aria_label("chart status").text_xs().text_color(if err { theme.danger } else { theme.muted_foreground }).child(s)))
        .child(super::icon_button(("chart-close", set), ph::X, "Back to the grid", "chart close").on_click(cx.listener(move |v, _, _, cx| {
            if let Some(vw) = view_mut(v, idx, set) {
                vw.chart = None;
            }
            cx.notify();
        })));
    Some(v_flex().px_2().py_1().gap_1().bg(theme.sidebar).border_b_1().border_color(theme.border).child(row).child(second).into_any_element())
}

// ---------------------------------------------------------------------------------------------
// The plot
// ---------------------------------------------------------------------------------------------

/// Longest category label on an axis.
const AXIS_LABEL_CHARS: usize = 22;

// TODO(shared): the egui chart's `x_axis_label`.
fn x_axis_label(data: &ChartData, v: f64) -> String {
    match data.x_kind {
        XKind::Category | XKind::Bin => {
            let i = v.round();
            if (v - i).abs() > 0.01 || i < 0.0 {
                return String::new();
            }
            let l = data.x_labels.get(i as usize).cloned().unwrap_or_default();
            let l = if data.x_kind == XKind::Bin { l.split(" – ").next().unwrap_or("").to_string() } else { l };
            super::clip(&l, AXIS_LABEL_CHARS)
        }
        XKind::Time => chart::fmt_time(v),
        XKind::RowNumber => chart::fmt_num(v + 1.0),
        XKind::Number => chart::fmt_num(v),
    }
}

/// The plot's layout in window pixels: the area inside the axes and the value ranges.
#[derive(Clone, Copy)]
struct Geo {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    /// The category (X) axis range: slots for categories and bins, values otherwise.
    lo: f64,
    hi: f64,
    /// The value axis range.
    vmin: f64,
    vmax: f64,
    category: bool,
    horizontal: bool,
    n: usize,
}

impl Geo {
    fn new(b: Bounds<Pixels>, data: &ChartData, spec: &ChartSpec) -> Geo {
        let n = data.points();
        let category = matches!(data.x_kind, XKind::Category | XKind::Bin);
        let horizontal = spec.kind == ChartKind::Bar && spec.horizontal;
        let (bx0, by0) = (f32::from(b.origin.x), f32::from(b.origin.y));
        let (bx1, by1) = (bx0 + f32::from(b.size.width), by0 + f32::from(b.size.height));
        let left = if horizontal { 150. } else { 64. };
        let (x0, y0, x1, y1) = (bx0 + left, by0 + 12., bx1 - 16., by1 - 30.);
        let (lo, hi) = if category {
            (-0.5, n as f64 - 0.5)
        } else {
            let (mut lo, mut hi) = data.x_values.iter().filter(|v| v.is_finite()).fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(*v), b.max(*v)));
            if !lo.is_finite() {
                (lo, hi) = (0.0, 1.0);
            }
            let pad = if hi > lo { (hi - lo) * 0.03 } else { 1.0 };
            if matches!(spec.kind, ChartKind::Bar | ChartKind::Histogram) {
                let w = bar_width(&data.x_values);
                (lo - w, hi + w)
            } else {
                (lo - pad, hi + pad)
            }
        };
        let stacked = spec.stacked && matches!(spec.kind, ChartKind::Bar | ChartKind::Area);
        let (mut vmin, mut vmax) = (f64::INFINITY, f64::NEG_INFINITY);
        if stacked {
            for i in 0..n {
                let (mut pos, mut neg) = (0.0, 0.0);
                for s in &data.series {
                    let v = s.values[i];
                    if v.is_finite() {
                        if v >= 0.0 { pos += v } else { neg += v }
                    }
                }
                vmin = vmin.min(neg);
                vmax = vmax.max(pos);
            }
        } else {
            for s in &data.series {
                for v in s.values.iter().filter(|v| v.is_finite()) {
                    vmin = vmin.min(*v);
                    vmax = vmax.max(*v);
                }
            }
        }
        if !vmin.is_finite() {
            (vmin, vmax) = (0.0, 1.0);
        }
        if spec.kind != ChartKind::Scatter && spec.kind != ChartKind::Line {
            vmin = vmin.min(0.0);
            vmax = vmax.max(0.0);
        }
        if vmax <= vmin {
            vmax = vmin + 1.0;
        }
        let pad = (vmax - vmin) * 0.05;
        if vmax > 0.0 || spec.kind == ChartKind::Scatter || spec.kind == ChartKind::Line {
            vmax += pad;
        }
        if vmin < 0.0 || spec.kind == ChartKind::Scatter || spec.kind == ChartKind::Line {
            vmin -= pad;
        }
        Geo { x0, y0, x1, y1, lo, hi, vmin, vmax, category, horizontal, n }
    }

    /// The category-axis coordinate of point `i`.
    fn xv(&self, data: &ChartData, i: usize) -> f64 {
        if self.category { i as f64 } else { data.x_values[i] }
    }

    /// The screen position along the category axis.
    fn cat_px(&self, x: f64) -> f32 {
        let t = ((x - self.lo) / (self.hi - self.lo)) as f32;
        if self.horizontal { self.y0 + t * (self.y1 - self.y0) } else { self.x0 + t * (self.x1 - self.x0) }
    }

    /// The screen position along the value axis.
    fn val_px(&self, v: f64) -> f32 {
        let t = ((v - self.vmin) / (self.vmax - self.vmin)) as f32;
        if self.horizontal { self.x0 + t * (self.x1 - self.x0) } else { self.y1 - t * (self.y1 - self.y0) }
    }

    /// A screen point from a category-axis coordinate and a value.
    fn at(&self, x: f64, v: f64) -> Point<Pixels> {
        if self.horizontal { point(px(self.val_px(v)), px(self.cat_px(x))) } else { point(px(self.cat_px(x)), px(self.val_px(v))) }
    }

    /// The pixel span of one category-axis unit.
    fn unit_px(&self) -> f32 {
        let span = if self.horizontal { self.y1 - self.y0 } else { self.x1 - self.x0 };
        span / (self.hi - self.lo) as f32
    }

    /// The category-axis coordinate under a screen point.
    fn x_at(&self, p: Point<Pixels>) -> f64 {
        let (pos, a, b) = if self.horizontal { (f32::from(p.y), self.y0, self.y1) } else { (f32::from(p.x), self.x0, self.x1) };
        self.lo + ((pos - a) / (b - a)) as f64 * (self.hi - self.lo)
    }

    fn inside(&self, p: Point<Pixels>) -> bool {
        let (x, y) = (f32::from(p.x), f32::from(p.y));
        x >= self.x0 && x <= self.x1 && y >= self.y0 && y <= self.y1
    }
}

/// The index of the point nearest to a category-axis coordinate.
fn nearest_point(data: &ChartData, xv: f64, category: bool) -> Option<usize> {
    let n = data.points();
    if n == 0 {
        return None;
    }
    if category {
        let i = xv.round();
        return (i >= 0.0 && (i as usize) < n && (xv - i).abs() <= 0.5).then_some(i as usize);
    }
    data.x_values.iter().enumerate().filter(|(_, x)| x.is_finite()).min_by(|a, b| (a.1 - xv).abs().partial_cmp(&(b.1 - xv).abs()).unwrap_or(std::cmp::Ordering::Equal)).map(|(i, _)| i)
}

/// A bar width for numeric X: a fraction of the smallest gap between neighbours.
// TODO(shared): the egui chart's `bar_width`.
fn bar_width(xs: &[f64]) -> f64 {
    let mut sorted: Vec<f64> = xs.iter().copied().filter(|v| v.is_finite()).collect();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let gap = sorted.windows(2).map(|w| w[1] - w[0]).filter(|d| *d > 0.0).fold(f64::INFINITY, f64::min);
    if gap.is_finite() { gap * 0.8 } else { 1.0 }
}

/// Up to about `n` round tick values across `lo..hi`.
fn ticks(lo: f64, hi: f64, n: usize) -> Vec<f64> {
    let span = hi - lo;
    if span <= 0.0 || !span.is_finite() {
        return vec![lo];
    }
    let raw = span / n.max(1) as f64;
    let mag = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 2.5, 5.0, 10.0].iter().map(|m| m * mag).find(|s| span / s <= n as f64).unwrap_or(10.0 * mag);
    let mut v = (lo / step).ceil() * step;
    let mut out = Vec::new();
    while v <= hi + step * 1e-9 && out.len() < 50 {
        out.push(if v.abs() < step * 1e-9 { 0.0 } else { v });
        v += step;
    }
    out
}

#[derive(Clone, Copy)]
enum Align {
    Left,
    Center,
    Right,
}

#[allow(clippy::too_many_arguments)]
fn text(window: &mut Window, cx: &mut App, s: &str, x: f32, y: f32, align: Align, color: Hsla, size: f32) {
    if s.is_empty() {
        return;
    }
    let font = window.text_style().font();
    let run = TextRun { len: s.len(), font, color, background_color: None, underline: None, strikethrough: None };
    let line = window.text_system().shape_line(SharedString::from(s.to_string()), px(size), &[run], None);
    let w = f32::from(line.width());
    let x = match align {
        Align::Left => x,
        Align::Center => x - w / 2.0,
        Align::Right => x - w,
    };
    let _ = line.paint(point(px(x), px(y - size * 0.65)), px(size * 1.3), TextAlign::Left, None, window, cx);
}

fn rect(window: &mut Window, x0: f32, y0: f32, x1: f32, y1: f32, color: Hsla) {
    let (l, t) = (x0.min(x1), y0.min(y1));
    let (w, h) = ((x1 - x0).abs().max(1.0), (y1 - y0).abs().max(1.0));
    window.paint_quad(fill(Bounds::new(point(px(l), px(t)), size(px(w), px(h))), color));
}

fn line(window: &mut Window, pts: &[Point<Pixels>], width: f32, color: Hsla) {
    if pts.len() < 2 {
        return;
    }
    let mut b = PathBuilder::stroke(px(width));
    b.move_to(pts[0]);
    for p in &pts[1..] {
        b.line_to(*p);
    }
    if let Ok(path) = b.build() {
        window.paint_path(path, color);
    }
}

fn polygon(window: &mut Window, pts: &[Point<Pixels>], color: Hsla) {
    if pts.len() < 3 {
        return;
    }
    let mut b = PathBuilder::fill();
    b.move_to(pts[0]);
    for p in &pts[1..] {
        b.line_to(*p);
    }
    b.close();
    if let Ok(path) = b.build() {
        window.paint_path(path, color);
    }
}

#[derive(Clone, Copy)]
struct Colors {
    fg: Hsla,
    muted: Hsla,
    grid: Hsla,
    bg: Hsla,
}

#[allow(clippy::too_many_arguments)]
fn plot(tab: TabId, set: usize, data: Arc<ChartData>, spec: ChartSpec, cell: PlotCell, hover: Option<Point<Pixels>>, _window: &mut Window, cx: &mut Context<CobaltView>) -> AnyElement {
    let theme = cx.theme().clone();
    let colors = Colors { fg: theme.foreground, muted: theme.muted_foreground, grid: theme.border.opacity(0.6), bg: theme.background };
    let paint_data = data.clone();
    let paint_spec = spec.clone();
    let paint_cell = cell.clone();
    let canvas = canvas(
        move |b, _, _| b,
        move |b, _, window, cx| {
            paint_cell.set(Some(b));
            if paint_spec.kind == ChartKind::Pie {
                paint_pie(b, &paint_data, hover, colors, window, cx);
            } else {
                paint_plot(b, &paint_data, &paint_spec, hover, colors, window, cx);
            }
        },
    )
    .size_full();
    let (click_data, click_spec, click_cell) = (data.clone(), spec.clone(), cell.clone());
    let (move_cell, move_data, move_spec) = (cell.clone(), data.clone(), spec.clone());
    let label = format!("chart {} · {} points", spec.kind.label().to_lowercase(), data.points());
    div()
        .id(("chart-plot", set))
        .role(Role::Image)
        .aria_label(label)
        .size_full()
        .child(canvas)
        .on_mouse_move(cx.listener(move |v, ev: &MouseMoveEvent, _, cx| {
            let Some(b) = move_cell.get() else { return };
            let on = b.contains(&ev.position) && hit(b, &move_data, &move_spec, ev.position).is_some();
            let before = v.setviews_ui.charts.hover.get(&(tab, set)).copied();
            if on {
                v.setviews_ui.charts.hover.insert((tab, set), ev.position);
            } else {
                v.setviews_ui.charts.hover.remove(&(tab, set));
            }
            if before.is_some() || on {
                cx.notify();
            }
        }))
        .on_hover(cx.listener(move |v, on: &bool, _, cx| {
            if !*on && v.setviews_ui.charts.hover.remove(&(tab, set)).is_some() {
                cx.notify();
            }
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |v, ev: &MouseDownEvent, _, cx| {
                let Some(b) = click_cell.get() else { return };
                let Some(p) = hit(b, &click_data, &click_spec, ev.position) else { return };
                let Some(idx) = super::tab_index(v, tab) else { return };
                let Some(rows) = click_data.rows.get(p) else { return };
                let Some(&first) = rows.first() else { return };
                let contiguous = rows.windows(2).all(|w| w[1] == w[0] + 1);
                let last = if contiguous { *rows.last().unwrap_or(&first) } else { first };
                if let Some(vw) = view_mut(v, idx, set) {
                    vw.grid.selection = Selection::Rows { r0: first as usize, r1: last as usize };
                    vw.grid.anchor = Some((first as usize, 0));
                    vw.grid.scroll_to = Some((first as usize, 0));
                }
                cx.notify();
            }),
        )
        .into_any_element()
}

/// The point (or sector) under a screen position.
fn hit(b: Bounds<Pixels>, data: &ChartData, spec: &ChartSpec, p: Point<Pixels>) -> Option<usize> {
    if spec.kind == ChartKind::Pie {
        return pie_hit(b, data, p);
    }
    let g = Geo::new(b, data, spec);
    if !g.inside(p) {
        return None;
    }
    nearest_point(data, g.x_at(p), g.category)
}

#[allow(clippy::needless_range_loop)]
fn paint_plot(b: Bounds<Pixels>, data: &ChartData, spec: &ChartSpec, hover: Option<Point<Pixels>>, c: Colors, window: &mut Window, cx: &mut App) {
    let g = Geo::new(b, data, spec);
    let n = g.n;
    // value axis: grid lines and labels
    for t in ticks(g.vmin, g.vmax, 6) {
        let p = g.val_px(t);
        let label = chart::fmt_num(t);
        if g.horizontal {
            rect(window, p, g.y0, p + 1.0, g.y1, c.grid);
            text(window, cx, &label, p, g.y1 + 14.0, Align::Center, c.muted, 11.0);
        } else {
            rect(window, g.x0, p, g.x1, p + 1.0, c.grid);
            text(window, cx, &label, g.x0 - 6.0, p, Align::Right, c.muted, 11.0);
        }
    }
    // category axis labels: thinned to what fits
    let (axis_px, per_label) = if g.horizontal {
        (g.y1 - g.y0, 16.0)
    } else {
        let longest = data.x_labels.iter().map(|l| l.chars().count()).max().unwrap_or(4).min(AXIS_LABEL_CHARS) as f32;
        (g.x1 - g.x0, if g.category { longest * 6.5 + 16.0 } else { 90.0 })
    };
    let max_labels = ((axis_px / per_label).floor() as usize).max(2);
    let marks: Vec<f64> = if g.category { (0..n).step_by(n.div_ceil(max_labels).max(1)).map(|i| i as f64).collect() } else { ticks(g.lo, g.hi, max_labels.min(8)) };
    for m in marks {
        let p = g.cat_px(m);
        let label = x_axis_label(data, m);
        if g.horizontal {
            text(window, cx, &label, g.x0 - 6.0, p, Align::Right, c.muted, 11.0);
        } else {
            text(window, cx, &label, p, g.y1 + 14.0, Align::Center, c.muted, 11.0);
        }
    }
    // axes
    let zero = g.val_px(0.0f64.clamp(g.vmin, g.vmax));
    if g.horizontal {
        rect(window, g.x0, g.y0, g.x0 + 1.0, g.y1, c.muted);
        rect(window, zero, g.y0, zero + 1.0, g.y1, c.muted.opacity(0.5));
    } else {
        rect(window, g.x0, g.y1, g.x1, g.y1 + 1.0, c.muted);
        rect(window, g.x0, zero, g.x1, zero + 1.0, c.muted.opacity(0.5));
    }
    let hovered = hover.filter(|p| g.inside(*p)).and_then(|p| nearest_point(data, g.x_at(p), g.category));
    let ns = data.series.len().max(1);
    match spec.kind {
        ChartKind::Bar | ChartKind::Histogram => {
            let width = if data.x_kind == XKind::Bin { 1.0 } else if g.category || data.x_kind == XKind::RowNumber { 0.8 } else { bar_width(&data.x_values) };
            let stacked = spec.stacked && spec.kind == ChartKind::Bar;
            let mut pos = vec![0.0f64; n];
            let mut neg = vec![0.0f64; n];
            for (s, series) in data.series.iter().enumerate() {
                let color = series_color(s);
                let (w, offset) = if stacked { (width, 0.0) } else { (width / ns as f64, (s as f64 - (ns as f64 - 1.0) / 2.0) * width / ns as f64) };
                for i in 0..n {
                    let v = series.values[i];
                    if !v.is_finite() {
                        continue;
                    }
                    let (base, top) = if stacked {
                        let acc = if v >= 0.0 { &mut pos[i] } else { &mut neg[i] };
                        let base = *acc;
                        *acc += v;
                        (base, *acc)
                    } else {
                        (0.0, v)
                    };
                    let x = g.xv(data, i) + offset;
                    let (a, b2) = (g.at(x - w / 2.0, base), g.at(x + w / 2.0, top));
                    let col = if hovered == Some(i) { color.opacity(0.8) } else { color };
                    // leave a hairline between neighbouring bars when they are wide enough
                    let gap = if g.unit_px() * w as f32 > 4.0 { 0.5 } else { 0.0 };
                    if g.horizontal {
                        rect(window, f32::from(a.x), f32::from(a.y) + gap, f32::from(b2.x), f32::from(b2.y) - gap, col);
                    } else {
                        rect(window, f32::from(a.x) + gap, f32::from(a.y), f32::from(b2.x) - gap, f32::from(b2.y), col);
                    }
                }
            }
        }
        ChartKind::Line | ChartKind::Area => {
            let stacked = spec.kind == ChartKind::Area && spec.stacked;
            let mut tops: Vec<Vec<f64>> = Vec::with_capacity(data.series.len());
            let mut base = vec![0.0f64; n];
            for series in &data.series {
                let top: Vec<f64> = (0..n).map(|i| if stacked { if series.values[i].is_nan() { base[i] } else { base[i] + series.values[i] } } else { series.values[i] }).collect();
                if stacked {
                    base.clone_from(&top);
                }
                tops.push(top);
            }
            let order: Vec<usize> = if stacked { (0..data.series.len()).rev().collect() } else { (0..data.series.len()).collect() };
            for s in order {
                let color = series_color(s);
                let pts: Vec<Point<Pixels>> = (0..n).filter(|i| tops[s][*i].is_finite()).map(|i| g.at(g.xv(data, i), tops[s][i])).collect();
                if spec.kind == ChartKind::Area && pts.len() >= 2 {
                    let floor = g.val_px(0.0f64.clamp(g.vmin, g.vmax));
                    let mut poly = pts.clone();
                    poly.push(point(pts[pts.len() - 1].x, px(floor)));
                    poly.push(point(pts[0].x, px(floor)));
                    polygon(window, &poly, color.opacity(if stacked { 0.9 } else { 0.35 }));
                }
                line(window, &pts, 1.8, color);
            }
        }
        ChartKind::Scatter => {
            let r = if n > 20_000 { 1.5 } else { 2.5 };
            for (s, series) in data.series.iter().enumerate() {
                let color = series_color(s);
                for i in 0..n {
                    let v = series.values[i];
                    if v.is_finite() {
                        let p = g.at(g.xv(data, i), v);
                        let (x, y) = (f32::from(p.x), f32::from(p.y));
                        rect(window, x - r, y - r, x + r, y + r, color);
                    }
                }
            }
        }
        ChartKind::Pie => {}
    }
    // legend (more than one series)
    if data.series.len() > 1 {
        let mut y = g.y0 + 6.0;
        for (s, series) in data.series.iter().enumerate().take(12) {
            rect(window, g.x1 - 150.0, y - 4.0, g.x1 - 142.0, y + 4.0, series_color(s));
            text(window, cx, &super::clip(&series.name, 20), g.x1 - 138.0, y, Align::Left, c.fg, 11.0);
            y += 15.0;
        }
    }
    // the hovered point's values, top left of the plot
    if let Some(i) = hovered {
        let mut lines = vec![format!("{}: {}", data.x_name, data.x_label(i))];
        for s in &data.series {
            if let Some(v) = s.values.get(i).filter(|v| v.is_finite()) {
                lines.push(format!("{}: {}", s.name, chart::fmt_num(*v)));
            }
        }
        let h = 15.0 * lines.len() as f32 + 6.0;
        rect(window, g.x0 + 4.0, g.y0 + 2.0, g.x0 + 260.0, g.y0 + 2.0 + h, c.bg.opacity(0.92));
        for (k, l) in lines.iter().enumerate() {
            text(window, cx, &super::clip(l, 40), g.x0 + 10.0, g.y0 + 12.0 + 15.0 * k as f32, Align::Left, c.fg, 11.0);
        }
        // a marker on the hovered slot
        let p = g.cat_px(g.xv(data, i));
        if g.horizontal {
            rect(window, g.x0, p, g.x1, p + 1.0, c.muted.opacity(0.6));
        } else {
            rect(window, p, g.y0, p + 1.0, g.y1, c.muted.opacity(0.6));
        }
    }
}

/// The donut's centre and radii inside `b`.
fn pie_geo(b: Bounds<Pixels>) -> (f32, f32, f32, f32, f32) {
    let (bx, by, bw, bh) = (f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height));
    let legend_w = 220.0f32.min(bw * 0.4);
    let radius = (((bw - legend_w) * 0.5).min(bh * 0.5) - 12.0).max(10.0);
    (bx + (bw - legend_w) * 0.5, by + bh * 0.5, radius, radius * 0.45, legend_w)
}

fn pie_hit(b: Bounds<Pixels>, data: &ChartData, p: Point<Pixels>) -> Option<usize> {
    let series = data.series.first()?;
    let total: f64 = series.values.iter().filter(|v| v.is_finite() && **v > 0.0).sum();
    if total <= 0.0 {
        return None;
    }
    let (cx0, cy0, radius, inner, _) = pie_geo(b);
    let (dx, dy) = (f32::from(p.x) - cx0, f32::from(p.y) - cy0);
    let r = (dx * dx + dy * dy).sqrt();
    if r < inner || r > radius {
        return None;
    }
    let mut a = dy.atan2(dx);
    let start = -std::f32::consts::FRAC_PI_2;
    while a < start {
        a += std::f32::consts::TAU;
    }
    let mut angle = start;
    for (i, v) in series.values.iter().enumerate() {
        if !(v.is_finite() && *v > 0.0) {
            continue;
        }
        let sweep = (*v / total) as f32 * std::f32::consts::TAU;
        if a >= angle && a <= angle + sweep {
            return Some(i);
        }
        angle += sweep;
    }
    None
}

#[allow(clippy::needless_range_loop)]
fn paint_pie(b: Bounds<Pixels>, data: &ChartData, hover: Option<Point<Pixels>>, c: Colors, window: &mut Window, cx: &mut App) {
    let Some(series) = data.series.first() else { return };
    let total: f64 = series.values.iter().filter(|v| v.is_finite() && **v > 0.0).sum();
    let (cx0, cy0, radius, inner, legend_w) = pie_geo(b);
    if total <= 0.0 {
        text(window, cx, "No positive values to draw.", cx0, cy0, Align::Center, c.muted, 13.0);
        return;
    }
    let hovered = hover.and_then(|p| pie_hit(b, data, p));
    let mut angle = -std::f32::consts::FRAC_PI_2;
    let n = series.values.len();
    for i in 0..n {
        let v = series.values[i];
        if !(v.is_finite() && v > 0.0) {
            continue;
        }
        let sweep = (v / total) as f32 * std::f32::consts::TAU;
        let steps = ((sweep / 0.05).ceil() as usize).max(2);
        let mut pts = Vec::with_capacity(steps * 2 + 2);
        for k in 0..=steps {
            let a = angle + sweep * k as f32 / steps as f32;
            pts.push(point(px(cx0 + radius * a.cos()), px(cy0 + radius * a.sin())));
        }
        for k in (0..=steps).rev() {
            let a = angle + sweep * k as f32 / steps as f32;
            pts.push(point(px(cx0 + inner * a.cos()), px(cy0 + inner * a.sin())));
        }
        let color = if hovered == Some(i) { series_color(i).opacity(0.8) } else { series_color(i) };
        polygon(window, &pts, color);
        angle += sweep;
    }
    // legend with shares
    let (bx1, by0, by1) = (f32::from(b.origin.x) + f32::from(b.size.width), f32::from(b.origin.y), f32::from(b.origin.y) + f32::from(b.size.height));
    let x0 = bx1 - legend_w + 8.0;
    let mut y = by0 + 14.0;
    let mut shown = 0;
    for i in 0..n {
        let v = series.values[i];
        if !(v.is_finite() && v > 0.0) {
            continue;
        }
        if y > by1 - 20.0 {
            break;
        }
        rect(window, x0, y - 5.0, x0 + 10.0, y + 5.0, series_color(i));
        let label = format!("{}  {} ({:.1}%)", super::clip(&data.x_label(i), 18), chart::fmt_num(v), v / total * 100.0);
        text(window, cx, &label, x0 + 16.0, y, Align::Left, if hovered == Some(i) { c.fg } else { c.muted }, 11.5);
        y += 16.0;
        shown = i + 1;
    }
    if n > shown {
        text(window, cx, &format!("… {} more (use Top)", n - shown), x0, y, Align::Left, c.muted, 11.0);
    }
    if let Some(h) = hovered {
        let v = series.values[h];
        text(window, cx, &super::clip(&data.x_label(h), 24), cx0, cy0 - 8.0, Align::Center, c.fg, 12.0);
        text(window, cx, &format!("{} ({:.1}%)", chart::fmt_num(v), v / total * 100.0), cx0, cy0 + 8.0, Align::Center, c.muted, 11.5);
    }
}
