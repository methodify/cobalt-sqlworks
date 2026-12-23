//! A graph of nodes and edges, laid out left to right, and the graph a result set describes: one
//! edge for each row, from the node one column names to the node another names.
//!
//! [`Graph::new`] takes any nodes and edges, so a view that isn't a result set can use the same
//! drawing. The layout puts each node one column to the right of what points to it, routes an edge
//! that skips columns between the nodes there, and turns an edge that closes a cycle around for
//! the layout only.

use crate::{CellFormatter, ResultSet};
use arrow::array::{Array as _, ArrayRef};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

/// The most nodes a graph of a result shows. Rows that need another node are left out and counted.
pub const MAX_NODES: usize = 300;
/// The most different edges, for the same reason.
pub const MAX_EDGES: usize = 2_000;

pub const NODE_W: f32 = 170.0;
/// The height of a node with a name, and with a kind under it.
pub const NODE_H: f32 = 30.0;
pub const NODE_H_KIND: f32 = 44.0;
const GAP_X: f32 = 70.0;
const GAP_Y: f32 = 16.0;
/// A column with more nodes than this is folded into several side by side.
const FOLD: usize = 30;
/// Beyond this many waypoints, long edges run straight.
const MAX_WAYPOINTS: usize = 4_000;

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub label: String,
    /// What it is (a type column's text). Two nodes with the same label and different kinds are
    /// different nodes.
    pub kind: Option<String>,
    /// The top left corner.
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Edge {
    pub from: usize,
    pub to: usize,
    /// The rows that name this edge.
    pub rows: usize,
    /// Where it runs, from the source to the target; empty for a node that points to itself.
    pub path: Vec<(f32, f32)>,
}

#[derive(Clone, Debug, Default)]
pub struct Graph {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub size: (f32, f32),
    pub node_h: f32,
    /// Rows left out because of [`MAX_NODES`] or [`MAX_EDGES`].
    pub left_out: usize,
}

/// The columns (by index) a result's graph reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GraphSpec {
    pub from: usize,
    pub to: usize,
}

/// A column name's words, in lower case: `ParentId`, `parent_id` and `Parent ID` are the same two.
pub(crate) fn words(name: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut lower = false;
    for c in name.chars() {
        if !c.is_alphanumeric() {
            lower = false;
            out.push(String::new());
            continue;
        }
        if out.is_empty() || (c.is_uppercase() && lower) {
            out.push(String::new());
        }
        lower = c.is_lowercase() || c.is_numeric();
        out.last_mut().expect("a word was pushed").extend(c.to_lowercase());
    }
    out.retain(|w| !w.is_empty());
    out
}

/// Names that say which way an edge points.
const PAIRS: [(&str, &str); 9] = [
    ("from", "to"),
    ("source", "target"),
    ("source", "destination"),
    ("src", "dst"),
    ("src", "dest"),
    ("parent", "child"),
    ("referencing", "referenced"),
    ("predecessor", "successor"),
    ("start", "end"),
];

/// The columns to start with: the first two selected, else a pair whose names say so (`from` and
/// `to`, `source_id` and `target_id`, `parent` and `child`), else a parent column and the id it
/// refers to, else the first two. `None` when the result has one column.
pub fn default_spec(rs: &ResultSet, selected: &[usize]) -> Option<GraphSpec> {
    let names: Vec<Vec<String>> = rs.columns.iter().map(|c| words(&c.name)).collect();
    if names.len() < 2 {
        return None;
    }
    if let [from, to, ..] = selected {
        return Some(GraphSpec { from: *from, to: *to });
    }
    // the name alone first, then with something after it (`from_id`), then anywhere
    let find = |w: &str| {
        names.iter().position(|n| n.len() == 1 && n[0] == w).or_else(|| names.iter().position(|n| n.first().is_some_and(|f| f == w))).or_else(|| names.iter().position(|n| n.iter().any(|x| x == w)))
    };
    for (a, b) in PAIRS {
        if let (Some(from), Some(to)) = (find(a), find(b)) {
            if from != to {
                return Some(GraphSpec { from, to });
            }
        }
    }
    if let Some(from) = find("parent") {
        // `id` and `parent_id`, `name` and `parent_name`
        let rest: Vec<&String> = names[from].iter().filter(|w| *w != "parent").collect();
        let to = names.iter().position(|n| !rest.is_empty() && n.iter().collect::<Vec<_>>() == rest).or_else(|| (0..names.len()).find(|i| *i != from));
        return to.map(|to| GraphSpec { from, to });
    }
    Some(GraphSpec { from: 0, to: 1 })
}

/// The column that says what a node column's nodes are: `From type` for `From`.
fn kind_column(rs: &ResultSet, col: usize) -> Option<usize> {
    let name = words(&rs.columns[col].name);
    rs.columns.iter().position(|c| {
        let w = words(&c.name);
        w.len() == name.len() + 1 && w.starts_with(&name) && matches!(w.last().map(String::as_str), Some("type" | "kind"))
    })
}

/// The column that says which workspace a node column's nodes are in: `To workspace` for `To`.
fn workspace_column(rs: &ResultSet, col: usize) -> Option<usize> {
    let name = words(&rs.columns[col].name);
    rs.columns.iter().position(|c| {
        let w = words(&c.name);
        w.len() == name.len() + 1 && w.starts_with(&name) && w.last().is_some_and(|w| w == "workspace")
    })
}

/// A node's label and kind, which together tell it from the others.
pub type Key = (String, Option<String>);

/// The graph of the rows in view, in view order. A row with one name empty adds a node without an
/// edge, and one with neither adds nothing.
pub fn of_result(rs: &ResultSet, spec: GraphSpec, fmt: &CellFormatter) -> Graph {
    of_result_capped(rs, spec, fmt, MAX_NODES, MAX_EDGES)
}

fn of_result_capped(rs: &ResultSet, spec: GraphSpec, fmt: &CellFormatter, max_nodes: usize, max_edges: usize) -> Graph {
    let mut b = Builder::new(max_nodes, max_edges);
    each_row(rs, spec, fmt, |from, to| b.add(from, to));
    b.finish()
}

/// The part of the graph that leads to `target`: the node, what points to it, what points to
/// those, and the edges between them. It reads every row, so it finds nodes that
/// [`of_result`] leaves out. `None` when no row in view names the node.
pub fn leading_to(rs: &ResultSet, spec: GraphSpec, fmt: &CellFormatter, target: &Key) -> Option<Graph> {
    leading_to_capped(rs, spec, fmt, target, MAX_NODES, MAX_EDGES)
}

fn leading_to_capped(rs: &ResultSet, spec: GraphSpec, fmt: &CellFormatter, target: &Key, max_nodes: usize, max_edges: usize) -> Option<Graph> {
    let mut named = false;
    let mut into: HashMap<Key, Vec<Key>> = HashMap::new();
    each_row(rs, spec, fmt, |from, to| {
        named |= from.as_ref() == Some(target) || to.as_ref() == Some(target);
        if let Some((from, to)) = from.zip(to) {
            into.entry(to).or_default().push(from);
        }
    });
    if !named {
        return None;
    }
    let mut keep: HashSet<&Key> = HashSet::from([target]);
    let mut queue: VecDeque<&Key> = VecDeque::from([target]);
    while let Some(k) = queue.pop_front() {
        queue.extend(into.get(k).into_iter().flatten().filter(|f| keep.insert(f)));
    }
    let mut b = Builder::new(max_nodes, max_edges);
    b.add(Some(target.clone()), None);
    each_row(rs, spec, fmt, |from, to| {
        if from.as_ref().is_some_and(|k| keep.contains(k)) && to.as_ref().is_some_and(|k| keep.contains(k)) {
            b.add(from, to);
        }
    });
    Some(b.finish())
}

/// The two nodes each row in view names.
fn each_row(rs: &ResultSet, spec: GraphSpec, fmt: &CellFormatter, mut f: impl FnMut(Option<Key>, Option<Key>)) {
    if spec.from >= rs.columns.len() || spec.to >= rs.columns.len() {
        return;
    }
    // kinds tell nodes apart only when both ends have one
    let kinds = kind_column(rs, spec.from).zip(kind_column(rs, spec.to));
    let places = kinds.map(|_| (workspace_column(rs, spec.from), workspace_column(rs, spec.to))).unwrap_or_default();
    for batch in rs.view_batches(65_536).flatten() {
        let texts = |c: usize| (batch.column(c).clone(), fmt.format_column(batch.column(c), &rs.columns[c]));
        let ends = [(texts(spec.from), kinds.map(|k| texts(k.0)), places.0.map(texts)), (texts(spec.to), kinds.map(|k| texts(k.1)), places.1.map(texts))];
        for r in 0..batch.num_rows() {
            let key = |i: usize| -> Option<Key> {
                let of = |c: &(ArrayRef, Arc<Vec<Arc<str>>>)| c.1.get(r).filter(|t| !c.0.is_null(r) && !t.is_empty()).map(|t| t.to_string());
                let (label, kind, place) = &ends[i];
                let label = of(label)?;
                let kind = match (kind.as_ref().and_then(of), place.as_ref().and_then(of)) {
                    (Some(k), Some(p)) => Some(format!("{k} · {p}")),
                    (k, p) => k.or(p),
                };
                Some((label, kind))
            };
            f(key(0), key(1));
        }
    }
}

/// Nodes and edges in the order rows name them, up to a number of each.
struct Builder {
    max_nodes: usize,
    max_edges: usize,
    ids: HashMap<Key, usize>,
    nodes: Vec<Key>,
    edge_ids: HashMap<(usize, usize), usize>,
    edges: Vec<(usize, usize, usize)>,
    left_out: usize,
}

impl Builder {
    fn new(max_nodes: usize, max_edges: usize) -> Self {
        Self { max_nodes, max_edges, ids: HashMap::new(), nodes: Vec::new(), edge_ids: HashMap::new(), edges: Vec::new(), left_out: 0 }
    }

    fn add(&mut self, from: Option<Key>, to: Option<Key>) {
        let new = [&from, &to].into_iter().flatten().filter(|k| !self.ids.contains_key(*k)).count();
        let new = if new == 2 && from == to { 1 } else { new };
        if self.nodes.len() + new > self.max_nodes {
            self.left_out += 1;
            return;
        }
        if self.edges.len() >= self.max_edges && from.is_some() && to.is_some() {
            let known = |k: &Option<Key>| k.as_ref().and_then(|k| self.ids.get(k).copied());
            if !known(&from).zip(known(&to)).is_some_and(|e| self.edge_ids.contains_key(&e)) {
                self.left_out += 1;
                return;
            }
        }
        let (from, to) = (from.map(|k| self.id(k)), to.map(|k| self.id(k)));
        if let Some(e) = from.zip(to) {
            let i = *self.edge_ids.entry(e).or_insert_with(|| {
                self.edges.push((e.0, e.1, 0));
                self.edges.len() - 1
            });
            self.edges[i].2 += 1;
        }
    }

    fn id(&mut self, k: Key) -> usize {
        *self.ids.entry(k).or_insert_with_key(|k| {
            self.nodes.push(k.clone());
            self.nodes.len() - 1
        })
    }

    fn finish(self) -> Graph {
        Graph { left_out: self.left_out, ..Graph::new(self.nodes, &self.edges) }
    }
}

/// One thing in a column of the layout: a node, or a point where a longer edge passes through.
struct Slot {
    node: Option<usize>,
    before: Vec<usize>,
    after: Vec<usize>,
    x: f32,
    /// The middle.
    y: f32,
}

impl Graph {
    /// Lay out `nodes` (a label and a kind) and `edges` (from, to, rows). Edges to nodes that
    /// don't exist are dropped.
    pub fn new(nodes: Vec<(String, Option<String>)>, edges: &[(usize, usize, usize)]) -> Self {
        let n = nodes.len();
        let node_h = if nodes.iter().any(|(_, k)| k.is_some()) { NODE_H_KIND } else { NODE_H };
        let mut g = Graph {
            nodes: nodes.into_iter().map(|(label, kind)| Node { label, kind, x: 0.0, y: 0.0 }).collect(),
            edges: edges.iter().filter(|e| e.0 < n && e.1 < n).map(|&(from, to, rows)| Edge { from, to, rows, path: Vec::new() }).collect(),
            node_h,
            ..Default::default()
        };
        let down = forward(n, &g.edges);
        let layer = layers(n, &down);
        g.place(&down, &layer);
        g
    }

    /// The edges into and out of a node.
    pub fn degree(&self, node: usize) -> (usize, usize) {
        (self.edges.iter().filter(|e| e.to == node).count(), self.edges.iter().filter(|e| e.from == node).count())
    }

    /// Place each connected part by itself, then set the parts out in rows, the largest first.
    fn place(&mut self, down: &[Option<(usize, usize)>], layer: &[usize]) {
        let n = self.nodes.len();
        let mut part: Vec<usize> = (0..n).collect();
        fn root(part: &mut [usize], mut i: usize) -> usize {
            while part[i] != i {
                part[i] = part[part[i]];
                i = part[i];
            }
            i
        }
        for e in &self.edges {
            let (a, b) = (root(&mut part, e.from), root(&mut part, e.to));
            part[a.max(b)] = a.min(b);
        }
        let mut parts: Vec<(Vec<usize>, Vec<usize>)> = Vec::new();
        let mut at: HashMap<usize, usize> = HashMap::new();
        for i in 0..n {
            let r = root(&mut part, i);
            let p = *at.entry(r).or_insert_with(|| {
                parts.push(Default::default());
                parts.len() - 1
            });
            parts[p].0.push(i);
        }
        for (i, e) in self.edges.iter().enumerate() {
            let r = root(&mut part, e.from);
            parts[at[&r]].1.push(i);
        }
        parts.sort_by_key(|p| std::cmp::Reverse(p.0.len()));
        let mut waypoints = MAX_WAYPOINTS;
        let sizes: Vec<(f32, f32)> = parts.iter().map(|(nodes, edges)| self.place_part(nodes, edges, down, layer, &mut waypoints)).collect();
        let area: f32 = sizes.iter().map(|(w, h)| (w + GAP_X) * (h + GAP_Y * 2.0)).sum();
        let wide = sizes.iter().map(|s| s.0).fold((area * 1.8).sqrt(), f32::max);
        let (mut x, mut y, mut tall) = (0f32, 0f32, 0f32);
        for ((nodes, edges), (w, h)) in parts.iter().zip(&sizes) {
            if x > 0.0 && x + w > wide {
                (x, y, tall) = (0.0, y + tall + GAP_Y * 2.0, 0.0);
            }
            for &i in nodes {
                self.nodes[i].x += x;
                self.nodes[i].y += y;
            }
            for &e in edges {
                self.edges[e].path.iter_mut().for_each(|p| *p = (p.0 + x, p.1 + y));
            }
            self.size = (self.size.0.max(x + w), self.size.1.max(y + h));
            tall = tall.max(*h);
            x += w + GAP_X;
        }
    }

    /// Place one connected part at the origin; returns its size.
    fn place_part(&mut self, nodes: &[usize], edges: &[usize], down: &[Option<(usize, usize)>], layer: &[usize], waypoints: &mut usize) -> (f32, f32) {
        let first = nodes.iter().map(|i| layer[*i]).min().unwrap_or(0);
        let last = nodes.iter().map(|i| layer[*i]).max().unwrap_or(0);
        let mut slots: Vec<Slot> = Vec::new();
        let mut cols: Vec<Vec<usize>> = vec![Vec::new(); last - first + 1];
        let mut slot_of: HashMap<usize, usize> = HashMap::new();
        let mut add = |slots: &mut Vec<Slot>, col: usize, node: Option<usize>| {
            slots.push(Slot { node, before: Vec::new(), after: Vec::new(), x: 0.0, y: 0.0 });
            cols[col].push(slots.len() - 1);
            slots.len() - 1
        };
        for &i in nodes {
            slot_of.insert(i, add(&mut slots, layer[i] - first, Some(i)));
        }
        let mut via: HashMap<usize, Vec<usize>> = HashMap::new();
        for &e in edges {
            let Some((a, b)) = down[e] else { continue };
            let between = layer[b] - layer[a] - 1;
            let mut at = slot_of[&a];
            if between > 0 && between <= *waypoints {
                *waypoints -= between;
                for l in layer[a] + 1..layer[b] {
                    let s = add(&mut slots, l - first, None);
                    slots[at].after.push(s);
                    slots[s].before.push(at);
                    via.entry(e).or_default().push(s);
                    at = s;
                }
            }
            let end = slot_of[&b];
            slots[at].after.push(end);
            slots[end].before.push(at);
        }
        // fewer crossings: order each column by where its neighbours are, down and up a few times
        let mut rank = vec![0f32; slots.len()];
        let set_rank = |rank: &mut [f32], col: &[usize]| col.iter().enumerate().for_each(|(i, s)| rank[*s] = (i as f32 + 0.5) / col.len() as f32);
        cols.iter().for_each(|c| set_rank(&mut rank, c));
        for sweep in 0..8 {
            let order: Vec<usize> = if sweep % 2 == 0 { (0..cols.len()).collect() } else { (0..cols.len()).rev().collect() };
            for c in order {
                let mut keyed: Vec<(f32, usize)> = cols[c]
                    .iter()
                    .map(|&s| {
                        let near = if sweep % 2 == 0 { &slots[s].before } else { &slots[s].after };
                        (if near.is_empty() { rank[s] } else { near.iter().map(|o| rank[*o]).sum::<f32>() / near.len() as f32 }, s)
                    })
                    .collect();
                keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
                cols[c] = keyed.into_iter().map(|k| k.1).collect();
                set_rank(&mut rank, &cols[c]);
            }
        }
        // the columns, each folded when it is long, centred on the tallest
        let node_h = self.node_h;
        let height = |s: &Slot| if s.node.is_some() { node_h } else { 0.0 };
        let (mut x, mut tall) = (0f32, 0f32);
        let mut runs: Vec<(Vec<usize>, f32)> = Vec::new();
        for col in &cols {
            for (i, run) in col.chunks(FOLD).enumerate() {
                if i > 0 {
                    x += NODE_W + GAP_X / 2.0;
                }
                let h = run.iter().map(|s| height(&slots[*s]) + GAP_Y).sum::<f32>() - GAP_Y;
                tall = tall.max(h);
                run.iter().for_each(|s| slots[*s].x = x);
                runs.push((run.to_vec(), h));
            }
            x += NODE_W + GAP_X;
        }
        for (run, h) in runs {
            let mut y = (tall - h) / 2.0;
            for s in run {
                let sh = height(&slots[s]);
                slots[s].y = y + sh / 2.0;
                y += sh + GAP_Y;
            }
        }
        for s in &slots {
            if let Some(i) = s.node {
                (self.nodes[i].x, self.nodes[i].y) = (s.x, s.y - node_h / 2.0);
            }
        }
        for &e in edges {
            let Some((a, b)) = down[e] else { continue };
            let (a_slot, b_slot) = (&slots[slot_of[&a]], &slots[slot_of[&b]]);
            let mut path = vec![(a_slot.x + NODE_W, a_slot.y)];
            for s in via.get(&e).into_iter().flatten() {
                path.push((slots[*s].x, slots[*s].y));
                path.push((slots[*s].x + NODE_W, slots[*s].y));
            }
            path.push((b_slot.x, b_slot.y));
            if a != self.edges[e].from {
                path.reverse();
            }
            self.edges[e].path = path;
        }
        (x - GAP_X, tall)
    }
}

/// Each edge as the layout follows it: turned around when it closes a cycle, `None` when it goes
/// from a node to itself.
fn forward(n: usize, edges: &[Edge]) -> Vec<Option<(usize, usize)>> {
    let mut out: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut fed = vec![false; n];
    for (i, e) in edges.iter().enumerate().filter(|(_, e)| e.from != e.to) {
        out[e.from].push(i);
        fed[e.to] = true;
    }
    let mut back: HashSet<usize> = HashSet::new();
    // 0 not seen, 1 on the way here, 2 done
    let mut state = vec![0u8; n];
    for start in (0..n).filter(|i| !fed[*i]).chain((0..n).filter(|i| fed[*i])) {
        if state[start] != 0 {
            continue;
        }
        state[start] = 1;
        let mut stack = vec![(start, 0)];
        while let Some((node, next)) = stack.last_mut() {
            let Some(&e) = out[*node].get(*next) else {
                state[*node] = 2;
                stack.pop();
                continue;
            };
            *next += 1;
            let to = edges[e].to;
            match state[to] {
                0 => {
                    state[to] = 1;
                    stack.push((to, 0));
                }
                1 => {
                    back.insert(e);
                }
                _ => {}
            }
        }
    }
    edges.iter().enumerate().map(|(i, e)| (e.from != e.to).then_some(if back.contains(&i) { (e.to, e.from) } else { (e.from, e.to) })).collect()
}

/// The column of each node: one past the furthest node that points to it. A node nothing points to
/// goes next to the first one it points to.
fn layers(n: usize, down: &[Option<(usize, usize)>]) -> Vec<usize> {
    let mut out: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut waits = vec![0usize; n];
    for (a, b) in down.iter().flatten() {
        out[*a].push(*b);
        waits[*b] += 1;
    }
    let sources: Vec<usize> = (0..n).filter(|i| waits[*i] == 0).collect();
    let mut layer = vec![0usize; n];
    let mut ready: VecDeque<usize> = sources.iter().copied().collect();
    while let Some(i) = ready.pop_front() {
        for &to in &out[i] {
            layer[to] = layer[to].max(layer[i] + 1);
            waits[to] -= 1;
            if waits[to] == 0 {
                ready.push_back(to);
            }
        }
    }
    for i in sources {
        if let Some(nearest) = out[i].iter().map(|o| layer[*o]).min() {
            layer[i] = nearest - 1;
        }
    }
    layer
}

#[cfg(test)]
mod tests {
    use super::*;
    use arrow::array::{ArrayRef, RecordBatch, StringArray};
    use cobalt_core::{ColumnInfo, SqlType};
    use std::sync::Arc;

    fn result(names: &[&str], rows: &[&[Option<&str>]]) -> Arc<ResultSet> {
        let cols: Vec<ColumnInfo> = names.iter().enumerate().map(|(i, n)| ColumnInfo::new(*n, SqlType::NVarChar { len: Some(50) }, true, i)).collect();
        let empty = ResultSet::from_batches(0, cols.clone(), Vec::new());
        let arrays: Vec<ArrayRef> = (0..names.len()).map(|c| Arc::new(StringArray::from(rows.iter().map(|r| r[c]).collect::<Vec<_>>())) as ArrayRef).collect();
        ResultSet::from_batches(0, cols, vec![RecordBatch::try_new(empty.schema.clone(), arrays).unwrap()])
    }

    fn graph(edges: &[(usize, usize)]) -> Graph {
        let n = edges.iter().map(|e| e.0.max(e.1) + 1).max().unwrap_or(0);
        Graph::new((0..n).map(|i| (i.to_string(), None)).collect(), &edges.iter().map(|e| (e.0, e.1, 1)).collect::<Vec<_>>())
    }

    /// No two nodes overlap, and no edge runs through a node it doesn't belong to.
    fn clear(g: &Graph) {
        for (i, a) in g.nodes.iter().enumerate() {
            assert!(a.x >= 0.0 && a.y >= 0.0 && a.x + NODE_W <= g.size.0 + 0.1 && a.y + g.node_h <= g.size.1 + 0.1, "{a:?} is outside {:?}", g.size);
            for b in &g.nodes[i + 1..] {
                assert!((a.x - b.x).abs() >= NODE_W || (a.y - b.y).abs() >= g.node_h, "{a:?} is on {b:?}");
            }
            for e in &g.edges {
                for p in e.path.windows(2).filter(|p| p[0].1 == p[1].1 && e.from != i && e.to != i) {
                    let (l, r) = (p[0].0.min(p[1].0), p[0].0.max(p[1].0));
                    assert!(r <= a.x || l >= a.x + NODE_W || p[0].1 <= a.y || p[0].1 >= a.y + g.node_h, "{e:?} runs through {a:?}");
                }
            }
        }
    }

    #[test]
    fn rows_become_edges_once_with_a_count() {
        let rs = result(&["a", "b"], &[&[Some("x"), Some("y")], &[Some("x"), Some("y")], &[Some("y"), Some("z")], &[None, Some("alone")], &[None, None]]);
        let g = of_result(&rs, default_spec(&rs, &[]).unwrap(), &CellFormatter::default());
        assert_eq!(g.nodes.iter().map(|n| n.label.as_str()).collect::<Vec<_>>(), ["x", "y", "z", "alone"]);
        assert_eq!(g.edges.iter().map(|e| (e.from, e.to, e.rows)).collect::<Vec<_>>(), [(0, 1, 2), (1, 2, 1)]);
        assert_eq!((g.left_out, g.degree(1)), (0, (1, 1)));
        clear(&g);
    }

    #[test]
    fn a_name_with_two_kinds_is_two_nodes() {
        let rs = result(&["From", "From type", "To", "To type"], &[&[Some("Load"), Some("Notebook"), Some("Sales"), Some("Lakehouse")], &[Some("Report"), Some("Report"), Some("Sales"), Some("SQLEndpoint")]]);
        let spec = default_spec(&rs, &[]).unwrap();
        assert_eq!(spec, GraphSpec { from: 0, to: 2 });
        let g = of_result(&rs, spec, &CellFormatter::default());
        assert_eq!((g.nodes.len(), g.node_h), (4, NODE_H_KIND));
        assert_eq!(g.nodes[3].kind.as_deref(), Some("SQLEndpoint"));
        clear(&g);
    }

    #[test]
    fn a_name_in_two_workspaces_is_two_nodes() {
        let rs = result(
            &["From", "From type", "To", "To type", "To workspace"],
            &[&[Some("Load"), Some("Notebook"), Some("Sales"), Some("Lakehouse"), Some("")], &[Some("Copy"), Some("Notebook"), Some("Sales"), Some("Lakehouse"), Some("Test")]],
        );
        let g = of_result(&rs, default_spec(&rs, &[]).unwrap(), &CellFormatter::default());
        assert_eq!(g.nodes.iter().map(|n| n.kind.as_deref().unwrap()).collect::<Vec<_>>(), ["Notebook", "Lakehouse", "Notebook", "Lakehouse · Test"]);
    }

    #[test]
    fn what_leads_to_a_node() {
        let row = |a, b| [Some(a), Some(b)];
        // report -> model -> lake <- notebook; model -> other; pipeline and notebook use each other
        let rows = [row("report", "model"), row("model", "lake"), row("model", "other"), row("notebook", "lake"), row("pipeline", "notebook"), row("notebook", "pipeline"), [Some("alone"), None]];
        let rs = result(&["from", "to"], &rows.iter().map(|r| r.as_slice()).collect::<Vec<_>>());
        let of = |t: &str, nodes| leading_to_capped(&rs, GraphSpec { from: 0, to: 1 }, &CellFormatter::default(), &(t.to_string(), None), nodes, 100);
        let names = |g: &Graph| g.nodes.iter().map(|n| n.label.clone()).collect::<Vec<_>>();
        let g = of("lake", 100).unwrap();
        assert_eq!(names(&g), ["lake", "report", "model", "notebook", "pipeline"]);
        assert_eq!((g.edges.len(), g.left_out), (5, 0));
        clear(&g);
        assert_eq!(names(&of("model", 100).unwrap()), ["model", "report"]);
        // nothing uses these, and one isn't there
        assert_eq!((names(&of("report", 100).unwrap()), names(&of("alone", 100).unwrap())), (vec!["report".to_string()], vec!["alone".to_string()]));
        assert!(of("missing", 100).is_none());
        assert_eq!(of("lake", 3).unwrap().left_out, 3);
    }

    #[test]
    fn the_columns_to_start_with() {
        let spec = |names: &[&str], sel: &[usize]| default_spec(&result(names, &[]), sel).map(|s| (s.from, s.to));
        assert_eq!(spec(&["n", "source_id", "TargetId"], &[]), Some((1, 2)));
        assert_eq!(spec(&["to", "from"], &[]), Some((1, 0)));
        assert_eq!(spec(&["name", "id", "parent_id"], &[]), Some((2, 1)));
        assert_eq!(spec(&["customer", "product", "n"], &[]), Some((0, 1)));
        assert_eq!(spec(&["from", "to", "via"], &[0, 2]), Some((0, 2)));
        assert_eq!(spec(&["only"], &[]), None);
    }

    #[test]
    fn the_caps_leave_rows_out_and_count_them() {
        let names: Vec<String> = (0..12).map(|i| format!("n{i}")).collect();
        let rows: Vec<[Option<&str>; 2]> = names.windows(2).map(|w| [Some(w[0].as_str()), Some(w[1].as_str())]).chain([[Some("n0"), Some("n2")]]).collect();
        let rs = result(&["from", "to"], &rows.iter().map(|r| r.as_slice()).collect::<Vec<_>>());
        let of = |nodes, edges| of_result_capped(&rs, GraphSpec { from: 0, to: 1 }, &CellFormatter::default(), nodes, edges);
        // five nodes hold the first four edges; the last row joins two that are there
        let g = of(5, 100);
        assert_eq!((g.nodes.len(), g.edges.len(), g.left_out), (5, 5, 7));
        let g = of(100, 3);
        assert_eq!((g.nodes.len(), g.edges.len(), g.left_out), (4, 3, 9));
    }

    #[test]
    fn edges_point_right_except_the_one_that_closes_a_cycle() {
        let g = graph(&[(0, 1), (1, 2), (2, 0), (2, 2)]);
        assert!(g.nodes[0].x < g.nodes[1].x && g.nodes[1].x < g.nodes[2].x);
        let back = &g.edges[2].path;
        assert!(back.first().unwrap().0 > back.last().unwrap().0);
        assert!(g.edges[3].path.is_empty());
        clear(&g);
    }

    #[test]
    fn a_long_edge_goes_around_the_nodes_between() {
        let g = graph(&[(0, 1), (1, 2), (2, 3), (0, 3)]);
        assert_eq!(g.edges[3].path.len(), 6);
        clear(&g);
    }

    #[test]
    fn a_wide_fan_folds_and_parts_sit_side_by_side() {
        let g = graph(&(1..200).map(|i| (0, i)).collect::<Vec<_>>());
        clear(&g);
        assert!(g.size.1 < 2_000.0, "{:?}", g.size);
        let g = graph(&(0..100).map(|i| (i * 2, i * 2 + 1)).collect::<Vec<_>>());
        clear(&g);
        assert!(g.size.0 > 1_000.0 && g.size.0 < g.size.1 * 4.0, "{:?}", g.size);
        clear(&graph(&[]));
    }
}
