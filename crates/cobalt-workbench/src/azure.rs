//! Azure SQL through Azure Resource Manager: browse subscriptions, servers and databases to add a
//! connection, and offer a firewall rule when a server refuses this computer's address.
//!
//! The account is the module's own link (like the Fabric panel's), borrowed silently from a
//! signed-in connection when one works. The browser opens only from a click, and a rule is added
//! only from the prompt's button.

use crate::fabric::FabricEvent;
use crate::ops::{self, Ctx, UiPrompter};
use crate::state::*;
use cobalt_auth::entra::EntraAccount;
use cobalt_auth::CredentialResolver;
use cobalt_core::{AuthMethod, ConnectionProfile, ProfileId};
use cobalt_fabric::arm::{firewall_refusal, ArmClient, AzureSqlDatabase, AzureSqlServer, Subscription, ARM_BASE};
use cobalt_fabric::FabricError;
use std::collections::{HashMap, HashSet};
use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const KV_SLOT: &str = "azure.account";
/// How long Azure may take to apply a firewall rule.
const RULE_DELAY: Duration = Duration::from_secs(5 * 60);

#[derive(Default)]
pub struct AzureState {
    slot: Option<ProfileId>,
    pub account: Option<EntraAccount>,
    pub signed_out: bool,
    /// The browser sign-in under way.
    pub signing_in: Option<SigningIn>,
    pub sign_in_error: Option<String>,
    pub subscriptions: Loadable<Vec<Subscription>>,
    /// By subscription id.
    pub servers: HashMap<String, Loadable<Vec<AzureSqlServer>>>,
    /// By server id.
    pub databases: HashMap<String, Loadable<Vec<AzureSqlDatabase>>>,
    pub expanded: HashSet<String>,
    /// The rule added last: until it applies, the server goes on refusing.
    added: Option<(String, Ipv4Addr, Instant)>,
    /// A stand-in for Azure: its address and token (the check scripts).
    #[cfg(feature = "agent")]
    pub stand_in: Option<(String, String)>,
}

pub struct SigningIn {
    cancel: Arc<AtomicBool>,
    pub url: Arc<parking_lot::Mutex<Option<String>>>,
}

/// The firewall prompt.
pub struct FirewallPrompt {
    pub profile: ConnectionProfile,
    pub purpose: ConnectPurpose,
    /// The server's name in Azure, and the address it refused.
    pub server: String,
    pub ip: Ipv4Addr,
    pub phase: FirewallPhase,
    /// The connection form whose test was refused; it comes back afterwards.
    pub form: Option<Box<ConnectionDialog>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FirewallPhase {
    Ask,
    SignIn,
    Adding,
    Failed(String),
    /// Added; Azure may still be applying it.
    Added,
}

pub enum AzureEvent {
    SignedIn { slot: ProfileId, account: EntraAccount },
    NeedSignIn,
    SignInFailed(String),
    Subscriptions(Result<Vec<Subscription>, String>),
    Servers { subscription: String, result: Result<Vec<AzureSqlServer>, String> },
    Databases { server: String, result: Result<Vec<AzureSqlDatabase>, String> },
    Rule { server: String, ip: Ipv4Addr, result: Result<String, String> },
}

/// What a background task needs to get a client.
#[derive(Clone)]
struct Access {
    resolver: Arc<CredentialResolver>,
    tenant: Option<String>,
    /// The module's own link first, then connections whose account may do.
    slot: Option<ProfileId>,
    others: Vec<ProfileId>,
    stand_in: Option<(String, String)>,
}

enum NoClient {
    SignIn,
    Error(String),
}

impl Access {
    fn new(state: &mut AppState, cx: &Ctx) -> Self {
        if state.azure.slot.is_none() {
            state.azure.slot = cx.store.get_kv::<String>(KV_SLOT).ok().flatten().and_then(|s| ProfileId::parse(&s));
        }
        let mut others: Vec<ProfileId> = Vec::new();
        if state.azure.slot.is_none() {
            // the refused connection's account knows the server best
            if let Dialog::Firewall(f) = &state.dialog {
                others.push(f.profile.id);
            }
            others.extend(state.library.profiles.iter().filter(|p| matches!(p.auth, AuthMethod::EntraInteractive { .. } | AuthMethod::EntraDeviceCode { .. })).map(|p| p.id));
            others.extend(state.fabric.slot);
            others.retain(|id| cx.resolver.is_remembered(id));
        }
        #[cfg(feature = "agent")]
        let stand_in = state.azure.stand_in.clone();
        #[cfg(not(feature = "agent"))]
        let stand_in = None;
        Self { resolver: cx.resolver.clone(), tenant: cx.settings.connections.entra_default_tenant.clone(), slot: state.azure.slot, others, stand_in }
    }

    /// A client on the first account that has a token for Azure, never asking. A borrowed account
    /// gets a link of its own; the event tells which account it is.
    async fn client(&self) -> Result<(ArmClient, Option<AzureEvent>), NoClient> {
        if let Some((base, token)) = &self.stand_in {
            return Ok((ArmClient::with_base(base, token), None));
        }
        let mut error = None;
        for id in self.slot.iter().chain(&self.others) {
            match self.resolver.resource_token_silent(*id, ARM_BASE, self.tenant.as_deref()).await {
                Ok(Some(ts)) => {
                    let slot = if self.slot == Some(*id) {
                        *id
                    } else {
                        let own = ProfileId::new();
                        self.resolver.share(id, own);
                        own
                    };
                    return Ok((ArmClient::new(ts.access.token.expose()), Some(AzureEvent::SignedIn { slot, account: ts.account })));
                }
                Ok(None) => {}
                Err(e) => error = Some(e.to_string()),
            }
        }
        Err(error.map_or(NoClient::SignIn, NoClient::Error))
    }
}

fn error_text(e: &FabricError) -> String {
    match e {
        FabricError::Api { status: 401, .. } => "Azure did not accept the sign-in. Sign in again.".into(),
        FabricError::Api { message, .. } if !message.is_empty() => message.clone(),
        FabricError::Throttled { retry_after } => format!("Azure asked Cobalt to slow down. Try again in {retry_after} seconds."),
        // the client's words name Fabric
        FabricError::Api { status, code, .. } => format!("Azure answered {status} {code}"),
        e => e.to_string(),
    }
}

/// Run `f` with a client and send its event; without an account, ask for a sign-in.
fn spawn<F, Fut>(state: &mut AppState, cx: &Ctx, f: F, failed: impl FnOnce(String) -> AzureEvent + Send + 'static)
where
    F: FnOnce(ArmClient) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = AzureEvent> + Send,
{
    let access = Access::new(state, cx);
    let (tx, host) = (cx.fabric_tx.clone(), cx.host.clone());
    cx.session.spawn(async move {
        let ev = match access.client().await {
            Ok((c, account)) => {
                if let Some(ev) = account {
                    let _ = tx.send(FabricEvent::Azure(ev));
                }
                f(c).await
            }
            Err(NoClient::SignIn) => AzureEvent::NeedSignIn,
            Err(NoClient::Error(e)) => failed(e),
        };
        let _ = tx.send(FabricEvent::Azure(ev));
        host.request_repaint();
    });
}

// ---- browse ----

/// Open the browser over the connection form, if one is open (it comes back on Cancel).
pub fn browse(state: &mut AppState, cx: &Ctx) {
    let form = match std::mem::take(&mut state.dialog) {
        Dialog::Connection(d) => Some(d),
        _ => None,
    };
    state.dialog = Dialog::AzureBrowse { form, search: String::new() };
    if !matches!(state.azure.subscriptions, Loadable::Loaded(_) | Loadable::Loading) {
        load_subscriptions(state, cx);
    }
}

/// The subscriptions again, and everything under them when it is next opened.
pub fn load_subscriptions(state: &mut AppState, cx: &Ctx) {
    let a = &mut state.azure;
    a.subscriptions = Loadable::Loading;
    a.servers.clear();
    a.databases.clear();
    a.expanded.clear();
    a.signed_out = false;
    spawn(state, cx, |c| async move { AzureEvent::Subscriptions(c.subscriptions().await.map_err(|e| error_text(&e))) }, |e| AzureEvent::Subscriptions(Err(e)));
}

pub fn toggle_subscription(state: &mut AppState, cx: &Ctx, id: &str) {
    if !toggle(&mut state.azure.expanded, id) || !wants(&state.azure.servers, id) {
        return;
    }
    state.azure.servers.insert(id.into(), Loadable::Loading);
    let (sub, sub2) = (id.to_string(), id.to_string());
    spawn(
        state,
        cx,
        |c| async move {
            let result = c.servers(&sub).await.map_err(|e| error_text(&e));
            AzureEvent::Servers { subscription: sub, result }
        },
        |e| AzureEvent::Servers { subscription: sub2, result: Err(e) },
    );
}

pub fn toggle_server(state: &mut AppState, cx: &Ctx, id: &str) {
    if !toggle(&mut state.azure.expanded, id) || !wants(&state.azure.databases, id) {
        return;
    }
    state.azure.databases.insert(id.into(), Loadable::Loading);
    let (server, server2) = (id.to_string(), id.to_string());
    spawn(
        state,
        cx,
        |c| async move {
            let result = c.databases(&server).await.map_err(|e| error_text(&e));
            AzureEvent::Databases { server, result }
        },
        |e| AzureEvent::Databases { server: server2, result: Err(e) },
    );
}

fn toggle(set: &mut HashSet<String>, id: &str) -> bool {
    let open = !set.remove(id);
    if open {
        set.insert(id.to_string());
    }
    open
}

fn wants<T>(m: &HashMap<String, Loadable<T>>, id: &str) -> bool {
    !matches!(m.get(id), Some(Loadable::Loaded(_) | Loadable::Loading))
}

/// A database was picked: the connection form for it, signing in with the account that found it.
pub fn pick(state: &mut AppState, cx: &Ctx, subscription: &str, host: &str, database: &str) {
    let Dialog::AzureBrowse { form, .. } = std::mem::take(&mut state.dialog) else { return };
    let tenant = state.azure.subscriptions.get().and_then(|v| v.iter().find(|s| s.id == subscription)).and_then(|s| s.tenant_id.clone());
    let account_hint = state.azure.account.as_ref().map(|a| a.username.clone()).filter(|u| !u.is_empty());
    let auth = AuthMethod::EntraInteractive { tenant, account_hint };
    let mut p = ConnectionProfile::new(host, auth.clone());
    let mut after = None;
    let mut is_new = true;
    if let Some(d) = form {
        // the rest of the form stays: its name, place and options
        p = ConnectionProfile { server: host.into(), port: None, auth, engine: cobalt_core::EngineFamily::Tds, ..d.profile.clone() };
        p.group = d.group_index.checked_sub(1).and_then(|i| state.library.groups.get(i)).map(|g| g.id);
        p.color = d.color_index.and_then(|i| cobalt_core::Color::PALETTE.get(i).copied());
        after = d.connect_after_save;
        is_new = d.is_new;
    }
    p.database = Some(database.to_string());
    ops::open_connection_dialog_from(state, cx, p, is_new, after);
}

// ---- sign in ----

/// The browser flow, from a click.
pub fn sign_in(state: &mut AppState, cx: &Ctx) {
    if cx.settings.connections.effective_entra_client_id().is_empty() {
        state.azure.sign_in_error = Some("No Entra client ID is configured (Settings › Connections).".into());
        return;
    }
    cancel_sign_in(state);
    let (cancel, url) = (Arc::new(AtomicBool::new(false)), Arc::new(parking_lot::Mutex::new(None)));
    state.azure.sign_in_error = None;
    state.azure.signing_in = Some(SigningIn { cancel: cancel.clone(), url: url.clone() });
    let slot = state.azure.slot.unwrap_or_default();
    let hint = state.azure.account.as_ref().map(|a| a.username.clone());
    let tenant = cx.settings.connections.entra_default_tenant.clone();
    let prompter = UiPrompter { cancel: cancel.clone(), device: Default::default(), url, host: cx.host.clone() };
    let (resolver, tx, host) = (cx.resolver.clone(), cx.fabric_tx.clone(), cx.host.clone());
    cx.session.spawn(async move {
        let r = resolver.interactive_token(slot, ARM_BASE, tenant.as_deref(), hint.as_deref(), false, &prompter).await;
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let ev = match r {
            Ok(ts) => AzureEvent::SignedIn { slot, account: ts.account },
            Err(e) => AzureEvent::SignInFailed(e.to_string()),
        };
        let _ = tx.send(FabricEvent::Azure(ev));
        host.request_repaint();
    });
}

pub fn cancel_sign_in(state: &mut AppState) {
    if let Some(s) = state.azure.signing_in.take() {
        s.cancel.store(true, Ordering::Relaxed);
    }
}

/// Cancel or Escape in either dialog: back to the form it was opened over.
pub fn close(state: &mut AppState) {
    cancel_sign_in(state);
    let form = match std::mem::take(&mut state.dialog) {
        Dialog::AzureBrowse { form, .. } => form,
        Dialog::Firewall(f) => f.form,
        other => {
            state.dialog = other;
            return;
        }
    };
    if let Some(d) = form {
        state.dialog = Dialog::Connection(d);
    }
}

// ---- the firewall ----

/// A connection failed: when Azure's firewall refused this computer's address, offer a rule.
/// Another open dialog is left alone (the error stays where the connection was wanted).
pub fn offer_rule(state: &mut AppState, cx: &Ctx, profile: ConnectionProfile, purpose: ConnectPurpose, error: &str) {
    if !cx.settings.features.azure_discovery {
        return;
    }
    let Some((server, ip)) = firewall_refusal(error) else { return };
    let form = match std::mem::take(&mut state.dialog) {
        Dialog::None if !matches!(purpose, ConnectPurpose::TestOnly) => None,
        Dialog::Connection(d) if matches!(purpose, ConnectPurpose::TestOnly) => Some(d),
        other => {
            state.dialog = other;
            return;
        }
    };
    let waiting = state.azure.added.as_ref().is_some_and(|(s, i, at)| *s == server && *i == ip && at.elapsed() < RULE_DELAY);
    let phase = if waiting { FirewallPhase::Added } else { FirewallPhase::Ask };
    state.azure.sign_in_error = None;
    state.dialog = Dialog::Firewall(Box::new(FirewallPrompt { profile, purpose, server, ip, phase, form }));
}

/// The prompt's Add button: find the server among the account's subscriptions and add the rule.
pub fn add_rule(state: &mut AppState, cx: &Ctx) {
    let Dialog::Firewall(f) = &mut state.dialog else { return };
    if f.phase == FirewallPhase::Adding {
        return;
    }
    f.phase = FirewallPhase::Adding;
    let (server, ip) = (f.server.clone(), f.ip);
    let server2 = server.clone();
    spawn(
        state,
        cx,
        move |c| async move {
            let result = find_and_add(&c, &server, ip).await;
            AzureEvent::Rule { server, ip, result }
        },
        move |e| AzureEvent::Rule { server: server2, ip, result: Err(e) },
    );
}

async fn find_and_add(c: &ArmClient, server: &str, ip: Ipv4Addr) -> Result<String, String> {
    let subs = c.subscriptions().await.map_err(|e| error_text(&e))?;
    let mut unread = Vec::new();
    for s in &subs {
        match c.servers(&s.id).await {
            Ok(v) => {
                if let Some(found) = v.iter().find(|v| v.name.eq_ignore_ascii_case(server)) {
                    return c.allow_address(&found.id, ip).await.map_err(|e| error_text(&e));
                }
            }
            Err(e) => unread.push(format!("{}: {}", s.name, error_text(&e))),
        }
    }
    let n = subs.len();
    let mut msg = format!("This account sees no server named {server} in its {n} subscription{}. Ask the server's administrator to allow {ip}.", if n == 1 { "" } else { "s" });
    if !unread.is_empty() {
        msg.push_str(&format!("\nNot readable: {}", unread.join("; ")));
    }
    Err(msg)
}

/// The prompt's Connect button, once the rule is there.
pub fn connect_again(state: &mut AppState, cx: &Ctx) {
    let Dialog::Firewall(f) = std::mem::take(&mut state.dialog) else { return };
    let FirewallPrompt { profile, purpose, form, .. } = *f;
    if let Some(d) = form {
        state.dialog = Dialog::Connection(d);
        return ops::test_connection(state, cx);
    }
    // the credentials of the refused attempt, so a typed password isn't asked for again
    let creds = match &purpose {
        ConnectPurpose::Tab { tab, .. } => state.tab_mut(*tab).and_then(|t| t.creds.clone()),
        ConnectPurpose::Tree { profile } => state.library.server(*profile).creds.clone(),
        ConnectPurpose::TestOnly => None,
    };
    match creds {
        Some(c) => ops::finish_connect(state, cx, profile, c, purpose),
        None => ops::begin_connect(state, cx, profile, purpose),
    }
}

pub fn on_event(state: &mut AppState, cx: &Ctx, ev: AzureEvent) {
    match ev {
        AzureEvent::SignedIn { slot, account } => {
            let interactive = state.azure.signing_in.take().is_some();
            state.azure.slot = Some(slot);
            state.azure.account = Some(account);
            state.azure.signed_out = false;
            let _ = cx.store.set_kv(KV_SLOT, &slot.to_string());
            if interactive {
                // go on with what the sign-in was for
                match &state.dialog {
                    Dialog::AzureBrowse { .. } => load_subscriptions(state, cx),
                    Dialog::Firewall(f) if f.phase == FirewallPhase::SignIn => add_rule(state, cx),
                    _ => {}
                }
            }
        }
        AzureEvent::NeedSignIn => {
            let a = &mut state.azure;
            a.signed_out = true;
            // what was loading can't go on
            if a.subscriptions.is_loading() {
                a.subscriptions = Loadable::NotLoaded;
            }
            a.servers.retain(|_, l| !l.is_loading());
            a.databases.retain(|_, l| !l.is_loading());
            if let Dialog::Firewall(f) = &mut state.dialog {
                if f.phase == FirewallPhase::Adding {
                    f.phase = FirewallPhase::SignIn;
                }
            }
        }
        AzureEvent::SignInFailed(e) => {
            state.azure.signing_in = None;
            state.azure.sign_in_error = Some(e);
        }
        AzureEvent::Subscriptions(r) => state.azure.subscriptions = r.map_or_else(Loadable::Failed, Loadable::Loaded),
        AzureEvent::Servers { subscription, result } => drop(state.azure.servers.insert(subscription, result.map_or_else(Loadable::Failed, Loadable::Loaded))),
        AzureEvent::Databases { server, result } => drop(state.azure.databases.insert(server, result.map_or_else(Loadable::Failed, Loadable::Loaded))),
        AzureEvent::Rule { server, ip, result } => {
            if result.is_ok() {
                state.azure.added = Some((server.clone(), ip, Instant::now()));
            }
            match &mut state.dialog {
                Dialog::Firewall(f) if f.server == server && f.ip == ip => f.phase = result.map_or_else(FirewallPhase::Failed, |_| FirewallPhase::Added),
                // the prompt was closed meanwhile
                _ => match result {
                    Ok(rule) => cx.toast(ToastKind::Success, format!("Added firewall rule {rule} to {server}.")),
                    Err(e) => cx.toast(ToastKind::Error, format!("The firewall rule for {server} was not added: {e}")),
                },
            }
        }
    }
}
