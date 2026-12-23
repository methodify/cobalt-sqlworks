//! What a result set shows instead of the grid: Explore's matrix, a pivot, a graph or a chart (Slate 6
//! step D; ported from `cobalt-app/src/ui/results/{chart,matrix,pivotview}.rs`).

use crate::app::CobaltView;
use crate::grid::results::{self, chart, matrix, view, view_fmt, view_mut};
use crate::kit::ph;
use cobalt_core::chart::Agg;
use cobalt_results::CellFormatter;
use cobalt_workbench::state::{ResultSetView, Selection};
use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Sizable as _};
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;
use std::sync::Arc;

/// Widget state kept between frames.
#[derive(Default)]
pub struct State {
    pub(crate) charts: chart::Charts,
    /// The graphs' zoom, pan and selection, by tab and set.
    /// The maps' zoom, position and selection, by tab and set.
    pub(crate) maps: std::collections::HashMap<(cobalt_core::TabId, usize), crate::map::Shared>,
    pub(crate) graphs: std::collections::HashMap<(cobalt_core::TabId, usize), std::rc::Rc<std::cell::RefCell<crate::graph::State>>>,
}

/// The view for set `set` of tab `idx` when it is not the plain grid; `None` shows the grid.
pub fn render(v: &mut CobaltView, idx: usize, set: usize, window: &mut Window, cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    let tab = v.wb.state.tabs.get(idx)?;
    let vw = view(v, idx, set)?;
    // Explore's matrix sits on the first set, unless a chart was asked for
    if set == 0 && vw.chart.is_none() && vw.graph.is_none() && vw.map.is_none() {
        if let Some(pt) = tab.explore.as_deref().filter(|e| e.matrix).and_then(|e| e.pivot.clone()) {
            return Some(matrix::render(SharedString::from(format!("explore-matrix-{}", tab.id)), pt, "explore matrix", cx));
        }
    }
    if vw.pivot.is_some() && vw.chart.is_none() {
        return pivot(v, idx, set, cx);
    }
    if vw.graph.is_some() && vw.chart.is_none() && v.wb.settings.features.result_graph {
        return graph(v, idx, set, cx);
    }
    if vw.map.is_some() && vw.chart.is_none() && v.wb.settings.features.result_map {
        return map(v, idx, set, cx);
    }
    if vw.chart.is_some() {
        return chart::render(v, idx, set, window, cx);
    }
    None
}

/// Rebuild the pivot's matrix when its fields or the rows changed.
// TODO(shared): the egui `pivotview::ensure`; belongs beside `default_pivot` in the workbench.
fn ensure(view: &mut ResultSetView, fmt: &CellFormatter) {
    let gen = view.rs.generation() ^ fmt.generation().rotate_left(32);
    let Some(p) = view.pivot.as_mut() else { return };
    let key = (p.rows.clone(), p.cols.clone(), p.values.clone(), p.agg, gen);
    if p.built_for.as_ref() == Some(&key) {
        return;
    }
    let rows: Vec<&str> = p.rows.iter().map(String::as_str).collect();
    let cols: Vec<&str> = p.cols.iter().map(String::as_str).collect();
    let values: Vec<&str> = p.values.iter().map(String::as_str).collect();
    p.table = cobalt_results::pivot::pivot_spec_by_name(&view.rs, &rows, &cols, &values, &[], &[]).map(|mut spec| {
        spec.agg = Some(p.agg);
        Arc::new(cobalt_results::pivot::pivot(&view.rs, &spec, fmt))
    });
    p.built_for = Some(key);
}

/// The graph with its strip: the two columns, what is shown, and the zoom.
fn graph(v: &mut CobaltView, idx: usize, set: usize, cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    use cobalt_results::graph::{leading_to, of_result, MAX_EDGES, MAX_NODES};
    let fmt = view_fmt(v, idx, set);
    let tab = v.wb.state.tabs[idx].id;
    let state = v.setviews_ui.graphs.entry((tab, set)).or_default().clone();
    let vw = view_mut(v, idx, set)?;
    let g = vw.graph.as_mut()?;
    // in a lineage report an edge means "uses", so selecting an item leaves what uses it
    let lineage = cobalt_workbench::studio::lineage_spec(&vw.rs) == Some(g.spec);
    let focus = {
        let mut s = state.borrow_mut();
        s.filters = lineage;
        let focus = s.selected.clone().filter(|_| lineage);
        if focus != g.focus {
            s.fit();
        }
        focus
    };
    let key = (g.spec, vw.rs.generation() ^ fmt.generation().rotate_left(32), focus.clone());
    if g.built_for.as_ref() != Some(&key) || g.data.is_none() {
        let part = focus.as_ref().and_then(|f| leading_to(&vw.rs, g.spec, &fmt, f));
        // a filter on the rows can take the item away
        g.focus = focus.filter(|_| part.is_some());
        if lineage && part.is_none() {
            state.borrow_mut().selected = None;
        }
        g.data = Some(Arc::new(part.unwrap_or_else(|| of_result(&vw.rs, g.spec, &fmt))));
        g.built_for = Some((key.0, key.1, g.focus.clone()));
    }
    let (spec, data) = (g.spec, g.data.clone()?);
    let names: Vec<String> = vw.rs.columns.iter().map(|c| c.name.clone()).collect();
    let theme = cx.theme().clone();
    let muted = |t: String| div().text_color(theme.muted_foreground).child(t);
    let plural = |n: usize, what: &str| format!("{} {what}{}", results::count(n as u64), if n == 1 { "" } else { "s" });
    let end = |from: bool, cx: &mut Context<CobaltView>| {
        let (label, picked) = if from { ("From", spec.from) } else { ("To", spec.to) };
        let options = names.iter().enumerate().map(|(i, n)| (n.clone(), i, i == picked)).collect();
        let state = state.clone();
        h_flex().gap_1().child(muted(label.to_string())).child(results::windows::choice(SharedString::from(format!("graph-{label}-{set}")), names[picked].clone(), format!("graph {}", label.to_lowercase()), options, move |v, i| {
            if let Some(g) = view_mut(v, idx, set).and_then(|vw| vw.graph.as_mut()) {
                *(if from { &mut g.spec.from } else { &mut g.spec.to }) = i;
            }
            state.borrow_mut().fit();
        }, cx))
    };
    let (from, to) = (end(true, cx), end(false, cx));
    let shown = format!("{} · {}", plural(data.nodes.len(), "node"), plural(data.edges.len(), "edge"));
    let picked = state.borrow().selected(&data).map(|n| {
        let (into, out) = data.degree(n);
        let name = results::clip(&crate::graph::node_name(&data, n), 60);
        if !lineage {
            return format!("{name}: {into} in, {out} out");
        }
        let itself = data.edges.iter().filter(|e| e.from == n && e.to == n).count();
        match (data.nodes.len() - 1, into - itself) {
            (0, _) => format!("{name}: no references to it found"),
            (all, direct) => format!("{name}: used by {}, {direct} directly", plural(all, "item")),
        }
    });
    let show_all = (lineage && picked.is_some()).then(|| {
        let state = state.clone();
        Button::new(("graph-show-all", set)).xsmall().outline().label("Show all").accessibility_label("graph show all").on_click(cx.listener(move |_, _, _, cx| {
            state.borrow_mut().selected = None;
            cx.notify();
        }))
    });
    let hint = (lineage && picked.is_none() && !data.nodes.is_empty()).then(|| muted("Select an item to see what uses it".into()));
    let zoom = |id: &'static str, glyph: &'static str, tip: &'static str, a11y: &'static str, factor: f32, cx: &mut Context<CobaltView>| {
        let state = state.clone();
        results::icon_button((id, set), glyph, tip, a11y).on_click(cx.listener(move |_, _, _, cx| {
            let mut s = state.borrow_mut();
            if factor > 0.0 { s.zoom_by(factor) } else { s.fit() }
            cx.notify();
        }))
    };
    let strip = h_flex()
        .flex_wrap()
        .gap_2()
        .px_2()
        .py_1()
        .text_xs()
        .bg(theme.sidebar)
        .border_b_1()
        .border_color(theme.border)
        .child(from)
        .child(to)
        .child(muted(shown.clone()).id(("graph-shown", set)).role(Role::Status).aria_label(format!("graph shows {shown}")).test_support())
        .children((data.left_out > 0).then(|| {
            let text = format!("{} left out: a graph shows up to {MAX_NODES} nodes and {} edges. Filter the result to see others.", plural(data.left_out, "row"), results::count(MAX_EDGES as u64));
            div().id(("graph-left-out", set)).role(Role::Status).aria_label(text.clone()).test_support().text_color(theme.warning).child(text)
        }))
        .children(picked.map(|t| div().id(("graph-selected", set)).role(Role::Status).aria_label(format!("graph selected {t}")).test_support().child(t)))
        .children(show_all)
        .children(hint)
        .child(div().flex_1())
        .child(zoom("graph-zoom-out", ph::MAGNIFYING_GLASS_MINUS, "Zoom out (Ctrl+wheel)", "graph zoom out", 1.0 / 1.2, cx))
        .child(zoom("graph-zoom-in", ph::MAGNIFYING_GLASS_PLUS, "Zoom in (Ctrl+wheel)", "graph zoom in", 1.2, cx))
        .child(zoom("graph-fit", ph::ARROWS_OUT_CARDINAL, "Zoom to fit", "graph zoom to fit", 0.0, cx))
        .child(results::icon_button(("graph-close", set), ph::X, "Back to the grid", "graph close").on_click(cx.listener(move |v, _, _, cx| {
            if let Some(vw) = view_mut(v, idx, set) {
                vw.graph = None;
            }
            v.setviews_ui.graphs.remove(&(tab, set));
            cx.notify();
        })));
    let body = if data.nodes.is_empty() {
        div().p_3().text_color(theme.muted_foreground).child("No rows with a value in these columns.").into_any_element()
    } else {
        crate::graph::canvas_of("result graph", &data, &state, cx)
    };
    Some(v_flex().size_full().min_w_0().child(strip).child(div().flex_1().min_h_0().child(body)).into_any_element())
}

/// The map with its strip: what it reads, what is shown, the place selected, and the zoom.
fn map(v: &mut CobaltView, idx: usize, set: usize, cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    use cobalt_results::geo::{coordinate_columns, of_result, shape_columns, MapSpec, MAX_POINTS, MAX_SHAPES};
    let fmt = view_fmt(v, idx, set);
    let tab = v.wb.state.tabs[idx].id;
    let state = v.setviews_ui.maps.entry((tab, set)).or_default().clone();
    let vw = view_mut(v, idx, set)?;
    let m = vw.map.as_mut()?;
    let key = (m.spec, m.earth, vw.rs.generation());
    if m.built_for != Some(key) || m.data.is_none() {
        // another order or filter moves the rows, so the row selected is another place
        if m.built_for.is_some() {
            state.borrow_mut().selected = None;
        }
        m.data = Some(Arc::new(of_result(&vw.rs, m.spec, Some(m.earth))));
        m.built_for = Some(key);
    }
    let (spec, earth, data) = (m.spec, m.earth, m.data.clone()?);
    let names: Vec<String> = vw.rs.columns.iter().map(|c| c.name.clone()).collect();
    let theme = cx.theme().clone();
    let plural = |n: usize, what: &str| format!("{} {what}{}", results::count(n as u64), if n == 1 { "" } else { "s" });
    let pick = |label: &'static str, picked: usize, columns: Vec<usize>, with: fn(MapSpec, usize) -> MapSpec, cx: &mut Context<CobaltView>| {
        let options = columns.into_iter().map(|i| (names[i].clone(), i, i == picked)).collect();
        let state = state.clone();
        h_flex().gap_1().child(div().text_color(theme.muted_foreground).child(label)).child(results::windows::choice(SharedString::from(format!("map-{label}-{set}")), names[picked].clone(), format!("map {}", label.to_lowercase()), options, move |v, i| {
            if let Some(m) = view_mut(v, idx, set).and_then(|vw| vw.map.as_mut()) {
                m.spec = with(m.spec, i);
            }
            state.borrow_mut().fit();
        }, cx))
    };
    let columns: Vec<AnyElement> = match spec {
        MapSpec::LatLon { lat, lon } => vec![
            pick("Latitude", lat, coordinate_columns(&vw.rs), |s, lat| if let MapSpec::LatLon { lon, .. } = s { MapSpec::LatLon { lat, lon } } else { s }, cx).into_any_element(),
            pick("Longitude", lon, coordinate_columns(&vw.rs), |s, lon| if let MapSpec::LatLon { lat, .. } = s { MapSpec::LatLon { lat, lon } } else { s }, cx).into_any_element(),
        ],
        MapSpec::Shape { col } => {
            let outlines = gpui_kit::component::checkbox::Checkbox::new(("map-outlines", set)).label("World outlines").aria_label("map world outlines").checked(earth).tooltip("The coordinates are longitudes and latitudes. Clear it for a floor plan or another drawing.").on_click(cx.listener(move |v, on: &bool, _, cx| {
                if let Some(m) = view_mut(v, idx, set).and_then(|vw| vw.map.as_mut()) {
                    m.earth = *on;
                }
                if let Some(s) = v.setviews_ui.maps.get(&(tab, set)) {
                    s.borrow_mut().fit();
                }
                cx.notify();
            }));
            vec![pick("Shapes", col, shape_columns(&vw.rs), |_, col| MapSpec::Shape { col }, cx).into_any_element(), outlines.into_any_element()]
        }
    };
    let mut shown = plural(data.shapes.len(), "place");
    if data.empty > 0 {
        shown += &format!(" · {} without one", plural(data.empty, "row"));
    }
    let mut notes: Vec<String> = Vec::new();
    if data.unreadable > 0 {
        notes.push(format!("{} can't be read as a place", plural(data.unreadable, "row")));
    }
    if data.left_out > 0 {
        notes.push(format!("{} left out: a map shows up to {} rows and {} points. Filter the result to see others.", plural(data.left_out, "row"), results::count(MAX_SHAPES as u64), results::count(MAX_POINTS as u64)));
    }
    if earth && !data.earth && !data.shapes.is_empty() {
        notes.push("These coordinates aren't longitudes and latitudes, so there are no outlines".into());
    }
    // the place selected, by the first columns that aren't the place itself
    let picked = state.borrow().selected.map(|row| {
        let used = |c: usize| match spec {
            MapSpec::LatLon { lat, lon } => c == lat || c == lon,
            MapSpec::Shape { col } => c == col,
        };
        let about: Vec<String> = (0..names.len()).filter(|c| !used(*c)).take(3).map(|c| format!("{}: {}", names[c], results::clip(&vw.rs.cell_text(row, c, &fmt), 40))).collect();
        std::iter::once(format!("Row {}", results::count(row as u64 + 1))).chain(about).collect::<Vec<_>>().join(" · ")
    });
    let zoom = |id: &'static str, glyph: &'static str, tip: &'static str, a11y: &'static str, factor: f64, cx: &mut Context<CobaltView>| {
        let state = state.clone();
        results::icon_button((id, set), glyph, tip, a11y).on_click(cx.listener(move |_, _, _, cx| {
            let mut s = state.borrow_mut();
            if factor > 0.0 { s.zoom_by(factor) } else { s.fit() }
            cx.notify();
        }))
    };
    let status = |id: &'static str, label: String, text: String| div().id((id, set)).role(Role::Status).aria_label(label).test_support().child(text);
    let strip = h_flex()
        .flex_wrap()
        .gap_2()
        .px_2()
        .py_1()
        .text_xs()
        .bg(theme.sidebar)
        .border_b_1()
        .border_color(theme.border)
        .children(columns)
        .child(status("map-shown", format!("map shows {shown}"), shown).text_color(theme.muted_foreground))
        .children((!notes.is_empty()).then(|| {
            let text = notes.join(". ");
            status("map-notes", text.clone(), text).text_color(theme.warning)
        }))
        .children(picked.map(|t| status("map-selected", format!("map selected {t}"), t)))
        .child(div().flex_1())
        .child(zoom("map-zoom-out", ph::MAGNIFYING_GLASS_MINUS, "Zoom out (mouse wheel)", "map zoom out", 1.0 / 1.5, cx))
        .child(zoom("map-zoom-in", ph::MAGNIFYING_GLASS_PLUS, "Zoom in (mouse wheel)", "map zoom in", 1.5, cx))
        .child(zoom("map-fit", ph::ARROWS_OUT_CARDINAL, "Zoom to fit", "map zoom to fit", 0.0, cx))
        .child(results::icon_button(("map-close", set), ph::X, "Back to the grid", "map close").on_click(cx.listener(move |v, _, _, cx| {
            if let Some(vw) = view_mut(v, idx, set) {
                vw.map = None;
            }
            v.setviews_ui.maps.remove(&(tab, set));
            cx.notify();
        })));
    let body = if data.shapes.is_empty() {
        div().p_3().text_color(theme.muted_foreground).child("No rows with a place in these columns.").into_any_element()
    } else {
        // the grid has the row selected when you go back to it
        crate::map::canvas_of(&data, &state, move |v, row| {
            if let Some(vw) = view_mut(v, idx, set) {
                vw.grid.selection = Selection::Rows { r0: row, r1: row };
                vw.grid.anchor = Some((row, 0));
                vw.grid.scroll_to = Some((row, 0));
            }
        }, cx)
    };
    Some(v_flex().size_full().min_w_0().child(strip).child(div().flex_1().min_h_0().child(body)).into_any_element())
}

#[derive(Clone, Copy)]
enum Well {
    Rows,
    Cols,
    Values,
}

impl Well {
    fn key(self) -> &'static str {
        match self {
            Well::Rows => "rows",
            Well::Cols => "cols",
            Well::Values => "values",
        }
    }
}

fn well_list(v: &mut CobaltView, idx: usize, set: usize, w: Well) -> Option<&mut Vec<String>> {
    let p = view_mut(v, idx, set)?.pivot.as_mut()?;
    Some(match w {
        Well::Rows => &mut p.rows,
        Well::Cols => &mut p.cols,
        Well::Values => &mut p.values,
    })
}

fn pivot(v: &mut CobaltView, idx: usize, set: usize, cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    let fmt = view_fmt(v, idx, set);
    ensure(view_mut(v, idx, set)?, &fmt);
    let theme = cx.theme().clone();
    let tab = v.wb.state.tabs[idx].id;
    let vw = view(v, idx, set)?;
    let columns: Vec<(String, bool)> = vw.rs.columns.iter().map(|c| (c.name.clone(), cobalt_results::chart::is_numeric(&c.sql_type))).collect();
    let p = vw.pivot.as_ref()?;
    let host = cx.weak_entity();
    let well = |label: &str, w: Well, list: &[String], numeric_only: bool| {
        let text = if list.is_empty() { "none".to_string() } else { list.join(", ") };
        let picked: Vec<String> = list.to_vec();
        let columns = columns.clone();
        let host = host.clone();
        h_flex().gap_1().child(div().text_color(theme.muted_foreground).child(label.to_string())).child(Button::new(SharedString::from(format!("pivot-{}-{set}", w.key()))).xsmall().outline().label(text).accessibility_label(format!("pivot {}", w.key())).on_click(crate::kit::invoke_opens).dropdown_menu(move |mut menu, _, _| {
            for (name, numeric) in &columns {
                if numeric_only && !numeric {
                    continue;
                }
                let on = picked.iter().any(|x| x == name);
                let (host, name) = (host.clone(), name.clone());
                menu = menu.item(PopupMenuItem::new(name.clone()).checked(on).accessibility_label(format!("pivot {} {name}", w.key())).on_click(move |_, _, cx| {
                    let name = name.clone();
                    let _ = host.update(cx, |v, cx| {
                        if let Some(l) = well_list(v, idx, set, w) {
                            if l.contains(&name) {
                                l.retain(|x| *x != name);
                            } else {
                                l.push(name);
                            }
                        }
                        cx.notify();
                    });
                }));
            }
            menu.scrollable(true).max_h(px(360.))
        }))
    };
    // count works on any column; the other aggregates want numbers
    let numeric_only = !matches!(p.agg, Agg::Count | Agg::CountDistinct);
    let agg_opts: Vec<(String, Agg, bool)> = Agg::ALL.into_iter().filter(|a| *a != Agg::None).map(|a| (a.label().to_string(), a, a == p.agg)).collect();
    let note = p.table.as_ref().map(|t| format!("{} rows in{}", results::count(t.rows_in as u64), if t.truncated { " · truncated" } else { "" }));
    let strip = h_flex()
        .flex_wrap()
        .gap_2()
        .px_2()
        .py_1()
        .text_xs()
        .bg(theme.sidebar)
        .border_b_1()
        .border_color(theme.border)
        .child(well("Rows", Well::Rows, &p.rows, false))
        .child(well("Columns", Well::Cols, &p.cols, false))
        .child(well("Values", Well::Values, &p.values, numeric_only))
        .child(results::windows::choice(("pivot-agg", set), p.agg.label(), "pivot agg", agg_opts, move |v, a| {
            if let Some(p) = view_mut(v, idx, set).and_then(|vw| vw.pivot.as_mut()) {
                p.agg = a;
            }
        }, cx))
        .children(note.map(|n| div().text_color(theme.muted_foreground).child(n)))
        .child(div().flex_1())
        .child(results::icon_button(("pivot-close", set), ph::X, "Back to the grid", "pivot close").on_click(cx.listener(move |v, _, _, cx| {
            if let Some(vw) = view_mut(v, idx, set) {
                vw.pivot = None;
            }
            cx.notify();
        })));
    let body: AnyElement = if p.values.is_empty() {
        div().p_3().text_color(theme.muted_foreground).child("Pick a value column above (and rows, columns or both).").into_any_element()
    } else if let Some(t) = p.table.clone() {
        matrix::render(SharedString::from(format!("pivot-matrix-{tab}-{set}")), t, "pivot matrix", cx)
    } else {
        div().p_3().text_color(theme.warning).child("A field isn't a column of this result.").into_any_element()
    };
    Some(v_flex().size_full().child(strip).child(div().flex_1().min_h_0().child(body)).into_any_element())
}
