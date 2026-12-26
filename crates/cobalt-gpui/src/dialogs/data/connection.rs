//! New / Edit connection: engine, server or database file, connection string, authentication
//! (SQL login, Entra browser / device code / az CLI, Windows, service principal, managed identity),
//! database, name, server group, colour, read-only guard, the Advanced options, and the recent
//! connections beside the form. Save, Save & Connect and Test call the same ops as egui.
//!
//! Nothing here signs in by itself: Entra sign-in starts only from Save & Connect or Test, and the
//! password is kept in the keychain only when the user ticks Remember.

use super::*;
use crate::kit::{self, ph};
use cobalt_core::{ApplicationIntent, AuthMethod, Color, Encrypt, SshAuth};
use cobalt_workbench::state::{ConnState, ConnectPurpose, ConnectionDialog};

const ENGINE_LABELS: [&str; 7] = ["SQL Server, Azure SQL, Fabric", "SQLite database file", "DuckDB database file", "PostgreSQL", "Bacpac file (read-only)", "Kusto (Azure Data Explorer, Eventhouse)", "DuckDB server (Quack)"];
const ENCRYPT: [(Encrypt, &str); 3] = [(Encrypt::Strict, "Strict (TDS 8)"), (Encrypt::Mandatory, "Mandatory"), (Encrypt::Optional, "Optional")];
const INTENT: [(ApplicationIntent, &str); 2] = [(ApplicationIntent::ReadWrite, "ReadWrite"), (ApplicationIntent::ReadOnly, "ReadOnly")];

/// The ways to sign in to Kusto, by their place in `ops::AUTH_LABELS`: all of Entra's.
const KUSTO_AUTH: [usize; 5] = [1, 2, 3, 5, 6];

fn edit(v: &mut CobaltView, f: impl FnOnce(&mut ConnectionDialog)) {
    if let Dialog::Connection(d) = &mut v.wb.state.dialog {
        f(d);
    }
}

/// The engine picked from the list (as the egui combo's click handler).
fn set_engine(d: &mut ConnectionDialog, i: usize) {
    d.engine_index = i;
    if matches!(i, 1 | 2 | 4) {
        d.auth_index = 7;
    } else if i == ops::QUACK_INDEX {
        d.auth_index = 0;
        // Optional means plain HTTP here
        d.profile.options.encrypt = Encrypt::Mandatory;
    } else if i == 3 {
        d.auth_index = 0;
        if d.profile.options.encrypt == Encrypt::Mandatory {
            d.profile.options.encrypt = Encrypt::Optional;
        }
    } else if i == ops::KUSTO_INDEX {
        if !KUSTO_AUTH.contains(&d.auth_index) {
            d.auth_index = 1;
        }
    } else if d.auth_index == 7 {
        d.auth_index = 0;
    }
}

/// Save, or Save & Connect (into the dialog's purpose, else a new tab).
fn save(v: &mut CobaltView, connect: bool, window: &mut Window, cx: &mut Context<CobaltView>) {
    if connect {
        let need_tab = matches!(&v.wb.state.dialog, Dialog::Connection(d) if d.connect_after_save.is_none());
        if need_tab {
            let idx = v.wb.state.new_tab();
            let tab = v.wb.state.tabs[idx].id;
            edit(v, |d| d.connect_after_save = Some(ConnectPurpose::Tab { tab, database: None }));
        }
    } else {
        edit(v, |d| d.connect_after_save = None);
    }
    v.op(|s, c| {
        ops::save_connection_dialog(s, c);
    }, cx);
    v.sync_tabs(window, cx);
}

fn cancel(v: &mut CobaltView, cx: &mut Context<CobaltView>) {
    if let Dialog::Connection(d) = std::mem::take(&mut v.wb.state.dialog) {
        if let Some(ConnectPurpose::Tab { tab, .. }) = &d.connect_after_save {
            if let Some(t) = v.wb.state.tab_mut(*tab) {
                t.conn = ConnState::Disconnected;
            }
        }
    }
    v.cancel_dialog(cx);
}

pub(super) fn render(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) -> AnyElement {
    let theme = cx.theme().clone();
    let groups: Vec<String> = v.wb.state.library.groups.iter().map(|g| g.name.clone()).collect();
    let duck_root = v.wb.paths.local_data_dir.clone();
    let ssh_on = v.wb.settings.features.ssh_tunnels;
    let agents_on = v.wb.settings.agents.enabled;
    let azure_on = v.wb.settings.features.azure_discovery;
    let kusto_on = v.wb.settings.features.kusto;
    let quack_on = v.wb.settings.features.duckdb_servers;
    let plain_secrets = v.wb.secrets.plain_file().is_some();
    let ui = &mut v.dialogs_ui.data;
    let Dialog::Connection(d) = &mut v.wb.state.dialog else { return div().into_any_element() };
    ui.open(format!("conn:{:?}", d.profile.id));

    // ---- the text boxes (only the visible ones), synced with the dialog ----
    let file_db = matches!(d.engine_index, 1 | 2 | 4);
    let postgres = d.engine_index == 3;
    let kusto = d.engine_index == ops::KUSTO_INDEX;
    let quack = d.engine_index == ops::QUACK_INDEX;
    let networked = d.engine_index == 0 || postgres || kusto || quack;
    if postgres || quack {
        d.auth_index = 0;
    } else if kusto && !KUSTO_AUTH.contains(&d.auth_index) {
        d.auth_index = 1;
    }
    let server_ph = if file_db {
        match d.engine_index {
            2 => "C:\\path\\to\\file.duckdb",
            4 => "C:\\path\\to\\file.bacpac",
            _ => "C:\\path\\to\\file.sqlite",
        }
    } else if kusto {
        "https://mycluster.westeurope.kusto.windows.net"
    } else if postgres || quack {
        "host or host:port"
    } else {
        "host, host,port, host\\instance, (localdb)\\MSSQLLocalDB, or Fabric endpoint"
    };
    let server = ui.text("server", &mut d.profile.server, server_ph, false, window, cx);
    if networked && d.is_new && !d.focus_done {
        // once, when a new dialog opens (not every frame: that would steal focus from the other boxes)
        server.update(cx, |s, cx| s.focus(window, cx));
        d.focus_done = true;
    }
    let port = (networked && !kusto).then(|| ui.text("port", &mut d.port_text, if postgres { "5432" } else if quack { "9494" } else { "1433" }, false, window, cx));
    let conn_string = (d.engine_index == 0).then(|| ui.text("conn-string", &mut d.conn_string, "Server=…;Database=…;User ID=…;Password=…", false, window, cx));
    let auth = if networked { d.auth_index } else { usize::MAX };
    let (mut user_in, mut password_in, mut tenant_in, mut hint_in, mut client_in, mut secret_in, mut cert_in) = (None, None, None, None, None, None, None);
    match auth {
        0 => {
            let mut user = d.profile.auth.user_name().unwrap_or("").to_string();
            let before = user.clone();
            if !quack {
                user_in = Some(ui.text("user", &mut user, "", false, window, cx));
            }
            if user != before {
                let pw = match &d.profile.auth {
                    AuthMethod::SqlLogin { password, .. } => password.clone(),
                    _ => None,
                };
                d.profile.auth = AuthMethod::SqlLogin { user, password: pw };
            }
            let saved = matches!(d.profile.auth, AuthMethod::SqlLogin { password: Some(_), .. });
            password_in = Some(ui.text("password", &mut d.password, if saved { "(saved)" } else { "" }, true, window, cx));
        }
        1..=3 => {
            tenant_in = Some(ui.text("tenant", &mut d.tenant, "optional: tenant ID or domain", false, window, cx));
            if auth == 1 {
                hint_in = Some(ui.text("account-hint", &mut d.account_hint, "optional: you@company.com", false, window, cx));
            }
        }
        5 => {
            tenant_in = Some(ui.text("tenant", &mut d.tenant, "", false, window, cx));
            client_in = Some(ui.text("client-id", &mut d.sp_client_id, "", false, window, cx));
            let saved = matches!(d.profile.auth, AuthMethod::EntraServicePrincipal { secret: Some(_), .. });
            secret_in = Some(ui.text("client-secret", &mut d.sp_secret, if saved { "(saved)" } else { "" }, true, window, cx));
            cert_in = Some(ui.text("certificate", &mut d.sp_cert, "optional: instead of the secret", false, window, cx));
        }
        6 => client_in = Some(ui.text("client-id", &mut d.sp_client_id, "optional: a user-assigned identity", false, window, cx)),
        _ => {}
    }
    let database_in = (networked && !quack).then(|| ui.opt_text("database", &mut d.profile.database, if postgres { "postgres" } else if kusto { "optional: the first one you can see" } else { "<default>" }, window, cx));
    let name_in = ui.opt_text("name", &mut d.profile.name, "optional friendly name", window, cx);
    // a connection that has a tunnel shows it whatever the setting says
    let ssh_section = networked && !kusto && !quack && (ssh_on || d.use_ssh);
    let ssh_auth = ops::ssh_auth_index(&d.ssh.auth);
    let ssh_in = (ssh_section && d.use_ssh).then(|| {
        let saved = d.ssh.secret.is_some() && d.profile.options.ssh.as_ref().is_some_and(|s| ops::ssh_auth_index(&s.auth) == ssh_auth);
        (
            ui.text("ssh-host", &mut d.ssh.host, "bastion.example.com", false, window, cx),
            ui.text("ssh-port", &mut d.ssh_port, "22", false, window, cx),
            ui.text("ssh-user", &mut d.ssh.user, "", false, window, cx),
            (ssh_auth == 1).then(|| ui.text("ssh-key", &mut d.ssh_key_path, "~/.ssh/id_ed25519", false, window, cx)),
            (ssh_auth != 0).then(|| ui.text("ssh-secret", &mut d.ssh_secret, if saved { "(saved)" } else if ssh_auth == 1 { "only if the key has one" } else { "" }, true, window, cx)),
        )
    });
    let adv_in = d.show_advanced.then(|| {
        let o = &mut d.profile.options;
        (
            if quack { ui.opt_text("cert-fingerprint", &mut o.certificate_fingerprint, "", window, cx) } else { ui.opt_text("host-in-cert", &mut o.host_name_in_certificate, "", window, cx) },
            ui.text("app-name", &mut o.application_name, "", false, window, cx),
            ui.number("connect-timeout", &mut o.connect_timeout_secs, 1..=600, window, cx),
            ui.number("command-timeout", &mut o.command_timeout_secs, 0..=86400, window, cx),
        )
    });

    // ---- the form ----
    let mut form = v_flex().w(px(450.)).gap_1();
    // a connection that has an engine shows it whatever the setting says
    let engines: Vec<usize> = (0..ENGINE_LABELS.len()).filter(|i| (*i != ops::KUSTO_INDEX || kusto_on || kusto) && (*i != ops::QUACK_INDEX || quack_on || quack)).collect();
    form = form.child(row(
        "Engine",
        combo("conn-engine", "Engine", ENGINE_LABELS[d.engine_index.min(ENGINE_LABELS.len() - 1)], engines.iter().map(|i| (ENGINE_LABELS[*i].to_string(), *i == d.engine_index)).collect(), 300., move |v, i, _, _| edit(v, |d| set_engine(d, engines[i])), cx),
    ));
    if file_db {
        form = form.child(row(
            "Database file",
            h_flex().gap_2().child(input(&server, "database file", 230.)).child(button("conn-browse-db", "Browse…", true, |_, _, cx| {
                pick_path(cx, false, |v, p| edit(v, |d| d.profile.server = p.to_string_lossy().to_string()));
            }, cx)),
        ));
        let writes = d.engine_index != 4;
        form = form.when(writes, |form| form.child(row(
            "",
            h_flex()
                .gap_4()
                .child(check("conn-file-ro", "Read-only", d.profile.options.read_only, true, |dl, c| {
                    if let Dialog::Connection(d) = dl {
                        d.profile.options.read_only = c;
                    }
                }, cx))
                .child(check("conn-file-create", "Create if missing", d.profile.options.create_if_missing, true, |dl, c| {
                    if let Dialog::Connection(d) = dl {
                        d.profile.options.create_if_missing = c;
                    }
                }, cx)),
        )));
        let text = ops::file_database_note(d.engine_index, &duck_root);
        form = form.child(note(text, cx));
    }
    if networked {
        form = form.child(row(if kusto { "Cluster" } else { "Server" }, input(&server, if kusto { "Cluster" } else { "Server" }, 300.)));
        if let Some(p) = &port {
            form = form.child(row("Port", input(p, "Port", 80.)));
        }
        if quack {
            form = form.child(row("", muted("A DuckDB that runs quack_serve. The first connection downloads DuckDB's own library and its httpfs and quack extensions.", cx).max_w(px(300.))));
        } else if postgres {
            form = form.child(row("Authentication", div().text_sm().child("User name and password")));
        } else {
            if azure_on && !kusto {
                form = form.child(row("", button("conn-azure", "Browse Azure…", true, |v, _, cx| v.op(cobalt_workbench::azure::browse, cx), cx).tooltip("Find an Azure SQL database in your subscriptions")));
            }
            if let Some(cs) = &conn_string {
                let empty = d.conn_string.trim().is_empty();
                form = form.child(
                    row(
                        "Connection string",
                        h_flex().gap_2().child(input(cs, "connection string", 230.)).child(
                            Button::new("conn-apply")
                                .small()
                                .label("Apply")
                                .accessibility_label("apply connection string")
                                .tooltip("Paste an ADO.NET / SqlClient connection string and click Apply to fill the fields above")
                                .disabled(empty)
                                .on_click(cx.listener(|v, _, _, cx| {
                                    edit(v, ops::apply_dialog_connection_string);
                                    cx.notify();
                                })),
                        ),
                    ),
                );
                if let Some(n) = &d.conn_string_note {
                    form = form.child(note(n.clone(), cx));
                }
            }
            let ways: Vec<usize> = if kusto { KUSTO_AUTH.to_vec() } else { (0..ops::AUTH_LABELS.len()).collect() };
            let labels = ways.iter().map(|i| (ops::AUTH_LABELS[*i].to_string(), *i == d.auth_index)).collect();
            form = form.child(row(
                "Authentication",
                combo("conn-auth", "Authentication", ops::AUTH_LABELS[d.auth_index.min(ops::AUTH_LABELS.len() - 1)], labels, 300., move |v, i, _, _| edit(v, |d| d.auth_index = ways[i]), cx),
            ));
        }
        if let Some(u) = &user_in {
            form = form.child(row("User name", input(u, "User name", 300.)));
        }
        if let Some(p) = &password_in {
            form = form.child(row(
                if quack { "Token" } else { "Password" },
                h_flex().gap_3().child(input(p, if quack { "Token" } else { "Password" }, 200.)).child(check("conn-remember", "Remember", d.remember_password, true, |dl, c| {
                    if let Dialog::Connection(d) = dl {
                        d.remember_password = c;
                    }
                }, cx)),
            ));
            if plain_secrets {
                form = form.child(row("", muted("This computer has no keychain that Cobalt can use. A password you remember goes in a file that only your account can read, and the file isn't encrypted.", cx).max_w(px(300.))));
            }
        }
        if let Some(t) = &tenant_in {
            form = form.child(row("Tenant", input(t, "Tenant", 300.)));
        }
        if let Some(h) = &hint_in {
            form = form.child(row("Account hint", input(h, "Account hint", 300.)));
        }
        if let Some(c) = &client_in {
            form = form.child(row("Client ID", input(c, "Client ID", 300.)));
        }
        if let Some(s) = &secret_in {
            form = form.child(row("Client secret", input(s, "Client secret", 300.)));
        }
        if let Some(c) = &cert_in {
            form = form.child(row(
                "Certificate (.pem)",
                h_flex().gap_2().child(input(c, "Certificate (.pem)", 230.)).child(button("conn-browse-pem", "Browse…", true, |_, _, cx| {
                    pick_path(cx, false, |v, p| edit(v, |d| d.sp_cert = p.to_string_lossy().to_string()));
                }, cx)),
            ));
            form = form.child(note("The PEM holds the certificate and its unencrypted RSA private key (as az ad sp create-for-rbac --create-cert writes it).", cx));
        }
        if auth == 6 {
            form = form.child(note("Works on an Azure VM, VM scale set, AKS node, App Service or Functions with an identity assigned; the token comes from the instance metadata endpoint.", cx));
        }
        if let Some(db) = &database_in {
            form = form.child(row("Database", input(db, "Database", 300.)));
        }
    }
    if ssh_section {
        form = form.child(row(
            "",
            check("conn-ssh", "Connect through an SSH server", d.use_ssh, true, |dl, c| {
                if let Dialog::Connection(d) = dl {
                    d.use_ssh = c;
                }
            }, cx),
        ));
    }
    if let Some((host_in, port_in, user_in, key_in, secret_in)) = &ssh_in {
        let label = ops::SSH_AUTH_LABELS;
        let mut ssh = v_flex()
            .pl_4()
            .gap_1()
            .child(row("SSH server", h_flex().gap_2().child(input(host_in, "SSH server", 210.)).child(input(port_in, "SSH port", 70.))))
            .child(row("SSH user", input(user_in, "SSH user", 290.)))
            .child(row(
                "Sign in with",
                combo("conn-ssh-auth", "SSH sign-in", label[ssh_auth], label.iter().enumerate().map(|(i, l)| (l.to_string(), i == ssh_auth)).collect(), 180., |v, i, _, _| {
                    edit(v, |d| {
                        d.ssh.auth = match i {
                            1 => SshAuth::Key { path: d.ssh_key_path.clone() },
                            2 => SshAuth::Password,
                            _ => SshAuth::Agent,
                        };
                        d.ssh_secret.clear();
                    })
                }, cx),
            ));
        if let Some(k) = key_in {
            ssh = ssh.child(row(
                "Key file",
                h_flex().gap_2().child(input(k, "SSH key file", 210.)).child(button("conn-browse-ssh", "Browse…", true, |_, _, cx| {
                    pick_path(cx, false, |v, p| edit(v, |d| d.ssh_key_path = p.to_string_lossy().to_string()));
                }, cx)),
            ));
        }
        if let Some(s) = secret_in {
            let (label, name) = if ssh_auth == 1 { ("Passphrase", "SSH key passphrase") } else { ("SSH password", "SSH password") };
            ssh = ssh.child(row(label, input(s, name, 290.)));
        }
        if let Some(pin) = d.ssh.host_key.clone() {
            ssh = ssh.child(row(
                "Trusted key",
                h_flex().gap_2().child(div().id("ssh-pin").role(Role::Status).aria_label(format!("trusted key {pin}")).test_support().w(px(210.)).truncate().text_xs().text_color(theme.muted_foreground).child(pin)).child(
                    Button::new("conn-ssh-forget").small().label("Forget").accessibility_label("forget the SSH server's key").tooltip("Ask again at the next connection: for a server whose key was replaced").on_click(cx.listener(|v, _, _, cx| {
                        edit(v, |d| d.ssh.host_key = None);
                        cx.notify();
                    })),
                ),
            ));
        }
        ssh = ssh.child(row("", muted("The SSH server looks up the database server's name and port. The password or passphrase is kept in the OS keychain.", cx).max_w(px(420.))));
        form = form.child(ssh);
    }
    form = form.child(row("Name", input(&name_in, "Name", 300.)));
    let gname = if d.group_index == 0 { "(none)".to_string() } else { groups.get(d.group_index - 1).cloned().unwrap_or_default() };
    let mut gitems = vec![("(none)".to_string(), d.group_index == 0)];
    gitems.extend(groups.iter().enumerate().map(|(i, g)| (g.clone(), d.group_index == i + 1)));
    form = form.child(row("Server group", combo("conn-group", "Server group", gname, gitems, 300., |v, i, _, _| edit(v, |d| d.group_index = i), cx)));
    let mut swatches = h_flex().gap_1().child(
        div()
            .id("conn-color-none")
            .role(Role::ListBoxOption)
            .aria_label("Use the group's color")
            .aria_selected(d.color_index.is_none())
            .test_support()
            .size(px(22.))
            .rounded_md()
            .border_1()
            .border_color(if d.color_index.is_none() { theme.foreground } else { theme.border })
            .flex()
            .items_center()
            .justify_center()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child("–")
            .on_click(cx.listener(|v, _, _, cx| {
                edit(v, |d| d.color_index = None);
                cx.notify();
            })),
    );
    for (i, c) in Color::PALETTE.iter().enumerate() {
        let on = d.color_index == Some(i);
        swatches = swatches.child(
            div()
                .id(("conn-color", i))
                .role(Role::ListBoxOption)
                .aria_label(format!("color {}", c.hex()))
                .aria_selected(on)
                .test_support()
                .size(px(22.))
                .rounded_md()
                .border_2()
                .border_color(if on { theme.foreground } else { gpui::transparent_black() })
                .bg(gpui::rgb(((c.0 as u32) << 16) | ((c.1 as u32) << 8) | c.2 as u32))
                .on_click(cx.listener(move |v, _, _, cx| {
                    edit(v, |d| d.color_index = Some(i));
                    cx.notify();
                })),
        );
    }
    form = form.child(row("Color", swatches));
    form = form.child(row(
        "",
        check("conn-guard", "Read-only guard (confirm before non-read statements)", d.profile.read_only_guard, true, |dl, c| {
            if let Dialog::Connection(d) = dl {
                d.profile.read_only_guard = c;
            }
        }, cx),
    ));
    if cobalt_workbench::agents::can_allow(ops::engine_of(d)) {
        form = form.child(row(
            "",
            v_flex()
                .child(check("conn-agents", "Let coding agents query this connection", d.profile.options.agents, true, |dl, c| {
                    if let Dialog::Connection(d) = dl {
                        d.profile.options.agents = c;
                    }
                }, cx))
                .when(d.profile.options.agents, |v| {
                    v.child(div().pl_6().max_w(px(420.)).text_xs().text_color(theme.muted_foreground).child(if agents_on {
                        "Agents can read what this login can. What a query returns goes to the agent, and from there to the company that runs its model."
                    } else {
                        "Nothing happens until you turn on Settings > Agents > Let coding agents use Cobalt."
                    }))
                }),
        ));
    }

    // ---- Advanced ----
    let open = d.show_advanced;
    form = form.child(
        Button::new("conn-advanced")
            .ghost()
            .small()
            .accessibility_label("Advanced")
            .aria_expanded(open)
            .child(h_flex().gap_1().child(kit::icon(if open { ph::CARET_DOWN } else { ph::CARET_RIGHT })).child("Advanced"))
            .on_click(cx.listener(|v, _, _, cx| {
                edit(v, |d| d.show_advanced = !d.show_advanced);
                cx.notify();
            })),
    );
    if let Some((cert_in, app_in, ct_in, cmd_in)) = &adv_in {
        let o = &d.profile.options;
        let enc_label = ENCRYPT.iter().find(|(e, _)| *e == o.encrypt).map(|(_, l)| *l).unwrap_or("Mandatory");
        let int_label = INTENT.iter().find(|(e, _)| *e == o.application_intent).map(|(_, l)| *l).unwrap_or("ReadWrite");
        let timeouts = vec![("Application name", input(app_in, "Application name", 250.)), ("Connect timeout (s)", input(ct_in, "Connect timeout (s)", 80.)), ("Command timeout (s, 0 = none)", input(cmd_in, "Command timeout (s, 0 = none)", 80.))];
        // only the SQL Server driver has a timeout of its own; the others follow the tab's
        let timeouts = timeouts.into_iter().take(if postgres || kusto { 2 } else { 3 });
        let adv = if quack {
            v_flex().pl_4().gap_1()
            .child(row("Certificate fingerprint", input(cert_in, "Certificate fingerprint", 250.)))
            .child(row("", muted("If the server made its own certificate, enter the SHA-256 fingerprint that quack_generate_keys shows there.", cx).max_w(px(300.))))
            .child(row(
                "",
                check("conn-quack-plain", "Connect without TLS", o.encrypt == Encrypt::Optional, true, |dl, c| {
                    if let Dialog::Connection(d) = dl {
                        d.profile.options.encrypt = if c { Encrypt::Optional } else { Encrypt::Mandatory };
                    }
                }, cx),
            )).child(row("", muted("Without TLS, the token and your data can be read on the way. Use it only on a network you trust. A server on this computer never uses TLS.", cx).max_w(px(300.))))
        } else if kusto {
            v_flex().pl_4().gap_1().child(row(
                "",
                check("conn-kusto-ro", "Read-only (the cluster refuses what would change something)", o.read_only, true, |dl, c| {
                    if let Dialog::Connection(d) = dl {
                        d.profile.options.read_only = c;
                    }
                }, cx),
            )).children(timeouts.map(|(label, el)| row(label, el))).child(row("", muted("The service stops every query after an hour.", cx)))
        } else {
            v_flex()
            .pl_4()
            .gap_1()
            .child(row(
                "Encrypt",
                combo("conn-encrypt", "Encrypt", enc_label, ENCRYPT.iter().map(|(e, l)| (l.to_string(), *e == o.encrypt)).collect(), 180., |v, i, _, _| edit(v, |d| d.profile.options.encrypt = ENCRYPT[i].0), cx),
            ))
            .child(row(
                "",
                check("conn-trust", "Trust server certificate", o.trust_server_certificate, true, |dl, c| {
                    if let Dialog::Connection(d) = dl {
                        d.profile.options.trust_server_certificate = c;
                    }
                }, cx),
            ))
            // these three are SQL Server's
            .when(!postgres, |f| f.child(row("Host name in certificate", input(cert_in, "Host name in certificate", 250.))))
            .children(timeouts.map(|(label, el)| row(label, el)))
            .when(!postgres, |f| f.child(row(
                "Application intent",
                combo("conn-intent", "Application intent", int_label, INTENT.iter().map(|(e, l)| (l.to_string(), *e == o.application_intent)).collect(), 180., |v, i, _, _| edit(v, |d| d.profile.options.application_intent = INTENT[i].0), cx),
            )))
            .when(!postgres, |f| f.child(row(
                "",
                check("conn-msf", "Multi-subnet failover", o.multi_subnet_failover, true, |dl, c| {
                    if let Dialog::Connection(d) = dl {
                        d.profile.options.multi_subnet_failover = c;
                    }
                }, cx),
            )))
        };
        form = form.child(adv);
    }

    // ---- recent connections ----
    let mut recent = v_flex().w(px(210.)).gap_1().child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(theme.muted_foreground).child("Recent"));
    if d.recent.is_empty() {
        recent = recent.child(muted("—", cx));
    }
    for (i, p) in d.recent.iter().enumerate() {
        let (id, name, server) = (p.id, p.display_name(), p.server.clone());
        recent = recent.child(
            v_flex()
                .id(("conn-recent", i))
                .role(Role::Button)
                .aria_label(format!("{name}\n{server}"))
                .test_support()
                .px_2()
                .py_1()
                .rounded_md()
                .hover(|s| s.bg(theme.list_hover))
                .child(div().text_sm().child(name))
                .child(muted(server, cx))
                .on_click(cx.listener(move |v, _, window, cx| {
                    let after = match &v.wb.state.dialog {
                        Dialog::Connection(d) => d.connect_after_save.clone(),
                        _ => None,
                    };
                    v.wb.state.dialog = Dialog::None;
                    v.op(|s, c| ops::open_connection_dialog(s, c, Some(id), None, after), cx);
                    v.sync_tabs(window, cx);
                })),
        );
    }

    // ---- messages and buttons ----
    let mut footer = v_flex().gap_2();
    if let Some((e, hint)) = &d.error {
        footer = footer.child(div().id("conn-error").role(Role::Status).aria_label(e.clone()).test_support().child(colored(e.clone(), theme.danger)));
        if let Some(h) = hint {
            footer = footer.child(muted(h.clone(), cx));
        }
    }
    match &d.test_result {
        Some(Ok(m)) => footer = footer.child(h_flex().id("conn-test-result").role(Role::Status).aria_label(m.clone()).test_support().gap_1().text_sm().text_color(theme.success).child(kit::icon(ph::CHECK_CIRCLE)).child(div().flex_1().min_w_0().child(m.clone()))),
        Some(Err(e)) => footer = footer.child(h_flex().id("conn-test-result").role(Role::Status).aria_label(e.clone()).test_support().gap_1().text_sm().text_color(theme.danger).child(kit::icon(ph::X_CIRCLE)).child(div().flex_1().min_w_0().child(e.clone()))),
        None => {}
    }
    let testing = d.testing;
    footer = footer.child(
        buttons()
            .child(button("conn-save-connect", "Save & Connect", !testing, |v, w, cx| save(v, true, w, cx), cx).primary())
            .child(button("conn-save", "Save", true, |v, w, cx| save(v, false, w, cx), cx))
            .child(button("conn-test", "Test connection", !testing, |v, _, cx| v.op(ops::test_connection, cx), cx).loading(testing))
            .child(button("cancel-dialog", "Cancel", true, |v, _, cx| cancel(v, cx), cx)),
    );

    let title = if d.is_new { "New connection" } else { "Edit connection" };
    let body = h_flex().items_start().gap_4().child(form).child(recent);
    let keys = Keys::new(|v, _, cx| cancel(v, cx)).enter(|v, window, cx| {
        // Save & Connect, as the primary button (not while a test runs)
        if matches!(&v.wb.state.dialog, Dialog::Connection(d) if !d.testing) {
            save(v, true, window, cx);
        }
    });
    card(v, "connection-dialog", title, 720., body, footer, keys, window, cx)
}
