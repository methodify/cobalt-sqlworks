//! The confirmations: save to Fabric, unsaved changes (one tab, several), delete a connection or
//! a group, empty the scratch database, the read-only guard, forget a local table.

use super::{buttons, card, closed, note};
use crate::app::CobaltView;
use cobalt_workbench::state::Dialog;
use cobalt_workbench::{fabric, localq, notebook, ops};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex, v_flex, ActiveTheme as _,
};
use gpui_kit::*;

type Cx<'a> = Context<'a, CobaltView>;

fn cancel_button(cx: &mut Cx) -> Button {
    Button::new("cancel-dialog").label("Cancel").on_click(cx.listener(|v, _, window, cx| super::cancel(v, window, cx)))
}

// ---- An SSH server's host key ----

/// Enter does nothing here: trusting a server is a click.
pub fn host_key(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) -> AnyElement {
    let Dialog::HostKey { profile, key, .. } = &v.wb.state.dialog else { unreachable!() };
    let at = profile.options.ssh.as_ref().map(|s| s.address()).unwrap_or_default();
    let (algorithm, fingerprint) = (key.algorithm.clone(), key.fingerprint.clone());
    card(v, "Trust this SSH server?", 520., window, cx)
        .child(div().text_sm().child(format!("Cobalt has not connected through {at} before. Its {algorithm} key has this fingerprint:")))
        .child(div().id("host-key-fingerprint").role(Role::Status).aria_label(fingerprint.clone()).test_support().text_sm().font_family(cx.theme().mono_font_family.clone()).child(fingerprint))
        .child(note("If you can, compare it with the one the server's administrator gives you. Cobalt remembers the key and refuses to connect if it changes.", cx))
        .child(
            buttons()
                .child(Button::new("host-key-trust").primary().label("Trust and connect").on_click(cx.listener(|v, _, window, cx| host_key_answer(v, true, window, cx))))
                .child(cancel_button(cx)),
        )
        .into_any_element()
}

pub fn host_key_answer(v: &mut CobaltView, trust: bool, window: &mut Window, cx: &mut Cx) {
    v.op(|s, c| ops::answer_host_key(s, c, trust), cx);
    closed(v, window, cx);
}

// ---- Save to Fabric ----

pub fn fabric_save(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) -> AnyElement {
    let Dialog::ConfirmFabricSave { tab_index } = v.wb.state.dialog else { unreachable!() };
    let st = &v.wb.state;
    let (name, ws) = st.tabs.get(tab_index).and_then(|t| t.fabric_item.as_ref()).map(|fi| (fi.item.display_name.clone(), st.fabric.workspace(&fi.item.workspace_id).map(|w| w.display_name.clone()).unwrap_or_default())).unwrap_or_default();
    card(v, "Save to Fabric", 420., window, cx)
        .child(div().text_sm().child(format!("Replace the notebook \"{name}\" in workspace \"{ws}\" with this version? Fabric keeps no history of the previous definition.")))
        .child(note("Save As… writes a local .ipynb instead and detaches the tab from Fabric.", cx))
        .child(
            buttons()
                .child(Button::new("fabric-save").primary().label("Save to Fabric").on_click(cx.listener(|v, _, window, cx| fabric_save_choice(v, 1, window, cx))))
                .child(Button::new("fabric-save-as").label("Save As…").on_click(cx.listener(|v, _, window, cx| fabric_save_choice(v, 2, window, cx))))
                .child(cancel_button(cx)),
        )
        .into_any_element()
}

/// 1 = save to Fabric, 2 = Save As a local file.
pub fn fabric_save_choice(v: &mut CobaltView, choice: u8, window: &mut Window, cx: &mut Cx) {
    let Dialog::ConfirmFabricSave { tab_index } = std::mem::take(&mut v.wb.state.dialog) else { return };
    match choice {
        1 => v.op(|s, c| fabric::save_notebook(s, c, tab_index), cx),
        _ => v.op(|s, c| notebook::save(s, c, tab_index, true), cx),
    }
    closed(v, window, cx);
}

// ---- Unsaved changes ----

pub fn close(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) -> AnyElement {
    let Dialog::ConfirmClose { tab_index } = v.wb.state.dialog else { unreachable!() };
    let title = v.wb.state.tabs.get(tab_index).map(|t| t.title.clone()).unwrap_or_default();
    card(v, "Unsaved changes", 380., window, cx)
        .child(div().text_sm().child(format!("\"{title}\" has unsaved changes. Save before closing?")))
        .child(note("Closed tabs can be restored with Ctrl+Shift+T for a while.", cx))
        .child(
            buttons()
                .child(Button::new("close-save").primary().label("Save").on_click(cx.listener(|v, _, window, cx| close_choice(v, 1, window, cx))))
                .child(Button::new("close-dont-save").label("Don't save").on_click(cx.listener(|v, _, window, cx| close_choice(v, 2, window, cx))))
                .child(cancel_button(cx)),
        )
        .into_any_element()
}

/// 1 = save, then close if the save went through; 2 = close without saving.
pub fn close_choice(v: &mut CobaltView, choice: u8, window: &mut Window, cx: &mut Cx) {
    let Dialog::ConfirmClose { tab_index } = std::mem::take(&mut v.wb.state.dialog) else { return };
    v.op(
        |s, c| {
            if choice == 1 {
                ops::save_file(s, c, tab_index, false);
                if !s.tabs.get(tab_index).map(|t| t.is_dirty()).unwrap_or(false) {
                    ops::close_tab(s, c, tab_index, true);
                }
            } else {
                ops::close_tab(s, c, tab_index, true);
            }
        },
        cx,
    );
    if v.wb.state.tabs.is_empty() {
        v.wb.state.new_tab();
    }
    closed(v, window, cx);
}

pub fn close_many(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) -> AnyElement {
    let Dialog::ConfirmCloseMany { tab_ids, dirty } = &v.wb.state.dialog else { unreachable!() };
    let n = tab_ids.len();
    let dirty = dirty.clone();
    let text = format!("{} of the {n} tab{} to close {} unsaved changes:", dirty.len(), if n == 1 { "" } else { "s" }, if dirty.len() == 1 { "has" } else { "have" });
    card(v, "Unsaved changes", 420., window, cx)
        .child(div().text_sm().child(text))
        .child(v_flex().id("dirty-tabs").max_h(px(160.)).overflow_y_scroll().pl_2().children(dirty.into_iter().map(|t| div().text_sm().child(t))))
        .child(note("Closed tabs can be restored with Ctrl+Shift+T for a while; their text is kept.", cx))
        .child(buttons().child(Button::new("close-many-dont-save").primary().label("Don't save").on_click(cx.listener(|v, _, window, cx| close_many_go(v, window, cx)))).child(cancel_button(cx)))
        .into_any_element()
}

pub fn close_many_go(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) {
    let Dialog::ConfirmCloseMany { tab_ids, .. } = std::mem::take(&mut v.wb.state.dialog) else { return };
    v.op(|s, c| ops::close_tabs(s, c, &tab_ids), cx);
    if v.wb.state.tabs.is_empty() {
        v.wb.state.new_tab();
    }
    closed(v, window, cx);
}

// ---- Delete a connection, a group; empty scratch ----

pub fn delete_profile(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) -> AnyElement {
    let Dialog::ConfirmDeleteProfile { profile } = v.wb.state.dialog else { unreachable!() };
    let name = v.wb.state.library.profile(profile).map(|p| p.display_name()).unwrap_or_default();
    card(v, "Delete connection", 380., window, cx)
        .child(div().text_sm().child(format!("Delete \"{name}\"? Its saved password is removed from the keychain too.")))
        .child(
            buttons()
                .child(Button::new("delete-go").danger().label("Delete").on_click(cx.listener(move |v, _, window, cx| {
                    v.wb.state.dialog = Dialog::None;
                    v.op(|s, c| ops::delete_profile(s, c, profile), cx);
                    closed(v, window, cx);
                })))
                .child(cancel_button(cx)),
        )
        .into_any_element()
}

pub fn empty_scratch(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) -> AnyElement {
    card(v, "Empty scratch database", 420., window, cx)
        .child(div().text_sm().child("Delete every table in the scratch database? Tabs connected to it are disconnected; the file is made again on the next connection."))
        .child(
            buttons()
                .child(Button::new("empty-go").danger().label("Empty").on_click(cx.listener(|v, _, window, cx| {
                    v.wb.state.dialog = Dialog::None;
                    v.op(ops::empty_scratch, cx);
                    closed(v, window, cx);
                })))
                .child(cancel_button(cx)),
        )
        .into_any_element()
}

pub fn delete_group(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) -> AnyElement {
    let Dialog::ConfirmDeleteGroup { group } = v.wb.state.dialog else { unreachable!() };
    let name = v.wb.state.library.group(group).map(|g| g.name.clone()).unwrap_or_default();
    card(v, "Delete group", 380., window, cx)
        .child(div().text_sm().child(format!("Delete group \"{name}\"? Its connections are kept (ungrouped).")))
        .child(
            buttons()
                .child(Button::new("delete-go").danger().label("Delete").on_click(cx.listener(move |v, _, window, cx| {
                    v.wb.state.dialog = Dialog::None;
                    v.op(|s, c| ops::delete_group(s, c, group), cx);
                    closed(v, window, cx);
                })))
                .child(cancel_button(cx)),
        )
        .into_any_element()
}

// ---- Read-only guard ----

pub fn write(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) -> AnyElement {
    let Dialog::ConfirmWrite { statement_preview, .. } = &v.wb.state.dialog else { unreachable!() };
    let preview = statement_preview.clone();
    let theme = cx.theme().clone();
    card(v, "Read-only guard", 460., window, cx)
        .child(
            h_flex()
                .gap_2()
                .items_start()
                .child(crate::kit::icon(crate::kit::ph::SHIELD_WARNING).text_xl().text_color(theme.warning))
                .child(div().text_sm().child("This connection is marked read-only and the script contains a statement that may modify data:")),
        )
        .child(div().text_sm().font_family(theme.mono_font_family.clone()).text_color(theme.warning).child(preview.clone()).id("guard-preview").role(Role::Status).aria_label(format!("statement: {preview}")).test_support())
        .child(
            buttons()
                .child(Button::new("run-anyway").warning().label("Run anyway").on_click(cx.listener(|v, _, window, cx| {
                    let Dialog::ConfirmWrite { tab_index, script, opts, start_line, .. } = std::mem::take(&mut v.wb.state.dialog) else { return };
                    v.op(|s, c| ops::execute(s, c, tab_index, script, opts, start_line), cx);
                    closed(v, window, cx);
                })))
                .child(cancel_button(cx)),
        )
        .into_any_element()
}

// ---- Forget a local table ----

pub fn forget_local(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) -> AnyElement {
    let Dialog::ConfirmForgetLocal { name } = &v.wb.state.dialog else { unreachable!() };
    let name = name.clone();
    let info = v.wb.local.tables().into_iter().find(|t| t.name == name);
    let (title, body) = localq::local_forget_prompt(&name, info.as_ref());
    card(v, title, 420., window, cx)
        .child(v_flex().children(body.lines().map(|l| note(l.to_string(), cx))))
        .child(
            buttons()
                .child(Button::new("forget-go").primary().label("Forget").accessibility_label("forget local go").on_click(cx.listener(|v, _, window, cx| {
                    let Dialog::ConfirmForgetLocal { name } = std::mem::take(&mut v.wb.state.dialog) else { return };
                    v.op(|s, c| ops::forget_local_table(s, c, &name), cx);
                    closed(v, window, cx);
                })))
                .child(cancel_button(cx)),
        )
        .into_any_element()
}
