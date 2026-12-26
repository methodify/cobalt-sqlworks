//! A chart in place of a result set's grid: the strip (kind, X, Y, aggregation, bins, top-N,
//! stacked, horizontal) and the chart painted on a canvas (bars grouped, stacked or horizontal,
//! lines, areas, scatters, histograms, and a pie as a donut with a legend). A click on a bar,
//! point or sector selects its rows in the grid. Ported from `cobalt-app/src/ui/results/chart.rs`,
//! which draws through egui_plot; here the axes are painted directly. As in egui_plot, a drag pans,
//! Ctrl + wheel zooms about the pointer, a right-drag zooms to a box and a double-click resets.
//!
//! One drawing routine serves two painters: the GPUI canvas, and an SVG writer that resvg turns
//! into the PNG for Copy image and Save PNG (GPUI cannot read back its pixels).
//!
//! The same chart (strip, plot, pictures) also draws on pages: a notebook cell's result set (with
//! Keep in notebook) and a dashboard tile; a [`ChartHost`] says where its result set lives.

use super::windows::choice;
use super::{count, view_fmt};
use crate::app::CobaltView;
use crate::kit::ph;
use cobalt_core::{Agg, ChartKind, ChartSpec, TabId};
use cobalt_results::chart::{self, ChartData, XKind};
use cobalt_results::CellFormatter;
use cobalt_workbench::state::{AppState, ResultSetView, Selection, ToastKind};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

/// Where a chart's result set lives: a query tab's set, a notebook cell's set, a dashboard tile.
#[derive(Clone, Copy, Debug)]
pub(crate) enum ChartHost {
    Set { idx: usize, set: usize },
    Cell { tab: usize, cell: usize, set: usize },
    Tile { tab: usize, tile: usize },
}

/// A chart's identity across frames (tab ids and cell ids stay put when tabs or cells move).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ChartKey {
    /// The tab (a dashboard tile's own hidden tab).
    tab: TabId,
    /// A hash of a notebook cell's id.
    cell: Option<u64>,
    set: usize,
}

impl ChartKey {
    /// The key of set `set` of the notebook cell `cell_id` in tab `tab`.
    pub(crate) fn cell(tab: TabId, cell_id: &str, set: usize) -> Self {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        cell_id.hash(&mut h);
        ChartKey { tab, cell: Some(h.finish()), set }
    }

    /// The key of a dashboard tile's chart (`tile_tab`: the tile's own tab).
    pub(crate) fn tile(tile_tab: TabId) -> Self {
        ChartKey { tab: tile_tab, cell: None, set: 0 }
    }
}

impl ChartHost {
    pub(crate) fn view<'a>(&self, s: &'a AppState) -> Option<&'a ResultSetView> {
        match *self {
            ChartHost::Set { idx, set } => s.tabs.get(idx)?.run.as_ref()?.result_sets.get(set),
            ChartHost::Cell { tab, cell, set } => s.tabs.get(tab)?.notebook.as_deref()?.cells.get(cell)?.run.as_ref()?.result_sets.get(set),
            ChartHost::Tile { tab, tile } => s.tabs.get(tab)?.dashboard.as_deref()?.tiles.get(tile)?.tab.run.as_ref()?.result_sets.iter().find(|v| !v.is_plan),
        }
    }

    pub(crate) fn view_mut<'a>(&self, s: &'a mut AppState) -> Option<&'a mut ResultSetView> {
        match *self {
            ChartHost::Set { idx, set } => s.tabs.get_mut(idx)?.run.as_mut()?.result_sets.get_mut(set),
            ChartHost::Cell { tab, cell, set } => s.tabs.get_mut(tab)?.notebook.as_deref_mut()?.cells.get_mut(cell)?.run.as_mut()?.result_sets.get_mut(set),
            ChartHost::Tile { tab, tile } => s.tabs.get_mut(tab)?.dashboard.as_deref_mut()?.tiles.get_mut(tile)?.tab.run.as_mut()?.result_sets.iter_mut().find(|v| !v.is_plan),
        }
    }

    pub(crate) fn key(&self, s: &AppState) -> Option<ChartKey> {
        match *self {
            ChartHost::Set { idx, set } => Some(ChartKey { tab: s.tabs.get(idx)?.id, cell: None, set }),
            ChartHost::Cell { tab, cell, set } => {
                let t = s.tabs.get(tab)?;
                Some(ChartKey::cell(t.id, &t.notebook.as_deref()?.cells.get(cell)?.id, set))
            }
            ChartHost::Tile { tab, tile } => Some(ChartKey::tile(s.tabs.get(tab)?.dashboard.as_deref()?.tiles.get(tile)?.tab.id)),
        }
    }

    /// The set number element ids carry (unique among the charts of one parent).
    fn n(&self) -> usize {
        match *self {
            ChartHost::Set { set, .. } | ChartHost::Cell { set, .. } => set,
            ChartHost::Tile { tile, .. } => tile,
        }
    }

    /// The file name Save PNG and Save SVG suggest, without its extension.
    fn file_stem(&self, s: &AppState) -> String {
        let (tab, extra, set) = match *self {
            ChartHost::Set { idx, set } => (idx, String::new(), set),
            ChartHost::Cell { tab, cell, set } => (tab, format!("-cell{}", cell + 1), set),
            ChartHost::Tile { tab, tile } => (tab, format!("-tile{}", tile + 1), 0),
        };
        let title = s.tabs.get(tab).map(|t| t.title.clone()).unwrap_or_else(|| "chart".into());
        let stem = title.trim_end_matches(".sql").trim_end_matches(".ipynb").trim_end_matches(".cobalt-dash.json");
        format!("{stem}{extra}-chart{}", if set > 0 { format!("-{}", set + 1) } else { String::new() })
    }
}

/// Where each chart was painted, where the pointer is over it, its zoom window and the button
/// held on it.
#[derive(Default)]
pub(crate) struct Charts {
    bounds: HashMap<ChartKey, PlotCell>,
    hover: HashMap<ChartKey, Point<Pixels>>,
    zoom: HashMap<ChartKey, Zoom>,
    press: HashMap<ChartKey, Press>,
}

/// The visible part of a plot in data units (category axis, value axis).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Win {
    lo: f64,
    hi: f64,
    vmin: f64,
    vmax: f64,
}

/// A zoom window, kept only while the chart's data is the same build.
struct Zoom {
    data: usize,
    win: Win,
}

/// A mouse button held on the plot: a click when it does not move, else a pan or a box.
struct Press {
    button: MouseButton,
    start: Point<Pixels>,
    last: Point<Pixels>,
    moved: bool,
}

/// The identity of one chart build (a new spec or new rows give a new `Arc`).
fn data_key(d: &Arc<ChartData>) -> usize {
    Arc::as_ptr(d) as usize
}

impl Charts {
    fn win(&self, key: &ChartKey, data: &Arc<ChartData>) -> Option<Win> {
        self.zoom.get(key).filter(|z| z.data == data_key(data)).map(|z| z.win)
    }
}

/// Where a plot was last painted (the canvas writes it; clicks read it).
type PlotCell = Rc<Cell<Option<Bounds<Pixels>>>>;

/// The strip and the chart for set `set` of tab `idx`.
pub(crate) fn render(v: &mut CobaltView, idx: usize, set: usize, _window: &mut Window, cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    let fmt = view_fmt(v, idx, set);
    let host = ChartHost::Set { idx, set };
    let key = host.key(&v.wb.state)?;
    let CobaltView { wb, setviews_ui, .. } = v;
    let vw = host.view_mut(&mut wb.state)?;
    vw.chart.as_ref()?;
    Some(chart_view(host, key, vw, &fmt, &mut setviews_ui.charts, None, true, cx))
}

/// A chart on a page (a notebook cell's set, a dashboard tile): the plot `height` tall, with the
/// strip above it when `strip`. `key` is the host's [`ChartHost::key`], `charts` is
/// `CobaltView::setviews_ui.charts` (the page holds the state borrowed while it draws).
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_on_page(host: ChartHost, key: ChartKey, view: &mut ResultSetView, fmt: &CellFormatter, charts: &mut Charts, height: f32, strip: bool, cx: &mut Context<CobaltView>) -> AnyElement {
    chart_view(host, key, view, fmt, charts, Some(height), strip, cx)
}

/// The strip (when `strip`) and the plot: filling the space (`height` `None`) or `height` tall.
#[allow(clippy::too_many_arguments)]
fn chart_view(host: ChartHost, key: ChartKey, view: &mut ResultSetView, fmt: &CellFormatter, charts: &mut Charts, height: Option<f32>, strip: bool, cx: &mut Context<CobaltView>) -> AnyElement {
    cobalt_workbench::results::chart::ensure_data(view, fmt);
    let strip = if strip { strip_row(host, view, cx) } else { None };
    let Some(c) = view.chart.as_ref() else { return div().into_any_element() };
    let theme = cx.theme().clone();
    let body: AnyElement = match c.data.clone() {
        None => div().into_any_element(),
        Some(d) if d.error.is_some() => div().p_6().flex().justify_center().text_color(theme.muted_foreground).child(d.error.clone().unwrap_or_default()).into_any_element(),
        Some(d) if d.points() == 0 => div().p_6().flex().justify_center().text_color(theme.muted_foreground).child("No rows to chart.").into_any_element(),
        Some(d) => {
            let spec = c.spec.clone();
            let cell = charts.bounds.entry(key).or_default().clone();
            let hover = charts.hover.get(&key).copied();
            let win = charts.win(&key, &d);
            let boxed = charts.press.get(&key).filter(|p| p.button == MouseButton::Right && p.moved).map(|p| (p.start, p.last));
            plot(host, key, d, spec, cell, hover, win, boxed, cx)
        }
    };
    match height {
        // min_w_0: the plot takes the width it is given, never its parent's
        None => v_flex().size_full().min_w_0().overflow_hidden().children(strip).child(div().flex_1().min_h_0().min_w_0().child(body)).into_any_element(),
        Some(h) => v_flex().w_full().min_w_0().overflow_hidden().children(strip).child(div().h(px(h)).w_full().min_w_0().child(body)).into_any_element(),
    }
}

// ---------------------------------------------------------------------------------------------
// The strip
// ---------------------------------------------------------------------------------------------

fn edit_spec(v: &mut CobaltView, host: ChartHost, f: impl FnOnce(&mut ChartSpec)) {
    if let Some(c) = host.view_mut(&mut v.wb.state).and_then(|vw| vw.chart.as_mut()) {
        f(&mut c.spec);
    }
}

fn strip_row(host: ChartHost, vw: &ResultSetView, cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    let theme = cx.theme().clone();
    let set = host.n();
    let columns: Vec<(String, bool)> = vw.rs.columns.iter().map(|c| (c.name.clone(), chart::is_numeric(&c.sql_type))).collect();
    let c = vw.chart.as_ref()?;
    let spec = c.spec.clone();
    let data = c.data.clone();
    let build_ms = c.build_ms;
    let kept = c.png.is_some();
    let mut row = h_flex().flex_wrap().gap_1p5().text_xs();
    for (i, k) in ChartKind::ALL.into_iter().enumerate() {
        row = row.child(Button::new(("chart-kind", i)).xsmall().ghost().label(k.label()).selected(spec.kind == k).accessibility_label(format!("chart kind {}", k.key())).on_click(cx.listener(move |v, _, _, cx| {
            edit_spec(v, host, |s| {
                s.kind = k;
                if k == ChartKind::Scatter && s.agg != Agg::None {
                    s.agg = Agg::None;
                }
                if k.is_round() && s.agg == Agg::None {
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
        .child(choice(("chart-x", set), spec.x.clone().unwrap_or_else(|| "row number".into()), "chart x", x_opts, move |v, x| edit_spec(v, host, |s| s.x = x), cx));
    // Y: numeric columns, one series each
    let entity = cx.weak_entity();
    let y_label = if spec.y.is_empty() { "count of rows".to_string() } else { spec.y.join(", ") };
    let numeric: Vec<String> = columns.iter().filter(|(_, n)| *n).map(|(n, _)| n.clone()).collect();
    let picked = spec.y.clone();
    row = row.child(div().text_color(theme.muted_foreground).child("Y")).child(Button::new(("chart-y", set)).xsmall().outline().label(y_label).accessibility_label("chart y").on_click(crate::kit::invoke_opens).dropdown_menu(move |mut menu, _, _| {
        menu = menu.label("Numeric columns (one series each)");
        if numeric.is_empty() {
            menu = menu.label("No numeric columns: the chart counts rows per X");
        }
        for name in &numeric {
            let on = picked.iter().any(|y| y == name);
            let (entity, name) = (entity.clone(), name.clone());
            menu = menu.item(PopupMenuItem::new(name.clone()).checked(on).accessibility_label(format!("chart y {name}")).on_click(move |_, _, cx| {
                let name = name.clone();
                let _ = entity.update(cx, |v, cx| {
                    edit_spec(v, host, |s| {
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
        let tip = |a: &Agg| {
            Some(match a {
                Agg::None => "Every row is a point; repeated X values stay separate",
                _ => "Rows with the same X fold into one point",
            })
        };
        row = row.child(super::windows::choice_tips(("chart-agg", set), spec.agg.label(), "chart agg", opts, tip, move |v, a| edit_spec(v, host, |s| s.agg = a), cx));
    }
    if spec.kind == ChartKind::Histogram {
        let auto = spec.bins.is_none();
        let points = data.as_ref().map(|d| d.points()).filter(|n| *n > 0).unwrap_or(20);
        row = row.child(Checkbox::new(("chart-auto-bins", set)).label("Auto bins").accessibility_label("chart auto bins").tooltip("Bin count from the data (Freedman–Diaconis, else Sturges), 5 to 200.").checked(auto).on_click(cx.listener(move |v, on: &bool, _, cx| {
            let on = *on;
            edit_spec(v, host, |s| s.bins = if on { None } else { Some(points) });
            cx.notify();
        })));
        match spec.bins {
            Some(b) => {
                let opts: Vec<(String, usize, bool)> = [5, 10, 15, 20, 30, 50, 75, 100, 150, 200].iter().map(|n| (n.to_string(), *n, *n == b)).collect();
                row = row.child(choice(("chart-bins", set), format!("{b} bins"), "chart bins", opts, move |v, n| edit_spec(v, host, |s| s.bins = Some(n)), cx));
            }
            None => {
                if let Some(d) = &data {
                    row = row.child(div().text_color(theme.muted_foreground).child(format!("{} bins", d.points())));
                }
            }
        }
    }
    if data.as_ref().map(|d| d.x_kind == XKind::Category).unwrap_or(false) {
        let pie = spec.kind.is_round();
        row = row.child(Checkbox::new(("chart-top", set)).label("Top").accessibility_label("chart top").checked(spec.top_n.is_some()).on_click(cx.listener(move |v, on: &bool, _, cx| {
            let on = *on;
            edit_spec(v, host, |s| s.top_n = if on { Some(if pie { 12 } else { 50 }) } else { None });
            cx.notify();
        })));
        if let Some(n) = spec.top_n {
            let opts: Vec<(String, usize, bool)> = [5, 10, 12, 20, 25, 50, 100, 250, 500, 1000].iter().map(|k| (k.to_string(), *k, *k == n)).collect();
            row = row.child(choice(("chart-top-n", set), n.to_string(), "chart top n", opts, move |v, k| edit_spec(v, host, |s| s.top_n = Some(k)), cx)).child(div().id(("chart-other", set)).text_color(theme.muted_foreground).child("+ other").tooltip(|w, cx| crate::kit::tip("The N largest X values by the first series. The rest fold into one \"other\" point (sum and count only).", w, cx)));
        }
    }
    // a column that splits the values into series
    if !spec.kind.is_round() {
        let mut opts: Vec<(String, Option<String>, bool)> = vec![("none".into(), None, spec.series.is_none())];
        opts.extend(columns.iter().map(|(n, _)| (n.clone(), Some(n.clone()), spec.series.as_deref() == Some(n.as_str()))));
        row = row.child(div().text_color(theme.muted_foreground).child("Series")).child(choice(("chart-series", set), spec.series.clone().unwrap_or_else(|| "none".into()), "chart series", opts, move |v, x| edit_spec(v, host, |s| {
            // one point per X for each series
            if x.is_some() && s.agg == Agg::None && s.kind != ChartKind::Scatter {
                s.agg = Agg::Sum;
            }
            s.series = x;
        }), cx));
    }
    if matches!(spec.kind, ChartKind::Bar | ChartKind::Area) && (spec.y.len() > 1 || spec.series.is_some()) {
        row = row.child(Checkbox::new(("chart-stacked", set)).label("Stacked").accessibility_label("chart stacked").checked(spec.stacked).on_click(cx.listener(move |v, on: &bool, _, cx| {
            let on = *on;
            edit_spec(v, host, |s| s.stacked = on);
            cx.notify();
        })));
    }
    if spec.kind == ChartKind::Bar {
        row = row.child(Checkbox::new(("chart-horizontal", set)).label("Horizontal").accessibility_label("chart horizontal").checked(spec.horizontal).on_click(cx.listener(move |v, on: &bool, _, cx| {
            let on = *on;
            edit_spec(v, host, |s| s.horizontal = on);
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
            if d.more_series > 0 {
                s.push_str(&format!(" · {} of {} series", d.series.len(), d.series.len() + d.more_series));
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
        .flex_wrap()
        .gap_2()
        .child(div().flex_1())
        .when_some(status, |d, (s, err)| d.child(div().id(("chart-status", set)).role(Role::Status).aria_label("chart status").text_xs().text_color(if err { theme.danger } else { theme.muted_foreground }).child(s)))
        .when(matches!(host, ChartHost::Cell { .. }), |d| {
            d.child(
                Button::new(("chart-keep", set))
                    .xsmall()
                    .ghost()
                    .accessibility_label("chart keep")
                    .tooltip("Save the chart as a picture with the cell's outputs, so the .ipynb shows it in Fabric, VS Code and GitHub. The chart itself is saved as its settings and comes back live when the notebook opens.")
                    .child(h_flex().gap_1().child(crate::kit::icon(if kept { ph::CHECK } else { ph::PUSH_PIN })).child(if kept { "Kept" } else { "Keep in notebook" }))
                    .on_click(cx.listener(move |v, _, _, cx| export(v, host, Export::Keep, cx))),
            )
        })
        .child(
            Button::new(("chart-copy-image", set))
                .xsmall()
                .ghost()
                .accessibility_label("chart copy image")
                .tooltip("Copy the chart as it is on screen to the clipboard (paste into Teams, a document, a mail).")
                .child(h_flex().gap_1().child(crate::kit::icon(ph::COPY)).child("Copy image"))
                .on_click(cx.listener(move |v, _, _, cx| export(v, host, Export::Copy, cx))),
        )
        .child(
            Button::new(("chart-save-png", set))
                .xsmall()
                .ghost()
                .accessibility_label("chart save png")
                .tooltip("Write the chart as it is on screen to a PNG file.")
                .child(h_flex().gap_1().child(crate::kit::icon(ph::FLOPPY_DISK)).child("Save PNG…"))
                .on_click(cx.listener(move |v, _, _, cx| export(v, host, Export::Png, cx))),
        )
        .child(
            Button::new(("chart-save-svg", set))
                .xsmall()
                .ghost()
                .accessibility_label("chart save svg")
                .tooltip("Write the chart as it is on screen to an SVG file: it stays sharp at any size, and you can edit it in a drawing program.")
                .child(h_flex().gap_1().child(crate::kit::icon(ph::FILE_SVG)).child("Save SVG…"))
                .on_click(cx.listener(move |v, _, _, cx| export(v, host, Export::Svg, cx))),
        )
        .child(super::icon_button(("chart-close", set), ph::X, if matches!(host, ChartHost::Tile { .. }) { "Hide the chart settings" } else { "Back to the grid" }, "chart close").on_click(cx.listener(move |v, _, _, cx| {
            match host {
                // a tile is always a chart: close hides its settings
                ChartHost::Tile { tab, tile } => {
                    if let Some(t) = v.wb.state.tabs.get_mut(tab).and_then(|t| t.dashboard.as_deref_mut()).and_then(|d| d.tiles.get_mut(tile)) {
                        t.configure = false;
                    }
                }
                _ => {
                    if let Some(vw) = host.view_mut(&mut v.wb.state) {
                        vw.chart = None;
                    }
                }
            }
            cx.notify();
        })));
    Some(v_flex().px_2().py_1().gap_1().bg(theme.sidebar).border_b_1().border_color(theme.border).child(row).child(second).into_any_element())
}

// ---------------------------------------------------------------------------------------------
// Copy image, Save PNG and Save SVG
// ---------------------------------------------------------------------------------------------

/// The picture's scale over the on-screen size.
const IMAGE_SCALE: f32 = 2.0;

/// What a chart picture is for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Export {
    /// The clipboard.
    Copy,
    /// A PNG file.
    Png,
    /// An SVG file.
    Svg,
    /// The notebook cell's outputs (written when the notebook is saved).
    Keep,
}

/// Copy the chart to the clipboard as a PNG, save it to a file or keep it in the notebook: drawn
/// again as SVG (same data, zoom window, size and theme as on screen) and rasterised by resvg off
/// the UI thread.
fn export(v: &mut CobaltView, host: ChartHost, what: Export, cx: &mut Context<CobaltView>) {
    let s = &v.wb.state;
    let Some(key) = host.key(s) else { return };
    let stem = host.file_stem(s);
    let Some(svg) = picture(v, host, key, cx) else { return };
    let raster = |svg: String, cx: &mut AsyncApp| cx.background_executor().spawn(async move { render_png(&svg, IMAGE_SCALE) });
    match what {
        Export::Png | Export::Svg => {
            let dir = std::env::current_dir().unwrap_or_default();
            let rx = cx.prompt_for_new_path(&dir, Some(&format!("{stem}.{}", if what == Export::Svg { "svg" } else { "png" })));
            cx.spawn(async move |this, cx| {
                let Ok(Ok(Some(mut path))) = rx.await else { return };
                if path.extension().is_none() {
                    path.set_extension(if what == Export::Svg { "svg" } else { "png" });
                }
                let _ = this.update(cx, |_, cx| write_picture(svg, path, cx));
            })
            .detach();
        }
        Export::Copy => {
            cx.spawn(async move |this, cx| {
                let result = raster(svg, cx).await;
                let _ = this.update(cx, |v, cx| {
                    let toast = match result {
                        Ok((png, (pw, ph))) => {
                            cx.write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(ImageFormat::Png, png)));
                            (ToastKind::Info, format!("Chart copied as an image ({pw}×{ph})"))
                        }
                        Err(e) => (ToastKind::Error, format!("Could not copy the chart: {e}")),
                    };
                    v.add_toasts(vec![toast]);
                    cx.notify();
                });
            })
            .detach();
        }
        Export::Keep => {
            let ChartHost::Cell { tab: ti, cell: ci, set } = host else { return };
            let Some((tab, cell_id)) = v.wb.state.tabs.get(ti).and_then(|t| Some((t.id, t.notebook.as_deref()?.cells.get(ci)?.id.clone()))) else { return };
            cx.spawn(async move |this, cx| {
                let result = raster(svg, cx).await;
                let _ = this.update(cx, |v, cx| {
                    let toast = match result {
                        Ok((png, (pw, ph))) => {
                            // the cell is found again by id: cells may have moved meanwhile
                            // TODO(shared): egui stores the picture the same way in its capture handler (cobalt-app/src/app.rs)
                            let stored = v.wb.state.tabs.iter_mut().find(|t| t.id == tab).and_then(|t| t.notebook.as_deref_mut()).and_then(|nb| {
                                let ci = nb.cell_index(&cell_id)?;
                                let c = nb.cells[ci].run.as_mut()?.result_sets.get_mut(set)?.chart.as_mut()?;
                                c.png = Some(Arc::new(png));
                                nb.dirty = true;
                                Some(())
                            });
                            if stored.is_none() {
                                return;
                            }
                            (ToastKind::Info, format!("Chart kept in the notebook as a picture ({pw}×{ph}); Save writes it with the outputs"))
                        }
                        Err(e) => (ToastKind::Error, format!("Could not keep the chart: {e}")),
                    };
                    v.add_toasts(vec![toast]);
                    cx.notify();
                });
            })
            .detach();
        }
    }
}

/// The chart as SVG, as it is on screen; a toast and `None` when there is nothing to draw.
fn picture(v: &mut CobaltView, host: ChartHost, key: ChartKey, cx: &mut Context<CobaltView>) -> Option<String> {
    let c = host.view(&v.wb.state).and_then(|vw| vw.chart.as_ref())?;
    let Some(data) = c.data.clone().filter(|d| d.error.is_none() && d.points() > 0) else {
        v.add_toasts(vec![(ToastKind::Warning, "There is no chart to copy or save yet.".into())]);
        cx.notify();
        return None;
    };
    let charts = &v.setviews_ui.charts;
    let win = charts.win(&key, &data);
    let (w, h) = charts.bounds.get(&key).and_then(|b| b.get()).map(|b| (f32::from(b.size.width), f32::from(b.size.height))).filter(|(w, h)| *w >= 50.0 && *h >= 50.0).unwrap_or((900.0, 480.0));
    let theme = cx.theme();
    let colors = Colors::of(theme);
    Some(chart_svg(&data, &c.spec, win, w, h, colors))
}

/// Write a chart's SVG to `path`: as it is for `.svg`, else as a PNG, off the UI thread.
fn write_picture(svg: String, path: std::path::PathBuf, cx: &mut Context<CobaltView>) {
    cx.spawn(async move |this, cx| {
        let as_svg = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg"));
        let to = path.clone();
        let result = cx
            .background_executor()
            .spawn(async move {
                let bytes = if as_svg { svg.into_bytes() } else { render_png(&svg, IMAGE_SCALE)?.0 };
                std::fs::write(&to, bytes).map_err(|e| e.to_string())
            })
            .await;
        let toast = match result {
            Ok(()) => (ToastKind::Info, format!("Chart saved to {}", path.display())),
            Err(e) => (ToastKind::Error, format!("Could not save the chart: {e}")),
        };
        let _ = this.update(cx, |v, cx| {
            v.add_toasts(vec![toast]);
            cx.notify();
        });
    })
    .detach();
}

/// The agent's `chart_save`: what Save PNG and Save SVG do once a file is picked.
#[cfg(feature = "agent")]
pub(crate) fn save_to(v: &mut CobaltView, set: usize, path: std::path::PathBuf, cx: &mut Context<CobaltView>) -> bool {
    let Some(host) = v.wb.state.active_tab.map(|idx| ChartHost::Set { idx, set }) else { return false };
    let Some(svg) = host.key(&v.wb.state).and_then(|key| picture(v, host, key, cx)) else { return false };
    write_picture(svg, path, cx);
    true
}

/// The system fonts, loaded once, for the text in chart pictures.
fn fonts() -> Arc<resvg::usvg::fontdb::Database> {
    static FONTS: OnceLock<Arc<resvg::usvg::fontdb::Database>> = OnceLock::new();
    FONTS
        .get_or_init(|| {
            let mut db = resvg::usvg::fontdb::Database::new();
            db.load_system_fonts();
            Arc::new(db)
        })
        .clone()
}

/// Rasterise an SVG at `scale` into PNG bytes and the picture's size in pixels.
pub(crate) fn render_png(svg: &str, scale: f32) -> Result<(Vec<u8>, (u32, u32)), String> {
    let opt = resvg::usvg::Options { fontdb: fonts(), font_family: "Arial".into(), ..Default::default() };
    let tree = resvg::usvg::Tree::from_str(svg, &opt).map_err(|e| e.to_string())?;
    let size = tree.size().to_int_size().scale_by(scale).ok_or("the chart has no size")?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size.width(), size.height()).ok_or("the chart is too large for a picture")?;
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    let png = pixmap.encode_png().map_err(|e| e.to_string())?;
    Ok((png, (size.width(), size.height())))
}

/// The chart as an SVG document of `w` × `h` (no hover): what Save SVG writes, and the picture
/// Copy image and Save PNG make.
fn chart_svg(data: &ChartData, spec: &ChartSpec, win: Option<Win>, w: f32, h: f32, colors: Colors) -> String {
    let mut p = SvgPainter::new(w, h, colors.bg);
    let b = Bounds::new(point(px(0.), px(0.)), size(px(w), px(h)));
    if spec.kind.is_round() {
        paint_pie(&mut p, b, data, spec, None, colors);
    } else {
        paint_plot(&mut p, b, data, spec, win, None, None, colors);
    }
    p.finish()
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
    /// The layout in `b`; `win` replaces the ranges fitted to the data (zoom and pan).
    fn new(b: Bounds<Pixels>, data: &ChartData, spec: &ChartSpec, win: Option<Win>) -> Geo {
        let n = data.points();
        let category = matches!(data.x_kind, XKind::Category | XKind::Bin);
        let horizontal = spec.kind == ChartKind::Bar && spec.horizontal;
        let (bx0, by0) = (f32::from(b.origin.x), f32::from(b.origin.y));
        let (bx1, by1) = (bx0 + f32::from(b.size.width), by0 + f32::from(b.size.height));
        let left = if horizontal { 150. } else { 64. };
        let (x0, y0, x1, y1) = (bx0 + left, by0 + 12., bx1 - 16., by1 - 30.);
        if let Some(w) = win {
            return Geo { x0, y0, x1, y1, lo: w.lo, hi: w.hi, vmin: w.vmin, vmax: w.vmax, category, horizontal, n };
        }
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

    /// The value under a screen point.
    fn val_at(&self, p: Point<Pixels>) -> f64 {
        let t = if self.horizontal { (f32::from(p.x) - self.x0) / (self.x1 - self.x0) } else { (self.y1 - f32::from(p.y)) / (self.y1 - self.y0) };
        self.vmin + t as f64 * (self.vmax - self.vmin)
    }

    fn inside(&self, p: Point<Pixels>) -> bool {
        let (x, y) = (f32::from(p.x), f32::from(p.y));
        x >= self.x0 && x <= self.x1 && y >= self.y0 && y <= self.y1
    }

    /// The window zoomed by `f` (below 1 zooms in) about the screen point `p`.
    fn zoomed(&self, p: Point<Pixels>, f: f64) -> Win {
        let (xc, vc) = (self.x_at(p), self.val_at(p));
        Win { lo: xc - (xc - self.lo) * f, hi: xc + (self.hi - xc) * f, vmin: vc - (vc - self.vmin) * f, vmax: vc + (self.vmax - vc) * f }
    }

    /// The window moved so the data under `from` sits under `to`.
    fn panned(&self, from: Point<Pixels>, to: Point<Pixels>) -> Win {
        let (dx, dv) = (self.x_at(from) - self.x_at(to), self.val_at(from) - self.val_at(to));
        Win { lo: self.lo + dx, hi: self.hi + dx, vmin: self.vmin + dv, vmax: self.vmax + dv }
    }

    /// The window spanning the box between two screen points.
    fn boxed(&self, a: Point<Pixels>, b: Point<Pixels>) -> Win {
        let (x0, x1) = (self.x_at(a), self.x_at(b));
        let (v0, v1) = (self.val_at(a), self.val_at(b));
        Win { lo: x0.min(x1), hi: x0.max(x1), vmin: v0.min(v1), vmax: v0.max(v1) }
    }
}

/// Whether a zoom window is usable (finite, not collapsed, not absurdly deep or wide).
fn sane(w: &Win) -> bool {
    let (a, b) = (w.hi - w.lo, w.vmax - w.vmin);
    [w.lo, w.hi, w.vmin, w.vmax].iter().all(|v| v.is_finite()) && a > 1e-9 && b > 1e-12 && a < 1e15 && b < 1e300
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
pub(crate) enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy)]
struct Colors {
    fg: Hsla,
    muted: Hsla,
    grid: Hsla,
    bg: Hsla,
    series: [u32; 8],
}

impl Colors {
    fn of(theme: &gpui_kit::component::Theme) -> Colors {
        Colors { fg: theme.foreground, muted: theme.muted_foreground, grid: theme.border.opacity(0.6), bg: theme.background, series: crate::themes::series(theme) }
    }

    fn series(&self, i: usize) -> Hsla {
        let n = self.series.len();
        let base = rgb(self.series[i % n]);
        if i < n {
            return base.into();
        }
        // later series: lighter tints of the same eight
        let t = 0.35;
        Rgba { r: base.r + (1.0 - base.r) * t, g: base.g + (1.0 - base.g) * t, b: base.b + (1.0 - base.b) * t, a: 1.0 }.into()
    }
}

/// What the chart is drawn with: the GPUI canvas or the SVG writer. Text is centred on `y`.
pub(crate) trait Painter {
    fn rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, color: Hsla);
    fn line(&mut self, pts: &[Point<Pixels>], width: f32, color: Hsla);
    fn polygon(&mut self, pts: &[Point<Pixels>], color: Hsla);
    #[allow(clippy::too_many_arguments)]
    fn text(&mut self, s: &str, x: f32, y: f32, align: Align, color: Hsla, size: f32);
    /// Clip what follows to a rectangle (`None` ends the clip).
    fn clip(&mut self, r: Option<(f32, f32, f32, f32)>);
}

/// Paints on the window during a canvas's paint phase.
pub(crate) struct GpuiPainter<'a, 'b> {
    pub(crate) window: &'a mut Window,
    pub(crate) cx: &'b mut App,
    pub(crate) mask: Option<ContentMask<Pixels>>,
}

impl Painter for GpuiPainter<'_, '_> {
    fn rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, color: Hsla) {
        let (l, t) = (x0.min(x1), y0.min(y1));
        let (w, h) = ((x1 - x0).abs().max(1.0), (y1 - y0).abs().max(1.0));
        self.window.with_content_mask(self.mask, |window| window.paint_quad(fill(Bounds::new(point(px(l), px(t)), size(px(w), px(h))), color)));
    }

    fn line(&mut self, pts: &[Point<Pixels>], width: f32, color: Hsla) {
        if pts.len() < 2 {
            return;
        }
        let mut b = PathBuilder::stroke(px(width));
        b.move_to(pts[0]);
        for p in &pts[1..] {
            b.line_to(*p);
        }
        if let Ok(path) = b.build() {
            self.window.with_content_mask(self.mask, |window| window.paint_path(path, color));
        }
    }

    fn polygon(&mut self, pts: &[Point<Pixels>], color: Hsla) {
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
            self.window.with_content_mask(self.mask, |window| window.paint_path(path, color));
        }
    }

    fn text(&mut self, s: &str, x: f32, y: f32, align: Align, color: Hsla, size: f32) {
        if s.is_empty() {
            return;
        }
        let font = self.window.text_style().font();
        let run = TextRun { len: s.len(), font, color, background_color: None, underline: None, strikethrough: None };
        let line = self.window.text_system().shape_line(SharedString::from(s.to_string()), px(size), &[run], None);
        let w = f32::from(line.width());
        let x = match align {
            Align::Left => x,
            Align::Center => x - w / 2.0,
            Align::Right => x - w,
        };
        let cx = &mut *self.cx;
        self.window.with_content_mask(self.mask, |window| {
            let _ = line.paint(point(px(x), px(y - size * 0.65)), px(size * 1.3), TextAlign::Left, None, window, cx);
        });
    }

    fn clip(&mut self, r: Option<(f32, f32, f32, f32)>) {
        self.mask = r.map(|(x0, y0, x1, y1)| ContentMask { bounds: Bounds::new(point(px(x0), px(y0)), size(px((x1 - x0).max(0.0)), px((y1 - y0).max(0.0)))) });
    }
}

/// Writes the chart as SVG for resvg.
pub(crate) struct SvgPainter {
    out: String,
    clips: usize,
    clipped: bool,
}

/// An SVG colour and its opacity.
fn svg_color(c: Hsla) -> (String, f32) {
    let r = Rgba::from(c);
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    (format!("#{:02x}{:02x}{:02x}", b(r.r), b(r.g), b(r.b)), r.a.clamp(0.0, 1.0))
}

fn svg_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn svg_points(pts: &[Point<Pixels>]) -> String {
    pts.iter().map(|p| format!("{:.2},{:.2}", f32::from(p.x), f32::from(p.y))).collect::<Vec<_>>().join(" ")
}

impl SvgPainter {
    pub(crate) fn new(w: f32, h: f32, bg: Hsla) -> Self {
        let mut out = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w:.0}" height="{h:.0}" viewBox="0 0 {w:.0} {h:.0}" font-family="Segoe UI, Helvetica, Arial, DejaVu Sans, Noto Sans, sans-serif">"#);
        let (c, _) = svg_color(bg.opacity(1.0));
        out.push_str(&format!(r#"<rect width="100%" height="100%" fill="{c}"/>"#));
        Self { out, clips: 0, clipped: false }
    }

    fn paint(&mut self, attr: &str, color: Hsla) -> String {
        let (c, a) = svg_color(color);
        if a < 1.0 { format!(r#"{attr}="{c}" {attr}-opacity="{a:.3}""#) } else { format!(r#"{attr}="{c}""#) }
    }

    pub(crate) fn finish(mut self) -> String {
        self.clip(None);
        self.out.push_str("</svg>");
        self.out
    }
}

impl Painter for SvgPainter {
    fn rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, color: Hsla) {
        let (l, t) = (x0.min(x1), y0.min(y1));
        let (w, h) = ((x1 - x0).abs().max(1.0), (y1 - y0).abs().max(1.0));
        let f = self.paint("fill", color);
        self.out.push_str(&format!(r#"<rect x="{l:.2}" y="{t:.2}" width="{w:.2}" height="{h:.2}" {f}/>"#));
    }

    fn line(&mut self, pts: &[Point<Pixels>], width: f32, color: Hsla) {
        if pts.len() < 2 {
            return;
        }
        let s = self.paint("stroke", color);
        self.out.push_str(&format!(r#"<polyline points="{}" fill="none" {s} stroke-width="{width}" stroke-linejoin="round" stroke-linecap="round"/>"#, svg_points(pts)));
    }

    fn polygon(&mut self, pts: &[Point<Pixels>], color: Hsla) {
        if pts.len() < 3 {
            return;
        }
        let f = self.paint("fill", color);
        self.out.push_str(&format!(r#"<polygon points="{}" {f}/>"#, svg_points(pts)));
    }

    fn text(&mut self, s: &str, x: f32, y: f32, align: Align, color: Hsla, size: f32) {
        if s.is_empty() {
            return;
        }
        let anchor = match align {
            Align::Left => "start",
            Align::Center => "middle",
            Align::Right => "end",
        };
        let f = self.paint("fill", color);
        self.out.push_str(&format!(r#"<text x="{x:.2}" y="{y:.2}" font-size="{size}" text-anchor="{anchor}" dominant-baseline="central" {f}>{}</text>"#, svg_escape(s)));
    }

    fn clip(&mut self, r: Option<(f32, f32, f32, f32)>) {
        if self.clipped {
            self.out.push_str("</g>");
            self.clipped = false;
        }
        if let Some((x0, y0, x1, y1)) = r {
            self.clips += 1;
            let id = self.clips;
            self.out.push_str(&format!(r#"<clipPath id="c{id}"><rect x="{x0:.2}" y="{y0:.2}" width="{:.2}" height="{:.2}"/></clipPath><g clip-path="url(#c{id})">"#, (x1 - x0).max(0.0), (y1 - y0).max(0.0)));
            self.clipped = true;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn plot(host: ChartHost, key: ChartKey, data: Arc<ChartData>, spec: ChartSpec, cell: PlotCell, hover: Option<Point<Pixels>>, win: Option<Win>, boxed: Option<(Point<Pixels>, Point<Pixels>)>, cx: &mut Context<CobaltView>) -> AnyElement {
    let theme = cx.theme().clone();
    let colors = Colors::of(&theme);
    let pie = spec.kind.is_round();
    let paint_data = data.clone();
    let paint_spec = spec.clone();
    let paint_cell = cell.clone();
    let canvas = canvas(
        move |b, _, _| b,
        move |b, _, window, cx| {
            paint_cell.set(Some(b));
            let mut p = GpuiPainter { window, cx, mask: None };
            if paint_spec.kind.is_round() {
                paint_pie(&mut p, b, &paint_data, &paint_spec, hover, colors);
            } else {
                paint_plot(&mut p, b, &paint_data, &paint_spec, win, hover, boxed, colors);
            }
        },
    )
    .size_full();
    let down_cell = cell.clone();
    let (up_data, up_spec, up_cell) = (data.clone(), spec.clone(), cell.clone());
    let (box_data, box_spec, box_cell) = (data.clone(), spec.clone(), cell.clone());
    let (move_cell, move_data, move_spec) = (cell.clone(), data.clone(), spec.clone());
    let (wheel_cell, wheel_data, wheel_spec) = (cell.clone(), data.clone(), spec.clone());
    let label = format!("chart {} · {} points", spec.kind.label().to_lowercase(), data.points());
    let press = move |button: MouseButton| {
        let down_cell = down_cell.clone();
        move |v: &mut CobaltView, ev: &MouseDownEvent, _: &mut Window, cx: &mut Context<CobaltView>| {
            let Some(b) = down_cell.get() else { return };
            if !b.contains(&ev.position) {
                return;
            }
            // a double-click puts the plot back to fit the data (egui_plot's reset)
            if button == MouseButton::Left && ev.click_count >= 2 && v.setviews_ui.charts.zoom.remove(&key).is_some() {
                cx.notify();
            }
            v.setviews_ui.charts.press.insert(key, Press { button, start: ev.position, last: ev.position, moved: false });
        }
    };
    div()
        .id(("chart-plot", host.n()))
        .role(Role::Image)
        .aria_label(label)
        .size_full()
        .child(canvas)
        .on_mouse_move(cx.listener(move |v, ev: &MouseMoveEvent, _, cx| {
            let Some(b) = move_cell.get() else { return };
            let charts = &mut v.setviews_ui.charts;
            // a held button: pan (left) or grow the zoom box (right)
            if let Some(pr) = charts.press.get_mut(&key) {
                if ev.pressed_button != Some(pr.button) {
                    charts.press.remove(&key);
                } else if !pie {
                    let from = pr.last;
                    pr.last = ev.position;
                    let d = ev.position - pr.start;
                    if f32::from(d.x).abs() + f32::from(d.y).abs() > 3.0 {
                        pr.moved = true;
                    }
                    if pr.moved {
                        if pr.button == MouseButton::Left {
                            let g = Geo::new(b, &move_data, &move_spec, charts.win(&key, &move_data));
                            let w = g.panned(from, ev.position);
                            if sane(&w) {
                                charts.zoom.insert(key, Zoom { data: data_key(&move_data), win: w });
                            }
                            charts.hover.remove(&key);
                        }
                        cx.notify();
                        return;
                    }
                }
            }
            let win = charts.win(&key, &move_data);
            let on = b.contains(&ev.position) && hit(b, &move_data, &move_spec, win, ev.position).is_some();
            let before = charts.hover.get(&key).copied();
            if on {
                charts.hover.insert(key, ev.position);
            } else {
                charts.hover.remove(&key);
            }
            if before.is_some() || on {
                cx.notify();
            }
        }))
        .on_hover(cx.listener(move |v, on: &bool, _, cx| {
            if !*on && v.setviews_ui.charts.hover.remove(&key).is_some() {
                cx.notify();
            }
        }))
        .on_scroll(cx.listener(move |v, ev: &ScrollEvent, _, cx| {
            // Ctrl + wheel zooms about the pointer, as in egui_plot; a plain wheel scrolls the page
            if pie || !(ev.modifiers.control || ev.modifiers.platform) {
                return;
            }
            let Some(b) = wheel_cell.get() else { return };
            let charts = &mut v.setviews_ui.charts;
            let g = Geo::new(b, &wheel_data, &wheel_spec, charts.win(&key, &wheel_data));
            if !g.inside(ev.position) {
                return;
            }
            let dy = f32::from(ev.delta.pixel_delta(px(20.)).y) as f64;
            let w = g.zoomed(ev.position, (-dy * 0.0025).exp().clamp(0.5, 2.0));
            if sane(&w) {
                charts.zoom.insert(key, Zoom { data: data_key(&wheel_data), win: w });
            }
            cx.stop_propagation();
            cx.notify();
        }))
        .on_mouse_down(MouseButton::Left, cx.listener(press(MouseButton::Left)))
        .on_mouse_down(MouseButton::Right, cx.listener(press(MouseButton::Right)))
        .on_mouse_up(
            MouseButton::Right,
            cx.listener(move |v, ev: &MouseUpEvent, _, cx| {
                let charts = &mut v.setviews_ui.charts;
                let Some(pr) = charts.press.remove(&key) else { return };
                if !pr.moved {
                    return;
                }
                if let Some(b) = box_cell.get() {
                    let g = Geo::new(b, &box_data, &box_spec, charts.win(&key, &box_data));
                    let d = ev.position - pr.start;
                    // a box too thin on either side is a slip, not a zoom
                    if f32::from(d.x).abs() > 6.0 && f32::from(d.y).abs() > 6.0 {
                        let w = g.boxed(pr.start, ev.position);
                        if sane(&w) {
                            charts.zoom.insert(key, Zoom { data: data_key(&box_data), win: w });
                        }
                    }
                }
                cx.notify();
            }),
        )
        .on_mouse_up(MouseButton::Left, {
            cx.listener(move |v, ev: &MouseUpEvent, _, cx| {
                let Some(pr) = v.setviews_ui.charts.press.remove(&key) else { return };
                if pr.moved {
                    cx.notify();
                    return;
                }
                // a click (no drag) selects the point's rows in the grid (a page shows no grid
                // beside its chart)
                let ChartHost::Set { set, .. } = host else { return };
                let Some(b) = up_cell.get() else { return };
                let win = v.setviews_ui.charts.win(&key, &up_data);
                let Some(p) = hit(b, &up_data, &up_spec, win, ev.position) else { return };
                let Some(idx) = super::tab_index(v, key.tab) else { return };
                let Some(rows) = up_data.rows.get(p) else { return };
                let Some(&first) = rows.first() else { return };
                let contiguous = rows.windows(2).all(|w| w[1] == w[0] + 1);
                let last = if contiguous { *rows.last().unwrap_or(&first) } else { first };
                if let Some(vw) = (ChartHost::Set { idx, set }).view_mut(&mut v.wb.state) {
                    vw.grid.selection = Selection::Rows { r0: first as usize, r1: last as usize };
                    vw.grid.anchor = Some((first as usize, 0));
                    vw.grid.scroll_to = Some((first as usize, 0));
                }
                cx.notify();
            })
        })
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(move |v, _: &MouseUpEvent, _, cx| {
                if v.setviews_ui.charts.press.remove(&key).is_some() {
                    cx.notify();
                }
            }),
        )
        .on_mouse_up_out(
            MouseButton::Right,
            cx.listener(move |v, _: &MouseUpEvent, _, cx| {
                if v.setviews_ui.charts.press.remove(&key).is_some() {
                    cx.notify();
                }
            }),
        )
        .into_any_element()
}

/// The point (or sector) under a screen position.
fn hit(b: Bounds<Pixels>, data: &ChartData, spec: &ChartSpec, win: Option<Win>, p: Point<Pixels>) -> Option<usize> {
    if spec.kind.is_round() {
        return pie_hit(b, data, spec.kind, p);
    }
    let g = Geo::new(b, data, spec, win);
    if !g.inside(p) {
        return None;
    }
    nearest_point(data, g.x_at(p), g.category)
}

#[allow(clippy::needless_range_loop, clippy::too_many_arguments)]
fn paint_plot(p: &mut impl Painter, b: Bounds<Pixels>, data: &ChartData, spec: &ChartSpec, win: Option<Win>, hover: Option<Point<Pixels>>, boxed: Option<(Point<Pixels>, Point<Pixels>)>, c: Colors) {
    let g = Geo::new(b, data, spec, win);
    let n = g.n;
    // value axis: grid lines and labels, as many as fit (none in a plot too short for two)
    let span = if g.horizontal { g.x1 - g.x0 } else { g.y1 - g.y0 };
    let fit = (span / if g.horizontal { 70.0 } else { 24.0 }).max(0.0) as usize;
    for t in if fit >= 2 { ticks(g.vmin, g.vmax, fit.min(6)) } else { Vec::new() } {
        let v = g.val_px(t);
        let label = chart::fmt_num(t);
        if g.horizontal {
            p.rect(v, g.y0, v + 1.0, g.y1, c.grid);
            p.text(&label, v, g.y1 + 14.0, Align::Center, c.muted, 11.0);
        } else {
            p.rect(g.x0, v, g.x1, v + 1.0, c.grid);
            p.text(&label, g.x0 - 6.0, v, Align::Right, c.muted, 11.0);
        }
    }
    // category axis labels: thinned to what fits in the visible range
    let (axis_px, per_label) = if g.horizontal {
        (g.y1 - g.y0, 16.0)
    } else {
        let longest = data.x_labels.iter().map(|l| l.chars().count()).max().unwrap_or(4).min(AXIS_LABEL_CHARS) as f32;
        (g.x1 - g.x0, if g.category { longest * 6.5 + 16.0 } else { 90.0 })
    };
    let max_labels = ((axis_px / per_label).floor() as usize).max(2);
    let marks: Vec<f64> = if g.category {
        let first = g.lo.ceil().max(0.0) as usize;
        let last = (g.hi.floor().max(-1.0) as i64).min(n as i64 - 1);
        if last < first as i64 {
            Vec::new()
        } else {
            let visible = last as usize - first + 1;
            let step = visible.div_ceil(max_labels).max(1);
            (first.div_ceil(step) * step..=last as usize).step_by(step).map(|i| i as f64).collect()
        }
    } else {
        ticks(g.lo, g.hi, max_labels.min(8))
    };
    for m in marks {
        let at = g.cat_px(m);
        let label = x_axis_label(data, m);
        if g.horizontal {
            p.text(&label, g.x0 - 6.0, at, Align::Right, c.muted, 11.0);
        } else {
            p.text(&label, at, g.y1 + 14.0, Align::Center, c.muted, 11.0);
        }
    }
    // axes
    let zero = g.val_px(0.0f64.clamp(g.vmin, g.vmax));
    if g.horizontal {
        p.rect(g.x0, g.y0, g.x0 + 1.0, g.y1, c.muted);
        p.rect(zero, g.y0, zero + 1.0, g.y1, c.muted.opacity(0.5));
    } else {
        p.rect(g.x0, g.y1, g.x1, g.y1 + 1.0, c.muted);
        p.rect(g.x0, zero, g.x1, zero + 1.0, c.muted.opacity(0.5));
    }
    let hovered = hover.filter(|h| g.inside(*h)).and_then(|h| nearest_point(data, g.x_at(h), g.category));
    let ns = data.series.len().max(1);
    // the marks, clipped to the plot area (zoomed or panned, they run past it)
    p.clip(Some((g.x0, g.y0, g.x1 + 1.0, g.y1 + 1.0)));
    match spec.kind {
        ChartKind::Bar | ChartKind::Histogram => {
            let width = if data.x_kind == XKind::Bin { 1.0 } else if g.category || data.x_kind == XKind::RowNumber { 0.8 } else { bar_width(&data.x_values) };
            let stacked = spec.stacked && spec.kind == ChartKind::Bar;
            let mut pos = vec![0.0f64; n];
            let mut neg = vec![0.0f64; n];
            for (s, series) in data.series.iter().enumerate() {
                let color = c.series(s);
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
                    if x + w / 2.0 < g.lo || x - w / 2.0 > g.hi {
                        continue;
                    }
                    let (a, b2) = (g.at(x - w / 2.0, base), g.at(x + w / 2.0, top));
                    let col = if hovered == Some(i) { color.opacity(0.8) } else { color };
                    // leave a hairline between neighbouring bars when they are wide enough
                    let gap = if g.unit_px() * w as f32 > 4.0 { 0.5 } else { 0.0 };
                    if g.horizontal {
                        p.rect(f32::from(a.x), f32::from(a.y) + gap, f32::from(b2.x), f32::from(b2.y) - gap, col);
                    } else {
                        p.rect(f32::from(a.x) + gap, f32::from(a.y), f32::from(b2.x) - gap, f32::from(b2.y), col);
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
                let color = c.series(s);
                let pts: Vec<Point<Pixels>> = (0..n).filter(|i| tops[s][*i].is_finite()).map(|i| g.at(g.xv(data, i), tops[s][i])).collect();
                if spec.kind == ChartKind::Area && pts.len() >= 2 {
                    let floor = g.val_px(0.0f64.clamp(g.vmin, g.vmax));
                    let mut poly = pts.clone();
                    poly.push(point(pts[pts.len() - 1].x, px(floor)));
                    poly.push(point(pts[0].x, px(floor)));
                    p.polygon(&poly, color.opacity(if stacked { 0.9 } else { 0.35 }));
                }
                p.line(&pts, 1.8, color);
            }
        }
        ChartKind::Scatter => {
            let r = if n > 20_000 { 1.5 } else { 2.5 };
            for (s, series) in data.series.iter().enumerate() {
                let color = c.series(s);
                for i in 0..n {
                    let v = series.values[i];
                    if v.is_finite() {
                        let at = g.at(g.xv(data, i), v);
                        let (x, y) = (f32::from(at.x), f32::from(at.y));
                        if x >= g.x0 - r && x <= g.x1 + r && y >= g.y0 - r && y <= g.y1 + r {
                            p.rect(x - r, y - r, x + r, y + r, color);
                        }
                    }
                }
            }
        }
        ChartKind::Pie | ChartKind::Donut => {}
    }
    // a marker on the hovered slot
    if let Some(i) = hovered {
        let at = g.cat_px(g.xv(data, i));
        if g.horizontal {
            p.rect(g.x0, at, g.x1, at + 1.0, c.muted.opacity(0.6));
        } else {
            p.rect(at, g.y0, at + 1.0, g.y1, c.muted.opacity(0.6));
        }
    }
    // the box a right-drag is drawing
    if let Some((a, z)) = boxed {
        let (x0, y0, x1, y1) = (f32::from(a.x), f32::from(a.y), f32::from(z.x), f32::from(z.y));
        p.rect(x0, y0, x1, y1, c.fg.opacity(0.08));
        p.rect(x0, y0, x1, y0 + 1.0, c.muted);
        p.rect(x0, y1, x1, y1 + 1.0, c.muted);
        p.rect(x0, y0, x0 + 1.0, y1, c.muted);
        p.rect(x1, y0, x1 + 1.0, y1, c.muted);
    }
    p.clip(None);
    // legend (more than one series)
    if data.series.len() > 1 {
        let mut y = g.y0 + 6.0;
        for (s, series) in data.series.iter().enumerate().take(12) {
            p.rect(g.x1 - 150.0, y - 4.0, g.x1 - 142.0, y + 4.0, c.series(s));
            p.text(&super::clip(&series.name, 20), g.x1 - 138.0, y, Align::Left, c.fg, 11.0);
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
        p.rect(g.x0 + 4.0, g.y0 + 2.0, g.x0 + 260.0, g.y0 + 2.0 + h, c.bg.opacity(0.92));
        for (k, l) in lines.iter().enumerate() {
            p.text(&super::clip(l, 40), g.x0 + 10.0, g.y0 + 12.0 + 15.0 * k as f32, Align::Left, c.fg, 11.0);
        }
    }
}

/// The circle's centre, its radius and its hole's (0 for a pie) inside `b`, and the legend's width.
fn pie_geo(b: Bounds<Pixels>, kind: ChartKind) -> (f32, f32, f32, f32, f32) {
    let (bx, by, bw, bh) = (f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height));
    let legend_w = 220.0f32.min(bw * 0.4);
    let radius = (((bw - legend_w) * 0.5).min(bh * 0.5) - 12.0).max(10.0);
    (bx + (bw - legend_w) * 0.5, by + bh * 0.5, radius, if kind == ChartKind::Donut { radius * 0.55 } else { 0.0 }, legend_w)
}

fn pie_hit(b: Bounds<Pixels>, data: &ChartData, kind: ChartKind, p: Point<Pixels>) -> Option<usize> {
    let series = data.series.first()?;
    let total: f64 = series.values.iter().filter(|v| v.is_finite() && **v > 0.0).sum();
    if total <= 0.0 {
        return None;
    }
    let (cx0, cy0, radius, inner, _) = pie_geo(b, kind);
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
fn paint_pie(p: &mut impl Painter, b: Bounds<Pixels>, data: &ChartData, spec: &ChartSpec, hover: Option<Point<Pixels>>, c: Colors) {
    let Some(series) = data.series.first() else { return };
    let total: f64 = series.values.iter().filter(|v| v.is_finite() && **v > 0.0).sum();
    let (cx0, cy0, radius, inner, legend_w) = pie_geo(b, spec.kind);
    if total <= 0.0 {
        p.text("No positive values to draw.", cx0, cy0, Align::Center, c.muted, 13.0);
        return;
    }
    let hovered = hover.and_then(|h| pie_hit(b, data, spec.kind, h));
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
        if inner <= 0.0 {
            pts.push(point(px(cx0), px(cy0)));
        }
        for k in (0..=steps).rev().filter(|_| inner > 0.0) {
            let a = angle + sweep * k as f32 / steps as f32;
            pts.push(point(px(cx0 + inner * a.cos()), px(cy0 + inner * a.sin())));
        }
        let color = if hovered == Some(i) { c.series(i).opacity(0.8) } else { c.series(i) };
        p.polygon(&pts, color);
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
        p.rect(x0, y - 5.0, x0 + 10.0, y + 5.0, c.series(i));
        let label = format!("{}  {} ({:.1}%)", super::clip(&data.x_label(i), 18), chart::fmt_num(v), v / total * 100.0);
        p.text(&label, x0 + 16.0, y, Align::Left, if hovered == Some(i) { c.fg } else { c.muted }, 11.5);
        y += 16.0;
        shown = i + 1;
    }
    if n > shown {
        p.text(&format!("… {} more (use Top)", n - shown), x0, y, Align::Left, c.muted, 11.0);
    }
    if let Some(h) = hovered {
        let v = series.values[h];
        let (name, value) = (super::clip(&data.x_label(h), 24), format!("{} ({:.1}%)", chart::fmt_num(v), v / total * 100.0));
        if inner > 0.0 {
            p.text(&name, cx0, cy0 - 8.0, Align::Center, c.fg, 12.0);
            p.text(&value, cx0, cy0 + 8.0, Align::Center, c.muted, 11.5);
        } else {
            // over the sectors, so on a background of its own
            p.rect(cx0 - 80.0, cy0 - 20.0, cx0 + 80.0, cy0 + 20.0, c.bg.opacity(0.92));
            p.text(&name, cx0, cy0 - 8.0, Align::Center, c.fg, 12.0);
            p.text(&value, cx0, cy0 + 8.0, Align::Center, c.muted, 11.5);
        }
    } else if inner >= 30.0 && matches!(spec.agg, Agg::Sum | Agg::Count | Agg::None) {
        // a total of averages or of minimums would mean nothing
        p.text(&chart::fmt_num(total), cx0, cy0 - 8.0, Align::Center, c.fg, 15.0);
        p.text("total", cx0, cy0 + 10.0, Align::Center, c.muted, 11.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cobalt_results::chart::Series;

    fn data(n: usize, series: usize) -> ChartData {
        ChartData {
            x_kind: XKind::Category,
            x_name: "region".into(),
            x_values: Vec::new(),
            x_labels: (0..n).map(|i| format!("r{i} & <co>")).collect(),
            series: (0..series).map(|s| Series { name: format!("s{s}"), values: (0..n).map(|i| (i + s + 1) as f64).collect() }).collect(),
            rows: (0..n).map(|i| vec![i as u32]).collect(),
            total_rows: n,
            distinct_x: n,
            has_other: false,
            bin_edges: Vec::new(),
            bins_auto: false, more_series: 0,
            generation: 1,
            error: None,
        }
    }

    fn colors() -> Colors {
        Colors { fg: hsla(0., 0., 0.1, 1.), muted: hsla(0., 0., 0.45, 1.), grid: hsla(0., 0., 0.8, 0.6), bg: hsla(0., 0., 1., 1.), series: [0x4C78A8; 8] }
    }

    fn renders(svg: &str) {
        let (png, (w, h)) = render_png(svg, IMAGE_SCALE).expect("resvg renders the chart");
        assert_eq!((w, h), (1200, 640));
        assert!(png.starts_with(b"\x89PNG") && png.len() > 1000, "a non-empty PNG");
    }

    #[::core::prelude::v1::test]
    fn bar_chart_svg_renders_to_png() {
        let spec = ChartSpec { kind: ChartKind::Bar, y: vec!["s0".into(), "s1".into()], agg: Agg::Sum, ..Default::default() };
        let svg = chart_svg(&data(8, 2), &spec, None, 600., 320., colors());
        assert!(svg.contains("<rect") && svg.contains("&amp; &lt;co&gt;"));
        renders(&svg);
        // a zoom window clips the bars to the plot
        let zoomed = chart_svg(&data(8, 2), &spec, Some(Win { lo: 1.5, hi: 4.5, vmin: 0., vmax: 6. }), 600., 320., colors());
        assert!(zoomed.contains("clipPath"));
        renders(&zoomed);
    }

    #[::core::prelude::v1::test]
    fn pie_and_donut_svg_render_to_png() {
        let b = Bounds::new(point(px(0.), px(0.)), size(px(600.), px(320.)));
        let d = data(5, 1);
        let (cx0, cy0, ..) = pie_geo(b, ChartKind::Pie);
        let near = point(px(cx0 + 2.0), px(cy0 - 10.0));
        let svg = |kind, agg| chart_svg(&d, &ChartSpec { kind, agg, ..Default::default() }, None, 600., 320., colors());
        let pie = svg(ChartKind::Pie, Agg::Sum);
        assert_eq!(pie.matches("<polygon").count(), 5);
        assert!(!pie.contains(">total<"));
        assert_eq!(pie_hit(b, &d, ChartKind::Pie, near), Some(0), "solid to the middle");
        renders(&pie);
        let donut = svg(ChartKind::Donut, Agg::Sum);
        assert_eq!(donut.matches("<polygon").count(), 5);
        assert!(donut.contains(">total<") && donut.contains(">15<"), "the total is in the hole");
        assert_eq!(pie_hit(b, &d, ChartKind::Donut, near), None, "a hole in the middle");
        renders(&donut);
        assert!(!svg(ChartKind::Donut, Agg::Avg).contains(">total<"), "averages don't add up");
    }

    #[::core::prelude::v1::test]
    fn zoom_and_pan_keep_the_point_under_the_pointer() {
        let d = data(10, 1);
        let spec = ChartSpec { kind: ChartKind::Bar, ..Default::default() };
        let b = Bounds::new(point(px(0.), px(0.)), size(px(800.), px(400.)));
        let g = Geo::new(b, &d, &spec, None);
        let at = point(px(300.), px(200.));
        let z = Geo::new(b, &d, &spec, Some(g.zoomed(at, 0.5)));
        assert!((z.x_at(at) - g.x_at(at)).abs() < 1e-6 && (z.val_at(at) - g.val_at(at)).abs() < 1e-6);
        assert!((z.hi - z.lo - (g.hi - g.lo) * 0.5).abs() < 1e-9);
        let moved = Geo::new(b, &d, &spec, Some(g.panned(at, point(px(350.), px(200.)))));
        assert!((moved.x_at(point(px(350.), px(200.))) - g.x_at(at)).abs() < 1e-6);
    }
}
