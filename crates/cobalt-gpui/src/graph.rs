//! Nodes and edges on a canvas that zooms and pans, for anything laid out as a
//! [`cobalt_results::graph::Graph`]. Select a node to see what it touches.
//!
//! The canvas keeps its own state in a [`Shared`] that the caller holds, so a caller needs only a
//! graph and somewhere to keep the state. The nodes are elements, so each has a name for UI
//! Automation; the edges are painted.

use crate::app::CobaltView;
use crate::grid::results::chart::{GpuiPainter, Painter};
use cobalt_results::graph::{Graph, NODE_W};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{v_flex, ActiveTheme as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

type Cx<'a> = Context<'a, CobaltView>;
type Shared = Rc<RefCell<State>>;

const MIN_ZOOM: f32 = 0.05;
const MAX_ZOOM: f32 = 4.0;
/// Below this the nodes are too small for text.
const TEXT_ZOOM: f32 = 0.35;
const MARGIN: f32 = 16.0;

/// A canvas's zoom, pan and selection.
#[derive(Default)]
pub(crate) struct State {
    /// 0 = fit before the next drawing.
    zoom: f32,
    pan: (f32, f32),
    /// The user zoomed or panned, so a new size or more rows no longer fit the graph again.
    moved: bool,
    pub(crate) selected: Option<cobalt_results::graph::Key>,
    /// The caller filters the graph by the selection, so nothing in it is dimmed.
    pub(crate) filters: bool,
    bounds: Option<Bounds<Pixels>>,
    /// The canvas's and the graph's size the fit was for.
    fitted: Option<(Size<Pixels>, (f32, f32))>,
    press: Option<Press>,
}

struct Press {
    start: Point<Pixels>,
    last: Point<Pixels>,
    dragged: bool,
}

impl State {
    /// The selected node, if this graph has it.
    pub(crate) fn selected(&self, g: &Graph) -> Option<usize> {
        let (label, kind) = self.selected.as_ref()?;
        g.nodes.iter().position(|n| n.label == *label && n.kind == *kind)
    }

    /// Show the whole graph.
    pub(crate) fn fit(&mut self) {
        self.moved = false;
        self.zoom = 0.0;
    }

    /// Zoom about the middle.
    pub(crate) fn zoom_by(&mut self, factor: f32) {
        if let Some(b) = self.bounds {
            self.zoom_about(factor, b.center());
        }
    }

    /// Zoom, keeping what is under `p` (window coordinates) in place.
    fn zoom_about(&mut self, factor: f32, p: Point<Pixels>) {
        let Some(b) = self.bounds.filter(|_| self.zoom > 0.0) else { return };
        let z = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        let (x, y) = (f32::from(p.x - b.origin.x), f32::from(p.y - b.origin.y));
        self.pan = (x - (x - self.pan.0) / self.zoom * z, y - (y - self.pan.1) / self.zoom * z);
        self.zoom = z;
        self.moved = true;
    }

    /// Settle the zoom and pan before drawing.
    fn place(&mut self, g: &Graph) {
        let Some(b) = self.bounds else { return };
        let now = Some((b.size, g.size));
        if self.zoom > 0.0 && (self.moved || self.fitted == now) {
            return;
        }
        let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
        self.zoom = ((w - MARGIN * 2.0) / g.size.0.max(1.0)).min((h - MARGIN * 2.0) / g.size.1.max(1.0)).clamp(MIN_ZOOM, 1.0);
        self.pan = ((w - g.size.0 * self.zoom) / 2.0, (h - g.size.1 * self.zoom) / 2.0);
        self.fitted = now;
    }

    /// The end of a click: whether it was one, and not a drag.
    fn clicked(&mut self) -> bool {
        !self.press.take().is_some_and(|p| p.dragged)
    }
}

/// `name` and `kind` on one line.
pub(crate) fn node_name(g: &Graph, n: usize) -> String {
    let node = &g.nodes[n];
    match &node.kind {
        Some(k) => format!("{} ({k})", node.label),
        None => node.label.clone(),
    }
}

/// The graph, filling its parent. `id` names the canvas ("result graph").
pub(crate) fn canvas_of(id: &'static str, g: &Arc<Graph>, state: &Shared, cx: &mut Cx) -> AnyElement {
    let theme = cx.theme().clone();
    state.borrow_mut().place(g);
    let (z, pan, selected, size) = {
        let s = state.borrow();
        (s.zoom, s.pan, s.selected(g), s.bounds.map(|b| (f32::from(b.size.width), f32::from(b.size.height))))
    };

    let dim = selected.filter(|_| !state.borrow().filters);
    // the edges, and where the canvas is (the first frame has to draw again once it knows)
    let edges = {
        let (g, state, host) = (g.clone(), state.clone(), cx.weak_entity());
        let colors = [theme.muted_foreground.opacity(if dim.is_some() { 0.2 } else { 0.6 }), theme.primary];
        canvas(
            |_, _, _| (),
            move |b, _, window, cx| {
                if state.borrow_mut().bounds.replace(b).map(|old| old.size) != Some(b.size) {
                    let host = host.clone();
                    window.defer(cx, move |_, cx| {
                        let _ = host.update(cx, |_, cx| cx.notify());
                    });
                }
                if z > 0.0 {
                    let origin = (f32::from(b.origin.x) + pan.0, f32::from(b.origin.y) + pan.1);
                    let mut p = GpuiPainter { window, cx, mask: Some(ContentMask { bounds: b }) };
                    paint_edges(&mut p, b, &g, origin, z, selected, colors);
                }
            },
        )
        .absolute()
        .size_full()
    };

    let mut near = vec![dim.is_none(); g.nodes.len()];
    if let Some(s) = dim {
        near[s] = true;
        for e in g.edges.iter().filter(|e| e.from == s || e.to == s) {
            near[e.from] = true;
            near[e.to] = true;
        }
    }
    let mut nodes: Vec<AnyElement> = Vec::new();
    if let Some((w, h)) = size.filter(|_| z > 0.0) {
        for (n, node) in g.nodes.iter().enumerate() {
            let (x, y) = (pan.0 + node.x * z, pan.1 + node.y * z);
            if x > w || y > h || x + NODE_W * z < 0.0 || y + g.node_h * z < 0.0 {
                continue;
            }
            let on = selected == Some(n);
            let fs = 12.0 * z;
            let line = || div().w_full().whitespace_nowrap().text_ellipsis();
            let (tip, state) = (g.clone(), state.clone());
            let key = (node.label.clone(), node.kind.clone());
            nodes.push(
                v_flex()
                    .id((id, n))
                    .role(Role::TreeItem)
                    .aria_label(format!("graph node {}", node_name(g, n)))
                    .aria_selected(on)
                    .test_support()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(NODE_W * z))
                    .h(px(g.node_h * z))
                    .px(px(8. * z))
                    .justify_center()
                    .overflow_hidden()
                    .rounded(px(6. * z))
                    .bg(theme.secondary)
                    .border_color(if on || (dim.is_some() && near[n]) { theme.primary } else { theme.border })
                    .map(|d| if on { d.border_2() } else { d.border_1() })
                    .when(!near[n], |d| d.opacity(0.4))
                    .text_size(px(fs))
                    .line_height(px(fs * 1.4))
                    .when(z >= TEXT_ZOOM, |d| {
                        d.child(line().child(node.label.clone())).children(node.kind.clone().map(|k| line().text_size(px(10. * z)).text_color(theme.muted_foreground).child(k)))
                    })
                    .tooltip(move |w, cx| {
                        let (into, out) = tip.degree(n);
                        Tooltip::new(format!("{}\n{into} in, {out} out", node_name(&tip, n))).build(w, cx)
                    })
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.stop_propagation();
                        let mut s = state.borrow_mut();
                        if s.clicked() {
                            s.selected = if s.selected.as_ref() == Some(&key) { None } else { Some(key.clone()) };
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
    }
    let (down, drag, click, scroll) = (state.clone(), state.clone(), state.clone(), state.clone());
    div()
        .id(id)
        .role(Role::Tree)
        .aria_label(id)
        .relative()
        .size_full()
        .overflow_hidden()
        .bg(theme.background)
        .child(edges)
        .children(nodes)
        .on_mouse_down(MouseButton::Left, move |e: &MouseDownEvent, _, _| {
            down.borrow_mut().press = Some(Press { start: e.position, last: e.position, dragged: false });
        })
        .on_mouse_move(cx.listener(move |_, e: &MouseMoveEvent, _, cx| {
            let mut s = drag.borrow_mut();
            if e.pressed_button != Some(MouseButton::Left) {
                s.press = None;
                return;
            }
            let Some(p) = s.press.as_mut() else { return };
            let far = e.position - p.start;
            p.dragged |= f32::from(far.x).abs() + f32::from(far.y).abs() > 4.0;
            if p.dragged {
                let d = e.position - p.last;
                p.last = e.position;
                s.pan = (s.pan.0 + f32::from(d.x), s.pan.1 + f32::from(d.y));
                s.moved = true;
                cx.notify();
            }
        }))
        // a click beside the nodes clears the selection
        .on_click(cx.listener(move |_, _, _, cx| {
            let mut s = click.borrow_mut();
            if s.clicked() {
                s.selected = None;
            }
            cx.notify();
        }))
        .on_scroll(cx.listener(move |_, e: &ScrollEvent, _, cx| {
            let d = e.delta.pixel_delta(px(20.));
            let (x, y) = (f32::from(d.x), f32::from(d.y));
            let mut s = scroll.borrow_mut();
            if e.modifiers.control || e.modifiers.platform {
                s.zoom_about((y * 0.0025).exp().clamp(0.5, 2.0), e.position);
            } else {
                // Shift turns a plain wheel sideways
                let (x, y) = if e.modifiers.shift && x == 0.0 { (y, 0.0) } else { (x, y) };
                s.pan = (s.pan.0 + x, s.pan.1 + y);
                s.moved = true;
            }
            cx.stop_propagation();
            cx.notify();
        }))
        .into_any_element()
}

/// The edges as curves with an arrowhead at the target; the selected node's last, on top.
fn paint_edges(p: &mut impl Painter, b: Bounds<Pixels>, g: &Graph, origin: (f32, f32), z: f32, selected: Option<usize>, [line, strong]: [Hsla; 2]) {
    let (left, top, right, bottom) = (f32::from(b.left()), f32::from(b.top()), f32::from(b.right()), f32::from(b.bottom()));
    let k = z.clamp(0.4, 1.5);
    let head = 6.0 * k;
    let touches = |e: &cobalt_results::graph::Edge| selected.is_some_and(|s| e.from == s || e.to == s);
    for e in g.edges.iter().filter(|e| !touches(e)).chain(g.edges.iter().filter(|e| touches(e))) {
        let on = touches(e);
        let color = if on { strong } else { line };
        let width = (1.0 + (e.rows as f32).log10()).min(5.0) * k + if on { 0.8 } else { 0.0 };
        let mut pts: Vec<(f32, f32)> = Vec::new();
        if e.path.is_empty() {
            // to itself: a loop on the node's top edge
            let n = &g.nodes[e.from];
            let (cx, cy, r) = (origin.0 + (n.x + NODE_W - 22.0) * z, origin.1 + n.y * z, 9.0 * z);
            pts.extend((0..=12).map(|i| std::f32::consts::PI * (1.0 - i as f32 / 12.0)).map(|a| (cx + r * a.cos(), cy - r * 1.2 * a.sin())));
        } else {
            let at: Vec<(f32, f32)> = e.path.iter().map(|q| (origin.0 + q.0 * z, origin.1 + q.1 * z)).collect();
            pts.push(at[0]);
            for w in at.windows(2) {
                let (a, c) = (w[0], w[1]);
                if (a.1 - c.1).abs() > 0.5 {
                    // level at both ends
                    pts.extend((1..12).map(|i| i as f32 / 12.0).map(|t| (a.0 + (c.0 - a.0) * (1.5 * t * (1.0 - t) + t * t * t), a.1 + (c.1 - a.1) * t * t * (3.0 - 2.0 * t))));
                }
                pts.push(c);
            }
        }
        let (x0, x1) = pts.iter().fold((f32::MAX, f32::MIN), |(l, h), q| (l.min(q.0), h.max(q.0)));
        let (y0, y1) = pts.iter().fold((f32::MAX, f32::MIN), |(l, h), q| (l.min(q.1), h.max(q.1)));
        if x0 > right || x1 < left || y0 > bottom || y1 < top {
            continue;
        }
        // the head points the way the last piece goes; the line stops at its base
        let (tip, before) = (pts[pts.len() - 1], pts[pts.len() - 2]);
        let (dx, dy) = (tip.0 - before.0, tip.1 - before.1);
        let len = (dx * dx + dy * dy).sqrt().max(0.01);
        let (dx, dy) = if e.path.is_empty() { (0.0, 1.0) } else { (dx / len, dy / len) };
        let last = pts.len() - 1;
        if !e.path.is_empty() && len > head {
            pts[last] = (tip.0 - dx * head, tip.1 - dy * head);
        }
        let pt = |x: f32, y: f32| point(px(x), px(y));
        p.line(&pts.iter().map(|q| pt(q.0, q.1)).collect::<Vec<_>>(), width, color);
        let half = head * 0.5 + width / 2.0;
        p.polygon(&[pt(tip.0, tip.1), pt(tip.0 - dx * head - dy * half, tip.1 - dy * head + dx * half), pt(tip.0 - dx * head + dy * half, tip.1 - dy * head - dx * half)], color);
    }
}
