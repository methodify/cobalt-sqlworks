//! The command palette (Ctrl+Shift+P): fuzzy search over the commands and the saved connections;
//! `#name` searches the tables, views and procedures the catalog caches know (Go to Object).
//! Up and Down move, Enter runs, Escape or a click outside closes.

use crate::app::CobaltView;
use cobalt_core::{ObjectKind, ObjectRef, ProfileId};
use cobalt_workbench::actions::TreeAction;
use cobalt_workbench::commands::{Command, COMMANDS};
use cobalt_workbench::ops;
use cobalt_workbench::state::AppState;
use gpui_kit::component::input::{Enter, Escape, Input, InputState, MoveDown, MoveUp};
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;

const HINT: &str = "Type a command or connection name… (# to find a table, view or procedure)";

#[derive(Default)]
pub struct State {
    input: Option<Entity<InputState>>,
    /// The query last copied between the input and the state.
    synced: String,
    was_open: bool,
    scroll: ScrollHandle,
    /// The row last scrolled into view (the list only follows the selection when it moves).
    scrolled_to: Option<usize>,
}

#[derive(Clone, Debug)]
enum Item {
    Command(Command),
    Connect(ProfileId),
    /// A table, view or procedure known to the catalog cache (Go to Object).
    Object(ProfileId, ObjectRef),
}

/// The palette, when open.
pub fn render(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    let open = v.wb.state.palette_open;
    let st = &mut v.overlays_ui.palette;
    let input = st.input.get_or_insert_with(|| cx.new(|cx| InputState::new(window, cx).placeholder(HINT))).clone();
    if !open {
        if st.was_open {
            st.was_open = false;
            if v.wb.state.active().is_some() {
                v.focus_editor(window, cx);
            } else {
                window.focus(&v.focus, cx);
            }
        }
        return None;
    }
    // opened this frame: the input starts from the state's query ("#" for Go to Object) and has
    // the keyboard
    if !st.was_open {
        st.was_open = true;
        st.scrolled_to = None;
        let q = v.wb.state.palette_query.clone();
        st.synced = q.clone();
        input.update(cx, |i, cx| {
            i.set_value(q, window, cx);
            i.focus(window, cx);
        });
    }
    let typed = input.read(cx).value().to_string();
    if typed != st.synced {
        st.synced = typed.clone();
        v.wb.state.palette_query = typed;
        v.wb.state.palette_selected = 0;
    } else if v.wb.state.palette_query != st.synced {
        let q = v.wb.state.palette_query.clone();
        st.synced = q.clone();
        input.update(cx, |i, cx| i.set_value(q, window, cx));
    }
    v.wb.state.palette_just_opened = false;

    let query = v.wb.state.palette_query.clone();
    let object_mode = query.starts_with('#');
    let items = items(&v.wb.state, &v.wb.settings, &query);
    if v.wb.state.palette_selected >= items.len() {
        v.wb.state.palette_selected = 0;
    }
    let selected = v.wb.state.palette_selected;
    let st = &mut v.overlays_ui.palette;
    if !items.is_empty() && st.scrolled_to != Some(selected) {
        st.scrolled_to = Some(selected);
        st.scroll.scroll_to_item(selected);
    }
    let scroll = st.scroll.clone();
    let theme = cx.theme().clone();
    let n = items.len();

    let list = v_flex()
        .id("palette-list")
        .role(Role::List)
        .aria_label("palette results")
        .test_support()
        .max_h(px(400.))
        .overflow_y_scroll()
        .track_scroll(&scroll)
        .children(items.iter().enumerate().map(|(i, (_, item, text, detail))| {
            let is_sel = i == selected;
            let item = item.clone();
            let detail_el: AnyElement = match item {
                Item::Command(_) if !detail.is_empty() => Kbd::label(detail.clone()).into_any_element(),
                Item::Command(_) => div().into_any_element(),
                _ => div().text_xs().text_color(theme.muted_foreground).child(detail.clone()).into_any_element(),
            };
            h_flex()
                .id(("palette-item", i))
                .role(Role::Button)
                .aria_label(text.clone())
                .aria_selected(is_sel)
                .test_support()
                .h(px(28.))
                .px_2()
                .flex_shrink_0()
                .rounded_md()
                .justify_between()
                .gap_2()
                .when(is_sel, |d| d.bg(theme.accent).text_color(theme.accent_foreground))
                .when(!is_sel, |d| d.hover(|s| s.bg(theme.list_hover)))
                .child(div().text_sm().overflow_x_hidden().child(text.clone()))
                .child(detail_el)
                .on_click(cx.listener(move |v, _, window, cx| {
                    close(&mut v.wb.state);
                    run(v, item.clone(), window, cx);
                }))
        }))
        .when(items.is_empty(), |d| {
            d.child(div().px_2().py_1().text_sm().text_color(theme.muted_foreground).child(if object_mode {
                "No matching objects. Connect a tab or expand a database in Servers so its objects are known."
            } else {
                "No matches"
            }))
        });

    let chosen: Vec<Item> = items.into_iter().map(|(_, it, _, _)| it).collect();
    let card = v_flex()
        .id("palette")
        .role(Role::Dialog)
        .aria_label("Command palette")
        .test_support()
        .occlude()
        .w(px(640.))
        .max_w(relative(0.92))
        .p_2()
        .gap_2()
        .rounded_lg()
        .bg(theme.popover)
        .border_1()
        .border_color(theme.border)
        .shadow_lg()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .capture_action(cx.listener(move |v, _: &MoveDown, _, cx| {
            if n > 0 {
                v.wb.state.palette_selected = (v.wb.state.palette_selected + 1) % n;
            }
            cx.stop_propagation();
            cx.notify();
        }))
        .capture_action(cx.listener(move |v, _: &MoveUp, _, cx| {
            if n > 0 {
                v.wb.state.palette_selected = (v.wb.state.palette_selected + n - 1) % n;
            }
            cx.stop_propagation();
            cx.notify();
        }))
        .capture_action(cx.listener(move |v, _: &Enter, window, cx| {
            cx.stop_propagation();
            let item = chosen.get(v.wb.state.palette_selected).cloned();
            close(&mut v.wb.state);
            if let Some(item) = item {
                run(v, item, window, cx);
            }
            cx.notify();
        }))
        .capture_action(cx.listener(|v, _: &Escape, _, cx| {
            cx.stop_propagation();
            close(&mut v.wb.state);
            cx.notify();
        }))
        .child(Input::new(&input).aria_label("palette"))
        .child(list);
    // a click outside closes it
    Some(
        div()
            .id("palette-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .justify_center()
            .pt(px(80.))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v, _, _, cx| {
                    close(&mut v.wb.state);
                    cx.notify();
                }),
            )
            .child(card)
            .into_any_element(),
    )
}

fn close(state: &mut AppState) {
    state.palette_open = false;
    state.palette_query.clear();
}

/// Run what was chosen (the egui shell's handling of `palette::show`'s answer).
fn run(v: &mut CobaltView, item: Item, window: &mut Window, cx: &mut Context<CobaltView>) {
    match item {
        Item::Command(c) => v.command(c, window, cx),
        Item::Connect(id) => {
            v.op(|s, c| ops::new_query_tab(s, c, Some(id), None, None, false), cx);
            v.sync_tabs(window, cx);
            v.focus_editor(window, cx);
        }
        Item::Object(profile, obj) => {
            let action = match obj.kind {
                ObjectKind::Table | ObjectKind::View | ObjectKind::Synonym | ObjectKind::TableFunction => Some(TreeAction::SelectTop { profile, obj }),
                ObjectKind::Procedure => script(profile, obj, "execute"),
                _ => script(profile, obj, "create"),
            };
            if let Some(a) = action {
                v.tree_actions(vec![a], window, cx);
                v.focus_editor(window, cx);
            }
        }
    }
}

/// `TreeAction::Script` with a script kind by name. `cobalt_driver::ScriptKind` is not reachable
/// from this crate; its serde form ("create", "execute") is.
// TODO(shared): re-export `cobalt_driver::ScriptKind` from `cobalt_workbench::actions`.
fn script(profile: ProfileId, obj: ObjectRef, kind: &str) -> Option<TreeAction> {
    let kind = serde_json::from_value(serde_json::Value::String(kind.to_string())).ok()?;
    Some(TreeAction::Script { profile, obj, kind })
}

/// The palette's rows, best first: (score, item, text, detail).
fn items(state: &AppState, settings: &cobalt_core::Settings, query: &str) -> Vec<(i32, Item, String, String)> {
    let mut items: Vec<(i32, Item, String, String)> = Vec::new();
    if let Some(q) = query.strip_prefix('#') {
        let q = q.trim();
        for (pid, o) in known_objects(state) {
            let text = format!("{}.{}", o.schema, o.name);
            if let Some(s) = fuzzy_score(q, &text) {
                let who = state.library.profile(pid).map(|p| p.display_name()).unwrap_or_default();
                let detail = format!("{} · {} · {who}", o.kind.label(), o.database);
                items.push((s, Item::Object(pid, o), text, detail));
            }
        }
    } else {
        for c in COMMANDS {
            let text = format!("{}: {}", c.category.label(), c.label);
            if let Some(s) = fuzzy_score(query, &text) {
                items.push((s, Item::Command(c.cmd), text, crate::keymap::shortcut_text(settings, c.cmd)));
            }
        }
        for p in &state.library.profiles {
            let text = format!("Connect: {}", p.display_name());
            if let Some(s) = fuzzy_score(query, &text) {
                items.push((s - 1, Item::Connect(p.id), text, p.server.clone()));
            }
        }
    }
    items.sort_by(|a, b| b.0.cmp(&a.0).then(a.2.cmp(&b.2)));
    items.truncate(40);
    items
}

// TODO(shared): `known_objects` and `fuzzy_score` are copied from `cobalt-app/src/ui/palette.rs`;
// they belong in the workbench (both front ends search the same way).

/// Every object the app currently knows about: catalogs loaded for completion on connected tabs,
/// plus whatever the Servers tree has expanded. De-duplicated per (connection, database, object).
fn known_objects(state: &AppState) -> Vec<(ProfileId, ObjectRef)> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    let mut push = |pid: ProfileId, o: &ObjectRef| {
        let key = (pid, o.database.to_ascii_lowercase(), o.schema.to_ascii_lowercase(), o.name.to_ascii_lowercase());
        if seen.insert(key) {
            out.push((pid, o.clone()));
        }
    };
    for t in &state.tabs {
        if let (Some(p), Some(cat)) = (&t.profile, &t.catalog) {
            for o in &cat.objects {
                push(p.id, o);
            }
        }
    }
    for (pid, node) in &state.library.servers {
        for dbn in node.db_nodes.values() {
            if let Some(objs) = dbn.objects.get() {
                for o in objs {
                    push(*pid, o);
                }
            }
            if let Some(cat) = dbn.catalog.get() {
                for o in &cat.objects {
                    push(*pid, o);
                }
            }
        }
    }
    out
}

fn fuzzy_score(query: &str, text: &str) -> Option<i32> {
    if query.is_empty() {
        return Some(0);
    }
    let q: Vec<char> = query.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let mut score = 0i32;
    let mut qi = 0;
    let mut last = usize::MAX;
    for (i, c) in t.iter().enumerate() {
        if qi < q.len() && *c == q[qi] {
            score += if last != usize::MAX && i == last + 1 { 5 } else if i == 0 || !t[i - 1].is_alphanumeric() { 4 } else { 1 };
            last = i;
            qi += 1;
        }
    }
    if qi == q.len() {
        let (tl, ql) = (text.to_lowercase(), query.to_lowercase());
        if tl.contains(&ql) {
            score += 20;
        }
        if tl.starts_with(&ql) {
            score += 30;
        }
        Some(score)
    } else {
        None
    }
}
