//! A result set's chart on a page (a notebook output, a dashboard tile): gpui-kit's charts over the
//! workbench's chart data, and a settings strip (kind, X, Y, aggregation).
//!
//! The query tab's chart view is `setviews`; this one draws a chart that does not live in the tab's
//! own run, so its settings are written back through a [`ChartAt`].

use super::{item, Weak};
use crate::app::CobaltView;
use cobalt_core::chart::{Agg, ChartKind};
use cobalt_results::CellFormatter;
use cobalt_workbench::state::{AppState, ResultSetView};
use gpui_kit::component::chart::{AreaChart, BarChart, LineChart, PieChart};
use gpui_kit::component::{
    button::Button,
    h_flex,
    menu::DropdownMenu as _,
    v_flex, ActiveTheme as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::rc::Rc;

/// One x value: its label and the y of each series.
type Point = Rc<(SharedString, Vec<f64>)>;

/// Where a page chart's result set lives in the state.
#[derive(Clone, Copy, Debug)]
pub(crate) enum ChartAt {
    Cell { tab: usize, cell: usize, set: usize },
    Tile { tab: usize, tile: usize },
}

pub(crate) fn view_mut(state: &mut AppState, at: ChartAt) -> Option<&mut ResultSetView> {
    match at {
        ChartAt::Cell { tab, cell, set } => state.tabs.get_mut(tab)?.notebook.as_deref_mut()?.cells.get_mut(cell)?.run.as_mut()?.result_sets.get_mut(set),
        ChartAt::Tile { tab, tile } => state.tabs.get_mut(tab)?.dashboard.as_deref_mut()?.tiles.get_mut(tile)?.tab.run.as_mut()?.result_sets.iter_mut().find(|s| !s.is_plan),
    }
}

/// Change the chart's spec at `at`.
fn edit(v: &mut CobaltView, at: ChartAt, f: impl FnOnce(&mut cobalt_core::ChartSpec)) {
    if let Some(c) = view_mut(&mut v.wb.state, at).and_then(|x| x.chart.as_mut()) {
        f(&mut c.spec);
    }
}

/// The chart of `view` (its data rebuilt when the spec or the rows moved), `height` tall, with
/// the settings strip above it when `configure`.
pub(crate) fn render(view: &mut ResultSetView, fmt: &CellFormatter, at: ChartAt, name: String, height: f32, configure: bool, cx: &mut Context<CobaltView>) -> AnyElement {
    cobalt_workbench::results::chart::ensure_data(view, fmt);
    let theme = cx.theme().clone();
    let Some(chart) = view.chart.as_ref() else { return div().into_any_element() };
    let spec = chart.spec.clone();
    let data = chart.data.clone();
    let columns: Vec<(String, bool)> = view.rs.columns.iter().map(|c| (c.name.clone(), cobalt_results::chart::is_numeric(&c.sql_type))).collect();
    let w = cx.entity().downgrade();
    let mut col = v_flex().id(SharedString::from(format!("chart-{name}"))).w_full().gap_1();
    if configure {
        col = col.child(strip(&w, at, &spec, &columns, &name));
    }
    let palette = [theme.chart_1, theme.chart_2, theme.chart_3, theme.chart_4, theme.chart_5];
    let body: AnyElement = match data {
        None => div().text_xs().text_color(theme.muted_foreground).child("Preparing the chart…").into_any_element(),
        Some(d) if d.error.is_some() => div().text_xs().text_color(theme.muted_foreground).child(d.error.clone().unwrap_or_default()).into_any_element(),
        Some(d) if d.series.is_empty() || d.points() == 0 => div().text_xs().text_color(theme.muted_foreground).child("Nothing to chart: pick a Y column.").into_any_element(),
        Some(d) => {
            let points: Vec<Point> = (0..d.points()).map(|i| Rc::new((SharedString::from(d.x_label(i)), d.series.iter().map(|s| s.values.get(i).copied().filter(|v| v.is_finite()).unwrap_or(0.0)).collect()))).collect();
            let label = format!("chart {name}");
            let plot: AnyElement = match spec.kind {
                ChartKind::Bar | ChartKind::Histogram => BarChart::new(points)
                    .id(SharedString::from(format!("bar-{name}")))
                    .accessibility_label(label)
                    .band(|p| p.0.clone())
                    .value(|p| p.1.first().copied().unwrap_or(0.0))
                    .value_axis(true)
                    .into_any_element(),
                ChartKind::Pie => {
                    let pal = palette;
                    let indexed: Vec<(usize, Point)> = points.into_iter().enumerate().collect();
                    PieChart::new(indexed)
                        .id(SharedString::from(format!("pie-{name}")))
                        .accessibility_label(label)
                        .value(|p| p.1 .1.first().copied().unwrap_or(0.0) as f32)
                        .color(move |p| pal[p.0 % pal.len()])
                        .label(|p| p.1 .0.clone())
                        .into_any_element()
                }
                ChartKind::Scatter => LineChart::new(points)
                    .id(SharedString::from(format!("scatter-{name}")))
                    .accessibility_label(label)
                    .x(|p| p.0.clone())
                    .y(|p| p.1.first().copied().unwrap_or(0.0))
                    .stroke(gpui::transparent_black())
                    .dot()
                    .into_any_element(),
                ChartKind::Line | ChartKind::Area => {
                    let n = d.series.len();
                    let mut c = AreaChart::new(points).id(SharedString::from(format!("area-{name}"))).accessibility_label(label).x(|p| p.0.clone());
                    for s in 0..n {
                        let color = palette[s % palette.len()];
                        let fill: Hsla = if spec.kind == ChartKind::Area { color.opacity(0.25) } else { gpui::transparent_black() };
                        c = c.y(move |p| p.1.get(s).copied().unwrap_or(0.0)).stroke(color).fill(fill).linear();
                    }
                    c.into_any_element()
                }
            };
            let legend = (d.series.len() > 1 || spec.kind == ChartKind::Bar && d.series.len() > 1).then(|| {
                h_flex().gap_3().text_xs().text_color(theme.muted_foreground).children(d.series.iter().enumerate().map(|(i, s)| {
                    let shown = matches!(spec.kind, ChartKind::Line | ChartKind::Area) || i == 0;
                    h_flex().gap_1().child(div().size(px(8.)).rounded_sm().bg(palette[i % palette.len()])).child(if shown { s.name.clone() } else { format!("{} (not drawn)", s.name) })
                }))
            });
            v_flex()
                .gap_1()
                .child(div().h(px(height)).w_full().child(plot))
                .children(legend)
                .when(d.has_other, |c| c.child(div().text_xs().text_color(theme.muted_foreground).child(format!("{} distinct X values; the rest are folded into \"other\"", d.distinct_x))))
                .into_any_element()
        }
    };
    col.child(body).into_any_element()
}

/// Kind, X, Y and aggregation, as dropdowns.
fn strip(w: &Weak, at: ChartAt, spec: &cobalt_core::ChartSpec, columns: &[(String, bool)], name: &str) -> impl IntoElement {
    let kind = spec.kind;
    let kinds = {
        let w = w.clone();
        Button::new(SharedString::from(format!("chart-kind-{name}"))).xsmall().outline().label(kind.label()).accessibility_label(format!("chart kind {}", kind.label())).dropdown_menu(move |mut m, _, _| {
            for k in ChartKind::ALL {
                m = m.item(item(&w, k.label(), move |v, _, cx| {
                    edit(v, at, |s| s.kind = k);
                    cx.notify();
                }).checked(k == kind));
            }
            m
        })
    };
    let x_now = spec.x.clone();
    let xs = {
        let w = w.clone();
        let cols: Vec<String> = columns.iter().map(|(c, _)| c.clone()).collect();
        let x_now2 = x_now.clone();
        Button::new(SharedString::from(format!("chart-x-{name}"))).xsmall().outline().label(format!("X: {}", x_now.clone().unwrap_or_else(|| "row number".into()))).accessibility_label("chart x").dropdown_menu(move |mut m, _, _| {
            m = m.item(item(&w, "Row number", move |v, _, cx| {
                edit(v, at, |s| s.x = None);
                cx.notify();
            }).checked(x_now2.is_none()));
            for c in &cols {
                let c2 = c.clone();
                m = m.item(item(&w, c.clone(), move |v, _, cx| {
                    let c3 = c2.clone();
                    edit(v, at, |s| s.x = Some(c3));
                    cx.notify();
                }).checked(x_now2.as_deref() == Some(c.as_str())));
            }
            m.max_h(px(320.)).scrollable(true)
        })
    };
    let y_now = spec.y.clone();
    let ys = {
        let w = w.clone();
        let nums: Vec<String> = columns.iter().filter(|(_, n)| *n).map(|(c, _)| c.clone()).collect();
        let label = if y_now.is_empty() { "Y: none".to_string() } else { format!("Y: {}", y_now.join(", ")) };
        Button::new(SharedString::from(format!("chart-y-{name}"))).xsmall().outline().label(label).accessibility_label("chart y").dropdown_menu(move |mut m, _, _| {
            for c in &nums {
                let on = y_now.contains(c);
                let c2 = c.clone();
                m = m.item(item(&w, c.clone(), move |v, _, cx| {
                    let c3 = c2.clone();
                    edit(v, at, |s| {
                        if let Some(p) = s.y.iter().position(|y| *y == c3) {
                            s.y.remove(p);
                        } else {
                            s.y.push(c3);
                        }
                    });
                    cx.notify();
                }).checked(on));
            }
            if nums.is_empty() {
                m = m.label("No numeric columns");
            }
            m.max_h(px(320.)).scrollable(true)
        })
    };
    let agg = spec.agg;
    let aggs = {
        let w = w.clone();
        Button::new(SharedString::from(format!("chart-agg-{name}"))).xsmall().outline().label(agg.label()).accessibility_label("chart aggregation").dropdown_menu(move |mut m, _, _| {
            for a in Agg::ALL {
                m = m.item(item(&w, a.label(), move |v, _, cx| {
                    edit(v, at, |s| s.agg = a);
                    cx.notify();
                }).checked(a == agg));
            }
            m
        })
    };
    h_flex().gap_1().flex_wrap().child(kinds).child(xs).child(ys).child(aggs)
}
