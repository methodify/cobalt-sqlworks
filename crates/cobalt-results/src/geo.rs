//! A result set as places on a map: a latitude and a longitude column, or a column of shapes (WKT
//! text, or SQL Server's `geography` and `geometry`).
//!
//! Everything is projected here, once: places on the earth to Web Mercator (0 to 1 across the
//! world), other coordinates (a floor plan, a national grid) as they are, with y upwards.

use crate::ResultSet;
use arrow::array::{Array as _, AsArray as _};
use arrow::datatypes::DataType;
use cobalt_core::SqlType;

/// The most rows a map draws, and the most points in their shapes. Later rows are left out and
/// counted.
pub const MAX_SHAPES: usize = 10_000;
pub const MAX_POINTS: usize = 200_000;
/// Where Web Mercator ends.
const MAX_LAT: f64 = 85.051_128_78;

pub type P = (f64, f64);

/// One value's points, lines and areas (rings: the outline, then its holes).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shape {
    pub points: Vec<P>,
    pub lines: Vec<Vec<P>>,
    pub areas: Vec<Vec<Vec<P>>>,
}

impl Shape {
    pub fn is_empty(&self) -> bool {
        self.points.is_empty() && self.lines.is_empty() && self.areas.is_empty()
    }
    fn paths(&self) -> impl Iterator<Item = &Vec<P>> {
        std::iter::once(&self.points).chain(&self.lines).chain(self.areas.iter().flatten())
    }
    fn paths_mut(&mut self) -> impl Iterator<Item = &mut Vec<P>> {
        std::iter::once(&mut self.points).chain(&mut self.lines).chain(self.areas.iter_mut().flatten())
    }
    fn count(&self) -> usize {
        self.paths().map(Vec::len).sum()
    }
}

/// The columns (by index) a result's map reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapSpec {
    LatLon { lat: usize, lon: usize },
    Shape { col: usize },
}

#[derive(Clone, Debug, Default)]
pub struct MapData {
    /// Each row in view that has a place, with its row number in the view (from 0).
    pub shapes: Vec<(usize, Shape)>,
    /// The coordinates are places on the earth (so outlines of the world fit under them).
    pub earth: bool,
    /// Rows with a value that isn't a place Cobalt can read.
    pub unreadable: usize,
    /// Rows without a value.
    pub empty: usize,
    /// Rows after the most a map draws.
    pub left_out: usize,
}

impl MapData {
    /// The projected bounds: left, top, right, bottom.
    pub fn bounds(&self) -> Option<(f64, f64, f64, f64)> {
        let b = self.shapes.iter().flat_map(|(_, s)| s.paths()).flatten().fold((f64::MAX, f64::MAX, f64::MIN, f64::MIN), |b, p| (b.0.min(p.0), b.1.min(p.1), b.2.max(p.0), b.3.max(p.1)));
        (b.0 <= b.2).then_some(b)
    }

    /// The row drawn at `at`, within `near` of a point or a line; the topmost first.
    pub fn hit(&self, at: P, near: f64) -> Option<usize> {
        let d2 = |p: P| (p.0 - at.0).powi(2) + (p.1 - at.1).powi(2);
        // the nearest point, then the nearest line, then the last area drawn
        let nearest = |of: &dyn Fn(&Shape) -> f64| {
            let best = self.shapes.iter().enumerate().map(|(i, (_, s))| (of(s), i)).fold((f64::MAX, 0), |a, b| if b.0 <= a.0 { b } else { a });
            (best.0 <= near * near).then_some(best.1)
        };
        nearest(&|s| s.points.iter().map(|p| d2(*p)).fold(f64::MAX, f64::min))
            .or_else(|| nearest(&|s| s.lines.iter().flat_map(|l| l.windows(2)).map(|w| d2(closest(at, w[0], w[1]))).fold(f64::MAX, f64::min)))
            .or_else(|| self.shapes.iter().rposition(|(_, s)| s.areas.iter().any(|rings| rings.iter().filter(|r| inside(at, r)).count() % 2 == 1)))
    }
}

/// The point of the segment `a`–`b` closest to `p`.
fn closest(p: P, a: P, b: P) -> P {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = dx * dx + dy * dy;
    let t = if len == 0.0 { 0.0 } else { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len).clamp(0.0, 1.0) };
    (a.0 + dx * t, a.1 + dy * t)
}

fn inside(p: P, ring: &[P]) -> bool {
    let mut odd = false;
    for (i, a) in ring.iter().enumerate() {
        let b = ring[(i + 1) % ring.len()];
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
            odd = !odd;
        }
    }
    odd
}

/// Longitude and latitude to Web Mercator, 0 to 1 from the west and from the north.
pub fn mercator((lon, lat): P) -> P {
    let lat = lat.clamp(-MAX_LAT, MAX_LAT).to_radians();
    (lon / 360.0 + 0.5, 0.5 - (std::f64::consts::FRAC_PI_4 + lat / 2.0).tan().ln() / std::f64::consts::TAU)
}

fn on_earth((lon, lat): P) -> bool {
    lon.abs() <= 180.0 && lat.abs() <= 90.0
}

fn is_text(t: &SqlType) -> bool {
    !crate::chart::is_numeric(t) && matches!(t.arrow_type(), DataType::Utf8 | DataType::LargeUtf8)
}

/// Columns that can be a latitude or a longitude, and columns that can hold shapes.
pub fn coordinate_columns(rs: &ResultSet) -> Vec<usize> {
    (0..rs.columns.len()).filter(|i| crate::chart::is_numeric(&rs.columns[*i].sql_type) || is_text(&rs.columns[*i].sql_type)).collect()
}

pub fn shape_columns(rs: &ResultSet) -> Vec<usize> {
    (0..rs.columns.len()).filter(|i| matches!(rs.columns[*i].sql_type, SqlType::Geography | SqlType::Geometry) || is_text(&rs.columns[*i].sql_type)).collect()
}

/// How many rows [`detect`] looks at for WKT.
pub const SNIFF_ROWS: usize = 20;

/// The columns to map, when the result has some: a `geography` or `geometry` column, a latitude
/// and a longitude by name (`lat`, `pickup_latitude`, `Long`), or text that is WKT in the first
/// rows.
pub fn detect(rs: &ResultSet) -> Option<MapSpec> {
    if let Some(col) = rs.columns.iter().position(|c| matches!(c.sql_type, SqlType::Geography | SqlType::Geometry)) {
        return Some(MapSpec::Shape { col });
    }
    let names: Vec<Vec<String>> = rs.columns.iter().map(|c| crate::graph::words(&c.name)).collect();
    let usable = coordinate_columns(rs);
    let (lats, lons) = (["lat", "latitude"], ["lon", "lng", "long", "longitude"]);
    for lat in usable.iter().copied() {
        let Some(at) = names[lat].iter().position(|w| lats.contains(&w.as_str())) else { continue };
        // `pickup_lat` goes with `pickup_lon`, not with `dropoff_lon`
        let pair = usable.iter().copied().find(|&lon| {
            let (a, b) = (&names[lat], &names[lon]);
            a.len() == b.len() && lons.contains(&b[at].as_str()) && a.iter().zip(b).enumerate().all(|(i, (x, y))| i == at || x == y)
        });
        if let Some(lon) = pair {
            return Some(MapSpec::LatLon { lat, lon });
        }
    }
    let rows = rs.row_count().min(SNIFF_ROWS);
    let batch = rs.raw_batches().next()?;
    let col = (0..rs.columns.len()).filter(|i| is_text(&rs.columns[*i].sql_type)).find(|&i| {
        let Ok(t) = arrow::compute::cast(&batch.column(i).slice(0, rows.min(batch.num_rows())), &DataType::LargeUtf8) else { return false };
        let t = t.as_string::<i64>();
        t.iter().flatten().find(|t| !t.trim().is_empty()).is_some_and(|t| wkt(t).is_some())
    })?;
    Some(MapSpec::Shape { col })
}

/// The places of the rows in view, in view order. `earth` says what the coordinates are; `None`
/// decides: a latitude and a longitude are, and shapes are when every one fits the earth's degrees.
pub fn of_result(rs: &ResultSet, spec: MapSpec, earth: Option<bool>) -> MapData {
    of_result_capped(rs, spec, earth, MAX_SHAPES, MAX_POINTS)
}

fn of_result_capped(rs: &ResultSet, spec: MapSpec, earth: Option<bool>, max_shapes: usize, max_points: usize) -> MapData {
    let mut out = MapData::default();
    let (mut row, mut points) = (0, 0);
    'rows: for batch in rs.view_batches(8_192).flatten() {
        let mut read = Reader::new(&batch, spec, rs);
        for r in 0..batch.num_rows() {
            match read.shape(r) {
                Read::Empty => out.empty += 1,
                Read::Bad => out.unreadable += 1,
                Read::Shape(s) => {
                    // a first shape larger than the limit still shows
                    if out.shapes.len() == max_shapes || (!out.shapes.is_empty() && points + s.count() > max_points) {
                        break 'rows;
                    }
                    points += s.count();
                    out.shapes.push((row, s));
                }
            }
            row += 1;
        }
    }
    out.left_out = rs.visible_count().saturating_sub(row);
    let fits = || out.shapes.iter().flat_map(|(_, s)| s.paths()).flatten().all(|p| on_earth(*p));
    out.earth = match spec {
        MapSpec::LatLon { .. } => true,
        MapSpec::Shape { .. } => earth.unwrap_or(true) && fits(),
    };
    for p in out.shapes.iter_mut().flat_map(|(_, s)| s.paths_mut()).flatten() {
        *p = if out.earth { mercator(*p) } else { (p.0, -p.1) };
    }
    out
}

enum Read {
    Empty,
    Bad,
    Shape(Shape),
}

/// A batch's columns, in the form the spec needs.
enum Reader {
    LatLon(Option<[arrow::array::Float64Array; 2]>),
    Text(Option<arrow::array::LargeStringArray>),
    Clr(Option<arrow::array::LargeBinaryArray>, bool),
}

impl Reader {
    fn new(batch: &arrow::record_batch::RecordBatch, spec: MapSpec, rs: &ResultSet) -> Self {
        let col = |i: usize, t: DataType| batch.columns().get(i).and_then(|c| arrow::compute::cast(c, &t).ok());
        match spec {
            MapSpec::LatLon { lat, lon } => Reader::LatLon(col(lat, DataType::Float64).zip(col(lon, DataType::Float64)).map(|(a, b)| [a.as_primitive().clone(), b.as_primitive().clone()])),
            MapSpec::Shape { col: c } => match rs.columns.get(c).map(|c| &c.sql_type) {
                Some(SqlType::Geography) => Reader::Clr(col(c, DataType::LargeBinary).map(|a| a.as_binary().clone()), true),
                Some(SqlType::Geometry) => Reader::Clr(col(c, DataType::LargeBinary).map(|a| a.as_binary().clone()), false),
                _ => Reader::Text(col(c, DataType::LargeUtf8).map(|a| a.as_string().clone())),
            },
        }
    }

    fn shape(&mut self, r: usize) -> Read {
        let read = match self {
            Reader::LatLon(Some([lat, lon])) => {
                if lat.is_null(r) || lon.is_null(r) {
                    return Read::Empty;
                }
                let p = (lon.value(r), lat.value(r));
                on_earth(p).then(|| Shape { points: vec![p], ..Default::default() })
            }
            Reader::Text(Some(t)) => {
                if t.is_null(r) || t.value(r).trim().is_empty() {
                    return Read::Empty;
                }
                wkt(t.value(r))
            }
            Reader::Clr(Some(b), geography) => {
                if b.is_null(r) {
                    return Read::Empty;
                }
                clr(b.value(r), *geography)
            }
            _ => None,
        };
        match read {
            Some(s) if s.is_empty() => Read::Empty,
            Some(s) => Read::Shape(s),
            None => Read::Bad,
        }
    }
}

// ---- WKT ----

/// Read well-known text: points, lines and polygons, their `MULTI` forms, collections, `Z` and `M`
/// values (ignored), and a leading `SRID=…;`. Curves aren't read.
pub fn wkt(text: &str) -> Option<Shape> {
    let mut t = text.trim();
    if t.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("srid=")) {
        t = t.split_once(';')?.1;
    }
    let mut r = Wkt { rest: t };
    let mut out = Shape::default();
    r.geometry(&mut out, 0)?;
    (r.rest.trim_start().is_empty() && out.paths().flatten().all(|p| p.0.is_finite() && p.1.is_finite())).then_some(out)
}

struct Wkt<'a> {
    rest: &'a str,
}

impl Wkt<'_> {
    fn word(&mut self) -> String {
        self.rest = self.rest.trim_start();
        let n = self.rest.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(self.rest.len());
        let (w, rest) = self.rest.split_at(n);
        self.rest = rest;
        w.to_ascii_uppercase()
    }

    fn eat(&mut self, c: char) -> bool {
        self.rest = self.rest.trim_start();
        match self.rest.strip_prefix(c) {
            Some(r) => {
                self.rest = r;
                true
            }
            None => false,
        }
    }

    fn is_empty_word(&mut self) -> bool {
        let before = self.rest;
        let empty = self.word() == "EMPTY";
        if !empty {
            self.rest = before;
        }
        empty
    }

    /// `( item, item, … )`, or `EMPTY`.
    fn list<T>(&mut self, mut item: impl FnMut(&mut Self) -> Option<T>) -> Option<Vec<T>> {
        if self.is_empty_word() {
            return Some(Vec::new());
        }
        if !self.eat('(') {
            return None;
        }
        let mut out = vec![item(self)?];
        while self.eat(',') {
            out.push(item(self)?);
        }
        self.eat(')').then_some(out)
    }

    /// Two numbers, then up to two more that don't matter.
    fn point(&mut self) -> Option<P> {
        self.rest = self.rest.trim_start();
        let n = self.rest.find([',', ')', '(']).unwrap_or(self.rest.len());
        let (nums, rest) = self.rest.split_at(n);
        let nums: Vec<f64> = nums.split_whitespace().map(|x| x.parse().ok()).collect::<Option<_>>()?;
        self.rest = rest;
        (2..=4).contains(&nums.len()).then(|| (nums[0], nums[1]))
    }

    fn path(&mut self) -> Option<Vec<P>> {
        self.list(Self::point)
    }

    fn geometry(&mut self, out: &mut Shape, depth: usize) -> Option<()> {
        let mut kind = self.word();
        // `POINT Z (…)` and `POINTZ (…)`
        let before = self.rest;
        if !matches!(self.word().as_str(), "Z" | "M" | "ZM") {
            self.rest = before;
        }
        const KINDS: [&str; 7] = ["POINT", "LINESTRING", "POLYGON", "MULTIPOINT", "MULTILINESTRING", "MULTIPOLYGON", "GEOMETRYCOLLECTION"];
        if !KINDS.contains(&kind.as_str()) {
            kind = KINDS.iter().find(|k| kind.strip_prefix(**k).is_some_and(|z| matches!(z, "Z" | "M" | "ZM")))?.to_string();
        }
        match kind.as_str() {
            "POINT" => {
                let p = self.path()?;
                if p.len() > 1 {
                    return None;
                }
                out.points.extend(p);
            }
            // each point with or without its own brackets
            "MULTIPOINT" => out.points.extend(self.list(|r| if r.rest.trim_start().starts_with('(') { r.path().filter(|p| p.len() == 1).map(|p| p[0]) } else { r.point() })?),
            "LINESTRING" => out.lines.extend(Some(self.path()?).filter(|l| !l.is_empty())),
            "MULTILINESTRING" => out.lines.extend(self.list(Self::path)?.into_iter().filter(|l| !l.is_empty())),
            "POLYGON" => out.areas.extend(Some(self.list(Self::path)?).filter(|a| !a.is_empty())),
            "MULTIPOLYGON" => out.areas.extend(self.list(|r| r.list(Self::path))?.into_iter().filter(|a| !a.is_empty())),
            _ => {
                // collections in collections, but not without end
                if depth > 16 {
                    return None;
                }
                self.list(|r| r.geometry(out, depth + 1))?;
            }
        }
        Some(())
    }
}

// ---- SQL Server's own form ----

/// Read a `geography` or `geometry` value as SQL Server sends it ([MS-SSCLRT]). A `geography` keeps
/// the latitude first. Curves and the whole globe aren't read.
pub fn clr(b: &[u8], geography: bool) -> Option<Shape> {
    let mut c = Bytes { b, at: 0 };
    let srid = c.i32()?;
    if srid == -1 {
        return Some(Shape::default());
    }
    let version = c.u8()?;
    if !(1..=2).contains(&version) {
        return None;
    }
    let props = c.u8()?;
    let (z, m, single_point, single_line) = (props & 1 != 0, props & 2 != 0, props & 8 != 0, props & 16 != 0);
    let n = if single_point { 1 } else if single_line { 2 } else { c.len(16)? };
    let mut pts = Vec::with_capacity(n);
    for _ in 0..n {
        let (a, b) = (c.f64()?, c.f64()?);
        pts.push(if geography { (b, a) } else { (a, b) });
    }
    // an empty point is a point that is not a number
    if pts.iter().any(|p| !p.0.is_finite() || !p.1.is_finite()) {
        return if single_point { Some(Shape::default()) } else { None };
    }
    let mut out = Shape::default();
    if single_point {
        out.points = pts;
        return Some(out);
    }
    if single_line {
        out.lines.push(pts);
        return Some(out);
    }
    c.at += n * 8 * (z as usize + m as usize);
    let figures = (0..c.len(5)?).map(|_| Some((c.u8()?, c.i32()?))).collect::<Option<Vec<_>>>()?;
    let shapes = (0..c.len(9)?).map(|_| Some((c.i32()?, c.i32()?, c.u8()?))).collect::<Option<Vec<_>>>()?;
    // version 2 says in the figure whether it has arcs
    if version == 2 && figures.iter().any(|f| f.0 >= 2) {
        return None;
    }
    let path = |f: usize| -> Option<Vec<P>> {
        let from = usize::try_from(figures.get(f)?.1).ok()?;
        let to = match figures.get(f + 1) {
            Some(next) => usize::try_from(next.1).ok()?,
            None => pts.len(),
        };
        Some(pts.get(from..to)?.to_vec())
    };
    for (i, (_, first, kind)) in shapes.iter().enumerate() {
        // the MULTI forms and collections only hold the shapes that follow
        if matches!(kind, 4..=7) || *first < 0 {
            continue;
        }
        let end = shapes[i + 1..].iter().find(|s| s.1 >= 0).map_or(figures.len(), |s| s.1 as usize);
        let paths = (*first as usize..end).map(path).collect::<Option<Vec<_>>>()?;
        match kind {
            1 => out.points.extend(paths.into_iter().flatten()),
            2 => out.lines.extend(paths),
            3 => out.areas.push(paths),
            _ => return None,
        }
    }
    Some(out)
}

struct Bytes<'a> {
    b: &'a [u8],
    at: usize,
}

impl Bytes<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let v = self.b.get(self.at..self.at + N)?.try_into().ok()?;
        self.at += N;
        Some(v)
    }
    fn u8(&mut self) -> Option<u8> {
        self.take::<1>().map(|b| b[0])
    }
    fn i32(&mut self) -> Option<i32> {
        self.take().map(i32::from_le_bytes)
    }
    fn f64(&mut self) -> Option<f64> {
        self.take().map(f64::from_le_bytes)
    }
    /// A number of things of `size` bytes each, no more than the value can hold.
    fn len(&mut self, size: usize) -> Option<usize> {
        let n = usize::try_from(self.i32()?).ok()?;
        (n.checked_mul(size)? <= self.b.len().saturating_sub(self.at)).then_some(n)
    }
}

// ---- drawing ----

/// The part of a filled outline inside a box (left, top, right, bottom), so a coast that runs off
/// the screen costs little to draw.
pub fn clip_area(ring: &[P], (l, t, r, b): (f64, f64, f64, f64)) -> Vec<P> {
    let mut pts = ring.to_vec();
    // one side at a time: how far inside a point is
    let sides: [&dyn Fn(P) -> f64; 4] = [&|p| p.0 - l, &|p| r - p.0, &|p| p.1 - t, &|p| b - p.1];
    for side in sides {
        let Some(&last) = pts.last() else { break };
        let mut out = Vec::with_capacity(pts.len());
        let mut a = last;
        for &p in &pts {
            let (da, dp) = (side(a), side(p));
            if (da >= 0.0) != (dp >= 0.0) {
                let k = da / (da - dp);
                out.push((a.0 + (p.0 - a.0) * k, a.1 + (p.1 - a.1) * k));
            }
            if dp >= 0.0 {
                out.push(p);
            }
            a = p;
        }
        pts = out;
    }
    pts
}

/// The pieces of a line that are inside a box (left, top, right, bottom).
pub fn clip_line(line: &[P], (l, t, r, b): (f64, f64, f64, f64)) -> Vec<Vec<P>> {
    let mut out: Vec<Vec<P>> = Vec::new();
    let mut open = false;
    for w in line.windows(2) {
        let (p, q) = (w[0], w[1]);
        let (dx, dy) = (q.0 - p.0, q.1 - p.1);
        let (mut from, mut to) = (0.0f64, 1.0f64);
        let mut seen = true;
        for (d, room) in [(-dx, p.0 - l), (dx, r - p.0), (-dy, p.1 - t), (dy, b - p.1)] {
            if d == 0.0 {
                seen &= room >= 0.0;
            } else if d < 0.0 {
                from = from.max(room / d);
            } else {
                to = to.min(room / d);
            }
        }
        if !seen || from > to {
            open = false;
            continue;
        }
        let at = |k: f64| (p.0 + dx * k, p.1 + dy * k);
        if !open || from > 0.0 {
            out.push(vec![at(from)]);
        }
        out.last_mut().expect("a piece was started").push(at(to));
        open = to >= 1.0;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use arrow::array::{ArrayRef, Float64Array, LargeBinaryArray, RecordBatch, StringArray};
    use cobalt_core::ColumnInfo;
    use std::sync::Arc;

    fn result(cols: Vec<(&str, SqlType, ArrayRef)>) -> Arc<ResultSet> {
        let info: Vec<ColumnInfo> = cols.iter().enumerate().map(|(i, (n, t, _))| ColumnInfo::new(*n, t.clone(), true, i)).collect();
        let schema = ResultSet::from_batches(0, info.clone(), Vec::new()).schema.clone();
        let arrays = cols.into_iter().zip(schema.fields()).map(|((_, _, a), f)| arrow::compute::cast(&a, f.data_type()).unwrap()).collect();
        ResultSet::from_batches(0, info, vec![RecordBatch::try_new(schema, arrays).unwrap()])
    }
    fn text(v: &[Option<&str>]) -> (SqlType, ArrayRef) {
        (SqlType::NVarChar { len: None }, Arc::new(StringArray::from(v.to_vec())))
    }
    fn floats(v: &[Option<f64>]) -> (SqlType, ArrayRef) {
        (SqlType::Float, Arc::new(Float64Array::from(v.to_vec())))
    }
    fn hex(s: &str) -> Vec<u8> {
        (0..s.len() / 2).map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap()).collect()
    }

    #[test]
    fn wkt_forms() {
        let p = |t: &str| wkt(t).unwrap_or_else(|| panic!("not read: {t}"));
        assert_eq!(p("POINT (30 10)").points, [(30.0, 10.0)]);
        assert_eq!(p(" srid=4326; point z(30 10 5) ").points, [(30.0, 10.0)]);
        assert_eq!(p("POINTZM(-1.5e1 .5 1 2)").points, [(-15.0, 0.5)]);
        assert_eq!(p("LINESTRING(1 2,3 4, 5 6)").lines, [[(1.0, 2.0), (3.0, 4.0), (5.0, 6.0)]]);
        let holed = p("POLYGON ((0 0, 9 0, 9 9, 0 0), (1 1, 2 1, 2 2, 1 1))");
        assert_eq!((holed.areas.len(), holed.areas[0].len()), (1, 2));
        assert_eq!(p("MULTIPOINT ((1 2), (3 4))"), p("MULTIPOINT (1 2, 3 4)"));
        assert_eq!(p("MULTIPOLYGON (((0 0, 1 0, 1 1, 0 0)), ((5 5, 6 5, 6 6, 5 5)))").areas.len(), 2);
        let all = p("GEOMETRYCOLLECTION (POINT (1 1), LINESTRING (0 0, 1 1), GEOMETRYCOLLECTION (POLYGON ((0 0, 1 0, 1 1, 0 0))))");
        assert_eq!((all.points.len(), all.lines.len(), all.areas.len()), (1, 1, 1));
        assert!(p("POLYGON EMPTY").is_empty() && p("GEOMETRYCOLLECTION EMPTY").is_empty());
        for bad in ["", "POINT", "POINT (1)", "POINT (1 2", "POINT (1 2) x", "POINT (nan 1)", "Point of sale", "CIRCULARSTRING (0 0, 1 1, 2 0)", "POINT (1 2, 3 4)", "LINESTRING (1 a, 2 2)"] {
            assert!(wkt(bad).is_none(), "{bad}");
        }
        assert!(wkt(&"GEOMETRYCOLLECTION (".repeat(100_000)).is_none(), "deep nesting ends");
    }

    #[test]
    fn sql_server_values() {
        // select geography::Point(47.65, -122.35, 4326), as the documentation of the format has it
        let mut point = hex("E6100000010C");
        point.extend(47.65f64.to_le_bytes());
        point.extend((-122.35f64).to_le_bytes());
        assert_eq!(clr(&point, true).unwrap().points, [(-122.35, 47.65)]);
        assert_eq!(clr(&point, false).unwrap().points, [(47.65, -122.35)], "geometry has x first");
        for n in 0..point.len() {
            assert!(clr(&point[..n], true).is_none(), "cut at {n}");
        }
        // a count larger than the value
        assert!(clr(&hex("E61000000104FFFFFF7F"), true).is_none());
    }

    #[test]
    fn columns_are_found_by_type_name_and_value() {
        let (n, f) = (text(&[Some("x")]), floats(&[Some(1.0)]));
        let col = |name: &'static str, c: &(SqlType, ArrayRef)| (name, c.0.clone(), c.1.clone());
        let ll = |lat, lon| Some(MapSpec::LatLon { lat, lon });
        assert_eq!(detect(&result(vec![col("name", &n), col("Longitude", &f), col("Latitude", &f)])), ll(2, 1));
        assert_eq!(detect(&result(vec![col("dropoff_lon", &f), col("pickupLat", &f), col("pickup_lon", &f)])), ll(1, 2));
        assert_eq!(detect(&result(vec![col("lat", &f), col("x", &f)])), None);
        assert_eq!(detect(&result(vec![col("latency", &f), col("long_name", &n)])), None);
        let w = text(&[Some("POINT (1 2)")]);
        assert_eq!(detect(&result(vec![col("name", &n), col("where_it_is", &w)])), Some(MapSpec::Shape { col: 1 }));
        let g = (SqlType::Geography, Arc::new(LargeBinaryArray::from_opt_vec(vec![None])) as ArrayRef);
        assert_eq!(detect(&result(vec![col("lat", &f), col("lon", &f), col("g", &g)])), Some(MapSpec::Shape { col: 2 }));
    }

    #[test]
    fn rows_without_a_place_are_counted_and_the_cap_holds() {
        let (lat, lon) = (floats(&[Some(0.0), None, Some(95.0), Some(10.0), Some(20.0)]), floats(&[Some(0.0), Some(1.0), Some(1.0), Some(10.0), Some(20.0)]));
        let rs = result(vec![("lat", lat.0, lat.1), ("lon", lon.0, lon.1)]);
        let spec = MapSpec::LatLon { lat: 0, lon: 1 };
        let d = of_result(&rs, spec, None);
        assert_eq!((d.shapes.len(), d.empty, d.unreadable, d.left_out, d.earth), (3, 1, 1, 0, true));
        assert_eq!(d.shapes.iter().map(|s| s.0).collect::<Vec<_>>(), [0, 3, 4]);
        let first = d.shapes[0].1.points[0];
        assert!((first.0 - 0.5).abs() < 1e-9 && (first.1 - 0.5).abs() < 1e-9);
        let d = of_result_capped(&rs, spec, None, 2, 100);
        assert_eq!((d.shapes.len(), d.left_out), (2, 1));
    }

    #[test]
    fn a_plan_that_is_no_place_on_earth_is_drawn_as_it_is() {
        let w = text(&[Some("POLYGON ((0 0, 500 0, 500 300, 0 0))"), Some("oops")]);
        let rs = result(vec![("w", w.0, w.1)]);
        let d = of_result(&rs, MapSpec::Shape { col: 0 }, None);
        assert_eq!((d.earth, d.unreadable, d.bounds()), (false, 1, Some((0.0, -300.0, 500.0, 0.0))));
        // and coordinates that fit the earth can be drawn as a plan
        let w = text(&[Some("POINT (3 4)")]);
        let rs = result(vec![("w", w.0, w.1)]);
        assert!(of_result(&rs, MapSpec::Shape { col: 0 }, None).earth);
        assert_eq!(of_result(&rs, MapSpec::Shape { col: 0 }, Some(false)).shapes[0].1.points, [(3.0, -4.0)]);
    }

    #[test]
    fn a_click_finds_a_point_then_a_line_then_an_area() {
        let square = |a: f64, b: f64| vec![(a, a), (b, a), (b, b), (a, b), (a, a)];
        let d = MapData {
            shapes: vec![
                (0, Shape { areas: vec![vec![square(0.0, 10.0), square(4.0, 6.0)]], ..Default::default() }),
                (1, Shape { lines: vec![vec![(0.0, 2.0), (10.0, 2.0)]], ..Default::default() }),
                (2, Shape { points: vec![(3.0, 2.0)], ..Default::default() }),
            ],
            ..Default::default()
        };
        assert_eq!(d.hit((3.2, 2.1), 0.5), Some(2));
        assert_eq!(d.hit((8.0, 2.3), 0.5), Some(1));
        assert_eq!(d.hit((8.0, 8.0), 0.5), Some(0));
        assert_eq!(d.hit((5.0, 5.0), 0.5), None, "in the hole");
        assert_eq!(d.hit((20.0, 5.0), 0.5), None);
    }

    #[test]
    fn clipping_keeps_what_is_inside() {
        let view = (0.0, 0.0, 10.0, 10.0);
        let big = [(-5.0, -5.0), (50.0, -5.0), (50.0, 50.0), (-5.0, 50.0)];
        let c = clip_area(&big, view);
        assert_eq!(c.len(), 4);
        assert!(c.iter().all(|p| (p.0 == 0.0 || p.0 == 10.0) && (p.1 == 0.0 || p.1 == 10.0)), "{c:?}");
        assert!(clip_area(&[(20.0, 20.0), (30.0, 20.0), (30.0, 30.0)], view).is_empty());
        let l = clip_line(&[(-5.0, 5.0), (5.0, 5.0), (5.0, 20.0), (8.0, 20.0), (8.0, 5.0)], view);
        assert_eq!(l, [vec![(0.0, 5.0), (5.0, 5.0), (5.0, 10.0)], vec![(8.0, 10.0), (8.0, 5.0)]]);
    }
}
