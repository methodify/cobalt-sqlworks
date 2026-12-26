//! The dacpac dialogs: the progress and result of an extract, and the preview of a publish.

use super::azure::{busy, cancel_button, status};
use super::{buttons, card, closed, note};
use crate::app::CobaltView;
use cobalt_workbench::dacpac::{self, ExtractPhase};
use cobalt_workbench::state::Dialog;
use gpui_kit::component::{
    button::ButtonVariants as _,
    checkbox::Checkbox,
    h_flex, v_flex, ActiveTheme as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;
use std::ops::Range;

type Cx<'a> = Context<'a, CobaltView>;

fn file(path: &std::path::Path) -> String {
    path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default()
}

pub(super) fn count(n: usize, one: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") }
}

/// A heading and its lines, in a box that scrolls when there are many.
pub(super) fn list(id: &'static str, heading: String, lines: &[String]) -> AnyElement {
    v_flex()
        .gap_1()
        .child(status(id, heading))
        .child(v_flex().id(SharedString::from(format!("{id}-lines"))).max_h(px(110.)).overflow_y_scroll().pl_3().gap_1().text_xs().children(lines.iter().map(|l| div().child(l.replace("**", "")))))
        .into_any_element()
}

pub fn extract(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) -> AnyElement {
    let Dialog::Extract(d) = &v.wb.state.dialog else { unreachable!() };
    let (database, path, phase) = (d.database.clone(), d.path.clone(), d.phase.clone());
    let danger = cx.theme().danger;
    let c = card(v, "Extract dacpac", 520., window, cx);
    let done = !matches!(phase, ExtractPhase::Reading | ExtractPhase::Writing);
    let c = match phase {
        ExtractPhase::Reading => c.child(busy("dacpac-status", format!("Reading the schema of {database}…"))),
        ExtractPhase::Writing => c.child(busy("dacpac-status", format!("Writing {}…", file(&path)))),
        ExtractPhase::Failed(e) => c.child(status("dacpac-error", e).text_color(danger)),
        ExtractPhase::Done(x) => c
            .child(status("dacpac-status", format!("{} has the schema of {database}: {}, and {} views, procedures, functions, and triggers. It has no rows.", file(&path), count(x.tables, "table"), x.modules)))
            .child(note(path.display().to_string(), cx))
            .when(!x.left_out.is_empty(), |c| c.child(list("dacpac-left-out", "Not in the package, because Cobalt can't write it yet:".into(), &x.left_out))),
    };
    let close = crate::dialogs::choice(v, "cancel-dialog", if done { "&Close" } else { "&Cancel" }, true, |v, window, cx| super::cancel(v, window, cx), cx);
    c.child(buttons().child(close)).into_any_element()
}

const ROW: f32 = 22.;

/// Enter does nothing here: changing a database is a click.
pub fn publish(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) -> AnyElement {
    let Dialog::Publish(d) = &v.wb.state.dialog else { unreachable!() };
    let theme = cx.theme().clone();
    let (database, path, choices, plan, error, risky_only, picked) = (d.database.clone(), d.path.clone(), d.choices, d.plan.clone(), d.error.clone(), d.risky_only, d.picked);
    let (shown, summary, unread) = (d.shown(), d.summary(), d.unread());
    let c = card(v, format!("Publish {} to {database}", file(&path)), 760., window, cx);
    if let Some(e) = error.or_else(|| plan.as_ref().and_then(|p| p.blocked.clone())) {
        return c.child(status("dacpac-error", e).text_color(theme.danger)).child(buttons().child(cancel_button(v, cx))).into_any_element();
    }
    let switch = |id: &'static str, label: &'static str, on: bool, set: fn(&mut cobalt_schema::publish::Choices, bool), cx: &mut Cx| {
        Checkbox::new(id).label(label).checked(on).on_click(cx.listener(move |v, b: &bool, _, cx| {
            let mut c = choices;
            set(&mut c, *b);
            v.op(|s, cx| dacpac::choose(s, cx, c), cx);
        }))
    };
    let switches = h_flex()
        .gap_4()
        .flex_wrap()
        .child(switch("dacpac-drops", "Drop what only the database has", choices.drops, |c, b| c.drops = b, cx))
        .child(switch("dacpac-sign-ins", "Users and permissions", choices.sign_ins, |c, b| c.sign_ins = b, cx))
        .child(switch("dacpac-options", "Database options", choices.options, |c, b| c.options = b, cx));
    let c = c.child(note("This makes the database's schema like the package's. Nothing changes until you choose Publish.", cx)).child(switches);
    let Some(plan) = plan else {
        return c.child(busy("dacpac-status", format!("Comparing the package with {database}…"))).child(buttons().child(cancel_button(v, cx))).into_any_element();
    };
    let empty = plan.is_empty();
    let risky = plan.all().any(|s| s.risk > cobalt_schema::publish::Risk::Safe);
    let c = c.child(
        h_flex()
            .gap_3()
            .child(status("dacpac-status", summary))
            .when(risky, |d| {
                d.child(Checkbox::new("dacpac-risky").label("Only steps with a risk").checked(risky_only).on_click(cx.listener(|v, b: &bool, _, cx| {
                    if let Dialog::Publish(d) = &mut v.wb.state.dialog {
                        (d.risky_only, d.picked) = (*b, None);
                    }
                    cx.notify();
                })))
            }),
    );
    let rows = shown.len();
    let listed = plan.clone();
    let steps = uniform_list("dacpac-steps", rows, cx.processor(move |_: &mut CobaltView, range: Range<usize>, _, cx| {
        use cobalt_schema::publish::Risk;
        let theme = cx.theme().clone();
        range
            .filter_map(|row| {
                let i = *shown.get(row)?;
                let s = listed.all().nth(i)?;
                let color = match s.risk {
                    Risk::Safe => theme.muted_foreground,
                    Risk::Depends => theme.warning,
                    Risk::Drops | Risk::LosesData => theme.danger,
                };
                let what = format!("{} {} {}", s.action.label(), s.kind, s.object);
                Some(
                    h_flex()
                        .id(("dacpac-step", i))
                        .role(Role::Button)
                        .aria_label(format!("step {}: {what}. {}. {}", i + 1, s.risk.label(), s.why))
                        .test_support()
                        .w_full()
                        .h(px(ROW))
                        .px_2()
                        .gap_2()
                        .text_xs()
                        .cursor_pointer()
                        .when(picked == Some(i), |d| d.bg(theme.list_active))
                        .when(picked != Some(i), |d| d.hover(|s| s.bg(theme.list_hover)))
                        .child(div().w(px(64.)).flex_none().text_color(color).child(s.risk.label()))
                        .child(div().flex_none().max_w(px(420.)).whitespace_nowrap().text_ellipsis().child(what))
                        .child(div().flex_1().min_w_0().whitespace_nowrap().text_ellipsis().text_color(theme.muted_foreground).child(s.why.clone()))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            if let Dialog::Publish(d) = &mut v.wb.state.dialog {
                                d.picked = if d.picked == Some(i) { None } else { Some(i) };
                            }
                            cx.notify();
                        }))
                        .into_any_element(),
                )
            })
            .collect::<Vec<_>>()
    }))
    .h_full();
    let sql = picked.and_then(|i| plan.all().nth(i)).map(|s| s.batches.join("\nGO\n"));
    let mut notes = plan.notes.clone();
    if !unread.is_empty() {
        notes.push(format!("Cobalt can't read these parts of the package, and doesn't publish them: {}.", unread.join(", ")));
    }
    c.when(rows > 0, |c| c.child(div().id("dacpac-list").role(Role::List).aria_label("steps").h(px((rows as f32 * ROW + 2.).min(220.))).flex_none().border_1().border_color(theme.border).rounded_md().child(steps)))
        .when_some(sql, |c, s| {
            let s = SharedString::from(s);
            c.child(div().id("dacpac-sql").role(Role::Document).aria_label(s.clone()).test_support().max_h(px(140.)).flex_none().overflow_y_scroll().p_2().rounded_md().bg(theme.muted).text_xs().font_family(theme.mono_font_family.clone()).child(s))
        })
        .when(!plan.kept.is_empty(), |c| c.child(list("dacpac-kept", format!("Only the database has these, and it keeps them ({}):", plan.kept.len()), &plan.kept)))
        .when(!notes.is_empty(), |c| c.child(list("dacpac-notes", "Not done, or worth knowing:".into(), &notes)))
        .child(
            buttons()
                .child(cancel_button(v, cx))
                .child(crate::dialogs::choice(v, "dacpac-script", "&Open script", !empty, |v, window, cx| go(v, false, window, cx), cx))
                .child({
                    let b = crate::dialogs::choice(v, "dacpac-publish", "&Publish", !empty, |v, window, cx| go(v, true, window, cx), cx);
                    if plan.count(cobalt_schema::publish::Risk::LosesData) > 0 { b.danger() } else { b.primary() }
                }),
        )
        .into_any_element()
}

fn go(v: &mut CobaltView, run: bool, window: &mut Window, cx: &mut Cx) {
    v.op(|s, cx| dacpac::open_script(s, cx, run), cx);
    closed(v, window, cx);
}
