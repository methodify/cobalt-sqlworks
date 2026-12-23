//! The map of a result: its places ([`cobalt_results::geo`]) over outlines of the world, on a
//! canvas that zooms and pans. The outlines are in the app (`assets/world.bin`, Natural Earth's
//! 1:50m land and borders, public domain), so a map asks the network for nothing.

use crate::app::CobaltView;
use crate::grid::results::chart::{GpuiPainter, Painter};
use cobalt_results::geo::{clip_area, clip_line, mercator, MapData, P};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

type Cx<'a> = Context<'a, CobaltView>;
pub(crate) type Shared = Rc<RefCell<State>>;

const MARGIN: f64 = 24.0;
/// The most a fit zooms in on the earth: about a hundredth of the way around it across the canvas,
/// which is as near as the outlines still say where you are.
const MIN_SPAN: f64 = 0.01;
const POINT: f32 = 4.0;

/// A canvas's zoom, position and selection.
#[derive(Default)]
pub(crate) struct State {
    /// Pixels for one unit; 0 = fit before the next drawing.
    scale: f64,
    /// What is in the middle.
    centre: P,
    /// The user zoomed or panned, so a new size or more rows no longer fit the map again.
    moved: bool,
    /// The row (in the view) of the place clicked last.
    pub(crate) selected: Option<usize>,
    bounds: Option<Bounds<Pixels>>,
    /// The canvas's size and the places' bounds the fit was for.
    fitted: Option<(Size<Pixels>, (f64, f64, f64, f64))>,
    press: Option<(Point<Pixels>, Point<Pixels>, bool)>,
}

impl State {
    pub(crate) fn fit(&mut self) {
        self.moved = false;
        self.scale = 0.0;
    }

    /// Zoom about the middle.
    pub(crate) fn zoom_by(&mut self, factor: f64) {
        if let Some(b) = self.bounds {
            self.zoom_about(factor, b.center());
        }
    }

    /// Zoom, keeping what is under `p` (window coordinates) in place.
    fn zoom_about(&mut self, factor: f64, p: Point<Pixels>) {
        let Some(fit) = self.fit_scale().filter(|_| self.scale > 0.0) else { return };
        let Some(at) = self.place(p) else { return };
        // out until the places (or the earth) are small, in until they fill the canvas many times
        self.scale = (self.scale * factor).clamp((fit / 20.0).min(200.0), fit * 100_000.0);
        let now = self.place(p).unwrap_or(at);
        self.centre = (self.centre.0 + at.0 - now.0, self.centre.1 + at.1 - now.1);
        self.moved = true;
    }

    fn fit_scale(&self) -> Option<f64> {
        let (size, (l, t, r, b)) = self.fitted?;
        let (w, h) = (f64::from(f32::from(size.width)), f64::from(f32::from(size.height)));
        Some(((w - MARGIN * 2.0).max(20.0) / (r - l)).min((h - MARGIN * 2.0).max(20.0) / (b - t)))
    }

    /// Settle the zoom and position before drawing.
    fn settle(&mut self, d: &MapData) {
        let (Some(b), Some((l, t, r, bottom))) = (self.bounds, d.bounds()) else { return };
        // one place, or several in a row, still get some room
        let least = if d.earth { MIN_SPAN } else { ((r - l).max(bottom - t) * 0.01).max(1.0) };
        let (cx, cy) = ((l + r) / 2.0, (t + bottom) / 2.0);
        let (w, h) = (((r - l) / 2.0).max(least / 2.0), ((bottom - t) / 2.0).max(least / 2.0));
        let now = Some((b.size, (cx - w, cy - h, cx + w, cy + h)));
        if self.scale > 0.0 && (self.moved || self.fitted == now) {
            return;
        }
        self.fitted = now;
        self.centre = (cx, cy);
        self.scale = self.fit_scale().unwrap_or(1.0);
    }

    /// The place at a window position.
    fn place(&self, p: Point<Pixels>) -> Option<P> {
        let c = self.bounds?.center();
        (self.scale > 0.0).then(|| (self.centre.0 + f64::from(f32::from(p.x - c.x)) / self.scale, self.centre.1 + f64::from(f32::from(p.y - c.y)) / self.scale))
    }
}

/// One outline of `assets/world.bin`, projected.
struct Outline {
    kind: u8,
    points: Vec<P>,
    /// Left, top, right, bottom.
    bounds: (f64, f64, f64, f64),
}

const LAND: u8 = 0;
const HOLE: u8 = 1;
const BORDER: u8 = 2;

fn read_world(mut b: &[u8]) -> Vec<Outline> {
    let mut out = Vec::new();
    while b.len() >= 5 {
        let (kind, n) = (b[0], u32::from_le_bytes([b[1], b[2], b[3], b[4]]) as usize);
        let Some(line) = b.get(5..5 + n * 4) else { break };
        let degrees = |a: u8, b: u8| i16::from_le_bytes([a, b]) as f64 * 180.0 / 32_767.0;
        let points: Vec<P> = line.chunks_exact(4).map(|c| mercator((degrees(c[0], c[1]), degrees(c[2], c[3])))).collect();
        let bounds = points.iter().fold((f64::MAX, f64::MAX, f64::MIN, f64::MIN), |b, p| (b.0.min(p.0), b.1.min(p.1), b.2.max(p.0), b.3.max(p.1)));
        out.push(Outline { kind, points, bounds });
        b = &b[5 + n * 4..];
    }
    out
}

fn world() -> &'static [Outline] {
    static WORLD: OnceLock<Vec<Outline>> = OnceLock::new();
    WORLD.get_or_init(|| read_world(include_bytes!("../../../assets/world.bin")))
}

/// From places to window pixels, for one drawing.
struct View {
    scale: f64,
    centre: P,
    middle: P,
    /// What is on the canvas, with a little around it.
    seen: (f64, f64, f64, f64),
}

impl View {
    fn new(s: &State, b: Bounds<Pixels>) -> Self {
        let m = b.center();
        let half = (f64::from(f32::from(b.size.width)) / 2.0 + 8.0, f64::from(f32::from(b.size.height)) / 2.0 + 8.0);
        View {
            scale: s.scale,
            centre: s.centre,
            middle: (f64::from(f32::from(m.x)), f64::from(f32::from(m.y))),
            seen: (s.centre.0 - half.0 / s.scale, s.centre.1 - half.1 / s.scale, s.centre.0 + half.0 / s.scale, s.centre.1 + half.1 / s.scale),
        }
    }

    fn at(&self, p: P) -> Point<Pixels> {
        point(px(((p.0 - self.centre.0) * self.scale + self.middle.0) as f32), px(((p.1 - self.centre.1) * self.scale + self.middle.1) as f32))
    }

    fn sees(&self, (l, t, r, b): (f64, f64, f64, f64)) -> bool {
        l <= self.seen.2 && r >= self.seen.0 && t <= self.seen.3 && b >= self.seen.1
    }

    /// Pixels, without the points too close to the one before to tell apart.
    fn thin(&self, pts: &[P]) -> Vec<Point<Pixels>> {
        let mut out: Vec<Point<Pixels>> = Vec::new();
        for (i, p) in pts.iter().enumerate() {
            let q = self.at(*p);
            let near = out.last().is_some_and(|o| f32::from(q.x - o.x).abs() + f32::from(q.y - o.y).abs() < 0.8);
            if !near || (i + 1 == pts.len() && out.len() == 1) {
                out.push(q);
            }
        }
        out
    }

    fn area(&self, p: &mut impl Painter, ring: &[P], color: Hsla) {
        p.polygon(&self.thin(&clip_area(ring, self.seen)), color);
    }

    fn line(&self, p: &mut impl Painter, line: &[P], width: f32, color: Hsla) {
        for piece in clip_line(line, self.seen) {
            p.line(&self.thin(&piece), width, color);
        }
    }
}

struct Colors {
    sea: Hsla,
    land: Hsla,
    border: Hsla,
    place: Hsla,
    selected: Hsla,
}

/// An outline and its holes as one: each hole is cut out by going there and back along the same
/// line, and around it the other way from the outline.
fn with_holes(rings: &[Vec<P>]) -> Vec<P> {
    let turn = |r: &[P]| r.iter().zip(r.iter().cycle().skip(1)).map(|(a, b)| a.0 * b.1 - b.0 * a.1).sum::<f64>();
    let Some((outline, holes)) = rings.split_first() else { return Vec::new() };
    let mut out = outline.clone();
    let Some(&start) = outline.first() else { return out };
    // back to the start, for a ring that doesn't end where it began
    out.push(start);
    for hole in holes {
        if (turn(hole) > 0.0) == (turn(outline) > 0.0) {
            out.extend(hole.iter().rev());
            out.extend(hole.last());
        } else {
            out.extend(hole);
            out.extend(hole.first());
        }
        out.push(start);
    }
    out
}

fn paint<T: Painter>(p: &mut T, view: &View, d: &MapData, selected: Option<usize>, c: &Colors, dot: impl Fn(&mut T, Point<Pixels>, f32, Hsla)) {
    if d.earth {
        for o in world().iter().filter(|o| view.sees(o.bounds)) {
            match o.kind {
                LAND => view.area(p, &o.points, c.land),
                HOLE => view.area(p, &o.points, c.sea),
                BORDER => view.line(p, &o.points, 1.0, c.border),
                _ => {}
            }
        }
    }
    // the selected place last, on top
    let order = d.shapes.iter().filter(|s| Some(s.0) != selected).chain(d.shapes.iter().filter(|s| Some(s.0) == selected));
    for (row, s) in order {
        let on = Some(*row) == selected;
        let color = if on { c.selected } else { c.place };
        for rings in &s.areas {
            view.area(p, &with_holes(rings), color.opacity(if on { 0.5 } else { 0.25 }));
            for r in rings {
                view.line(p, r, if on { 2.5 } else { 1.5 }, color);
            }
        }
        for l in &s.lines {
            view.line(p, l, if on { 4.0 } else { 2.0 }, color);
        }
        let r = if on { POINT * 1.6 } else { POINT };
        for q in s.points.iter().filter(|q| view.sees((q.0, q.1, q.0, q.1))) {
            dot(p, view.at(*q), r, color.opacity(if on { 1.0 } else { 0.8 }));
        }
    }
}

/// The map, filling its parent. `clicked` runs with the row of the place clicked.
pub(crate) fn canvas_of(d: &Arc<MapData>, state: &Shared, clicked: impl Fn(&mut CobaltView, usize) + 'static, cx: &mut Cx) -> AnyElement {
    let theme = cx.theme().clone();
    state.borrow_mut().settle(d);
    let colors = Colors { sea: theme.background, land: theme.muted_foreground.opacity(0.18), border: theme.muted_foreground.opacity(0.4), place: theme.primary, selected: theme.warning };
    let drawing = {
        let (d, state, host) = (d.clone(), state.clone(), cx.weak_entity());
        canvas(
            |_, _, _| (),
            move |b, _, window, cx| {
                if state.borrow_mut().bounds.replace(b).map(|old| old.size) != Some(b.size) {
                    // the first frame has to draw again once it knows where it is
                    let host = host.clone();
                    window.defer(cx, move |_, cx| {
                        let _ = host.update(cx, |_, cx| cx.notify());
                    });
                }
                let s = state.borrow();
                if s.scale <= 0.0 {
                    return;
                }
                let view = View::new(&s, b);
                let selected = s.selected;
                drop(s);
                let ring = colors.sea;
                paint(&mut GpuiPainter { window, cx, mask: Some(ContentMask { bounds: b }) }, &view, &d, selected, &colors, |p, m, r, color| {
                    let dot = quad(Bounds::centered_at(m, size(px(r * 2.0), px(r * 2.0))), px(r), color, px(1.), ring, BorderStyle::Solid);
                    p.window.with_content_mask(p.mask, |w| w.paint_quad(dot));
                });
            },
        )
        .absolute()
        .size_full()
    };
    let (down, drag, up, scroll) = (state.clone(), state.clone(), state.clone(), state.clone());
    let d = d.clone();
    div()
        .id("result-map")
        .role(Role::Image)
        .aria_label("result map")
        .test_support()
        .relative()
        .size_full()
        .overflow_hidden()
        .bg(theme.background)
        .child(drawing)
        .on_mouse_down(MouseButton::Left, move |e: &MouseDownEvent, _, _| down.borrow_mut().press = Some((e.position, e.position, false)))
        .on_mouse_move(cx.listener(move |_, e: &MouseMoveEvent, _, cx| {
            let mut s = drag.borrow_mut();
            if e.pressed_button != Some(MouseButton::Left) {
                s.press = None;
                return;
            }
            let Some((start, last, dragged)) = s.press else { return };
            let far = e.position - start;
            let dragged = dragged || f32::from(far.x).abs() + f32::from(far.y).abs() > 4.0;
            if dragged && s.scale > 0.0 {
                let by = e.position - last;
                s.centre = (s.centre.0 - f64::from(f32::from(by.x)) / s.scale, s.centre.1 - f64::from(f32::from(by.y)) / s.scale);
                s.moved = true;
                s.press = Some((start, e.position, true));
                cx.notify();
            }
        }))
        .on_click(cx.listener(move |v, e: &ClickEvent, _, cx| {
            let mut s = up.borrow_mut();
            if s.press.take().is_some_and(|p| p.2) {
                return;
            }
            let Some(at) = s.place(e.position()) else { return };
            s.selected = d.hit(at, f64::from(POINT + 3.0) / s.scale).map(|i| d.shapes[i].0);
            let row = s.selected;
            drop(s);
            if let Some(row) = row {
                clicked(v, row);
            }
            cx.notify();
        }))
        .on_scroll(cx.listener(move |_, e: &ScrollEvent, _, cx| {
            let y = f32::from(e.delta.pixel_delta(px(20.)).y);
            scroll.borrow_mut().zoom_about(f64::from((y * 0.0025).exp().clamp(0.5, 2.0)), e.position);
            cx.stop_propagation();
            cx.notify();
        }))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cobalt_results::geo::Shape;

    #[::core::prelude::v1::test]
    fn the_outlines_hold_the_world() {
        let w = world();
        let points = |k: u8| w.iter().filter(|o| o.kind == k).map(|o| o.points.len()).sum::<usize>();
        assert!(points(LAND) > 50_000 && points(BORDER) > 15_000 && points(HOLE) > 100);
        assert_eq!(w.iter().map(|o| 5 + o.points.len() * 4).sum::<usize>(), include_bytes!("../../../assets/world.bin").len(), "read to the end");
        // Paris is on land, and the middle of the Atlantic isn't
        let on_land = |lon, lat| {
            let p = mercator((lon, lat));
            w.iter().filter(|o| o.kind == LAND).any(|o| MapData { shapes: vec![(0, Shape { areas: vec![vec![o.points.clone()]], ..Default::default() })], ..Default::default() }.hit(p, 0.0).is_some())
        };
        assert!(on_land(2.35, 48.86) && !on_land(-35.0, 30.0));
    }

    #[::core::prelude::v1::test]
    fn a_hole_is_cut_out_whichever_way_it_runs() {
        let square = |a: f64, b: f64| vec![(a, a), (b, a), (b, b), (a, b), (a, a)];
        let area = |r: &[P]| r.windows(2).map(|w| w[0].0 * w[1].1 - w[1].0 * w[0].1).sum::<f64>().abs() / 2.0;
        let mut back = square(4.0, 6.0);
        back.reverse();
        for hole in [square(4.0, 6.0), back] {
            assert_eq!(area(&with_holes(&[square(0.0, 10.0), hole, square(1.0, 2.0)])), 100.0 - 4.0 - 1.0);
        }
    }

    /// Set COBALT_MAP_PNG to a folder to look at the pictures.
    #[::core::prelude::v1::test]
    fn a_map_draws_places_over_land() {
        use crate::grid::results::chart::{render_png, SvgPainter};
        let colors = Colors { sea: white(), land: hsla(0., 0., 0.45, 0.18), border: hsla(0., 0., 0.45, 0.4), place: hsla(0.6, 0.8, 0.5, 1.), selected: hsla(0.1, 0.9, 0.5, 1.) };
        let line = |pts: &[P]| pts.iter().map(|p| mercator(*p)).collect::<Vec<_>>();
        let cities = [(2.35, 48.86), (10.75, 59.91), (-0.13, 51.5), (12.5, 41.9), (-3.7, 40.4)];
        let mut europe: Vec<(usize, Shape)> = cities.iter().enumerate().map(|(i, c)| (i, Shape { points: line(&[*c]), ..Default::default() })).collect();
        europe.push((5, Shape { lines: vec![line(&cities)], ..Default::default() }));
        europe.push((6, Shape { areas: vec![vec![line(&[(20., 44.), (30., 44.), (30., 52.), (20., 52.), (20., 44.)]), line(&[(23., 46.), (27., 46.), (27., 50.), (23., 50.), (23., 46.)])]], ..Default::default() }));
        let world = vec![(0, Shape { points: line(&[(-170., -60.), (175., 75.)]), ..Default::default() })];
        for (name, shapes, zoom) in [("europe", europe.clone(), 1.0), ("near", europe, 12.0), ("world", world, 1.0)] {
            let b = Bounds::new(point(px(0.), px(0.)), size(px(900.), px(600.)));
            let mut s = State { bounds: Some(b), ..Default::default() };
            let d = MapData { shapes, earth: true, ..Default::default() };
            s.settle(&d);
            s.zoom_by(zoom);
            let mut p = SvgPainter::new(900., 600., colors.sea);
            paint(&mut p, &View::new(&s, b), &d, Some(1), &colors, |p, m, r, c| p.polygon(&[point(m.x - px(r), m.y), point(m.x, m.y - px(r)), point(m.x + px(r), m.y), point(m.x, m.y + px(r))], c));
            let svg = p.finish();
            assert!(svg.len() < 1_500_000, "{name}: the points too close together are left out ({} bytes)", svg.len());
            let (png, _) = render_png(&svg, 1.0).unwrap();
            assert!(name == "near" || png.len() > 20_000, "{name}: {} bytes", png.len());
            if let Ok(dir) = std::env::var("COBALT_MAP_PNG") {
                std::fs::write(std::path::Path::new(&dir).join(format!("map-{name}.png")), png).unwrap();
            }
        }
    }

    #[::core::prelude::v1::test]
    fn zooming_keeps_the_place_under_the_pointer() {
        let shapes = vec![(0, Shape { points: vec![mercator((2.0, 48.0)), mercator((13.0, 52.0))], ..Default::default() })];
        let mut s = State { bounds: Some(Bounds::new(point(px(100.), px(50.)), size(px(800.), px(400.)))), ..Default::default() };
        s.settle(&MapData { shapes, earth: true, ..Default::default() });
        let p = point(px(300.), px(120.));
        let before = s.place(p).unwrap();
        s.zoom_about(3.0, p);
        let after = s.place(p).unwrap();
        assert!((before.0 - after.0).abs() < 1e-9 && (before.1 - after.1).abs() < 1e-9);
        // one place gets a fit with some room around it
        let mut one = State { bounds: s.bounds, ..Default::default() };
        one.settle(&MapData { shapes: vec![(0, Shape { points: vec![(0.5, 0.5)], ..Default::default() })], earth: true, ..Default::default() });
        assert!(one.scale.is_finite() && one.scale > 1_000.0 && one.centre == (0.5, 0.5));
    }
}
