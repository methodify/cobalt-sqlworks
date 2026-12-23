//! Add or edit a saved Analysis Services endpoint (Azure AS, SSAS over HTTP, Power BI over XMLA):
//! name, kind, the kind's fields, sign-in (Entra through the Fabric panel's account, Basic,
//! Anonymous), Test, Save. Test and Save call `tabular_root` as egui does.

use super::*;
use crate::kit::{self, ph};
use cobalt_core::tabular::{TabularAuthKind, TabularProfile, TabularTarget};
use cobalt_workbench::state::Loadable;
use cobalt_workbench::tabular_root;

fn complete(draft: &TabularProfile) -> bool {
    !draft.name.trim().is_empty()
        && match &draft.target {
            TabularTarget::AzureAs { region, server, .. } => !region.trim().is_empty() && !server.trim().is_empty(),
            TabularTarget::Http { url, .. } => url.trim().len() > 8,
            TabularTarget::PowerBi { workspace_name, .. } => !workspace_name.trim().is_empty(),
        }
}

fn save(v: &mut CobaltView, cx: &mut Context<CobaltView>) {
    if let Dialog::TabularProfile { draft, password, .. } = std::mem::take(&mut v.wb.state.dialog) {
        let pw = if password.is_empty() { None } else { Some(password) };
        v.op(|s, c| tabular_root::save_profile(s, c, *draft, pw), cx);
    }
}

fn test(v: &mut CobaltView, cx: &mut Context<CobaltView>) {
    let Dialog::TabularProfile { draft, password, test, .. } = &mut v.wb.state.dialog else { return };
    *test = Some(Loadable::Loading);
    let profile = (**draft).clone();
    let pw = if password.is_empty() { None } else { Some(password.clone()) };
    v.op(|s, c| tabular_root::test_profile(s, c, profile, pw), cx);
}

pub(super) fn render(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) -> AnyElement {
    let theme = cx.theme().clone();
    let signed_in = v.wb.state.fabric.account.as_ref().map(|a| a.username.clone());
    let ui = &mut v.dialogs_ui.data;
    let Dialog::TabularProfile { draft, password, editing, test: test_state } = &mut v.wb.state.dialog else { return div().into_any_element() };
    let editing = *editing;
    ui.open(format!("tabular:{}", draft.id));

    // ---- text boxes ----
    let name_in = ui.text("name", &mut draft.name, "how it shows in the tree", false, window, cx);
    let mut target_rows: Vec<(&'static str, &'static str, Entity<InputState>, f32)> = Vec::new();
    match &mut draft.target {
        TabularTarget::AzureAs { region, server, model } => {
            target_rows.push(("Region", "tabular region", ui.text("region", region, "westus", false, window, cx), 160.));
            target_rows.push(("Server", "tabular server", ui.text("server", server, "the server name after asazure://<region>.asazure.windows.net/", false, window, cx), 380.));
            target_rows.push(("Model", "tabular model", ui.text("model", model, "optional: the tree lists the server's models", false, window, cx), 380.));
        }
        TabularTarget::Http { url, model } => {
            target_rows.push(("URL", "tabular url", ui.text("url", url, "https://host/olap/msmdpump.dll", false, window, cx), 380.));
            target_rows.push(("Model", "tabular model", ui.text("model", model, "optional: the tree lists the server's databases", false, window, cx), 380.));
        }
        TabularTarget::PowerBi { workspace_id, workspace_name, model_name, .. } => {
            target_rows.push(("Workspace", "tabular workspace", ui.text("workspace", workspace_name, "the workspace name (powerbi://api.powerbi.com/v1.0/myorg/<name>)", false, window, cx), 380.));
            target_rows.push(("Workspace id", "tabular workspace id", ui.text("workspace-id", workspace_id, "the workspace GUID (from the portal URL)", false, window, cx), 380.));
            target_rows.push(("Model", "tabular model", ui.text("model", model_name, "optional", false, window, cx), 380.));
        }
    }
    let (user_in, password_in) = match &mut draft.auth {
        TabularAuthKind::Basic { user } => (
            Some(ui.text("user", user, "", false, window, cx)),
            Some(ui.text("password", password, if editing { "unchanged unless typed" } else { "" }, true, window, cx)),
        ),
        _ => (None, None),
    };

    // ---- the form ----
    let mut form = v_flex().gap_1().child(muted(
        "Queries go to the XMLA endpoint over HTTPS. Fabric semantic models are on the Fabric panel already; this is for Azure Analysis Services, SQL Server Analysis Services through its HTTP endpoint (msmdpump.dll on IIS), and Power BI workspaces over XMLA.",
        cx,
    ));
    form = form.child(row("Name", input(&name_in, "tabular name", 380.)));
    let is_aas = matches!(draft.target, TabularTarget::AzureAs { .. });
    let is_http = matches!(draft.target, TabularTarget::Http { .. });
    let is_pbi = matches!(draft.target, TabularTarget::PowerBi { .. });
    form = form.child(row(
        "Kind",
        h_flex()
            .gap_1()
            .child(choice("tabular-kind-aas", "Azure Analysis Services", Some("tabular kind asazure"), is_aas, true, move |dl| {
                if let Dialog::TabularProfile { draft, .. } = dl {
                    if !is_aas {
                        draft.target = TabularTarget::AzureAs { region: "westus".into(), server: String::new(), model: String::new() };
                        draft.auth = TabularAuthKind::Entra;
                    }
                }
            }, cx))
            .child(choice("tabular-kind-http", "HTTP (msmdpump)", Some("tabular kind http"), is_http, true, move |dl| {
                if let Dialog::TabularProfile { draft, .. } = dl {
                    if !is_http {
                        draft.target = TabularTarget::Http { url: "https://".into(), model: String::new() };
                        draft.auth = TabularAuthKind::Basic { user: String::new() };
                    }
                }
            }, cx))
            .child(choice("tabular-kind-pbi", "Power BI workspace", Some("tabular kind powerbi"), is_pbi, true, move |dl| {
                if let Dialog::TabularProfile { draft, .. } = dl {
                    if !is_pbi {
                        draft.target = TabularTarget::PowerBi { workspace_id: String::new(), workspace_name: String::new(), dataset_id: String::new(), model_name: String::new() };
                        draft.auth = TabularAuthKind::Entra;
                    }
                }
            }, cx)),
    ));
    for (label, a11y, inp, w) in &target_rows {
        form = form.child(row(*label, input(inp, *a11y, *w)));
    }
    let entra = matches!(draft.auth, TabularAuthKind::Entra);
    let basic = matches!(draft.auth, TabularAuthKind::Basic { .. });
    let anon = matches!(draft.auth, TabularAuthKind::Anonymous);
    form = form.child(row(
        "Sign in",
        h_flex()
            .gap_1()
            .child(
                choice("tabular-auth-entra", "Microsoft Entra", Some("tabular auth entra"), entra, true, |dl| {
                    if let Dialog::TabularProfile { draft, .. } = dl {
                        draft.auth = TabularAuthKind::Entra;
                    }
                }, cx)
                .tooltip("The Fabric panel's sign-in (Azure AS and Power BI)"),
            )
            .child(
                choice("tabular-auth-basic", "Basic", Some("tabular auth basic"), basic, true, move |dl| {
                    if let Dialog::TabularProfile { draft, .. } = dl {
                        if !basic {
                            draft.auth = TabularAuthKind::Basic { user: String::new() };
                        }
                    }
                }, cx)
                .tooltip("User name and password (IIS basic authentication over HTTPS)"),
            )
            .child(choice("tabular-auth-anon", "Anonymous", Some("tabular auth anonymous"), anon, true, |dl| {
                if let Dialog::TabularProfile { draft, .. } = dl {
                    draft.auth = TabularAuthKind::Anonymous;
                }
            }, cx)),
    ));
    if entra {
        form = form.child(note(
            match &signed_in {
                Some(a) => format!("as {a} (the Fabric panel's account)"),
                None => "sign in on the Fabric panel first".to_string(),
            },
            cx,
        ));
    }
    if let (Some(u), Some(p)) = (&user_in, &password_in) {
        form = form.child(row("User", input(u, "tabular user", 380.))).child(row("Password", input(p, "tabular password", 380.)));
    }

    // ---- test result and buttons ----
    let mut footer = v_flex().gap_2();
    let loading = matches!(test_state, Some(Loadable::Loading));
    match &*test_state {
        Some(Loadable::Loading) => footer = footer.child(h_flex().gap_2().child(gpui_kit::component::spinner::Spinner::new().small()).child(muted("Connecting…", cx))),
        Some(Loadable::Loaded(s)) => footer = footer.child(h_flex().gap_1().text_sm().text_color(theme.success).child(kit::icon(ph::CHECK)).child(s.clone())),
        Some(Loadable::Failed(e)) => {
            footer = footer.child(
                h_flex()
                    .id("tabular-test-error")
                    .role(Role::Status)
                    .aria_label(e.clone())
                    .test_support()
                    .gap_1()
                    .text_sm()
                    .text_color(theme.warning)
                    .child(kit::icon(ph::WARNING))
                    .child(e.lines().next().unwrap_or("").to_string())
                    .tooltip({
                        let e = e.clone();
                        move |window, cx| gpui_kit::component::tooltip::Tooltip::new(e.clone()).build(window, cx)
                    }),
            )
        }
        _ => {}
    }
    let ok = complete(draft);
    footer = footer.child(
        buttons()
            .child(crate::dialogs::choice(v, "tabular-save", if editing { "&Save" } else { "&Add" }, ok, |v, _, cx| save(v, cx), cx).small().primary())
            .child(crate::dialogs::choice(v, "tabular-test", "&Test", ok && !loading, |v, _, cx| test(v, cx), cx).small())
            .child(crate::dialogs::choice(v, "cancel-dialog", "&Cancel", true, |v, _, cx| v.cancel_dialog(cx), cx).small()),
    );
    let title = if editing { "Edit Analysis Services endpoint" } else { "Add Analysis Services endpoint" };
    let keys = Keys::new(|v, _, cx| v.cancel_dialog(cx));
    let keys = if ok { keys.enter(|v, _, cx| save(v, cx)) } else { keys };
    card(v, "tabular-dialog", title, 560., form, footer, keys, window, cx)
}
