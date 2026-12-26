//! The Servers sidebar: the Local Spark, Local and Analysis Services roots, then the connection
//! library (groups → servers → databases) with the object explorer under each database (folders,
//! schemas, objects, columns, keys, indexes, parameters) and the model explorer under each
//! semantic model. The tree is flattened from the workbench state each frame (`tree::rows`) and
//! drawn as a virtual list, so thousands of objects stay fast. Clicks, double clicks, context
//! menus and drag and drop raise the egui tree's `TreeAction`s, handled by `ops::tree_action`.
//!
//! Accessible names match the egui tree: `server: local`, `database: cobalt_test`,
//! `group: Prod`, `folder: Tables`, `Table: dbo.Customers`, `column: id`, `local table x`.

pub(crate) mod menu;
mod model;
pub(crate) mod tree;

use crate::app::CobaltView;
use crate::kit::{icon, ph};
use cobalt_core::{GroupId, ObjectKind, ObjectRef, ProfileId};
use cobalt_local::TableSource;
use cobalt_workbench::actions::TreeAction;
use cobalt_workbench::localq;
use cobalt_workbench::state::{Folder, Loadable, SubFolder};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    menu::ContextMenuExt as _,
    tooltip::Tooltip,
    v_flex, ActiveTheme as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use tree::{LocalTable, Roots, Row, RowKind, Tint};

const ROW_H: f32 = 24.;

/// Widget state the Servers pane keeps between frames.
pub struct State {
    pub filter: Entity<InputState>,
    /// This frame's rows (the virtual list draws a window of them).
    rows: Rc<Vec<Row>>,
    scroll: UniformListScrollHandle,
    /// The Spark session's (ready, starting), for the Local Spark menu.
    spark: (bool, bool),
    /// The per-database object filter boxes (databases with more than 40 objects).
    db_filters: HashMap<(ProfileId, String), Entity<InputState>>,
    /// A folder's own filter box (folder menu → Filter…).
    folder_filters: HashMap<(ProfileId, String, Folder), Entity<InputState>>,
}

impl State {
    pub fn new(window: &mut Window, cx: &mut Context<CobaltView>) -> Self {
        let filter = text_box(window, cx, "Filter servers", String::new());
        Self { filter, rows: Rc::new(Vec::new()), scroll: UniformListScrollHandle::new(), spark: (false, false), db_filters: HashMap::new(), folder_filters: HashMap::new() }
    }
}

/// A one-line input that redraws the window as it is typed in.
fn text_box(window: &mut Window, cx: &mut Context<CobaltView>, placeholder: &str, value: String) -> Entity<InputState> {
    let placeholder = placeholder.to_string();
    let e = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).default_value(value));
    cx.subscribe(&e, |_, _, _: &InputEvent, cx| cx.notify()).detach();
    e
}

/// A server row being dragged (reorder, or into a group).
pub struct DragServer(pub ProfileId);
/// A group row being dragged (reorder among its siblings).
pub struct DragGroup(pub GroupId);

/// What follows the pointer while a row is dragged.
struct DragPreview(SharedString);

impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div().px_2().py_1().rounded_md().bg(theme.popover).border_1().border_color(theme.border).text_sm().text_color(theme.foreground).child(self.0.clone())
    }
}

/// The theme colours the rows use, resolved once per frame.
#[derive(Clone, Copy)]
struct Palette {
    fg: Hsla,
    muted: Hsla,
    faint: Hsla,
    accent: Hsla,
    success: Hsla,
    warning: Hsla,
    error: Hsla,
    hover: Hsla,
    active: Hsla,
}

impl Palette {
    fn of(cx: &App) -> Palette {
        let t = cx.theme();
        Palette { fg: t.foreground, muted: t.muted_foreground, faint: t.muted_foreground.opacity(0.7), accent: t.primary, success: t.success, warning: t.warning, error: t.danger, hover: t.list_hover, active: t.list_active }
    }
    fn tint(&self, t: Tint) -> Hsla {
        match t {
            Tint::Muted => self.muted,
            Tint::Faint => self.faint,
            Tint::Accent => self.accent,
            Tint::Success => self.success,
            Tint::Warning => self.warning,
            Tint::Error => self.error,
            Tint::Rgb(r, g, b) => rgb(((r as u32) << 16) | ((g as u32) << 8) | b as u32).into(),
        }
    }
}

/// A local-engine table as the tree shows it.
fn local_tables(v: &CobaltView) -> Vec<LocalTable> {
    v.wb
        .local
        .tables()
        .iter()
        .map(|t| LocalTable {
            name: t.name.clone(),
            detail: localq::local_tree_detail(t),
            is_result: matches!(t.source, TableSource::Result { .. }),
            is_scratch: matches!(t.source, TableSource::Scratch { .. }),
            live: t.live,
            columns: t.columns.iter().map(|c| (c.name.clone(), c.sql_type.to_string())).collect(),
        })
        .collect()
}

/// Input text into the state; filter boxes whose folder filter was closed are dropped.
fn sync_inputs(v: &mut CobaltView, cx: &mut Context<CobaltView>) {
    let filter = v.servers_ui.filter.read(cx).value().to_string();
    if filter != v.wb.state.library.filter {
        v.wb.state.library.filter = filter;
    }
    let lib = &mut v.wb.state.library;
    let ui = &mut v.servers_ui;
    ui.db_filters.retain(|(p, db), _| lib.servers.get(p).is_some_and(|n| n.db_nodes.contains_key(db)));
    for ((p, db), e) in &ui.db_filters {
        let val = e.read(cx).value().to_string();
        if let Some(d) = lib.servers.get_mut(p).and_then(|n| n.db_nodes.get_mut(db)) {
            if d.filter != val {
                d.filter = val;
            }
        }
    }
    ui.folder_filters.retain(|(p, db, f), _| lib.servers.get(p).and_then(|n| n.db_nodes.get(db)).is_some_and(|d| d.filter_open.contains(f)));
    for ((p, db, f), e) in &ui.folder_filters {
        let val = e.read(cx).value().to_string();
        if let Some(d) = lib.servers.get_mut(p).and_then(|n| n.db_nodes.get_mut(db)) {
            if d.folder_filters.get(f).map(|s| *s != val).unwrap_or(!val.is_empty()) {
                d.folder_filters.insert(*f, val);
            }
        }
    }
}

/// The Servers pane: header, filter, the tree.
pub fn render(v: &mut CobaltView, _window: &mut Window, cx: &mut Context<CobaltView>) -> AnyElement {
    sync_inputs(v, cx);
    let (spark, toasts) = v.wb.with_cx(|s, c| cobalt_workbench::sparkq::root(s, c));
    v.add_toasts(toasts);
    let local = local_tables(v);
    let state = &v.wb.state;
    let active = state.active();
    let roots = Roots {
        spark: &spark,
        spark_active: active.is_some_and(|t| t.spark.is_some()),
        local: &local,
        local_active: active.is_some_and(|t| t.local.is_some()),
        active_profile: active.and_then(|t| t.profile.as_ref()).map(|p| p.id),
    };
    let rows = tree::rows(state, &roots);
    v.servers_ui.spark = (spark.ready, spark.starting);
    let n = rows.len();
    v.servers_ui.rows = Rc::new(rows);
    let pal = Palette::of(cx);

    let list = uniform_list(
        "servers-tree",
        n,
        cx.processor(|this: &mut CobaltView, range: Range<usize>, window, cx| {
            let rows = this.servers_ui.rows.clone();
            let pal = Palette::of(cx);
            range.filter_map(|i| rows.get(i)).map(|r| row_element(this, r, &pal, window, cx)).collect::<Vec<_>>()
        }),
    )
    .track_scroll(&v.servers_ui.scroll)
    .flex_1()
    .min_h_0();

    let tool = |id: &'static str, glyph: &'static str, name: &'static str, tip: &'static str| Button::new(id).xsmall().ghost().accessibility_label(name).tooltip(tip).child(icon(glyph));
    let header = h_flex()
        .px_2()
        .h(px(30.))
        .justify_between()
        .child(div().text_xs().font_weight(FontWeight::BOLD).text_color(pal.muted).child("SERVERS"))
        .child(
            h_flex()
                .gap_0p5()
                .child(tool("collapse-all", ph::ARROWS_IN_LINE_VERTICAL, "Collapse all", "Collapse all").on_click(cx.listener(|v, _, _, cx| {
                    for s in v.wb.state.library.servers.values_mut() {
                        s.expanded = false;
                    }
                    cx.notify();
                })))
                .child(tool("new-group", ph::FOLDER_PLUS, "New server group", "New server group").on_click(cx.listener(|v, _, window, cx| v.tree_actions(vec![TreeAction::NewGroup], window, cx))))
                .child(tool("open-sqlite", ph::FILE_SQL, "open sqlite database", "Open a database file (SQLite, DuckDB, or a bacpac) as a connection…").on_click(cx.listener(|v, _, window, cx| v.tree_actions(vec![TreeAction::OpenSqlite], window, cx))))
                .child(tool("new-connection", ph::PLUS, "New connection", "New connection (Ctrl+Shift+N)").on_click(cx.listener(|v, _, window, cx| v.tree_actions(vec![TreeAction::NewConnection { group: None }], window, cx)))),
        );
    v_flex()
        .size_full()
        .child(header)
        .child(div().px_2().pb_1().child(Input::new(&v.servers_ui.filter).small().aria_label("Filter servers").prefix(icon(ph::MAGNIFYING_GLASS).text_color(pal.muted))))
        .child(div().h(px(1.)).bg(cx.theme().border))
        .child(list)
        .into_any_element()
}

/// One row of the tree.
fn row_element(v: &mut CobaltView, row: &Row, pal: &Palette, window: &mut Window, cx: &mut Context<CobaltView>) -> AnyElement {
    if matches!(row.kind, RowKind::DbFilter { .. } | RowKind::FolderFilter { .. }) {
        return filter_row(v, row, pal, window, cx);
    }
    // the scripts tree rows use, for the font suggestion (as the egui tree rows note them)
    cobalt_workbench::font_packs::note_system(&row.label);
    if let Some(d) = &row.detail {
        cobalt_workbench::font_packs::note_system(d);
    }
    let pal = *pal;
    let indent = 4. + 14. * row.depth as f32;
    let caret = match row.expanded {
        Some(_) if row.loading => ph::CIRCLE_NOTCH,
        Some(true) => ph::CARET_DOWN,
        Some(false) => ph::CARET_RIGHT,
        None => "",
    };
    let mut el = h_flex()
        .id(SharedString::from(row.key.clone()))
        .role(Role::Button)
        .aria_label(row.a11y.clone())
        .test_support()
        .w_full()
        .h(px(ROW_H))
        .flex_shrink_0()
        .pl(px(indent))
        .pr_2()
        .gap_1()
        .text_sm()
        .whitespace_nowrap()
        .overflow_hidden()
        .rounded_sm()
        .cursor_pointer()
        .when(row.selected, |d| d.bg(pal.active))
        .hover(|s| s.bg(pal.hover))
        .child(div().w(px(14.)).flex_shrink_0().text_size(px(11.)).text_color(pal.muted).child(icon(caret)))
        .when_some(row.dot, |d, dot| d.child(div().size(px(8.)).flex_shrink_0().rounded_full().bg(pal.tint(dot))))
        .when(!row.icon.is_empty(), |d| d.child(icon(row.icon).flex_shrink_0().text_color(pal.tint(row.icon_tint))))
        // a long name ends in an ellipsis; the detail gives way first
        .child(div().min_w_0().overflow_hidden().text_ellipsis().text_color(row.label_tint.map(|t| pal.tint(t)).unwrap_or(pal.fg)).child(row.label.clone()))
        .when(row.lock, |d| d.child(icon(ph::LOCK_SIMPLE).flex_shrink_0().text_xs().text_color(pal.faint)))
        .when_some(row.detail.clone(), |d, det| d.child(div().min_w_0().flex_shrink(1000.).overflow_hidden().text_ellipsis().text_xs().text_color(pal.faint).child(det)));
    if let Some(open) = row.expanded {
        // egui reports an open row as selected; both are set so either check reads it
        el = el.aria_expanded(open).aria_selected(open);
    }

    // a Retry button on a failed catalog or model
    let retry = match &row.kind {
        RowKind::TabularRetry(i) => v.wb.state.tabular.profiles.get(*i).map(|p| TreeAction::TabularRefresh(p.id)),
        RowKind::Model(m) => model::retry(m).map(TreeAction::Model),
        _ => None,
    };
    if let Some(a) = retry {
        el = el.child(Button::new("retry").xsmall().ghost().label("Retry").on_click(cx.listener(move |v, _, window, cx| v.tree_actions(vec![a.clone()], window, cx))));
    }

    let kind = row.kind.clone();
    el = el.on_click(cx.listener(move |v, e: &ClickEvent, window, cx| on_click(v, &kind, e.click_count(), window, cx)));
    // assistive tech expands and collapses a row the way a click on its caret does
    if let Some(open) = row.expanded {
        let toggle = |want_open: bool| {
            let (weak, kind) = (cx.entity().downgrade(), row.kind.clone());
            move |_: Option<&gpui::accesskit::ActionData>, window: &mut Window, cx: &mut App| {
                if open != want_open {
                    let _ = weak.update(cx, |v, cx| on_click(v, &kind, 1, window, cx));
                }
            }
        };
        el = el.on_a11y_action(AccessibleAction::Expand, toggle(true)).on_a11y_action(AccessibleAction::Collapse, toggle(false));
    }

    // hover: the Describe card for tables and views (columns fetched on first hover), else text
    match &row.kind {
        RowKind::Object { profile, obj, .. } if tree::describable(obj.kind) => {
            let weak = cx.entity().downgrade();
            let (p, o) = (*profile, obj.clone());
            el = el.tooltip(move |window, cx| {
                let (weak, o) = (weak.clone(), o.clone());
                Tooltip::element(move |_, cx| describe(&weak, p, &o, cx)).build(window, cx)
            });
            let o = obj.clone();
            el = el.on_hover(cx.listener(move |v, hovered: &bool, window, cx| {
                if *hovered {
                    load_describe(v, p, &o, window, cx);
                }
            }));
        }
        _ => {
            if let Some(tip) = row.tooltip.clone() {
                el = el.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx));
            }
        }
    }

    // drag and drop: servers reorder or join a group; groups reorder
    match &row.kind {
        RowKind::Server(id) => {
            let id = *id;
            let label = SharedString::from(row.label.clone());
            el = el
                .on_drag(DragServer(id), move |_, _, _, cx| {
                    let l = label.clone();
                    cx.new(|_| DragPreview(l))
                })
                .can_drop(move |any, _, _| any.downcast_ref::<DragServer>().is_some_and(|d| d.0 != id))
                .drag_over::<DragServer>(move |s, _, _, _| s.border_t_2().border_color(pal.accent))
                .on_drop(cx.listener(move |v, d: &DragServer, window, cx| {
                    if d.0 != id {
                        v.tree_actions(vec![TreeAction::PlaceProfile { profile: d.0, before: id }], window, cx);
                    }
                }));
        }
        RowKind::Group(g) => {
            let g = *g;
            let members: Rc<Vec<ProfileId>> = Rc::new(v.wb.state.library.profiles.iter().filter(|p| p.group == Some(g)).map(|p| p.id).collect());
            let label = SharedString::from(row.label.clone());
            let m2 = members.clone();
            el = el
                .on_drag(DragGroup(g), move |_, _, _, cx| {
                    let l = label.clone();
                    cx.new(|_| DragPreview(l))
                })
                .can_drop(move |any, _, _| {
                    // a server not in this group joins it; another group lands before this one
                    if let Some(d) = any.downcast_ref::<DragServer>() {
                        !members.contains(&d.0)
                    } else {
                        any.downcast_ref::<DragGroup>().is_some_and(|d| d.0 != g)
                    }
                })
                .drag_over::<DragServer>(move |s, _, _, _| s.border_1().border_color(pal.accent))
                .drag_over::<DragGroup>(move |s, _, _, _| s.border_t_2().border_color(pal.accent))
                .on_drop(cx.listener(move |v, d: &DragServer, window, cx| {
                    if !m2.contains(&d.0) {
                        v.tree_actions(vec![TreeAction::MoveProfile { profile: d.0, group: Some(g) }], window, cx);
                    }
                }))
                .on_drop(cx.listener(move |v, d: &DragGroup, window, cx| {
                    if d.0 != g {
                        v.tree_actions(vec![TreeAction::PlaceGroup { group: d.0, before: g }], window, cx);
                    }
                }));
        }
        // a table, view or other object drags its name into an editor
        RowKind::Object { obj, .. } => {
            let name = SharedString::from(obj.bracketed());
            el = el.on_drag(crate::kit::DragText(name), |d, _, _, cx| cx.new(|_| d.clone()));
        }
        _ => {}
    }

    let (ready, starting) = v.servers_ui.spark;
    let items = menu::items(&v.wb.state, row, ready, starting, &v.wb.settings.features);
    if items.is_empty() {
        return el.into_any_element();
    }
    let items = Rc::new(items);
    let weak = cx.entity().downgrade();
    el.context_menu(move |m, window, cx| menu::build(m, &items, &weak, window, cx)).into_any_element()
}

/// A click on a row: open or close it; a double click runs the row's action (new query, Select
/// Top, insert a name…), or opens and closes again when it has none.
fn on_click(v: &mut CobaltView, kind: &RowKind, count: usize, window: &mut Window, cx: &mut Context<CobaltView>) {
    if count >= 2 {
        if let Some(a) = tree::double_click_in(&v.wb.state, kind) {
            let editor = matches!(a, TreeAction::NewQuery { .. } | TreeAction::SelectTop { .. } | TreeAction::Script { .. } | TreeAction::InsertIntoEditor(_) | TreeAction::SparkQuery(_) | TreeAction::LocalQuery(_) | TreeAction::TabularQuery(..));
            v.tree_actions(vec![a], window, cx);
            if editor {
                v.focus_editor(window, cx);
            }
            return;
        }
    }
    let actions = tree::click(&mut v.wb.state, kind);
    v.tree_actions(actions, window, cx);
    cx.notify();
}

/// The database-wide object filter, or a folder's own filter with its close button.
fn filter_row(v: &mut CobaltView, row: &Row, pal: &Palette, window: &mut Window, cx: &mut Context<CobaltView>) -> AnyElement {
    let indent = 4. + 14. * row.depth as f32;
    let base = h_flex().id(SharedString::from(row.key.clone())).w_full().h(px(ROW_H)).flex_shrink_0().overflow_hidden().pl(px(indent)).pr_2().gap_1();
    match &row.kind {
        RowKind::DbFilter { profile, database } => {
            let key = (*profile, database.clone());
            let current = v.wb.state.library.servers.get(profile).and_then(|n| n.db_nodes.get(database)).map(|d| d.filter.clone()).unwrap_or_default();
            let input = match v.servers_ui.db_filters.get(&key) {
                Some(e) => e.clone(),
                None => {
                    let e = text_box(window, cx, "Filter objects", current);
                    v.servers_ui.db_filters.insert(key, e.clone());
                    e
                }
            };
            base.child(div().w(px(200.)).child(Input::new(&input).xsmall().aria_label("Filter objects").prefix(icon(ph::MAGNIFYING_GLASS).text_color(pal.muted)))).into_any_element()
        }
        RowKind::FolderFilter { profile, database, folder } => {
            let (profile, folder) = (*profile, *folder);
            let key = (profile, database.clone(), folder);
            let current = v.wb.state.library.servers.get(&profile).and_then(|n| n.db_nodes.get(database)).and_then(|d| d.folder_filters.get(&folder).cloned()).unwrap_or_default();
            let input = match v.servers_ui.folder_filters.get(&key) {
                Some(e) => e.clone(),
                None => {
                    let e = text_box(window, cx, &row.label, current);
                    e.update(cx, |s, cx| s.focus(window, cx));
                    v.servers_ui.folder_filters.insert(key, e.clone());
                    e
                }
            };
            let database = database.clone();
            base.child(div().w(px(180.)).child(Input::new(&input).xsmall().aria_label(row.a11y.clone())))
                .child(Button::new("clear-filter").xsmall().ghost().accessibility_label("Clear and hide the filter").tooltip("Clear and hide the filter").child(icon(ph::X)).on_click(cx.listener(move |v, _, _, cx| {
                    if let Some(d) = v.wb.state.library.servers.get_mut(&profile).and_then(|n| n.db_nodes.get_mut(&database)) {
                        d.folder_filters.remove(&folder);
                        d.filter_open.remove(&folder);
                    }
                    cx.notify();
                })))
                .into_any_element()
        }
        _ => base.into_any_element(),
    }
}

/// First hover on a table or view: fetch its columns (and a table's row count and size).
fn load_describe(v: &mut CobaltView, profile: ProfileId, obj: &ObjectRef, window: &mut Window, cx: &mut Context<CobaltView>) {
    let oid = obj.object_id.unwrap_or(0);
    let Some(dbn) = v.wb.state.library.servers.get(&profile).and_then(|n| n.db_nodes.get(&obj.database)) else { return };
    let mut actions = Vec::new();
    if !dbn.columns.contains_key(&oid) {
        actions.push(TreeAction::LoadObjectChildren { profile, obj: obj.clone(), sub: SubFolder::Columns });
    }
    if obj.kind == ObjectKind::Table && !dbn.stats.contains_key(&oid) {
        actions.push(TreeAction::LoadTableStats { profile, obj: obj.clone() });
    }
    if !actions.is_empty() {
        v.tree_actions(actions, window, cx);
    }
}

/// The Describe card: name, kind, rows and size, then the columns (name · type · nullability).
fn describe(view: &WeakEntity<CobaltView>, profile: ProfileId, obj: &ObjectRef, cx: &mut App) -> AnyElement {
    enum Cols {
        Loading,
        Failed(String),
        Loaded(Vec<(String, String, bool, bool)>),
    }
    let Some(view) = view.upgrade() else { return div().into_any_element() };
    let oid = obj.object_id.unwrap_or(0);
    let kusto = menu::is_kusto(&view.read(cx).wb.state, profile);
    let (cols, stats) = {
        let dbn = view.read(cx).wb.state.library.servers.get(&profile).and_then(|n| n.db_nodes.get(&obj.database));
        let cols = match dbn.and_then(|d| d.columns.get(&oid)) {
            Some(Loadable::Loaded(c)) => Cols::Loaded(c.iter().map(|c| (c.name.clone(), if kusto { cobalt_sql::kql::type_name(&c.sql_type) } else { c.sql_type.to_string() }, c.nullable, c.is_identity)).collect()),
            Some(Loadable::Failed(e)) => Cols::Failed(e.lines().next().unwrap_or("").to_string()),
            _ => Cols::Loading,
        };
        let stats = match dbn.and_then(|d| d.stats.get(&oid)) {
            Some(Loadable::Loaded(s)) => Some(tree::stats_text(s)),
            Some(Loadable::Loading) => Some("counting…".to_string()),
            _ => None,
        };
        (cols, stats)
    };
    let pal = Palette::of(cx);
    let head = h_flex()
        .gap_2()
        .child(div().font_weight(FontWeight::BOLD).child(obj.qualified()))
        .child(div().text_xs().text_color(pal.muted).child(if kusto { tree::kusto_label(obj.kind) } else { obj.kind.label() }))
        .when_some(stats, |d, s| d.child(div().text_xs().text_color(pal.faint).child(s)));
    let body = match cols {
        Cols::Loaded(cols) => {
            let n = cols.len();
            v_flex()
                .child(div().text_xs().text_color(pal.faint).child(format!("{n} column{}", if n == 1 { "" } else { "s" })))
                .children(cols.into_iter().take(60).map(|(name, ty, nullable, identity)| {
                    h_flex()
                        .gap_3()
                        .text_xs()
                        .child(div().min_w(px(140.)).font_family(crate::fonts::mono()).when(identity, |d| d.text_color(pal.accent)).child(name))
                        .child(div().min_w(px(110.)).font_family(crate::fonts::mono()).text_color(pal.muted).child(ty))
                        .when(!kusto, |d| d.child(div().text_color(pal.faint).child(if nullable { "null" } else { "not null" })))
                }))
                .when(n > 60, |d| d.child(div().text_xs().text_color(pal.faint).child(format!("… and {} more (expand Columns)", n - 60))))
        }
        Cols::Failed(e) => v_flex().child(div().text_xs().text_color(pal.error).child(e)),
        Cols::Loading => v_flex().child(div().text_xs().text_color(pal.muted).child("Loading columns…")),
    };
    v_flex().max_w(px(460.)).gap_1().child(head).child(body).child(div().text_xs().text_color(pal.faint).child(if kusto { "Double-click: take 1000" } else { "Double-click: SELECT TOP 1000" })).into_any_element()
}
