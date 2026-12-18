//! The Servers tree: the connection library as rows (groups, servers, databases), flattened from
//! the workbench state each frame and drawn as a virtual list. Clicks become `TreeAction`s, the
//! same ones the egui tree raises, handled by `ops::tree_action`.
//!
//! Accessible names match the egui tree: `server: local`, `database: cobalt_test`, `group: Prod`.

use cobalt_core::{ConnectionProfile, GroupId, ProfileId};
use cobalt_workbench::actions::TreeAction;
use cobalt_workbench::state::{AppState, Loadable};
use crate::app::CobaltView;
use cobalt_workbench::ops;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputState},
    v_flex, ActiveTheme as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;

#[derive(Clone, Debug, PartialEq)]
pub enum RowKind {
    Group(GroupId),
    Server(ProfileId),
    Database { profile: ProfileId, database: String },
    /// A note under a node (loading, an error, nothing here).
    Note,
}

#[derive(Clone, Debug)]
pub struct Row {
    pub kind: RowKind,
    pub depth: usize,
    pub label: String,
    pub detail: Option<String>,
    /// `Some(open)` for rows that open and close.
    pub expanded: Option<bool>,
    pub loading: bool,
    pub connected: bool,
    /// The accessible name (`server: local`).
    pub a11y: String,
}

impl Row {
    fn note(depth: usize, text: impl Into<String>) -> Row {
        let text = text.into();
        Row { kind: RowKind::Note, depth, a11y: text.clone(), label: text, detail: None, expanded: None, loading: false, connected: false }
    }
}

/// Every visible row, top to bottom.
pub fn rows(state: &AppState) -> Vec<Row> {
    let lib = &state.library;
    let filter = lib.filter.trim().to_lowercase();
    let matches = |p: &ConnectionProfile| filter.is_empty() || p.display_name().to_lowercase().contains(&filter) || p.server.to_lowercase().contains(&filter);
    let mut out = Vec::new();
    // ungrouped first, then groups (as the egui tree)
    for p in lib.profiles.iter().filter(|p| p.group.is_none() || !lib.groups.iter().any(|g| Some(g.id) == p.group)) {
        if matches(p) {
            server(state, p, 0, &mut out);
        }
    }
    for g in lib.groups.iter().filter(|g| g.parent.is_none()) {
        group(state, g.id, 0, &filter, &mut out);
    }
    if lib.profiles.is_empty() {
        out.push(Row::note(0, "No saved connections yet"));
    }
    out
}

fn group(state: &AppState, id: GroupId, depth: usize, filter: &str, out: &mut Vec<Row>) {
    let lib = &state.library;
    let Some(g) = lib.group(id) else { return };
    let open = lib.expanded_groups.contains(&id) || !filter.is_empty();
    out.push(Row { kind: RowKind::Group(id), depth, label: g.name.clone(), detail: None, expanded: Some(open), loading: false, connected: false, a11y: format!("group: {}", g.name) });
    if !open {
        return;
    }
    for child in lib.groups.iter().filter(|c| c.parent == Some(id)) {
        group(state, child.id, depth + 1, filter, out);
    }
    for p in lib.profiles.iter().filter(|p| p.group == Some(id)) {
        if filter.is_empty() || p.display_name().to_lowercase().contains(filter) || p.server.to_lowercase().contains(filter) {
            server(state, p, depth + 1, out);
        }
    }
}

fn server(state: &AppState, p: &ConnectionProfile, depth: usize, out: &mut Vec<Row>) {
    let node = state.library.servers.get(&p.id);
    let expanded = node.map(|n| n.expanded).unwrap_or(false);
    let connected = node.map(|n| n.engine.is_some() || n.creds.is_some()).unwrap_or(false);
    let loading = node.map(|n| n.databases.is_loading()).unwrap_or(false);
    let name = p.display_name();
    let engine = node.and_then(|n| n.engine.as_ref()).map(|e| e.short_label());
    let detail = match (p.read_only_guard, engine) {
        (true, Some(e)) => Some(format!("read-only · {e}")),
        (true, None) => Some("read-only".to_string()),
        (false, e) => e,
    };
    out.push(Row { kind: RowKind::Server(p.id), depth, a11y: format!("server: {name}"), label: name, detail, expanded: Some(expanded), loading, connected });
    if !expanded {
        return;
    }
    let Some(node) = node else { return };
    match &node.databases {
        Loadable::Loaded(dbs) => {
            for db in dbs.iter().filter(|d| node.show_system_dbs || !d.is_system) {
                let open = node.db_nodes.get(&db.name).map(|d| d.expanded).unwrap_or(false);
                let detail = if db.state != "ONLINE" && !db.state.is_empty() { Some(db.state.clone()) } else if db.is_read_only { Some("read-only".into()) } else { None };
                out.push(Row { kind: RowKind::Database { profile: p.id, database: db.name.clone() }, depth: depth + 1, a11y: format!("database: {}", db.name), label: db.name.clone(), detail, expanded: Some(open), loading: false, connected: true });
            }
        }
        Loadable::Loading => out.push(Row::note(depth + 1, "Loading…")),
        Loadable::Failed(e) => out.push(Row::note(depth + 1, format!("Couldn't load: {e}"))),
        Loadable::NotLoaded => {}
    }
}

/// A click on a row: open or close it, connecting or loading what it needs (as the egui tree).
pub fn click(state: &mut AppState, row: &RowKind) -> Vec<TreeAction> {
    let mut actions = Vec::new();
    match row {
        RowKind::Group(id) => {
            let g = &mut state.library.expanded_groups;
            if !g.remove(id) {
                g.insert(*id);
            }
        }
        RowKind::Server(id) => {
            let node = state.library.servers.entry(*id).or_default();
            if node.expanded {
                node.expanded = false;
            } else {
                node.expanded = true;
                let connected = node.engine.is_some() || node.creds.is_some();
                if !connected {
                    actions.push(TreeAction::ConnectServer(*id));
                } else if node.databases.needs_load() {
                    actions.push(TreeAction::RefreshServer(*id));
                }
            }
        }
        RowKind::Database { profile, database } => {
            let node = state.library.servers.entry(*profile).or_default();
            let dbn = node.db_nodes.entry(database.clone()).or_default();
            dbn.expanded = !dbn.expanded;
            if dbn.expanded && dbn.objects.needs_load() {
                actions.push(TreeAction::ExpandDatabase { profile: *profile, database: database.clone() });
            }
        }
        RowKind::Note => {}
    }
    actions
}

/// A double click: a new query on the server or database.
pub fn double_click(row: &RowKind) -> Option<TreeAction> {
    match row {
        RowKind::Server(id) => Some(TreeAction::NewQuery { profile: *id, database: None }),
        RowKind::Database { profile, database } => Some(TreeAction::NewQuery { profile: *profile, database: Some(database.clone()) }),
        _ => None,
    }
}

/// Widget state the Servers pane keeps between frames.
pub struct State {
    pub filter: Entity<InputState>,
}

impl State {
    pub fn new(window: &mut Window, cx: &mut Context<CobaltView>) -> Self {
        Self { filter: cx.new(|cx| InputState::new(window, cx).placeholder("Filter servers")) }
    }
}

/// The Servers pane: header, filter, the connection library with its databases.
pub fn render(v: &mut CobaltView, _window: &mut Window, cx: &mut Context<CobaltView>) -> AnyElement {
    let filter = v.servers_ui.filter.read(cx).value().to_string();
    if filter != v.wb.state.library.filter {
        v.wb.state.library.filter = filter;
    }
    let rows = rows(&v.wb.state);
    let theme = cx.theme().clone();
    let list = v_flex().id("servers").flex_1().min_h_0().overflow_y_scroll().children(rows.into_iter().enumerate().map(|(i, row)| {
        let kind = row.kind.clone();
        let kind2 = row.kind.clone();
        let chevron = match row.expanded {
            Some(true) => "▾",
            Some(false) => "▸",
            None => " ",
        };
        let dot = if row.connected && matches!(row.kind, RowKind::Server(_)) { theme.success } else { theme.muted_foreground };
        h_flex()
            .id(("srow", i))
            .role(Role::Button)
            .aria_label(row.a11y.clone())
            .test_support()
            .pl(px(8. + 14. * row.depth as f32))
            .pr_2()
            .h(px(24.))
            .gap_1()
            .text_sm()
            .hover(|s| s.bg(theme.list_hover))
            .child(div().w(px(12.)).text_color(theme.muted_foreground).child(chevron))
            .when(matches!(row.kind, RowKind::Server(_) | RowKind::Database { .. }), |d| d.child(div().size(px(7.)).rounded_full().bg(dot)))
            .child(div().child(row.label.clone()))
            .when_some(row.detail.clone(), |d, det| d.child(div().text_xs().text_color(theme.muted_foreground).child(det)))
            .when(row.loading, |d| d.child(div().text_xs().text_color(theme.muted_foreground).child("…")))
            .on_click(cx.listener(move |v, e: &ClickEvent, window, cx| {
                if e.click_count() >= 2 {
                    if let Some(a) = double_click(&kind2) {
                        v.tree_actions(vec![a], window, cx);
                        v.focus_editor(window, cx);
                    }
                } else {
                    let actions = click(&mut v.wb.state, &kind);
                    v.tree_actions(actions, window, cx);
                }
            }))
    }));
    v_flex()
        .size_full()
        .child(
            h_flex()
                .px_2()
                .h(px(30.))
                .justify_between()
                .child(div().text_xs().text_color(theme.muted_foreground).child("SERVERS"))
                .child(Button::new("new-connection").xsmall().ghost().label("+").tooltip("New connection").on_click(cx.listener(|v, _, _, cx| {
                    v.op(|s, c| ops::open_connection_dialog(s, c, None, None, None), cx);
                }))),
        )
        .child(div().px_2().pb_1().child(Input::new(&v.servers_ui.filter).small()))
        .child(list)
        .into_any_element()
}
