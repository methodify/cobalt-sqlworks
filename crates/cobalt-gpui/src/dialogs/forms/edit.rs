//! The small editing dialogs: server group, rename tab, rename local table, save as scratch,
//! run with parameters, execution options, ADS import.

use super::{buttons, card, closed, dropdown, note, text, text_with};
use crate::app::CobaltView;
use cobalt_core::{ExecOptions, IsolationLevel};
use cobalt_workbench::state::{Dialog, ToastKind};
use cobalt_workbench::{localq, notebook, ops};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    h_flex,
    input::Input,
    v_flex, ActiveTheme as _, Disableable as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;

/// A tri-state session option: its name, value, and how to set it.
type TriOption = (&'static str, Option<bool>, fn(&mut ExecOptions, Option<bool>));

type Cx<'a> = Context<'a, CobaltView>;

fn cancel_button(label: &'static str, cx: &mut Cx) -> Button {
    Button::new("cancel-dialog").label(label).on_click(cx.listener(|v, _, window, cx| super::cancel(v, window, cx)))
}

fn label(text: &'static str) -> Div {
    div().text_sm().child(text)
}

// ---- Server group ----

pub fn group(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) -> AnyElement {
    let Dialog::Group { group, is_new } = &v.wb.state.dialog else { unreachable!() };
    let (name, desc, current, is_new) = (group.name.clone(), group.description.clone().unwrap_or_default(), group.color, *is_new);
    let (name_box, name_new) = text(v, "group-name", &name, "", window, cx);
    let (desc_box, desc_new) = text(v, "group-description", &desc, "", window, cx);
    if let Dialog::Group { group, .. } = &mut v.wb.state.dialog {
        if let Some(n) = name_new {
            group.name = n;
        }
        if let Some(d) = desc_new {
            group.description = if d.trim().is_empty() { None } else { Some(d) };
        }
    }
    let can_save = matches!(&v.wb.state.dialog, Dialog::Group { group, .. } if !group.name.trim().is_empty());
    let theme = cx.theme().clone();
    let swatches = h_flex().gap_1().children(cobalt_core::Color::PALETTE.into_iter().enumerate().map(|(i, c)| {
        div()
            .id(("group-color", i))
            .role(Role::ListBoxOption)
            .aria_label(format!("color {}", c.hex()))
            .aria_selected(c == current)
            .test_support()
            .size(px(24.))
            .p(px(2.))
            .rounded(px(6.))
            .border_2()
            .border_color(if c == current { theme.foreground } else { gpui::transparent_black() })
            .cursor_pointer()
            .child(div().size_full().rounded(px(5.)).bg(super::color(c)))
            .on_click(cx.listener(move |v, _, _, cx| {
                if let Dialog::Group { group, .. } = &mut v.wb.state.dialog {
                    group.color = c;
                }
                cx.notify();
            }))
    }));
    card(v, if is_new { "New server group" } else { "Edit server group" }, 380., window, cx)
        .child(v_flex().gap_1().child(label("Name")).child(Input::new(&name_box).aria_label("Name")))
        .child(v_flex().gap_1().child(label("Color")).child(swatches))
        .child(v_flex().gap_1().child(label("Description")).child(Input::new(&desc_box).aria_label("Description")))
        .child(buttons().child(Button::new("group-save").primary().label("Save").disabled(!can_save).on_click(cx.listener(|v, _, window, cx| group_save(v, window, cx)))).child(cancel_button("Cancel", cx)))
        .into_any_element()
}

pub fn group_save(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) {
    let Dialog::Group { group, .. } = std::mem::take(&mut v.wb.state.dialog) else { return };
    v.op(|s, c| ops::save_group(s, c, &group), cx);
    closed(v, window, cx);
}

// ---- Rename tab ----

pub fn rename(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) -> AnyElement {
    let Dialog::Rename { title, .. } = &v.wb.state.dialog else { unreachable!() };
    let title = title.clone();
    let (b, new) = text(v, "rename-title", &title, "", window, cx);
    let mut ok = !title.trim().is_empty();
    if let (Some(n), Dialog::Rename { title, .. }) = (new, &mut v.wb.state.dialog) {
        ok = !n.trim().is_empty();
        *title = n;
    }
    card(v, "Rename tab", 360., window, cx)
        .child(Input::new(&b).aria_label("Rename tab"))
        .child(buttons().child(Button::new("rename-ok").primary().label("OK").disabled(!ok).on_click(cx.listener(|v, _, window, cx| rename_ok(v, window, cx)))).child(cancel_button("Cancel", cx)))
        .into_any_element()
}

pub fn rename_ok(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) {
    let Dialog::Rename { tab_index, title } = std::mem::take(&mut v.wb.state.dialog) else { return };
    if let Some(t) = v.wb.state.tabs.get_mut(tab_index) {
        t.title = title.trim().to_string();
        t.custom_title = true;
    }
    closed(v, window, cx);
}

// ---- Rename local table ----

pub fn rename_local(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) -> AnyElement {
    let Dialog::RenameLocalTable { name, to } = &v.wb.state.dialog else { unreachable!() };
    let (name, to) = (name.clone(), to.clone());
    let (b, new) = text(v, "local-new-name", &to, "", window, cx);
    if let (Some(n), Dialog::RenameLocalTable { to, .. }) = (new, &mut v.wb.state.dialog) {
        *to = n;
    }
    card(v, "Rename local table", 380., window, cx)
        .child(note(format!("{name} → a name of letters, digits and underscores (lower-cased)"), cx))
        .child(Input::new(&b).aria_label("local table new name"))
        .child(buttons().child(Button::new("rename-local-ok").primary().label("Rename").on_click(cx.listener(|v, _, window, cx| rename_local_ok(v, window, cx)))).child(cancel_button("Cancel", cx)))
        .into_any_element()
}

pub fn rename_local_ok(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) {
    let Dialog::RenameLocalTable { name, to } = std::mem::take(&mut v.wb.state.dialog) else { return };
    v.op(
        |_, c| {
            if let Err(e) = c.local.rename(&name, &to) {
                c.toast(ToastKind::Warning, e);
            }
        },
        cx,
    );
    closed(v, window, cx);
}

// ---- Save as local table ----

pub fn save_scratch(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) -> AnyElement {
    let Dialog::SaveScratch { name, .. } = &v.wb.state.dialog else { unreachable!() };
    let name = name.clone();
    let (b, new) = text(v, "scratch-name", &name, "", window, cx);
    let mut ok = !name.trim().is_empty();
    if let (Some(n), Dialog::SaveScratch { name, .. }) = (new, &mut v.wb.state.dialog) {
        ok = !n.trim().is_empty();
        *name = n;
    }
    let dir = v.wb.local.scratch_dir().map(|d| d.display().to_string()).unwrap_or_default();
    card(v, "Save as local table", 420., window, cx)
        .child(note(format!("The rows are written as Parquet to {dir} and the table is scratch.<name> in every session until you delete it (Servers › Local)."), cx))
        .child(h_flex().gap_1().child(div().text_sm().child("scratch.")).child(div().flex_1().child(Input::new(&b).aria_label("scratch name"))))
        .child(
            buttons()
                .child(Button::new("scratch-save").primary().label("Save").accessibility_label("scratch save").disabled(!ok).on_click(cx.listener(|v, _, window, cx| save_scratch_ok(v, window, cx))))
                .child(cancel_button("Cancel", cx)),
        )
        .into_any_element()
}

pub fn save_scratch_ok(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) {
    let Dialog::SaveScratch { from, name } = std::mem::take(&mut v.wb.state.dialog) else { return };
    v.op(|s, c| localq::save_scratch(s, c, from, name), cx);
    closed(v, window, cx);
}

// ---- Run with parameters ----

pub fn run_with_parameters(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) -> AnyElement {
    let Dialog::RunWithParameters { params, .. } = &v.wb.state.dialog else { unreachable!() };
    let params = params.clone();
    let theme = cx.theme().clone();
    let mono = theme.mono_font_family.clone();
    let mut rows = Vec::new();
    for (i, (name, value)) in params.iter().enumerate() {
        let (b, new) = text(v, &format!("param:{i}"), value, "", window, cx);
        if let (Some(n), Dialog::RunWithParameters { params, .. }) = (new, &mut v.wb.state.dialog) {
            if let Some(p) = params.get_mut(i) {
                p.1 = n;
            }
        }
        rows.push(
            h_flex()
                .gap_3()
                .child(div().w(px(130.)).text_sm().font_family(mono.clone()).overflow_hidden().child(name.clone()))
                .child(div().flex_1().font_family(mono.clone()).child(Input::new(&b).aria_label(format!("parameter {name}")))),
        );
    }
    let empty = params.is_empty();
    card(v, "Run with parameters", 460., window, cx)
        .child(note("The parameters cell's assignments; a changed value is applied for this run only (the cell keeps its text), then every code cell runs.", cx))
        .when(empty, |d| d.child(div().text_sm().text_color(theme.warning).child("The parameters cell has no `name = value` lines.")))
        .when(!empty, |d| {
            d.child(v_flex().id("run-params").gap_2().max_h(px(260.)).overflow_y_scroll().children(rows))
                .child(note("Values are Python expressions, as in the cell: '2026-01-01', 100, True.", cx))
        })
        .child(buttons().child(Button::new("params-run").primary().label("Run").disabled(empty).on_click(cx.listener(|v, _, window, cx| run_with_parameters_ok(v, window, cx)))).child(cancel_button("Cancel", cx)))
        .into_any_element()
}

pub fn run_with_parameters_ok(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) {
    let Dialog::RunWithParameters { tab_index, params } = std::mem::take(&mut v.wb.state.dialog) else { return };
    v.op(|s, c| notebook::run_with_parameters(s, c, tab_index, params), cx);
    closed(v, window, cx);
}

// ---- Execution options ----

/// The dialog's options, changed in place.
fn opts_mut(v: &mut CobaltView) -> Option<&mut ExecOptions> {
    match &mut v.wb.state.dialog {
        Dialog::ExecOptions { opts, .. } => Some(opts),
        _ => None,
    }
}

fn number_box<T: std::str::FromStr + PartialEq + ToString + Copy>(v: &mut CobaltView, key: &str, value: T, window: &mut Window, cx: &mut Cx) -> (Entity<gpui_kit::component::input::InputState>, Option<T>) {
    let s = value.to_string();
    let shows = |last: &str| last.trim().parse::<T>().map_or(true, |x| x == value);
    let (b, new) = text_with(v, key, &s, "", &shows, window, cx);
    (b, new.and_then(|n| n.trim().parse::<T>().ok()))
}

pub fn exec_options(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) -> AnyElement {
    let Dialog::ExecOptions { opts, .. } = &v.wb.state.dialog else { unreachable!() };
    let o = opts.clone();
    let (cap_box, cap) = number_box(v, "row-cap", o.row_cap, window, cx);
    let (timeout_box, timeout) = number_box(v, "timeout", o.timeout_secs, window, cx);
    let lock_box = o.lock_timeout_ms.map(|ms| number_box(v, "lock-timeout", ms, window, cx));
    if let Some(opts) = opts_mut(v) {
        if let Some(n) = cap {
            opts.row_cap = n;
        }
        if let Some(n) = timeout {
            opts.timeout_secs = n;
        }
        if let Some((_, Some(n))) = &lock_box {
            opts.lock_timeout_ms = Some((*n).max(-1));
        }
    }
    let o = opts_mut(v).cloned().unwrap_or(o);
    let isolation = vec![
        (None, "(session default)".to_string()),
        (Some(IsolationLevel::ReadUncommitted), "READ UNCOMMITTED".into()),
        (Some(IsolationLevel::ReadCommitted), "READ COMMITTED".into()),
        (Some(IsolationLevel::RepeatableRead), "REPEATABLE READ".into()),
        (Some(IsolationLevel::Serializable), "SERIALIZABLE".into()),
        (Some(IsolationLevel::Snapshot), "SNAPSHOT".into()),
    ];
    let grid_row = |l: &'static str, el: AnyElement| h_flex().gap_3().child(div().w(px(190.)).text_sm().child(l)).child(el);
    let mut checks = v_flex().gap_1();
    for (i, (l, on, set)) in [
        ("SET NOCOUNT ON", o.nocount, (|o: &mut ExecOptions, b| o.nocount = b) as fn(&mut ExecOptions, bool)),
        ("SET ARITHABORT ON", o.arithabort, |o, b| o.arithabort = b),
        ("SET XACT_ABORT ON", o.xact_abort, |o, b| o.xact_abort = b),
        ("SET STATISTICS IO ON", o.statistics_io, |o, b| o.statistics_io = b),
        ("SET STATISTICS TIME ON", o.statistics_time, |o, b| o.statistics_time = b),
    ]
    .into_iter()
    .enumerate()
    {
        checks = checks.child(Checkbox::new(("exec-check", i)).label(l).checked(on).on_click(cx.listener(move |v, b: &bool, _, cx| {
            if let Some(o) = opts_mut(v) {
                set(o, *b);
            }
            cx.notify();
        })));
    }
    // the tri-state session options, two to a row
    let tri: [TriOption; 7] = [
        ("ANSI_NULLS", o.ansi_nulls, |o, b| o.ansi_nulls = b),
        ("ANSI_PADDING", o.ansi_padding, |o, b| o.ansi_padding = b),
        ("ANSI_WARNINGS", o.ansi_warnings, |o, b| o.ansi_warnings = b),
        ("QUOTED_IDENTIFIER", o.quoted_identifier, |o, b| o.quoted_identifier = b),
        ("CONCAT_NULL_YIELDS_NULL", o.concat_null_yields_null, |o, b| o.concat_null_yields_null = b),
        ("NUMERIC_ROUNDABORT", o.numeric_roundabort, |o, b| o.numeric_roundabort = b),
        ("IMPLICIT_TRANSACTIONS", o.implicit_transactions, |o, b| o.implicit_transactions = b),
    ];
    let mono = cx.theme().mono_font_family.clone();
    let mut tri_rows = v_flex().gap_1();
    for pair in tri.chunks(2) {
        let mut r = h_flex().gap_3();
        for (name, value, set) in pair.iter().copied() {
            let options = vec![(None, "(default)".to_string()), (Some(true), "ON".into()), (Some(false), "OFF".into())];
            r = r.child(
                h_flex()
                    .gap_2()
                    .w(px(250.))
                    .child(div().w(px(150.)).text_xs().font_family(mono.clone()).child(name))
                    .child(dropdown(ElementId::Name(format!("tri-{name}").into()), name, options, &value, "(default)".into(), 90., move |v, b| {
                        if let Some(o) = opts_mut(v) {
                            set(o, b);
                        }
                    }, cx)),
            );
        }
        tri_rows = tri_rows.child(r);
    }
    // lock timeout and deadlock priority
    let deadlock = vec![(None, "(default)".to_string()), (Some(-5i8), "LOW".into()), (Some(0), "NORMAL".into()), (Some(5), "HIGH".into())];
    let deadlock_fallback = o.deadlock_priority.map(|n| n.to_string()).unwrap_or_else(|| "(default)".into());
    let lock = h_flex()
        .gap_2()
        .child(Checkbox::new("lock-timeout-set").label("LOCK_TIMEOUT (ms, -1 = wait)").checked(o.lock_timeout_ms.is_some()).on_click(cx.listener(|v, b: &bool, _, cx| {
            if let Some(o) = opts_mut(v) {
                o.lock_timeout_ms = if *b { Some(o.lock_timeout_ms.unwrap_or(-1)) } else { None };
            }
            cx.notify();
        })))
        .when_some(lock_box, |d, (b, _)| d.child(div().w(px(90.)).child(Input::new(&b).small().aria_label("LOCK_TIMEOUT"))))
        .child(div().ml_3().text_sm().child("DEADLOCK_PRIORITY"))
        .child(dropdown("deadlock", "DEADLOCK_PRIORITY", deadlock, &o.deadlock_priority, deadlock_fallback, 90., |v, p| {
            if let Some(o) = opts_mut(v) {
                o.deadlock_priority = p;
            }
        }, cx));
    card(v, "Execution options for this tab", 560., window, cx)
        .child(
            v_flex()
                .gap_2()
                .child(grid_row("Row cap (0 = unlimited)", div().w(px(140.)).child(Input::new(&cap_box).small().aria_label("Row cap (0 = unlimited)")).into_any_element()))
                .child(grid_row("Timeout seconds (0 = none)", div().w(px(140.)).child(Input::new(&timeout_box).small().aria_label("Timeout seconds (0 = none)")).into_any_element()))
                .child(grid_row("Isolation level", dropdown("isolation", "Isolation level", isolation, &o.isolation, "(session default)".into(), 200., |v, iso| {
                    if let Some(o) = opts_mut(v) {
                        o.isolation = iso;
                    }
                }, cx))),
        )
        .child(checks)
        .child(note("Session options ((default) = leave the server's setting; the Settings page holds the defaults for new tabs)", cx))
        .child(tri_rows)
        .child(lock)
        .child(
            buttons()
                .child(Button::new("exec-apply").primary().label("Apply").on_click(cx.listener(|v, _, window, cx| {
                    let Dialog::ExecOptions { tab_index, opts } = std::mem::take(&mut v.wb.state.dialog) else { return };
                    if let Some(t) = v.wb.state.tabs.get_mut(tab_index) {
                        t.exec = opts;
                    }
                    closed(v, window, cx);
                })))
                .child(cancel_button("Cancel", cx)),
        )
        .into_any_element()
}

// ---- Import Azure Data Studio connections ----

pub fn ads_import(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) -> AnyElement {
    let Dialog::AdsImport { path, summary, error } = &v.wb.state.dialog else { unreachable!() };
    let (path, summary, error) = (path.clone(), summary.clone(), error.clone());
    let (b, new) = text(v, "ads-path", &path, "", window, cx);
    let mut path_ok = !path.trim().is_empty();
    if let (Some(n), Dialog::AdsImport { path, .. }) = (new, &mut v.wb.state.dialog) {
        path_ok = !n.trim().is_empty();
        *path = n;
    }
    let theme = cx.theme().clone();
    let done = summary.is_some();
    card(v, "Import Azure Data Studio connections", 520., window, cx)
        .child(note("Reads server groups and connections from ADS's settings.json. Passwords stay in the OS credential store under ADS's name and aren't migrated; you'll be asked once per connection.", cx))
        .child(
            h_flex()
                .gap_2()
                .child(div().flex_1().child(Input::new(&b).aria_label("settings.json path")))
                .child(Button::new("ads-browse").label("Browse…").on_click(cx.listener(|_, _, _, cx| {
                    let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: None });
                    cx.spawn(async move |this, cx| {
                        if let Ok(Ok(Some(paths))) = rx.await {
                            if let Some(p) = paths.into_iter().next() {
                                let _ = this.update(cx, |v, cx| {
                                    if let Dialog::AdsImport { path, .. } = &mut v.wb.state.dialog {
                                        *path = p.to_string_lossy().to_string();
                                    }
                                    cx.notify();
                                });
                            }
                        }
                    })
                    .detach();
                }))),
        )
        .when_some(summary, |d, s| d.child(div().id("ads-summary").role(Role::Status).aria_label(s.clone()).text_sm().text_color(theme.success).child(s)))
        .when_some(error, |d, e| d.child(div().id("ads-error").role(Role::Alert).aria_label(e.clone()).text_sm().text_color(theme.danger).child(e)))
        .child(
            buttons()
                .child(Button::new("ads-import").primary().label("Import").disabled(!path_ok || done).on_click(cx.listener(|v, _, _, cx| {
                    let Dialog::AdsImport { path, .. } = std::mem::take(&mut v.wb.state.dialog) else { return };
                    let r = v.op(|s, c| ops::import_ads(s, c, path.trim()), cx);
                    v.wb.state.dialog = match r {
                        Ok(s) => Dialog::AdsImport { path, summary: Some(s), error: None },
                        Err(e) => Dialog::AdsImport { path, summary: None, error: Some(e) },
                    };
                    cx.notify();
                })))
                .child(cancel_button(if done { "Close" } else { "Cancel" }, cx)),
        )
        .into_any_element()
}
