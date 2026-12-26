//! Every dialog but the four large ones and the two the window draws: signing in, groups, the
//! confirmations, parameters, dashboard tiles, execution options, Spark lakehouse, semantic model
//! chooser, Local tables (save, rename, forget, diff), tab rename, update, ADS import. Ported from
//! `cobalt-app/src/ui/dialogs.rs` (`show`, lines 25–1418).
//!
//! As in the egui app, the dialog's own state (`state.dialog`) is the model: each frame the text
//! boxes are copied into it, and a button or Enter takes it out of the state and calls the
//! workbench. The text boxes live here (created when a dialog opens, dropped when it closes);
//! a change made to the dialog elsewhere (an agent verb, a reopen) is pushed back into the box.
//! Enter confirms and Escape cancels where the egui dialogs do.

mod azure;
mod bacpac;
mod confirm;
mod dacpac;
mod edit;
mod pickers;
mod status;
mod tiles;

use crate::app::CobaltView;
use cobalt_workbench::ops;
use cobalt_workbench::state::{AppState, ConnState, ConnectPurpose, Dialog};
use gpui_kit::component::{
    button::Button,
    h_flex,
    input::{Enter, Escape, InputEvent, InputState, TextareaState},
    menu::{DropdownMenu as _, PopupMenuItem},
    v_flex, ActiveTheme as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;
use std::collections::HashMap;
use std::rc::Rc;

/// Widget state of the open dialog.
#[derive(Default)]
pub struct State {
    /// Which dialog the text boxes belong to (see [`dialog_key`]).
    key: Option<String>,
    fields: HashMap<String, Field>,
    /// The order the boxes were made in (the first takes focus).
    order: Vec<String>,
    /// The dialog card's own focus (Enter and Escape reach it when no box has focus).
    focus: Option<FocusHandle>,
    focused: bool,
}

/// One text box and the text last copied between it and the dialog.
struct Field {
    ent: Ent,
    last: String,
    _changes: Subscription,
}

enum Ent {
    Line(Entity<InputState>),
    Area(Entity<TextareaState>),
}

impl Field {
    fn value(&self, cx: &App) -> String {
        match &self.ent {
            Ent::Line(e) => e.read(cx).value().to_string(),
            Ent::Area(e) => e.read(cx).value().to_string(),
        }
    }

    fn set(&self, text: String, window: &mut Window, cx: &mut App) {
        match &self.ent {
            Ent::Line(e) => e.update(cx, |s, cx| s.set_value(text, window, cx)),
            Ent::Area(e) => e.update(cx, |s, cx| s.set_value(text, window, cx)),
        }
    }

    fn focus(&self, window: &mut Window, cx: &mut App) {
        match &self.ent {
            Ent::Line(e) => e.update(cx, |s, cx| s.focus(window, cx)),
            Ent::Area(e) => e.update(cx, |s, cx| s.focus(window, cx)),
        }
    }
}

/// The open dialog's body, or `None` for a dialog this module does not draw.
pub fn render(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    let key = dialog_key(&v.wb.state.dialog)?;
    let st = &mut v.dialogs_ui.forms;
    if st.key.as_deref() != Some(key.as_str()) {
        st.key = Some(key);
        st.fields.clear();
        st.order.clear();
        st.focused = false;
    }
    if st.focus.is_none() {
        st.focus = Some(cx.focus_handle());
    }
    let body = match &v.wb.state.dialog {
        Dialog::AuthWaiting { .. } => status::auth(v, window, cx),
        Dialog::UpdateAvailable { .. } => status::update(v, window, cx),
        Dialog::Diagnostics => status::diagnostics(v, window, cx),
        Dialog::HostKey { .. } => confirm::host_key(v, window, cx),
        Dialog::AzureBrowse { .. } => azure::browse(v, window, cx),
        Dialog::Firewall(_) => azure::firewall(v, window, cx),
        Dialog::Extract(_) => dacpac::extract(v, window, cx),
        Dialog::Publish(_) => dacpac::publish(v, window, cx),
        Dialog::Bacpac => bacpac::show(v, window, cx),
        Dialog::ConfirmFabricSave { .. } => confirm::fabric_save(v, window, cx),
        Dialog::ConfirmClose { .. } => confirm::close(v, window, cx),
        Dialog::ConfirmCloseMany { .. } => confirm::close_many(v, window, cx),
        Dialog::ConfirmDeleteProfile { .. } => confirm::delete_profile(v, window, cx),
        Dialog::ConfirmEmptyScratch => confirm::empty_scratch(v, window, cx),
        Dialog::ConfirmDeleteGroup { .. } => confirm::delete_group(v, window, cx),
        Dialog::ConfirmWrite { .. } => confirm::write(v, window, cx),
        Dialog::ConfirmForgetLocal { .. } => confirm::forget_local(v, window, cx),
        Dialog::Group { .. } => edit::group(v, window, cx),
        Dialog::Rename { .. } => edit::rename(v, window, cx),
        Dialog::RenameLocalTable { .. } => edit::rename_local(v, window, cx),
        Dialog::SaveScratch { .. } => edit::save_scratch(v, window, cx),
        Dialog::RunWithParameters { .. } => edit::run_with_parameters(v, window, cx),
        Dialog::ExecOptions { .. } => edit::exec_options(v, window, cx),
        Dialog::AdsImport { .. } => edit::ads_import(v, window, cx),
        Dialog::TileEditor { .. } => tiles::tile_editor(v, window, cx),
        Dialog::PinTile { .. } => tiles::pin_tile(v, window, cx),
        Dialog::SparkLakehouse { .. } => pickers::spark_lakehouse(v, window, cx),
        Dialog::ChooseModel { .. } => pickers::choose_model(v, window, cx),
        Dialog::DiffSetup { .. } => pickers::diff_setup(v, window, cx),
        _ => return None,
    };
    // focus once when the dialog opens: its first text box, else the card
    let st = &mut v.dialogs_ui.forms;
    if !st.focused {
        st.focused = true;
        match st.order.first().and_then(|k| st.fields.get(k)) {
            Some(f) => f.focus(window, cx),
            None => {
                if let Some(h) = &st.focus {
                    h.focus(window, cx);
                }
            }
        }
    }
    Some(body)
}

/// A key per dialog instance: the text boxes are made again when it changes. `None` for the
/// dialogs drawn elsewhere.
fn dialog_key(d: &Dialog) -> Option<String> {
    Some(match d {
        Dialog::AuthWaiting { profile, .. } => format!("auth:{}", profile.id),
        Dialog::UpdateAvailable { info } => format!("update:{}", info.version),
        Dialog::Diagnostics => "diagnostics".into(),
        Dialog::HostKey { profile, .. } => format!("host-key:{}", profile.id),
        Dialog::AzureBrowse { .. } => "azure".into(),
        Dialog::Firewall(f) => format!("firewall:{}", f.server),
        Dialog::Extract(d) => format!("extract:{}", d.path.display()),
        Dialog::Publish(d) => format!("publish:{}", d.path.display()),
        Dialog::Bacpac => "bacpac".into(),
        Dialog::ConfirmFabricSave { tab_index } => format!("fabric-save:{tab_index}"),
        Dialog::ConfirmClose { tab_index } => format!("close:{tab_index}"),
        Dialog::ConfirmCloseMany { tab_ids, .. } => format!("close-many:{}", tab_ids.len()),
        Dialog::ConfirmDeleteProfile { profile } => format!("del-profile:{profile}"),
        Dialog::ConfirmEmptyScratch => "empty-scratch".into(),
        Dialog::ConfirmDeleteGroup { group } => format!("del-group:{group}"),
        Dialog::ConfirmWrite { tab_index, .. } => format!("write:{tab_index}"),
        Dialog::ConfirmForgetLocal { name } => format!("forget:{name}"),
        Dialog::Group { group, is_new } => format!("group:{}:{is_new}", group.id),
        Dialog::Rename { tab_index, .. } => format!("rename:{tab_index}"),
        Dialog::RenameLocalTable { name, .. } => format!("rename-local:{name}"),
        Dialog::SaveScratch { .. } => "save-scratch".into(),
        Dialog::RunWithParameters { tab_index, params } => format!("params:{tab_index}:{}", params.len()),
        Dialog::ExecOptions { tab_index, .. } => format!("exec:{tab_index}"),
        Dialog::AdsImport { .. } => "ads".into(),
        Dialog::TileEditor { tab_index, tile, .. } => format!("tile:{tab_index}:{tile:?}"),
        Dialog::PinTile { tab_index, set, .. } => format!("pin:{tab_index}:{set}"),
        Dialog::SparkLakehouse { tab_index, .. } => format!("spark:{tab_index:?}"),
        Dialog::ChooseModel { tab_index, explore, .. } => format!("model:{tab_index:?}:{explore}"),
        Dialog::DiffSetup { .. } => "diff".into(),
        _ => return None,
    })
}

// ---- building blocks the dialogs share ----

/// The dialog card (the window's `card` look): the title is the `Role::Dialog` name; Enter and
/// Escape inside it confirm and cancel.
pub(super) fn card(v: &CobaltView, title: impl Into<SharedString>, width: f32, window: &Window, cx: &mut Context<CobaltView>) -> Stateful<Div> {
    let theme = cx.theme().clone();
    let title: SharedString = title.into();
    let focus = v.dialogs_ui.forms.focus.clone().unwrap_or_else(|| cx.focus_handle());
    let max_h = window.viewport_size().height - px(60.);
    v_flex()
        .id("dialog")
        .role(Role::Dialog)
        .aria_label(title.clone())
        .test_support()
        .track_focus(&focus)
        .key_context("CobaltDialog")
        .w(px(width))
        .max_h(max_h)
        .overflow_y_scroll()
        .p_4()
        .gap_3()
        .rounded_lg()
        .bg(theme.background)
        .border_1()
        .border_color(theme.border)
        .shadow_lg()
        .on_action(cx.listener(|v, _: &Enter, window, cx| confirm(v, window, cx)))
        .on_action(cx.listener(|v, _: &Escape, window, cx| cancel(v, window, cx)))
        .on_key_down(cx.listener(|v, e: &KeyDownEvent, window, cx| {
            let m = &e.keystroke.modifiers;
            if m.control || m.alt || m.platform {
                return;
            }
            match e.keystroke.key.as_str() {
                "enter" => confirm(v, window, cx),
                "escape" => cancel(v, window, cx),
                _ => return,
            }
            cx.stop_propagation();
        }))
        .child(div().text_lg().child(title))
}

/// Small muted text (the egui dialogs' `size(11–12).color(text_muted)` lines).
pub(super) fn note(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_xs().text_color(cx.theme().muted_foreground).child(text.into())
}

/// A row of buttons at the foot of a dialog.
pub(super) fn buttons() -> Div {
    h_flex().gap_2().flex_wrap()
}

/// A one-line text box for `value`, made on first use. Returns the box and, when the person
/// typed since the last frame, the new text (the caller writes it into the dialog). A `value`
/// changed elsewhere goes into the box.
pub(super) fn text(v: &mut CobaltView, key: &str, value: &str, placeholder: &str, window: &mut Window, cx: &mut Context<CobaltView>) -> (Entity<InputState>, Option<String>) {
    text_with(v, key, value, placeholder, &|last| last == value, window, cx)
}

/// [`text`] with a test for "the box already shows `value`" (numbers: text that does not parse
/// yet is not an outside change).
pub(super) fn text_with(v: &mut CobaltView, key: &str, value: &str, placeholder: &str, shows: &dyn Fn(&str) -> bool, window: &mut Window, cx: &mut Context<CobaltView>) -> (Entity<InputState>, Option<String>) {
    let st = &mut v.dialogs_ui.forms;
    if !st.fields.contains_key(key) {
        let (ph, val) = (placeholder.to_string(), value.to_string());
        let e = cx.new(|cx| InputState::new(window, cx).placeholder(ph).default_value(val));
        let sub = cx.subscribe(&e, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        });
        st.fields.insert(key.to_string(), Field { ent: Ent::Line(e), last: value.to_string(), _changes: sub });
        st.order.push(key.to_string());
    }
    let changed = sync(st.fields.get_mut(key).expect("made above"), value, shows, window, cx);
    let Ent::Line(e) = &st.fields[key].ent else { unreachable!("a line box") };
    (e.clone(), changed)
}

/// A multi-line text box (see [`text`]).
pub(super) fn area(v: &mut CobaltView, key: &str, value: &str, placeholder: &str, rows: usize, window: &mut Window, cx: &mut Context<CobaltView>) -> (Entity<TextareaState>, Option<String>) {
    let st = &mut v.dialogs_ui.forms;
    if !st.fields.contains_key(key) {
        let (ph, val) = (placeholder.to_string(), value.to_string());
        let e = cx.new(|cx| TextareaState::new(window, cx).rows(rows).placeholder(ph).default_value(val));
        let sub = cx.subscribe(&e, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        });
        st.fields.insert(key.to_string(), Field { ent: Ent::Area(e), last: value.to_string(), _changes: sub });
        st.order.push(key.to_string());
    }
    let changed = sync(st.fields.get_mut(key).expect("made above"), value, &|last| last == value, window, cx);
    let Ent::Area(e) = &st.fields[key].ent else { unreachable!("an area box") };
    (e.clone(), changed)
}

fn sync(f: &mut Field, value: &str, shows: &dyn Fn(&str) -> bool, window: &mut Window, cx: &mut App) -> Option<String> {
    let now = f.value(cx);
    if now != f.last {
        f.last = now.clone();
        return Some(now);
    }
    if !shows(&f.last) {
        f.last = value.to_string();
        f.set(value.to_string(), window, cx);
    }
    None
}

/// A drop-down choice (the egui `ComboBox`): a button showing the current option's label and a
/// menu of the options; picking one calls `set`.
#[allow(clippy::too_many_arguments)]
pub(super) fn dropdown<T: Clone + PartialEq + 'static>(
    id: impl Into<ElementId>,
    a11y: impl Into<SharedString>,
    options: Vec<(T, String)>,
    current: &T,
    fallback: String,
    width: f32,
    set: impl Fn(&mut CobaltView, T) + 'static,
    cx: &mut Context<CobaltView>,
) -> AnyElement {
    let label = options.iter().find(|(o, _)| o == current).map(|(_, l)| l.clone()).unwrap_or(fallback);
    let weak = cx.entity().downgrade();
    let set = Rc::new(set);
    let current = current.clone();
    Button::new(id)
        .outline()
        .small()
        .w(px(width))
        .accessibility_label(a11y)
        .child(h_flex().w_full().justify_between().gap_1().child(div().overflow_hidden().child(label)).child(crate::kit::icon(crate::kit::ph::CARET_DOWN)))
        .on_click(crate::kit::invoke_opens).dropdown_menu(move |mut menu, _, _| {
            for (o, l) in &options {
                let (w, o2, set) = (weak.clone(), o.clone(), set.clone());
                menu = menu.item(PopupMenuItem::new(l.clone()).checked(*o == current).on_click(move |_, _, cx| {
                    let o2 = o2.clone();
                    let _ = w.update(cx, |v, cx| {
                        set(v, o2);
                        cx.notify();
                    });
                }));
            }
            menu
        })
        .into_any_element()
}

/// A clickable list row (the egui `selectable_label`).
pub(super) fn row(id: impl Into<ElementId>, a11y: impl Into<SharedString>, selected: bool, cx: &App) -> Stateful<Div> {
    let theme = cx.theme();
    let (hover, active) = (theme.list_hover, theme.list_active);
    h_flex()
        .id(id)
        .role(Role::Button)
        .aria_label(a11y)
        .test_support()
        .px_2()
        .py_1()
        .gap_1()
        .rounded_md()
        .text_sm()
        .cursor_pointer()
        .when(selected, |d| d.bg(active))
        .hover(move |s| s.bg(hover))
}

/// Run a workbench op without asking for a redraw (for loads started while drawing).
pub(super) fn quiet<R>(v: &mut CobaltView, f: impl FnOnce(&mut AppState, &ops::Ctx) -> R) -> R {
    let (r, toasts) = v.wb.with_cx(f);
    v.add_toasts(toasts);
    r
}

/// The dialog was closed (or replaced): drop its boxes, bring the tabs up to date, and give the
/// focus back to the editor when no other dialog opened.
pub(super) fn closed(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) {
    let st = &mut v.dialogs_ui.forms;
    st.key = None;
    st.fields.clear();
    st.order.clear();
    v.sync_tabs(window, cx);
    if !v.wb.state.dialog.is_open() {
        v.focus.focus(window, cx);
        v.focus_editor(window, cx);
    }
    cx.notify();
}

/// Close the dialog the way its Cancel button (or Escape) does.
pub(super) fn cancel(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) {
    if matches!(v.wb.state.dialog, Dialog::HostKey { .. }) {
        return confirm::host_key_answer(v, false, window, cx);
    }
    if matches!(v.wb.state.dialog, Dialog::AzureBrowse { .. } | Dialog::Firewall(_)) {
        cobalt_workbench::azure::close(&mut v.wb.state);
        return closed(v, window, cx);
    }
    if matches!(v.wb.state.dialog, Dialog::Bacpac) {
        cobalt_workbench::bacpac::close(&mut v.wb.state);
        return closed(v, window, cx);
    }
    match std::mem::take(&mut v.wb.state.dialog) {
        Dialog::AuthWaiting { purpose, cancel, .. } => {
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            if let ConnectPurpose::Tab { tab, .. } = purpose {
                if let Some(t) = v.wb.state.tab_mut(tab) {
                    t.conn = ConnState::Disconnected;
                    t.pending_run = None;
                }
            }
        }
        Dialog::None => return,
        _ => {}
    }
    closed(v, window, cx);
}

/// Enter: the dialog's default button, where the egui dialog has one.
fn confirm(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) {
    match &v.wb.state.dialog {
        Dialog::ConfirmFabricSave { .. } => confirm::fabric_save_choice(v, 1, window, cx),
        Dialog::ConfirmClose { .. } => confirm::close_choice(v, 1, window, cx),
        Dialog::ConfirmCloseMany { .. } => confirm::close_many_go(v, window, cx),
        Dialog::Group { group, .. } if !group.name.trim().is_empty() => edit::group_save(v, window, cx),
        Dialog::Rename { title, .. } if !title.trim().is_empty() => edit::rename_ok(v, window, cx),
        Dialog::RenameLocalTable { .. } => edit::rename_local_ok(v, window, cx),
        Dialog::SaveScratch { name, .. } if !name.trim().is_empty() => edit::save_scratch_ok(v, window, cx),
        Dialog::RunWithParameters { params, .. } if !params.is_empty() => edit::run_with_parameters_ok(v, window, cx),
        Dialog::TileEditor { .. } => tiles::tile_save(v, window, cx),
        Dialog::PinTile { .. } => tiles::pin_ok(v, window, cx),
        Dialog::UpdateAvailable { .. } => status::update_enter(v, window, cx),
        _ => {}
    }
}

/// `cobalt_core::Color` as a GPUI colour.
pub(super) fn color(c: cobalt_core::Color) -> Hsla {
    rgb(((c.0 as u32) << 16) | ((c.1 as u32) << 8) | c.2 as u32).into()
}

