//! The command palette (Ctrl+Shift+P): fuzzy search over the commands and the saved connections;
//! `#name` searches the tables, views and procedures the catalog caches know (Go to Object).
//! Up and Down move, Enter runs, Escape or a click outside closes.

use crate::app::CobaltView;
use cobalt_core::{ObjectKind, ObjectRef, ProfileId};
use cobalt_workbench::actions::TreeAction;
use cobalt_driver::ScriptKind;
use cobalt_workbench::commands::{fuzzy_score, known_objects, Command, COMMANDS};
use cobalt_workbench::ops;
use cobalt_workbench::state::AppState;
use gpui_kit::component::input::{Enter, Escape, Input, InputState, MoveDown, MoveUp};
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;

const HINT: &str = "Type a command or connection name… (# to find a table, view or procedure; : to go to a line)";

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
    /// A line of the active editor (Go to Line, `:` and a number).
    Line(usize),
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
    let line_mode = query.starts_with(':');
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
        // whole rows (28 px each), so the last one shown is never cut in half
        .max_h(px(28. * 14.))
        .overflow_y_scroll()
        .track_scroll(&scroll)
        .children(items.iter().enumerate().map(|(i, (_, item, text, detail))| {
            let is_sel = i == selected;
            let item = item.clone();
            let detail_el: AnyElement = match item {
                Item::Command(_) if !detail.is_empty() => div().flex_shrink_0().child(Kbd::label(detail.clone())).into_any_element(),
                Item::Command(_) => div().into_any_element(),
                // a long detail (a Fabric host name) gives way first, ending in an ellipsis
                _ => div().flex_shrink(1000.).min_w_0().max_w(relative(0.5)).overflow_hidden().whitespace_nowrap().text_ellipsis().text_xs().text_color(theme.muted_foreground).child(detail.clone()).into_any_element(),
            };
            h_flex()
                .id(("palette-item", i))
                .role(Role::Button)
                .aria_label(text.clone())
                .test_support()
                .h(px(28.))
                .px_2()
                .flex_shrink_0()
                .rounded_md()
                .justify_between()
                .gap_2()
                .when(is_sel, |d| d.bg(theme.accent).text_color(theme.accent_foreground))
                .when(!is_sel, |d| d.hover(|s| s.bg(theme.list_hover)))
                // one line: a long name ends in an ellipsis instead of wrapping into the next row
                .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_sm().child(text.clone()))
                .child(detail_el)
                .on_click(cx.listener(move |v, _, window, cx| {
                    close(&mut v.wb.state);
                    run(v, item.clone(), window, cx);
                }))
        }))
        .when(items.is_empty(), |d| {
            d.child(div().px_2().py_1().text_sm().text_color(theme.muted_foreground).child(if object_mode {
                "No matching objects. Connect a tab or expand a database in Servers so its objects are known."
            } else if line_mode {
                "Type a line number, then press Enter."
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
            .occlude()
            .flex()
            // the card is as tall as its list, not the window
            .items_start()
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
                ObjectKind::Procedure => Some(TreeAction::Script { profile, obj, kind: ScriptKind::Execute }),
                _ => Some(TreeAction::Script { profile, obj, kind: ScriptKind::Create }),
            };
            if let Some(a) = action {
                v.tree_actions(vec![a], window, cx);
                v.focus_editor(window, cx);
            }
        }
        Item::Line(n) => {
            if let Some(t) = v.wb.state.active_mut() {
                let at = t.text.split_inclusive('\n').take(n.saturating_sub(1)).map(|l| l.chars().count()).sum::<usize>();
                t.editor.pending_edit = Some(cobalt_workbench::state::PendingEdit::SetCursor(at));
            }
            v.sync_tabs(window, cx);
        }
    }
}


/// The palette's rows, best first: (score, item, text, detail).
fn items(state: &AppState, settings: &cobalt_core::Settings, query: &str) -> Vec<(i32, Item, String, String)> {
    let mut items: Vec<(i32, Item, String, String)> = Vec::new();
    if let Some(q) = query.strip_prefix(':') {
        let Some(t) = state.active().filter(|t| !t.is_notebook() && !t.is_explore() && !t.is_dashboard()) else { return items };
        let lines = t.text.split('\n').count();
        match q.trim().parse::<usize>() {
            Ok(n) if n >= 1 => {
                let n = n.min(lines);
                items.push((0, Item::Line(n), format!("Go to line {n}"), format!("of {lines}")));
            }
            _ => {}
        }
        return items;
    }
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
        for c in COMMANDS.iter().filter(|c| (c.cmd != Command::SendFeedback || settings.features.feedback) && (!matches!(c.cmd, Command::QueryStoreTop | Command::QueryStoreRegressed) || settings.features.query_store)) {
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
