//! The dialog of a bacpac export or import: the questions of an import, how far it is, and the result.

use super::azure::{busy, status};
use super::dacpac::{count, list};
use super::{buttons, card, closed, dropdown, note, text};
use crate::app::CobaltView;
use cobalt_core::EngineKind;
use cobalt_workbench::bacpac::{self, Phase, TIERS};
use cobalt_workbench::state::{fmt_count, fmt_size};
use gpui_kit::component::{button::ButtonVariants as _, h_flex, input::Input, progress::Progress, v_flex, ActiveTheme as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::time::Duration;

type Cx<'a> = Context<'a, CobaltView>;

fn clock(d: Duration) -> String {
    let s = d.as_secs();
    if s < 3600 { format!("{}:{:02}", s / 60, s % 60) } else { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) }
}

fn rows(n: u64) -> String {
    if n == 1 { "1 row".into() } else { format!("{} rows", fmt_count(n)) }
}

pub fn show(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) -> AnyElement {
    let Some(j) = &v.wb.state.bacpac else { return div().into_any_element() };
    let (file, path, database, phase) = (j.file_name(), j.path.display().to_string(), j.database.clone(), j.phase.clone());
    let title = if j.import { format!("Import {file}") } else { format!("Export {database} to a bacpac") };
    let took = match j.elapsed().as_secs() {
        0 => "less than a second".to_string(),
        s @ 1..60 => format!("{s} s"),
        _ => clock(j.elapsed()),
    };
    let danger = cx.theme().danger;
    if phase == Phase::Ask {
        return ask(v, title, window, cx);
    }
    let running = j.running();
    let (progress, at) = (j.progress(), j.at());
    let c = card(v, title, 560., window, cx);
    let button = |v: &mut CobaltView, label: &'static str, cx: &mut Cx| crate::dialogs::choice(v, "cancel-dialog", label, true, |v, window, cx| super::cancel(v, window, cx), cx);
    if running {
        // the time goes on while the server says nothing
        v.schedule_wake(Duration::from_millis(500), cx);
        let stopping = phase == Phase::Stopping;
        let (doing, done) = progress;
        return c
            .child(Progress::new("bacpac-progress").value(done.unwrap_or(0.) * 100.).loading(done.is_none()).accessibility_label(doing.clone()))
            .child(h_flex().justify_between().child(status("bacpac-status", doing)).child(note(took, cx)))
            // always there, so the dialog doesn't jump
            .child(note(if at.is_empty() { " ".to_string() } else { at }, cx).whitespace_nowrap().text_ellipsis())
            .child(note("To go on with your work, hide this. The status bar shows how far it is.", cx))
            .child(buttons().child(button(v, "&Hide", cx)).child(crate::dialogs::choice(v, "bacpac-stop", "&Stop", !stopping, |v, _, cx| v.op(|s, _| bacpac::stop(s), cx), cx)))
            .into_any_element();
    }
    let close = button(v, "&Close", cx);
    match phase {
        Phase::Failed(e) => c.child(status("bacpac-error", e).text_color(danger)).child(buttons().child(close)),
        Phase::Exported(x) => c
            .child(status("bacpac-status", format!("{file} has {} and {} of {database}. It is {} large, and took {took}.", count(x.tables, "table"), rows(x.rows), fmt_size(x.size))))
            .child(note(path, cx))
            .when(!x.left_out.is_empty(), |c| c.child(list("bacpac-left-out", "Not in the file, because Cobalt can't write it yet:".into(), &x.left_out)))
            .when(!x.notes.is_empty(), |c| c.child(list("bacpac-notes", "Worth knowing:".into(), &x.notes)))
            .child(buttons().child(close)),
        Phase::Imported(x) => {
            let failed: Vec<String> = x.failed.iter().map(|f| format!("{}: {}", f.what, f.error)).collect();
            c.child(status("bacpac-status", format!("{database} has {} and {} from {file}. It took {took}.", count(x.tables, "table"), rows(x.rows))))
                .when(!failed.is_empty(), |c| c.child(list("bacpac-failed", "The rows are in, but the server refused these:".into(), &failed)))
                .when(!x.notes.is_empty(), |c| c.child(list("bacpac-notes", "Not done, or worth knowing:".into(), &x.notes)))
                .child(
                    buttons()
                        .child(close)
                        .when(!failed.is_empty(), |d| {
                            d.child(crate::dialogs::choice(v, "bacpac-open-failed", "&Open their SQL", true, |v, window, cx| {
                                v.op(bacpac::open_failed, cx);
                                closed(v, window, cx);
                            }, cx))
                        })
                        .child(crate::dialogs::choice(v, "bacpac-query", "New &query", true, |v, window, cx| {
                            v.op(bacpac::open_database, cx);
                            closed(v, window, cx);
                        }, cx).primary()),
                )
        }
        _ => c.child(busy("bacpac-status", format!("Reading {file}…"))).child(buttons().child(button(v, "&Cancel", cx))),
    }
    .into_any_element()
}

/// Enter does nothing here: writing to a server is a click.
fn ask(v: &mut CobaltView, title: String, window: &mut Window, cx: &mut Cx) -> AnyElement {
    let Some(j) = &v.wb.state.bacpac else { unreachable!() };
    let (database, tier, engine, guarded) = (j.database.clone(), j.tier, j.engine, j.guarded);
    let about = j.file.as_ref().map(|f| format!("The file has {} with {} of rows.", count(f.tables.len(), "table"), fmt_size(f.tables.iter().map(|t| t.size()).sum()))).unwrap_or_default();
    let (name, changed) = text(v, "bacpac-name", &database, "Name of the database", window, cx);
    if let (Some(n), Some(j)) = (changed, &mut v.wb.state.bacpac) {
        j.database = n;
    }
    let Some(j) = &v.wb.state.bacpac else { unreachable!() };
    let (named, there) = (!j.database.trim().is_empty(), bacpac::is_there(&v.wb.state, j));
    let where_to = match engine {
        EngineKind::FabricSqlDb => "Fabric makes its databases itself: name one that you have made there. It has to be empty.",
        _ if there => "This database is there already. An import needs it to be empty.",
        _ => "Cobalt makes this database, with the collation of the file. If the import fails or you stop it, Cobalt removes the database again.",
    };
    let tiers = (engine == EngineKind::AzureSqlDb && !there).then(|| {
        let options = TIERS.iter().map(|(t, label)| (Some(*t), label.to_string())).collect();
        dropdown("bacpac-tier", "service objective", options, &tier, String::new(), 420., |v, t| {
            if let Some(j) = &mut v.wb.state.bacpac {
                j.tier = t;
            }
        }, cx)
    });
    card(v, title, 560., window, cx)
        .child(status("bacpac-status", about))
        .child(v_flex().gap_1().child(note("Database", cx)).child(Input::new(&name).small().aria_label("database name")))
        .when_some(tiers, |c, t| c.child(v_flex().gap_1().child(note("Service objective", cx)).child(t).child(note("Azure charges for the database from now on. A larger one loads faster, and you can change it at any time.", cx))))
        .child(status("bacpac-where", where_to).text_xs().text_color(cx.theme().muted_foreground))
        .when(guarded, |c| c.child(status("bacpac-guard", "This connection has the read-only guard on. The import writes to the server all the same.").text_color(cx.theme().warning)))
        .child(
            buttons()
                .child(super::azure::cancel_button(v, cx))
                .child(crate::dialogs::choice(v, "bacpac-start", "&Import", named, |v, _, cx| v.op(bacpac::start, cx), cx).primary()),
        )
        .into_any_element()
}
