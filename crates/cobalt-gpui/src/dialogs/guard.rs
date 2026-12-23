//! The long forms (Connection, Import, Export, Analysis Services endpoint) keep what you typed:
//! a click outside does nothing, and Escape on a form you changed asks first ("Discard your
//! changes?", Keep editing by default). Escape on an untouched form, and the form's Cancel
//! button, close it at once. The short dialogs close on Escape or a click outside as before.
//!
//! "Changed" compares the form's fields with how they were when it opened. A value the workbench
//! fills in by itself (an Import file's columns once it is read) moves the starting point along,
//! as long as you hadn't changed anything yet.

use super::data::KeyHandler;
use crate::app::CobaltView;
use cobalt_workbench::state::{Dialog, Loadable};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex, v_flex, ActiveTheme as _,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;

#[derive(Default)]
pub struct State {
    form: Option<Form>,
    focus: Option<FocusHandle>,
}

struct Form {
    kind: &'static str,
    /// The fields as the form opened (or as the workbench last filled them in).
    base: String,
    /// The fields last frame.
    last: String,
    /// What the workbench fills in by itself; a change moves `base` along while untouched.
    auto: String,
    busy: bool,
    /// Asking "Discard your changes?"; the Escape action to run on Discard.
    asking: Option<KeyHandler>,
}

/// The open long form's kind, its user fields, what the workbench fills in by itself, and whether
/// it is busy (testing, importing, exporting, or done: closing then loses nothing).
fn fields(d: &Dialog) -> Option<(&'static str, String, String, bool)> {
    match d {
        Dialog::Connection(c) => Some((
            "connection",
            format!(
                "{:?}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{:?}|{}|{:?}|{}|{}|{}",
                c.profile, c.password, c.remember_password, c.auth_index, c.tenant, c.account_hint, c.sp_client_id, c.sp_secret, c.sp_cert, c.port_text, c.conn_string, c.engine_index, c.group_index, c.color_index, c.use_ssh, c.ssh, c.ssh_port, c.ssh_key_path, c.ssh_secret
            ),
            String::new(),
            c.testing,
        )),
        Dialog::Import(d) => Some((
            "import",
            format!(
                "{}|{}|{}|{}|{}|{}|{}|{:?}",
                d.path,
                d.delimiter,
                d.has_header,
                d.destination,
                d.schema_name,
                d.table_name,
                d.existing,
                d.columns.iter().map(|c| (&c.name, &c.sql_type, c.nullable, c.include)).collect::<Vec<_>>()
            ),
            format!("{}|{:?}|{}", d.inspection.is_some(), d.inspect_error, matches!(d.existing_columns, Loadable::Loaded(_))),
            d.running || d.result.is_some(),
        )),
        Dialog::Export(e) => Some((
            "export",
            format!(
                "{}|{}|{}|{}|{}|{}|{:?}|{}|{}|{}|{}|{}|{}|{}",
                e.format_index, e.path, e.selection_only, e.delta_mode, e.delta_partition, e.destination, e.onelake_item, e.onelake_name, e.onelake_schema, e.csv_delimiter, e.csv_headers, e.json_lines, e.sqlite_table, e.sqlite_mode
            ),
            String::new(),
            e.running || e.result.is_some(),
        )),
        Dialog::TabularProfile { draft, password, .. } => Some(("tabular", format!("{draft:?}|{password}"), String::new(), false)),
        _ => None,
    }
}

/// Follow the open dialog (after it is drawn, so its boxes have filled the fields in).
pub fn track(v: &mut CobaltView) {
    let Some((kind, now, auto, busy)) = fields(&v.wb.state.dialog) else {
        v.dialogs_ui.guard.form = None;
        return;
    };
    let g = &mut v.dialogs_ui.guard;
    match &mut g.form {
        Some(f) if f.kind == kind => {
            if f.auto != auto {
                if f.last == f.base {
                    f.base = now.clone();
                }
                f.auto = auto;
            }
            f.last = now;
            f.busy = busy;
        }
        _ => g.form = Some(Form { kind, base: now.clone(), last: now, auto, busy, asking: None }),
    }
}

/// Whether a long form is open (a click outside it does nothing).
pub fn is_long(v: &CobaltView) -> bool {
    fields(&v.wb.state.dialog).is_some()
}

/// Escape in a long form: close it (`close`) when nothing would be lost, else ask first. While
/// asking, Escape means Keep editing.
pub fn escape(v: &mut CobaltView, close: KeyHandler, window: &mut Window, cx: &mut Context<CobaltView>) {
    let Some(f) = v.dialogs_ui.guard.form.as_mut() else { return close(v, window, cx) };
    if f.asking.is_some() {
        f.asking = None;
        let card = v.dialogs_ui.data.card_focus(cx);
        window.focus(&card, cx);
        cx.notify();
        return;
    }
    if f.busy || f.last == f.base {
        return close(v, window, cx);
    }
    f.asking = Some(close);
    cx.notify();
}

/// The open long form with "Discard your changes?" over it while asking.
pub fn wrap(v: &mut CobaltView, form: AnyElement, window: &mut Window, cx: &mut Context<CobaltView>) -> AnyElement {
    let asking = v.dialogs_ui.guard.form.as_ref().is_some_and(|f| f.asking.is_some());
    if !asking {
        return form;
    }
    let theme = cx.theme().clone();
    let focus = v.dialogs_ui.guard.focus.get_or_insert_with(|| cx.focus_handle()).clone();
    if !focus.is_focused(window) {
        window.focus(&focus, cx);
    }
    // back to the form, with the keyboard
    let keep = |v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>| {
        if let Some(f) = v.dialogs_ui.guard.form.as_mut() {
            f.asking = None;
        }
        let card = v.dialogs_ui.data.card_focus(cx);
        window.focus(&card, cx);
        cx.notify();
    };
    let discard = |v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>| {
        if let Some(close) = v.dialogs_ui.guard.form.as_mut().and_then(|f| f.asking.take()) {
            close(v, window, cx);
        }
    };
    let ask = v_flex()
        .id("discard-changes")
        .role(Role::Dialog)
        .aria_label("Discard your changes?")
        .test_support()
        .track_focus(&focus)
        .w(px(360.))
        .p_4()
        .gap_3()
        .rounded_lg()
        .bg(theme.background)
        .border_1()
        .border_color(theme.border)
        .shadow_lg()
        .on_key_down(cx.listener(move |v, e: &KeyDownEvent, window, cx| {
            if matches!(e.keystroke.key.as_str(), "escape" | "enter") {
                keep(v, window, cx);
                cx.stop_propagation();
            }
        }))
        .child(div().text_lg().child("Discard your changes?"))
        .child(div().text_sm().text_color(theme.muted_foreground).child("You changed this form. Closing it loses what you typed."))
        .child(
            h_flex()
                .justify_end()
                .gap_2()
                .child(Button::new("discard-changes-discard").label("Discard").accessibility_label("Discard").on_click(cx.listener(move |v, _, window, cx| discard(v, window, cx))))
                .child(Button::new("discard-changes-keep").primary().label("Keep editing").accessibility_label("Keep editing").on_click(cx.listener(move |v, _, window, cx| keep(v, window, cx)))),
        );
    div()
        .relative()
        .child(form)
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .rounded_lg()
                .bg(gpui::hsla(0., 0., 0.02, 0.3))
                .child(ask),
        )
        .into_any_element()
}
