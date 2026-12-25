//! The per-profile credential policy: what to do when a connection needs credentials.
//!
//! - SQL login: stored password → prompt.
//! - Entra interactive / device code: unexpired cached token → silent refresh from the stored
//!   refresh token → interactive flow (browser or device code).
//!   Tokens belong to accounts: each connection has a link to the account it signs in with, so
//!   connections on one account share its refresh token and never touch another account's.
//! - Azure CLI, Windows integrated, service principal: straight through.

use crate::entra::{
    azure_cli_token_for_scope, client_certificate_token, client_secret_token, device_code_login,
    interactive_login, managed_identity_token, refresh, CancelToken, DeviceCodePrompt,
    EntraAccount, EntraConfig, TokenSet,
};
use crate::secrets::SecretStore;
use crate::{AuthError, Result};
use cobalt_core::{
    AuthMethod, ConnectionProfile, EngineFamily, ProfileId, ResolvedCredentials, Secret, SecretRef,
};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

/// A cached access token is reused only if it has at least this long left.
pub const TOKEN_MARGIN: Duration = Duration::from_secs(60);
/// `SecretRef` kind under which versions up to 0.19 stored a refresh token for each profile. It is
/// still read (once, until the profile has a link) and never written, so an older version beside
/// this one keeps its sign-ins.
pub const REFRESH_TOKEN_KIND: &str = "refresh_token";

/// How the resolver talks to the user. Implemented by the UI; [`HeadlessPrompter`] for tests.
pub trait Prompter: Send + Sync {
    /// Ask for a SQL login (or service-principal) password. `Ok(None)` = the user cancelled.
    fn password(&self, profile: &ConnectionProfile) -> Result<Option<Secret>>;
    /// Open the interactive sign-in URL (normally [`crate::entra::open_in_browser`]).
    fn open_browser(&self, url: &str);
    /// Show the device code and where to enter it.
    fn device_code(&self, prompt: &DeviceCodePrompt);
    /// Polled while a browser / device-code flow is in progress.
    fn cancelled(&self) -> bool;
}

pub struct CredentialResolver {
    secrets: Arc<dyn SecretStore>,
    cfg: RwLock<EntraConfig>,
    /// Access tokens. One refresh token per account serves every resource the user consented to
    /// (SQL, the Fabric REST API, OneLake).
    cache: Mutex<HashMap<CacheKey, TokenSet>>,
    /// The links read or made so far, by profile.
    links: Mutex<HashMap<ProfileId, Link>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct CacheKey {
    account: String,
    /// As asked for: a token from one tenant is no use in another.
    tenant: String,
    resource: String,
}

/// The account a profile signs in with.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Link {
    /// [`EntraAccount::home_account_id`] (user and tenant), or the best there is without one.
    account: String,
    #[serde(default)]
    username: String,
    /// The connection's account setting when this sign-in was made, in lower case. The name can
    /// be an alias of `username`, so only a change means that another account is wanted.
    #[serde(default)]
    hint: Option<String>,
}

/// An account setting as it is compared.
fn norm(hint: Option<&str>) -> Option<String> {
    hint.map(|h| h.trim().to_lowercase()).filter(|h| !h.is_empty())
}

/// Resource whose `.default` scope a token is minted for.
pub const SQL_RESOURCE: &str = "https://database.windows.net/";
/// Kusto: Azure Data Explorer and Fabric Eventhouses.
pub const KUSTO_RESOURCE: &str = "https://kusto.kusto.windows.net";
pub const FABRIC_API_RESOURCE: &str = "https://api.fabric.microsoft.com";
pub const ONELAKE_RESOURCE: &str = "https://storage.azure.com/";
/// The Power BI service: semantic model queries (the Arrow query API and the XMLA endpoint).
/// The same Entra resource app as Fabric, a different audience; one refresh token serves both.
pub const POWERBI_RESOURCE: &str = "https://analysis.windows.net/powerbi/api";

/// Delegated Power BI permissions the semantic model features rely on.
pub const POWERBI_REQUIRED_SCOPES: &[(&str, &str)] = &[("Dataset.Read.All", "query semantic models")];

/// Required Power BI scopes missing from a token's granted scope string.
pub fn missing_powerbi_scopes(granted: &str) -> Vec<&'static str> {
    let have: Vec<&str> = granted.split_whitespace().map(|s| s.rsplit('/').next().unwrap_or(s)).collect();
    POWERBI_REQUIRED_SCOPES.iter().filter(|(name, _)| !have.iter().any(|h| h.eq_ignore_ascii_case(name))).map(|(name, _)| *name).collect()
}

/// Delegated Fabric API permissions the app relies on, with what each one is for. A token that
/// lacks one (an older sign-in, before the registration gained it) needs a consent round.
pub const FABRIC_REQUIRED_SCOPES: &[(&str, &str)] = &[
    ("Workspace.Read.All", "list your workspaces"),
    ("Item.Read.All", "list warehouses, lakehouses and notebooks"),
    ("Item.ReadWrite.All", "open and save notebooks"),
    ("OneLake.ReadWrite.All", "read and write lakehouse data through OneLake"),
];

/// Required Fabric scopes missing from a token's granted scope string.
pub fn missing_fabric_scopes(granted: &str) -> Vec<&'static str> {
    let have: Vec<&str> = granted.split_whitespace().map(|s| s.rsplit('/').next().unwrap_or(s)).collect();
    FABRIC_REQUIRED_SCOPES.iter().filter(|(name, _)| !have.iter().any(|h| h.eq_ignore_ascii_case(name))).map(|(name, _)| *name).collect()
}

/// The tenant-admin consent page for this app (when a tenant blocks user consent).
pub fn admin_consent_url(client_id: &str, tenant: Option<&str>) -> String {
    format!("https://login.microsoftonline.com/{}/adminconsent?client_id={}", tenant.filter(|t| !t.trim().is_empty()).unwrap_or("organizations"), client_id.trim())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UserFlow {
    Interactive,
    DeviceCode,
}

impl CredentialResolver {
    pub fn new(secrets: Arc<dyn SecretStore>, cfg: EntraConfig) -> Self {
        Self {
            secrets,
            cfg: RwLock::new(cfg),
            cache: Mutex::new(HashMap::new()),
            links: Mutex::new(HashMap::new()),
        }
    }

    pub fn config(&self) -> EntraConfig {
        self.cfg.read().unwrap().clone()
    }

    /// The service a profile's tokens are for.
    pub fn resource_for(&self, profile: &ConnectionProfile) -> String {
        match profile.engine {
            EngineFamily::Kusto => KUSTO_RESOURCE.into(),
            _ => self.config().sql_resource,
        }
    }

    /// Replace the Entra settings (after the user edits Settings → Connections).
    pub fn set_config(&self, cfg: EntraConfig) {
        *self.cfg.write().unwrap() = cfg;
    }

    pub fn secrets(&self) -> &Arc<dyn SecretStore> {
        &self.secrets
    }

    /// Where versions up to 0.19 kept a profile's refresh token (see [`REFRESH_TOKEN_KIND`]).
    pub fn refresh_token_ref(profile_id: &ProfileId) -> SecretRef {
        SecretRef::for_profile(profile_id, REFRESH_TOKEN_KIND)
    }

    fn account_ref(account: &str) -> SecretRef {
        SecretRef { key: format!("entra:{account}:{REFRESH_TOKEN_KIND}") }
    }

    fn link_ref(id: &ProfileId) -> SecretRef {
        SecretRef::for_profile(id, "entra_account")
    }

    /// Where a username's account is noted, for a new connection that names it. By tenant setting
    /// too, because the same person is a different account in another tenant.
    fn user_ref(username: &str, tenant: &str) -> SecretRef {
        SecretRef { key: format!("entra-user:{}@{}", username.to_lowercase(), tenant.to_lowercase()) }
    }

    fn link(&self, id: &ProfileId) -> Option<Link> {
        if let Some(l) = self.links.lock().unwrap().get(id) {
            return Some(l.clone());
        }
        let link: Link = serde_json::from_str(self.read(&Self::link_ref(id))?.expose()).ok()?;
        self.links.lock().unwrap().insert(*id, link.clone());
        Some(link)
    }

    fn set_link(&self, id: ProfileId, link: Link) {
        if self.link(&id).as_ref() == Some(&link) {
            return;
        }
        self.write(&Self::link_ref(&id), &Secret::new(serde_json::to_string(&link).unwrap_or_default()));
        self.links.lock().unwrap().insert(id, link);
    }

    fn read(&self, r: &SecretRef) -> Option<Secret> {
        self.secrets.get(r).unwrap_or_else(|e| {
            tracing::warn!(error = %e, "could not read a stored sign-in; continuing without it");
            None
        })
    }

    fn write(&self, r: &SecretRef, s: &Secret) {
        if let Err(e) = self.secrets.set(r, s) {
            tracing::warn!(error = %e, "could not store the sign-in; you will be asked to sign in again next time");
        }
    }

    /// The account `id` uses for the account setting `hint`: the linked one, unless the setting
    /// changed to a name that isn't its own; then the account of that name, if it has signed in.
    fn account_for(&self, id: &ProfileId, hint: Option<&str>, tenant: &str) -> Option<Link> {
        let link = self.link(id);
        let Some(hint) = norm(hint) else { return link };
        if let Some(l) = link.filter(|l| l.hint.as_ref() == Some(&hint) || l.username.to_lowercase() == hint) {
            return Some(l);
        }
        // a sign-in from before there were links stays with its connection
        if self.link(id).is_none() && self.read(&Self::refresh_token_ref(id)).is_some() {
            return None;
        }
        let account = self.read(&Self::user_ref(&hint, tenant))?.expose().to_string();
        Some(Link { account, username: hint.clone(), hint: Some(hint) })
    }

    /// The refresh token to try for `id`: its account's, else the one an older version stored.
    fn refresh_token(&self, id: &ProfileId, link: Option<&Link>) -> Option<Secret> {
        match link {
            Some(l) => self.read(&Self::account_ref(&l.account)).or_else(|| self.cache.lock().unwrap().iter().filter(|(k, _)| k.account == l.account).find_map(|(_, t)| t.refresh.clone())),
            None if self.link(id).is_none() => self.read(&Self::refresh_token_ref(id)),
            // linked to an account that its settings no longer name
            None => None,
        }
    }

    /// The refresh token a profile signs in with (the dev examples).
    pub fn stored_refresh_token(&self, id: &ProfileId) -> Option<Secret> {
        self.refresh_token(id, self.link(id).as_ref())
    }

    /// Let `to` use the account `from` is signed in with.
    pub fn share(&self, from: &ProfileId, to: ProfileId) {
        if let Some(l) = self.link(from) {
            self.set_link(to, Link { hint: None, ..l });
        } else if let Some(rt) = self.read(&Self::refresh_token_ref(from)) {
            self.write(&Self::refresh_token_ref(&to), &rt);
        }
    }

    /// Resolve credentials for `profile`, prompting through `prompt` when nothing silent works.
    pub async fn resolve(
        &self,
        profile: &ConnectionProfile,
        prompt: &dyn Prompter,
    ) -> Result<ResolvedCredentials> {
        match &profile.auth {
            AuthMethod::None => Ok(ResolvedCredentials::None),
            AuthMethod::SqlLogin { user, password } => {
                let stored = match password {
                    Some(r) => self.secrets.get(r)?,
                    None => None,
                };
                let password = match stored {
                    Some(p) => p,
                    None => prompt.password(profile)?.ok_or(AuthError::Cancelled)?,
                };
                Ok(ResolvedCredentials::SqlLogin {
                    user: user.clone(),
                    password,
                })
            }
            AuthMethod::EntraInteractive {
                tenant,
                account_hint,
            } => {
                self.user_token(
                    profile,
                    tenant.as_deref(),
                    account_hint.as_deref(),
                    UserFlow::Interactive,
                    prompt,
                )
                .await
            }
            AuthMethod::EntraDeviceCode { tenant } => {
                self.user_token(
                    profile,
                    tenant.as_deref(),
                    None,
                    UserFlow::DeviceCode,
                    prompt,
                )
                .await
            }
            AuthMethod::AzureCli { tenant } => {
                let tenant = tenant
                    .as_deref()
                    .or(self.config().tenant.as_deref())
                    .map(str::to_owned);
                let scope = self.config().with_resource(&self.resource_for(profile)).sql_scope();
                let t = azure_cli_token_for_scope(tenant.as_deref(), &scope).await?;
                Ok(ResolvedCredentials::EntraToken {
                    token: t.token,
                    expires_at: Some(t.expires_at),
                })
            }
            AuthMethod::WindowsIntegrated => Ok(ResolvedCredentials::WindowsIntegrated),
            AuthMethod::ManagedIdentity { client_id } => {
                let resource = if profile.engine == EngineFamily::Kusto { KUSTO_RESOURCE } else { SQL_RESOURCE };
                let t = managed_identity_token(resource, client_id.as_deref()).await?;
                Ok(ResolvedCredentials::EntraToken {
                    token: t.token,
                    expires_at: Some(t.expires_at),
                })
            }
            AuthMethod::EntraServicePrincipal {
                tenant,
                client_id,
                secret,
                certificate,
            } => {
                if let Some(path) = certificate.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
                    let cfg = self.config().with_resource(&self.resource_for(profile));
                    let t = client_certificate_token(&cfg, tenant, client_id, std::path::Path::new(path)).await?;
                    return Ok(ResolvedCredentials::EntraToken {
                        token: t.token,
                        expires_at: Some(t.expires_at),
                    });
                }
                let stored = match secret {
                    Some(r) => self.secrets.get(r)?,
                    None => None,
                };
                let secret = match stored {
                    Some(s) => s,
                    None => prompt.password(profile)?.ok_or(AuthError::Cancelled)?,
                };
                let cfg = self.config().with_resource(&self.resource_for(profile));
                let t = client_secret_token(&cfg, tenant, client_id, &secret).await?;
                Ok(ResolvedCredentials::EntraToken {
                    token: t.token,
                    expires_at: Some(t.expires_at),
                })
            }
        }
    }

    /// Sign `profile_id` out. The account's tokens go too, unless one of `others` uses it.
    pub fn forget(&self, profile_id: &ProfileId, others: &[ProfileId]) -> Result<()> {
        let link = self.link(profile_id);
        self.links.lock().unwrap().remove(profile_id);
        self.secrets.delete(&Self::link_ref(profile_id))?;
        self.secrets.delete(&Self::refresh_token_ref(profile_id))?;
        let Some(link) = link else { return Ok(()) };
        if others.iter().any(|o| o != profile_id && self.link(o).is_some_and(|l| l.account == link.account)) {
            return Ok(());
        }
        self.cache.lock().unwrap().retain(|k, _| k.account != link.account);
        let _ = self.secrets.delete(&Self::user_ref(&link.username, self.config().tenant()));
        self.secrets.delete(&Self::account_ref(&link.account))
    }

    /// The account behind the cached token, if this process has acquired one for the profile.
    pub fn signed_in_account(&self, profile_id: &ProfileId) -> Option<EntraAccount> {
        let link = self.link(profile_id)?;
        self.cache.lock().unwrap().iter().find(|(k, _)| k.account == link.account).map(|(_, t)| t.account.clone())
    }

    /// Drop the cached access token for one resource, so the next silent request goes through the
    /// refresh token again (after a consent granted elsewhere, e.g. by a tenant admin, the cached
    /// token still lacks the new permission until it expires).
    pub fn forget_resource(&self, profile_id: ProfileId, resource: &str) {
        if let Some(link) = self.link(&profile_id) {
            self.cache.lock().unwrap().retain(|k, _| k.account != link.account || k.resource != resource);
        }
    }

    /// Whether a refresh token is stored for the profile (i.e. a silent sign-in is likely).
    pub fn is_remembered(&self, profile_id: &ProfileId) -> bool {
        self.refresh_token(profile_id, self.link(profile_id).as_ref()).is_some()
    }

    /// Put a token set in the in-memory cache (and persist its refresh token). Public so the
    /// app can pre-warm from a flow it ran itself, and for tests.
    pub fn insert_cached(&self, profile_id: ProfileId, set: TokenSet) {
        let cfg = self.config();
        self.remember(profile_id, &cfg, None, None, set);
    }

    async fn user_token(
        &self,
        profile: &ConnectionProfile,
        tenant: Option<&str>,
        login_hint: Option<&str>,
        flow: UserFlow,
        prompt: &dyn Prompter,
    ) -> Result<ResolvedCredentials> {
        let resource = self.resource_for(profile);
        let ts = self.resource_token(profile.id, &resource, tenant, login_hint, flow, prompt).await?;
        Ok(token_creds(&ts))
    }

    /// A token for the Fabric REST API (`https://api.fabric.microsoft.com/.default`) on the
    /// account behind `profile_id`, silently when possible, otherwise via `prompt`.
    pub async fn fabric_api_token(&self, profile_id: ProfileId, tenant: Option<&str>, login_hint: Option<&str>, prompt: &dyn Prompter) -> Result<TokenSet> {
        self.resource_token(profile_id, FABRIC_API_RESOURCE, tenant, login_hint, UserFlow::Interactive, prompt).await
    }

    /// A token for OneLake / ADLS (`https://storage.azure.com/.default`).
    pub async fn onelake_token(&self, profile_id: ProfileId, tenant: Option<&str>, login_hint: Option<&str>, prompt: &dyn Prompter) -> Result<TokenSet> {
        self.resource_token(profile_id, ONELAKE_RESOURCE, tenant, login_hint, UserFlow::Interactive, prompt).await
    }

    /// Always interactive: skips the cache and the refresh token so the user sees Entra again.
    /// `consent` forces the permissions screen (`prompt=consent`), which is how a sign-in picks
    /// up permissions added to the app registration after it was first granted; otherwise the
    /// account picker is shown. The new refresh token replaces the stored one.
    pub async fn interactive_token(&self, id: ProfileId, resource: &str, tenant: Option<&str>, login_hint: Option<&str>, consent: bool, prompt: &dyn Prompter) -> Result<TokenSet> {
        let cfg = self.config().with_tenant(tenant).with_resource(resource).with_prompt(if consent { "consent" } else { "select_account" });
        cfg.require_client_id()?;
        let cancel = CancelToken::new();
        let run = interactive_login(&cfg, login_hint, |url| prompt.open_browser(url), cancel.clone());
        let watch_cancel = async {
            loop {
                if prompt.cancelled() {
                    cancel.cancel();
                    return;
                }
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
        };
        let ts = tokio::select! {
            r = run => r?,
            _ = watch_cancel => return Err(AuthError::Cancelled),
        };
        // every token cached for this account lacks what was consented to now
        let account = account_key(id, &ts.account, None);
        self.cache.lock().unwrap().retain(|k, _| k.account != account);
        Ok(self.remember(id, &cfg, norm(login_hint), None, ts))
    }

    /// Silent-only variant: cached or refreshed, never interactive. `Ok(None)` means sign-in is
    /// needed (the caller decides whether to prompt).
    pub async fn resource_token_silent(&self, profile_id: ProfileId, resource: &str, tenant: Option<&str>) -> Result<Option<TokenSet>> {
        self.silent(profile_id, resource, tenant, None).await
    }

    /// [`Self::resource_token_silent`] for a connection that names its account (`login_hint`).
    pub async fn account_token_silent(&self, profile_id: ProfileId, resource: &str, tenant: Option<&str>, login_hint: Option<&str>) -> Result<Option<TokenSet>> {
        self.silent(profile_id, resource, tenant, login_hint).await
    }

    async fn silent(&self, id: ProfileId, resource: &str, tenant: Option<&str>, login_hint: Option<&str>) -> Result<Option<TokenSet>> {
        let cfg = self.config().with_tenant(tenant).with_resource(resource);
        cfg.require_client_id()?;
        let link = self.account_for(&id, login_hint, cfg.tenant());
        // 1. Cached, still valid.
        if let Some(l) = &link {
            let key = CacheKey { account: l.account.clone(), tenant: cfg.tenant().into(), resource: resource.into() };
            let cached = self.cache.lock().unwrap().get(&key).cloned();
            if let Some(ts) = cached.filter(|t| t.access.is_valid_for(TOKEN_MARGIN)) {
                tracing::debug!(%id, resource, "using cached Entra access token");
                self.set_link(id, l.clone());
                return Ok(Some(ts));
            }
        }
        // 2. Silent refresh.
        let Some(rt) = self.refresh_token(&id, link.as_ref()) else { return Ok(None) };
        match refresh(&cfg, &rt).await {
            Ok(ts) => {
                tracing::info!(%id, resource, user = %ts.account.username, "Entra token refreshed silently");
                let hint = link.as_ref().map_or_else(|| norm(login_hint), |l| l.hint.clone());
                Ok(Some(self.remember(id, &cfg, hint, link.as_ref(), ts)))
            }
            Err(e @ (AuthError::InteractionRequired(_) | AuthError::Provider { .. })) => {
                // Consent for this resource may be missing while the refresh token is fine for
                // others: keep the token.
                tracing::warn!(%id, resource, error = %e, "refresh rejected for this resource; an interactive sign-in is needed");
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }

    async fn resource_token(
        &self,
        id: ProfileId,
        resource: &str,
        tenant: Option<&str>,
        login_hint: Option<&str>,
        flow: UserFlow,
        prompt: &dyn Prompter,
    ) -> Result<TokenSet> {
        if let Some(ts) = self.silent(id, resource, tenant, login_hint).await? {
            return Ok(ts);
        }
        let cfg = self.config().with_tenant(tenant).with_resource(resource);

        let cancel = CancelToken::new();
        let run = async {
            match flow {
                UserFlow::Interactive => {
                    interactive_login(
                        &cfg,
                        login_hint,
                        |url| prompt.open_browser(url),
                        cancel.clone(),
                    )
                    .await
                }
                UserFlow::DeviceCode => {
                    device_code_login(&cfg, |p| prompt.device_code(p), cancel.clone()).await
                }
            }
        };
        let watch_cancel = async {
            loop {
                if prompt.cancelled() {
                    cancel.cancel();
                    return;
                }
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
        };
        let ts = tokio::select! {
            r = run => r?,
            _ = watch_cancel => return Err(AuthError::Cancelled),
        };
        Ok(self.remember(id, &cfg, norm(login_hint), None, ts))
    }

    /// Keep a token set under its account, and link the profile to that account. `used` is the
    /// account whose refresh token bought it. Returns the set with the account filled in.
    fn remember(&self, id: ProfileId, cfg: &EntraConfig, hint: Option<String>, used: Option<&Link>, mut ts: TokenSet) -> TokenSet {
        let account = account_key(id, &ts.account, used);
        if let (true, Some(l)) = (ts.account == EntraAccount::default(), used) {
            let known = self.cache.lock().unwrap().iter().find(|(k, _)| k.account == l.account).map(|(_, t)| t.account.clone());
            ts.account = known.unwrap_or_else(|| EntraAccount { username: l.username.clone(), ..Default::default() });
        }
        if let Some(rt) = &ts.refresh {
            self.write(&Self::account_ref(&account), rt);
            if !ts.account.username.is_empty() {
                let user = Self::user_ref(&ts.account.username, cfg.tenant());
                if self.read(&user).is_none_or(|k| k.expose() != account) {
                    self.write(&user, &Secret::new(account.clone()));
                }
            }
        }
        self.set_link(id, Link { account: account.clone(), username: ts.account.username.clone(), hint });
        self.cache.lock().unwrap().insert(CacheKey { account, tenant: cfg.tenant().into(), resource: cfg.sql_resource.clone() }, ts.clone());
        ts
    }
}

/// What an account's tokens are kept under. Without an id, the refresh came from `used`; without
/// that either, the sign-in is this profile's alone.
fn account_key(id: ProfileId, a: &EntraAccount, used: Option<&Link>) -> String {
    match (&a.home_account_id, used) {
        (Some(h), _) => h.clone(),
        (None, Some(l)) => l.account.clone(),
        (None, None) => format!("profile:{id}"),
    }
}

fn token_creds(ts: &TokenSet) -> ResolvedCredentials {
    ResolvedCredentials::EntraToken {
        token: ts.access.token.clone(),
        expires_at: Some(ts.access.expires_at),
    }
}

// ---------------------------------------------------------------------------------------------

/// Callback invoked with a sign-in URL.
pub type OpenUrlFn = Box<dyn Fn(&str) + Send + Sync>;

/// A [`Prompter`] with canned answers, for tests and headless use. Records everything it is
/// asked so tests can assert on the prompt order.
#[derive(Default)]
pub struct HeadlessPrompter {
    password: Option<Secret>,
    on_open: Option<OpenUrlFn>,
    opened: Mutex<Vec<String>>,
    device_prompts: Mutex<Vec<DeviceCodePrompt>>,
    password_prompts: AtomicUsize,
    cancelled: AtomicBool,
}

impl HeadlessPrompter {
    pub fn new() -> Self {
        Self::default()
    }
    /// Answer every password prompt with this value.
    pub fn with_password(mut self, p: impl Into<Secret>) -> Self {
        self.password = Some(p.into());
        self
    }
    /// Run this when the interactive flow hands over a URL (a test's fake browser).
    pub fn with_on_open(mut self, f: impl Fn(&str) + Send + Sync + 'static) -> Self {
        self.on_open = Some(Box::new(f));
        self
    }
    pub fn set_cancelled(&self, v: bool) {
        self.cancelled.store(v, Ordering::SeqCst);
    }
    pub fn opened_urls(&self) -> Vec<String> {
        self.opened.lock().unwrap().clone()
    }
    pub fn device_prompts(&self) -> Vec<DeviceCodePrompt> {
        self.device_prompts.lock().unwrap().clone()
    }
    pub fn password_prompt_count(&self) -> usize {
        self.password_prompts.load(Ordering::SeqCst)
    }
}

impl Prompter for HeadlessPrompter {
    fn password(&self, _profile: &ConnectionProfile) -> Result<Option<Secret>> {
        self.password_prompts.fetch_add(1, Ordering::SeqCst);
        Ok(self.password.clone())
    }
    fn open_browser(&self, url: &str) {
        self.opened.lock().unwrap().push(url.to_owned());
        if let Some(f) = &self.on_open {
            f(url);
        }
    }
    fn device_code(&self, prompt: &DeviceCodePrompt) {
        self.device_prompts.lock().unwrap().push(prompt.clone());
    }
    fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entra::AccessToken;
    use crate::secrets::MemoryStore;
    use chrono::Utc;

    fn resolver() -> (Arc<MemoryStore>, CredentialResolver) {
        let store = Arc::new(MemoryStore::new());
        (
            store.clone(),
            CredentialResolver::new(store, EntraConfig::new("test-client")),
        )
    }

    fn token_set(secs: i64, refresh: Option<&str>) -> TokenSet {
        TokenSet {
            access: AccessToken {
                token: Secret::new("at"),
                expires_at: Utc::now() + chrono::Duration::seconds(secs),
                scope: "s".into(),
            },
            refresh: refresh.map(Secret::new),
            account: EntraAccount {
                username: "u@x.y".into(),
                ..Default::default()
            },
        }
    }

    #[tokio::test]
    async fn sql_login_uses_stored_password_without_prompting() {
        let (store, r) = resolver();
        let mut p = ConnectionProfile::new(
            "srv",
            AuthMethod::SqlLogin {
                user: "sa".into(),
                password: None,
            },
        );
        let sref = SecretRef::for_profile(&p.id, "password");
        store.set(&sref, &Secret::new("stored")).unwrap();
        p.auth = AuthMethod::SqlLogin {
            user: "sa".into(),
            password: Some(sref),
        };
        let prompt = HeadlessPrompter::new().with_password("typed");
        match r.resolve(&p, &prompt).await.unwrap() {
            ResolvedCredentials::SqlLogin { user, password } => {
                assert_eq!(user, "sa");
                assert_eq!(password.expose(), "stored");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(prompt.password_prompt_count(), 0);
    }

    #[tokio::test]
    async fn sql_login_prompts_when_nothing_stored() {
        let (_store, r) = resolver();
        let p = ConnectionProfile::new(
            "srv",
            AuthMethod::SqlLogin {
                user: "sa".into(),
                password: None,
            },
        );
        let prompt = HeadlessPrompter::new().with_password("typed");
        match r.resolve(&p, &prompt).await.unwrap() {
            ResolvedCredentials::SqlLogin { password, .. } => {
                assert_eq!(password.expose(), "typed")
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(prompt.password_prompt_count(), 1);
        // Stored ref that points nowhere also prompts.
        let p2 = ConnectionProfile::new(
            "srv",
            AuthMethod::SqlLogin {
                user: "sa".into(),
                password: Some(SecretRef {
                    key: "missing".into(),
                }),
            },
        );
        assert!(r.resolve(&p2, &prompt).await.is_ok());
        assert_eq!(prompt.password_prompt_count(), 2);
    }

    #[tokio::test]
    async fn sql_login_cancelled_prompt_is_cancelled() {
        let (_store, r) = resolver();
        let p = ConnectionProfile::new(
            "srv",
            AuthMethod::SqlLogin {
                user: "sa".into(),
                password: None,
            },
        );
        let e = r.resolve(&p, &HeadlessPrompter::new()).await.unwrap_err();
        assert!(matches!(e, AuthError::Cancelled));
    }

    #[tokio::test]
    async fn windows_integrated_passes_through() {
        let (_store, r) = resolver();
        let p = ConnectionProfile::new("srv", AuthMethod::WindowsIntegrated);
        assert!(matches!(
            r.resolve(&p, &HeadlessPrompter::new()).await.unwrap(),
            ResolvedCredentials::WindowsIntegrated
        ));
    }

    #[tokio::test]
    async fn entra_without_client_id_is_a_clear_error() {
        let store = Arc::new(MemoryStore::new());
        let r = CredentialResolver::new(store, EntraConfig::default());
        let p = ConnectionProfile::new(
            "srv",
            AuthMethod::EntraInteractive {
                tenant: None,
                account_hint: None,
            },
        );
        let e = r.resolve(&p, &HeadlessPrompter::new()).await.unwrap_err();
        assert!(matches!(e, AuthError::MissingClientId));
        assert!(e.to_string().contains("Settings"));
    }

    #[tokio::test]
    async fn cached_valid_token_is_used_without_any_io() {
        let (store, r) = resolver();
        let p = ConnectionProfile::new(
            "srv",
            AuthMethod::EntraInteractive {
                tenant: None,
                account_hint: None,
            },
        );
        r.insert_cached(p.id, token_set(600, Some("rt")));
        assert!(store.contains(&CredentialResolver::link_ref(&p.id)));
        let prompt = HeadlessPrompter::new().with_on_open(|_| panic!("no browser expected"));
        match r.resolve(&p, &prompt).await.unwrap() {
            ResolvedCredentials::EntraToken { token, expires_at } => {
                assert_eq!(token.expose(), "at");
                assert!(expires_at.is_some());
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(r.signed_in_account(&p.id).unwrap().username, "u@x.y");
        assert!(r.is_remembered(&p.id));
    }

    #[tokio::test]
    async fn forget_clears_cache_and_store() {
        let (store, r) = resolver();
        let id = ProfileId::new();
        r.insert_cached(id, token_set(600, Some("rt")));
        store.set(&CredentialResolver::refresh_token_ref(&id), &Secret::new("older version's")).unwrap();
        r.forget(&id, &[]).unwrap();
        assert!(r.signed_in_account(&id).is_none());
        assert!(!store.contains(&CredentialResolver::refresh_token_ref(&id)));
        assert!(!store.contains(&CredentialResolver::account_ref(&format!("profile:{id}"))));
        assert!(!r.is_remembered(&id));
    }

    #[tokio::test]
    async fn set_config_replaces_settings() {
        let (_store, r) = resolver();
        let mut cfg = r.config();
        cfg.tenant = Some("contoso.com".into());
        r.set_config(cfg.clone());
        assert_eq!(r.config(), cfg);
    }
}
