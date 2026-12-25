//! Azure SQL: the browser over subscriptions, servers and databases, and the firewall prompt.

use super::{buttons, card, closed, note, row, text};
use crate::app::CobaltView;
use crate::kit::{icon, ph};
use cobalt_workbench::azure::{self, FirewallPhase};
use cobalt_workbench::state::{Dialog, Loadable};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::Input,
    spinner::Spinner,
    v_flex, ActiveTheme as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

type Cx<'a> = Context<'a, CobaltView>;

pub(super) fn cancel_button(v: &mut CobaltView, cx: &mut Cx) -> Button {
    crate::dialogs::choice(v, "cancel-dialog", "&Cancel", true, |v, window, cx| super::cancel(v, window, cx), cx)
}

/// A line a screen reader and the check scripts can find.
pub(super) fn status(id: impl Into<ElementId>, s: impl Into<SharedString>) -> Stateful<Div> {
    let s: SharedString = s.into();
    div().id(id).role(Role::Status).aria_label(s.clone()).test_support().text_sm().child(s)
}

pub(super) fn busy(id: &'static str, s: impl Into<SharedString>) -> AnyElement {
    h_flex().gap_2().child(Spinner::new().small()).child(status(id, s)).into_any_element()
}

/// The sign-in's place in either dialog: the button, or the wait for the browser.
fn sign_in(v: &CobaltView, cx: &mut Cx) -> AnyElement {
    let danger = cx.theme().danger;
    let a = &v.wb.state.azure;
    if let Some(s) = &a.signing_in {
        let url = s.url.lock().clone();
        return v_flex()
            .gap_2()
            .child(busy("azure-status", "Complete the sign-in in your browser…"))
            .when_some(url, |d, u| d.child(h_flex().child(Button::new("azure-open-again").small().label("Open browser again").on_click(move |_, _, cx| cx.open_url(&u)))))
            .into_any_element();
    }
    v_flex()
        .gap_2()
        .child(status("azure-status", "Sign in to Azure to go on."))
        .when_some(a.sign_in_error.clone(), |d, e| d.child(status("azure-error", e).text_color(danger)))
        .child(h_flex().child(Button::new("azure-sign-in").primary().label("Sign in to Azure").on_click(cx.listener(|v, _, _, cx| v.op(azure::sign_in, cx)))))
        .into_any_element()
}

// ---- browse ----

pub fn browse(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) -> AnyElement {
    let Dialog::AzureBrowse { search, .. } = &v.wb.state.dialog else { unreachable!() };
    let search = search.clone();
    let (search_in, changed) = text(v, "azure-search", &search, "Filter servers and databases", window, cx);
    let search = changed.unwrap_or(search);
    if let Dialog::AzureBrowse { search: s, .. } = &mut v.wb.state.dialog {
        s.clone_from(&search);
    }
    let a = &v.wb.state.azure;
    let account = a.account.as_ref().map(|a| a.username.clone()).filter(|u| !u.is_empty());
    let body = if a.signing_in.is_some() || a.signed_out {
        sign_in(v, cx)
    } else {
        match &a.subscriptions {
            Loadable::NotLoaded | Loadable::Loading => busy("azure-status", "Loading subscriptions…"),
            Loadable::Failed(e) => status("azure-error", e.clone()).text_color(cx.theme().danger).into_any_element(),
            Loadable::Loaded(s) if s.is_empty() => status("azure-status", "This account has no Azure subscriptions.").into_any_element(),
            Loadable::Loaded(_) => v_flex().id("azure-tree").max_h(px(360.)).overflow_y_scroll().children(rows(v, &search.trim().to_lowercase(), cx)).into_any_element(),
        }
    };
    let loaded = matches!(v.wb.state.azure.subscriptions, Loadable::Loaded(_) | Loadable::Failed(_));
    card(v, "Browse Azure SQL", 560., window, cx)
        .child(note(account.map_or_else(|| "Pick a database to fill in a new connection.".to_string(), |u| format!("Pick a database to fill in a new connection. Signed in as {u}.")), cx))
        .child(Input::new(&search_in).small().aria_label("filter servers and databases"))
        .child(body)
        .child(
            buttons()
                .child(cancel_button(v, cx))
                .when(loaded, |d| d.child(Button::new("azure-refresh").label("Refresh").on_click(cx.listener(|v, _, _, cx| v.op(azure::load_subscriptions, cx)))))
                .when(loaded, |d| d.child(Button::new("azure-other-account").label("Use another account…").on_click(cx.listener(|v, _, _, cx| v.op(azure::sign_in, cx))))),
        )
        .into_any_element()
}

/// The tree's rows. The filter looks at what has been loaded: a server stays when its name or
/// one of its databases matches.
fn rows(v: &CobaltView, search: &str, cx: &mut Cx) -> Vec<AnyElement> {
    let a = &v.wb.state.azure;
    let hit = |s: &str| search.is_empty() || s.to_lowercase().contains(search);
    let danger = cx.theme().danger;
    let muted = cx.theme().muted_foreground;
    let detail = |s: String| div().text_xs().text_color(muted).child(s);
    let caret = |open: bool| icon(if open { ph::CARET_DOWN } else { ph::CARET_RIGHT });
    let mut out: Vec<AnyElement> = Vec::new();
    let line = |at: usize, indent: f32, s: String, failed: bool| status(("azure-line", at), s).pl(px(indent)).py_1().text_xs().text_color(if failed { danger } else { muted }).into_any_element();
    for (i, s) in a.subscriptions.get().into_iter().flatten().enumerate() {
        let open = a.expanded.contains(&s.id);
        let id = s.id.clone();
        out.push(row(("az-sub", i), format!("subscription {}", s.name), false, cx).child(caret(open)).child(s.name.clone()).on_click(cx.listener(move |v, _, _, cx| v.op(|s, c| azure::toggle_subscription(s, c, &id), cx))).into_any_element());
        if !open {
            continue;
        }
        let servers = match a.servers.get(&s.id) {
            Some(Loadable::Loaded(l)) => l,
            Some(Loadable::Failed(e)) => {
                let at = out.len();
                out.push(line(at, 28., e.clone(), true));
                continue;
            }
            _ => {
                let at = out.len();
                out.push(line(at, 28., "Loading servers…".into(), false));
                continue;
            }
        };
        if servers.is_empty() {
            let at = out.len();
            out.push(line(at, 28., "No Azure SQL servers".into(), false));
        }
        for (j, sv) in servers.iter().enumerate() {
            let dbs = a.databases.get(&sv.id);
            let own = hit(&sv.name);
            if !own && !dbs.and_then(Loadable::get).is_some_and(|l| l.iter().any(|d| hit(&d.name))) {
                continue;
            }
            let open = a.expanded.contains(&sv.id);
            let id = sv.id.clone();
            out.push(
                row(SharedString::from(format!("az-server-{i}-{j}")), format!("azure server {}", sv.name), false, cx)
                    .pl(px(24.))
                    .child(caret(open))
                    .child(sv.name.clone())
                    .child(detail(format!("{} · {}", sv.resource_group(), sv.location)))
                    .on_click(cx.listener(move |v, _, _, cx| v.op(|s, c| azure::toggle_server(s, c, &id), cx)))
                    .into_any_element(),
            );
            if !open {
                continue;
            }
            match dbs {
                Some(Loadable::Loaded(l)) if l.is_empty() => {
                    let at = out.len();
                    out.push(line(at, 52., "No databases".into(), false));
                }
                Some(Loadable::Loaded(l)) => {
                    for (k, d) in l.iter().enumerate().filter(|(_, d)| own || hit(&d.name)) {
                        let (sub, host, db) = (s.id.clone(), sv.host.clone(), d.name.clone());
                        let about = [d.tier.as_str(), if d.status == "Online" { "" } else { d.status.as_str() }].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · ");
                        out.push(
                            row(SharedString::from(format!("az-db-{i}-{j}-{k}")), format!("azure database {}", d.name), false, cx)
                                .pl(px(48.))
                                .child(icon(ph::DATABASE))
                                .child(d.name.clone())
                                .child(detail(about))
                                .on_click(cx.listener(move |v, _, window, cx| {
                                    v.op(|s, c| azure::pick(s, c, &sub, &host, &db), cx);
                                    closed(v, window, cx);
                                }))
                                .into_any_element(),
                        );
                    }
                }
                Some(Loadable::Failed(e)) => {
                    let at = out.len();
                    out.push(line(at, 52., e.clone(), true));
                }
                _ => {
                    let at = out.len();
                    out.push(line(at, 52., "Loading databases…".into(), false));
                }
            }
        }
    }
    out
}

// ---- firewall ----

/// Enter does nothing here: opening a firewall is a click.
pub fn firewall(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) -> AnyElement {
    let Dialog::Firewall(f) = &v.wb.state.dialog else { unreachable!() };
    let (server, ip, phase) = (f.server.clone(), f.ip, f.phase.clone());
    let danger = cx.theme().danger;
    let add = |v: &mut CobaltView, label: &'static str, cx: &mut Cx| crate::dialogs::choice(v, "firewall-add", label, true, |v, _, cx| v.op(azure::add_rule, cx), cx).primary();
    let c = card(v, "Add a firewall rule?", 500., window, cx).child(status("firewall-message", format!("The firewall of {server} doesn't allow this computer's address, {ip}.")));
    match phase {
        FirewallPhase::Ask => c
            .child(note(format!("Cobalt can add a rule to {server} that allows {ip} and no other address. Everyone behind that address can then reach the server's sign-in. The rule stays until someone removes it."), cx))
            .child(buttons().child(add(v, "&Add firewall rule", cx)).child(cancel_button(v, cx))),
        FirewallPhase::SignIn => c.child(note("The rule is added after you sign in.", cx)).child(sign_in(v, cx)).child(buttons().child(cancel_button(v, cx))),
        FirewallPhase::Adding => c.child(busy("azure-status", "Adding the rule…")).child(buttons().child(cancel_button(v, cx))),
        FirewallPhase::Failed(e) => c.child(status("azure-error", e).text_color(danger)).child(
            buttons()
                .child(add(v, "&Try again", cx))
                .child(Button::new("firewall-account").label("Use another account…").on_click(cx.listener(|v, _, _, cx| {
                    if let Dialog::Firewall(f) = &mut v.wb.state.dialog {
                        f.phase = FirewallPhase::SignIn;
                    }
                    v.op(azure::sign_in, cx);
                })))
                .child(cancel_button(v, cx)),
        ),
        FirewallPhase::Added => c.child(status("azure-status", "The rule is added. Azure can take up to five minutes to apply it.")).child(
            buttons()
                .child(crate::dialogs::choice(v, "firewall-connect", "C&onnect", true, |v, window, cx| {
                    v.op(azure::connect_again, cx);
                    closed(v, window, cx);
                }, cx).primary())
                .child(cancel_button(v, cx)),
        ),
    }
    .into_any_element()
}
