//! Effects: everything the UI asks the app to *do* — connect (with credential resolution),
//! run, cancel, metadata loads, history, files, hot exit, copy, export, library edits.

use crate::copy::{self, CopyKind};
use crate::session::{Command, MetadataRequest, SessionManager};
use crate::state::*;
use crate::editor_text::{byte_to_char, char_to_byte};
use crate::actions::ResultsAction;
use crate::actions::TreeAction;
use cobalt_auth::{CredentialResolver, Prompter, SecretStore};
use cobalt_core::*;
use cobalt_store::{AppPaths, HistoryQuery, HistoryStatus, NewHistoryEntry, Store, TabSnapshot};
use crossbeam_channel::Sender;
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Fabric cache key (survives cache clears: `pref:` prefix) holding the last lakehouse exported to.
const LAST_LAKEHOUSE_KEY: &str = "pref:last_lakehouse";

/// Immutable services handed to UI code alongside `&mut AppState`.
pub struct Ctx<'a> {
    pub session: &'a SessionManager,
    pub store: &'a Arc<Store>,
    pub resolver: &'a Arc<CredentialResolver>,
    pub secrets: &'a Arc<dyn SecretStore>,
    pub settings: &'a Settings,
    pub paths: &'a AppPaths,
    pub auth_tx: &'a Sender<AuthDone>,
    pub export_tx: &'a Sender<ExportDone>,
    pub fabric_tx: &'a Sender<crate::fabric::FabricEvent>,
    pub host: &'a crate::host::Host,
    pub toasts: &'a RefCell<Vec<(ToastKind, String)>>,
    /// The local query engine.
    pub local: &'a Arc<cobalt_local::Engine>,
}

impl Ctx<'_> {
    pub fn toast(&self, kind: ToastKind, msg: impl Into<String>) {
        self.toasts.borrow_mut().push((kind, msg.into()));
    }
}

pub struct AuthDone {
    pub purpose: ConnectPurpose,
    pub profile: ConnectionProfile,
    pub result: Result<ResolvedCredentials, String>,
    /// An SSH server's host key, asked for before the first connection through it.
    pub host_key: Option<cobalt_driver::ssh::HostKey>,
}

pub struct ExportDone {
    pub result: Result<String, String>,
    /// Set for run-to-export: the tab whose run fed the export (the message lands in its Messages).
    pub tab: Option<TabId>,
    /// Local output (first result set), so the message can offer "Open folder" and Settings can
    /// have it opened.
    pub path: Option<PathBuf>,
}

/// What the command line asked for: `cobalt [file.sql|plan.sqlplan]… [-S server] [-d database]`.
#[derive(Debug, Default, Clone)]
pub struct LaunchArgs {
    pub files: Vec<PathBuf>,
    pub server: Option<String>,
    pub database: Option<String>,
}

impl LaunchArgs {
    /// The arguments with each file as a full path, for a Cobalt that runs in another folder.
    pub fn absolute(args: Vec<String>) -> Vec<String> {
        let mut value = false;
        args.into_iter()
            .map(|a| {
                let is_value = std::mem::replace(&mut value, matches!(a.as_str(), "-S" | "--server" | "-d" | "-D" | "--database"));
                if is_value || a.starts_with('-') || a.starts_with("file://") {
                    return a;
                }
                std::path::absolute(&a).map(|p| p.to_string_lossy().into_owned()).unwrap_or(a)
            })
            .collect()
    }

    /// `None` when nothing was asked for.
    pub fn parse(args: impl Iterator<Item = String>) -> Option<Self> {
        let mut out = LaunchArgs::default();
        let mut args = args.peekable();
        while let Some(a) = args.next() {
            match a.as_str() {
                "-S" | "--server" => out.server = args.next(),
                "-d" | "-D" | "--database" => out.database = args.next(),
                s if s.starts_with("-S") && s.len() > 2 => out.server = Some(s[2..].to_string()),
                s if (s.starts_with("-d") || s.starts_with("-D")) && s.len() > 2 => out.database = Some(s[2..].to_string()),
                s if s.starts_with('-') => tracing::warn!(arg = s, "unknown command-line option ignored"),
                s => out.files.push(PathBuf::from(s.strip_prefix("file://").unwrap_or(s))),
            }
        }
        if out.files.is_empty() && out.server.is_none() && out.database.is_none() { None } else { Some(out) }
    }
}

/// Open the files and/or connection the command line asked for. A `-S` that matches a saved
/// connection (name or server) opens a query tab on it; otherwise the connection editor opens
/// pre-filled so one click saves and connects.
pub fn apply_launch(state: &mut AppState, cx: &Ctx, launch: LaunchArgs) {
    let mut opened_tab: Option<usize> = None;
    if let Some(server) = &launch.server {
        let want = server.trim().to_ascii_lowercase();
        let found = state.library.profiles.iter().find(|p| p.server.eq_ignore_ascii_case(&want) || p.display_name().eq_ignore_ascii_case(&want) || p.name.as_deref().map(|n| n.eq_ignore_ascii_case(&want)).unwrap_or(false)).map(|p| p.id);
        match found {
            Some(id) => {
                let idx = new_query_tab(state, cx, Some(id), launch.database.clone(), None, false);
                opened_tab = Some(idx);
            }
            None => {
                open_connection_dialog(state, cx, None, None, None);
                if let Dialog::Connection(d) = &mut state.dialog {
                    d.profile.server = server.clone();
                    d.profile.database = launch.database.clone();
                }
            }
        }
    }
    for path in &launch.files {
        match path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref() {
            Some("sqlplan") => open_plan_file(state, cx, path.clone()),
            _ if cobalt_core::DashboardFile::is_dashboard_path(path) => {
                crate::dashboard::open_path(state, cx, path.clone());
            }
            _ if cobalt_core::explore::ExploreSpec::is_explore_path(path) => {
                crate::exploreq::open_path(state, cx, path);
            }
            Some("ipynb") => {
                crate::notebook::open_path(state, cx, path.clone());
            }
            _ => {
                if let Some(idx) = opened_tab.take().filter(|&i| state.tabs.get(i).is_some_and(|t| t.text.trim().is_empty())) {
                    // put the first file into the tab that -S just opened
                    match std::fs::read_to_string(path) {
                        Ok(text) => {
                            let t = &mut state.tabs[idx];
                            t.text = text;
                            t.file_path = Some(path.clone());
                            t.title = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "query".into());
                            t.custom_title = true;
                            t.mark_saved();
                        }
                        Err(e) => cx.toast(ToastKind::Error, format!("Could not open {}: {e}", path.display())),
                    }
                } else {
                    open_file_as(state, cx, path.clone(), false);
                }
            }
        }
    }
}

/// Rows each result set keeps in the grid while a run streams to an export target.
pub const RUN_EXPORT_PREVIEW_ROWS: u64 = 1_000;

/// A run-to-export target resolved from the Run to File dialog; carried on the tab until the run
/// starts (`execute`), which is also after a reconnect or a read-only-guard confirmation.
pub struct ExportJob {
    pub ext: String,
    pub path: String,
    pub delta_mode: usize,
    pub delta_partition: Vec<String>,
    pub sqlite_table: String,
    pub sqlite_mode: usize,
    /// Where the DuckDB library lives (the DuckDB format).
    pub duckdb_root: PathBuf,
    pub settings: ExportSettings,
    pub fmt: cobalt_results::CellFormatter,
    pub onelake: Option<OneLakeJob>,
}

/// A file described by the Import dialog, ready to stream into an export target: the reader
/// projects the included columns and casts them to the SQL types chosen in the dialog.
#[derive(Clone)]
pub struct ImportSpec {
    pub path: PathBuf,
    pub format: cobalt_import::FileFormat,
    /// The file's own Arrow schema (before projection).
    pub schema: arrow::datatypes::SchemaRef,
    /// Source column indexes to keep, in output order.
    pub indexes: Vec<usize>,
    pub columns: Vec<ColumnInfo>,
}

pub struct OneLakeJob {
    pub item: cobalt_fabric::SqlItem,
    pub name: String,
    pub schema: String,
    pub slot: ProfileId,
    pub tenant: Option<String>,
    pub hint: Option<String>,
}

impl ExportJob {
    /// The exporter options for result set `index` (the SQLite table name varies by set).
    pub fn export_options(&self, index: usize) -> cobalt_export::ExportOptions {
        let mut o = cobalt_export::ExportOptions::from_settings(&self.settings);
        if self.ext == "sqlite" {
            o.sqlite = sqlite_options(&self.sqlite_table, self.sqlite_mode, index);
        }
        if self.ext == "duckdb" {
            let so = sqlite_options(&self.sqlite_table, self.sqlite_mode, index);
            o.duckdb = cobalt_export::DuckDbOptions { table: so.table, mode: so.mode, lib_root: self.duckdb_root.clone() };
        }
        o
    }

    /// Human-readable target for the results header and messages.
    pub fn display_target(&self) -> String {
        match &self.onelake {
            Some(o) if self.ext == "delta" => {
                let shown = if o.schema.is_empty() { o.name.clone() } else { format!("{}.{}", o.schema, o.name) };
                format!("{}/Tables/{shown}", o.item.display_name)
            }
            Some(o) => format!("{}/Files/{}", o.item.display_name, o.name),
            None => self.path.clone(),
        }
    }

    /// Local path for result set `index`: the second set and on get a `_2`, `_3`… suffix.
    fn local_path(&self, index: usize) -> PathBuf {
        let p = PathBuf::from(&self.path);
        if index == 0 || self.ext == "sqlite" || self.ext == "duckdb" {
            // every result set of a SQLite export lands in the one file, as its own table
            return p;
        }
        let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let mut name = format!("{stem}_{}", index + 1);
        if let Some(e) = p.extension() {
            name.push('.');
            name.push_str(&e.to_string_lossy());
        }
        let out = p.with_file_name(name);
        // keep the separator style the user typed
        if self.path.contains('/') && !self.path.contains('\\') {
            PathBuf::from(out.to_string_lossy().replace('\\', "/"))
        } else {
            out
        }
    }

    fn onelake_name(&self, index: usize) -> String {
        let base = self.onelake.as_ref().map(|o| o.name.clone()).unwrap_or_default();
        if index == 0 { base } else { format!("{base}_{}", index + 1) }
    }

    fn delta_options(&self, table_name: Option<String>) -> cobalt_export_delta::DeltaOptions {
        let mode = match self.delta_mode {
            1 => cobalt_export_delta::DeltaMode::Overwrite,
            2 => cobalt_export_delta::DeltaMode::Append,
            _ => cobalt_export_delta::DeltaMode::Create,
        };
        cobalt_export_delta::DeltaOptions { mode, partition_columns: self.delta_partition.clone(), table_name, description: None }
    }
}

pub(crate) struct UiPrompter {
    pub(crate) cancel: Arc<AtomicBool>,
    pub(crate) device: Arc<parking_lot::Mutex<Option<(String, String)>>>,
    pub(crate) url: Arc<parking_lot::Mutex<Option<String>>>,
    pub(crate) host: crate::host::Host,
}

impl Prompter for UiPrompter {
    fn password(&self, _profile: &ConnectionProfile) -> cobalt_auth::Result<Option<Secret>> {
        Ok(None)
    }
    fn open_browser(&self, url: &str) {
        *self.url.lock() = Some(url.to_string());
        cobalt_auth::entra::open_in_browser(url);
        self.host.request_repaint();
    }
    fn device_code(&self, prompt: &cobalt_auth::entra::DeviceCodePrompt) {
        *self.device.lock() = Some((prompt.user_code.clone(), prompt.verification_uri.clone()));
        self.host.request_repaint();
    }
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

// ---------------------------------------------------------------------------------------------
// Library
// ---------------------------------------------------------------------------------------------

pub fn load_library(state: &mut AppState, cx: &Ctx) {
    match (cx.store.list_groups(), cx.store.list_profiles()) {
        (Ok(g), Ok(p)) => {
            state.library.groups = g;
            state.library.profiles = p;
            if state.library.expanded_groups.is_empty() {
                for g in &state.library.groups {
                    state.library.expanded_groups.insert(g.id);
                }
            }
        }
        (Err(e), _) | (_, Err(e)) => cx.toast(ToastKind::Error, format!("Could not load connections: {e}")),
    }
}

pub fn open_connection_dialog(state: &mut AppState, cx: &Ctx, existing: Option<ProfileId>, group: Option<GroupId>, connect_after: Option<ConnectPurpose>) {
    let (profile, is_new) = match existing.and_then(|id| state.library.profile(id).cloned()) {
        Some(p) => (p, false),
        None => {
            let mut p = ConnectionProfile::new("", AuthMethod::SqlLogin { user: String::new(), password: None });
            p.group = group;
            (p, true)
        }
    };
    open_connection_dialog_from(state, cx, profile, is_new, connect_after);
}

/// The connection editor prefilled with `profile` (new or existing).
pub fn open_connection_dialog_from(state: &mut AppState, cx: &Ctx, profile: ConnectionProfile, is_new: bool, connect_after: Option<ConnectPurpose>) {
    let (tenant, account_hint, sp_client_id) = match &profile.auth {
        AuthMethod::EntraInteractive { tenant, account_hint } => (tenant.clone().unwrap_or_default(), account_hint.clone().unwrap_or_default(), String::new()),
        AuthMethod::EntraDeviceCode { tenant } | AuthMethod::AzureCli { tenant } => (tenant.clone().unwrap_or_default(), String::new(), String::new()),
        AuthMethod::EntraServicePrincipal { tenant, client_id, .. } => (tenant.clone(), String::new(), client_id.clone()),
        AuthMethod::ManagedIdentity { client_id } => (String::new(), String::new(), client_id.clone().unwrap_or_default()),
        _ => (String::new(), String::new(), String::new()),
    };
    let auth_index = auth_index_of(&profile.auth);
    let sp_cert = match &profile.auth {
        AuthMethod::EntraServicePrincipal { certificate: Some(c), .. } => c.clone(),
        _ => String::new(),
    };
    let remember_password = matches!(&profile.auth, AuthMethod::SqlLogin { password: Some(_), .. });
    let recent = cx.store.recent_profiles(8).unwrap_or_default();
    let group_index = profile.group.and_then(|g| state.library.groups.iter().position(|x| x.id == g)).map(|i| i + 1).unwrap_or(0);
    let color_index = profile.color.and_then(|c| Color::PALETTE.iter().position(|p| *p == c));
    let engine_index = match profile.engine {
        cobalt_core::EngineFamily::Sqlite => 1,
        cobalt_core::EngineFamily::DuckDb => 2,
        cobalt_core::EngineFamily::Postgres => 3,
        cobalt_core::EngineFamily::Bacpac => 4,
        cobalt_core::EngineFamily::Kusto => KUSTO_INDEX,
        cobalt_core::EngineFamily::Quack => QUACK_INDEX,
        cobalt_core::EngineFamily::Tds => 0,
    };
    let ssh = profile.options.ssh.clone().unwrap_or_default();
    state.dialog = Dialog::Connection(Box::new(ConnectionDialog {
        use_ssh: profile.options.ssh.is_some(),
        ssh_port: ssh.port.to_string(),
        ssh_trusted: ssh.host_key.as_ref().map(|_| (ssh.host.clone(), ssh.port)),
        ssh_key_path: match &ssh.auth {
            cobalt_core::SshAuth::Key { path } => path.clone(),
            _ => String::new(),
        },
        ssh_secret: String::new(),
        ssh,
        port_text: profile.port.map(|p| p.to_string()).unwrap_or_default(),
        profile,
        is_new,
        password: String::new(),
        remember_password,
        auth_index,
        tenant,
        account_hint,
        sp_client_id,
        sp_secret: String::new(),
        sp_cert,
        show_advanced: false,
        conn_string: String::new(),
        conn_string_note: None,
        engine_index,
        focus_done: false,
        error: None,
        testing: false,
        test_result: None,
        connect_after_save: connect_after,
        recent,
        group_index,
        color_index,
    }));
}

pub const AUTH_LABELS: &[&str] = &["SQL Login", "Microsoft Entra ID (browser sign-in)", "Microsoft Entra ID (device code)", "Azure CLI (az login)", "Windows Authentication", "Entra service principal", "Managed identity (Azure VM / App Service)"];

pub fn auth_index_of(a: &AuthMethod) -> usize {
    match a {
        AuthMethod::SqlLogin { .. } => 0,
        AuthMethod::EntraInteractive { .. } => 1,
        AuthMethod::EntraDeviceCode { .. } => 2,
        AuthMethod::AzureCli { .. } => 3,
        AuthMethod::WindowsIntegrated => 4,
        AuthMethod::EntraServicePrincipal { .. } => 5,
        AuthMethod::ManagedIdentity { .. } => 6,
        AuthMethod::None => 7,
    }
}

/// The connection dialog's Apply: fill the fields from the pasted connection string, and leave
/// a note (applied, ignored keys, or the parse error) in `conn_string_note`.
pub fn apply_dialog_connection_string(d: &mut ConnectionDialog) {
    match d.profile.apply_connection_string(&d.conn_string) {
        Ok(secrets) => {
            d.auth_index = auth_index_of(&d.profile.auth);
            d.port_text = d.profile.port.map(|p| p.to_string()).unwrap_or_default();
            if let Some(pw) = secrets.password {
                d.password = pw;
            }
            if let Some(sec) = secrets.client_secret {
                d.sp_secret = sec;
            }
            match &d.profile.auth {
                AuthMethod::EntraInteractive { account_hint, .. } => d.account_hint = account_hint.clone().unwrap_or_default(),
                AuthMethod::EntraServicePrincipal { client_id, .. } => d.sp_client_id = client_id.clone(),
                _ => {}
            }
            d.conn_string_note = Some(if secrets.ignored.is_empty() { "Applied.".to_string() } else { format!("Applied; ignored: {}", secrets.ignored.join(", ")) });
            d.error = None;
        }
        Err(e) => d.conn_string_note = Some(e),
    }
}

/// The note under a file database's path in the connection dialog (DuckDB says whether its
/// engine is installed under `local_data_dir`).
pub fn file_database_note(engine_index: usize, local_data_dir: &std::path::Path) -> String {
    if engine_index == 4 {
        "Queries read the rows from the file. Nothing is imported, and the file doesn't change.".to_string()
    } else if engine_index == 2 {
        let installed = cobalt_duckdb::is_installed(local_data_dir);
        format!(
            "No server, port or sign-in: the file is the database. {}",
            if installed { format!("DuckDB {} engine installed.", cobalt_duckdb::VERSION) } else { format!("The DuckDB {} engine (20 to 40 MB) downloads on the first connection.", cobalt_duckdb::VERSION) }
        )
    } else {
        "No server, port or sign-in: the file is the database. Attached databases show in the tree.".to_string()
    }
}

/// Build the profile's `AuthMethod` from the dialog fields (without secrets).
pub fn auth_from_dialog(d: &ConnectionDialog) -> AuthMethod {
    let opt = |s: &str| if s.trim().is_empty() { None } else { Some(s.trim().to_string()) };
    if d.engine_index == QUACK_INDEX {
        // a token and no user: kept and asked for as a password
        return AuthMethod::SqlLogin { user: "token".into(), password: None };
    }
    match d.auth_index {
        0 => AuthMethod::SqlLogin { user: d.profile.auth.user_name().unwrap_or("").to_string(), password: None },
        1 => AuthMethod::EntraInteractive { tenant: opt(&d.tenant), account_hint: opt(&d.account_hint) },
        2 => AuthMethod::EntraDeviceCode { tenant: opt(&d.tenant) },
        3 => AuthMethod::AzureCli { tenant: opt(&d.tenant) },
        4 => AuthMethod::WindowsIntegrated,
        6 => AuthMethod::ManagedIdentity { client_id: opt(&d.sp_client_id) },
        7 => AuthMethod::None,
        _ => AuthMethod::EntraServicePrincipal { tenant: d.tenant.trim().to_string(), client_id: d.sp_client_id.trim().to_string(), secret: None, certificate: opt(&d.sp_cert) },
    }
}

/// Kusto's place in the dialog's list of engines.
pub const KUSTO_INDEX: usize = 5;
/// A DuckDB server's place there.
pub const QUACK_INDEX: usize = 6;

/// The engine picked in the dialog.
pub fn engine_of(d: &ConnectionDialog) -> cobalt_core::EngineFamily {
    match d.engine_index {
        1 => cobalt_core::EngineFamily::Sqlite,
        2 => cobalt_core::EngineFamily::DuckDb,
        3 => cobalt_core::EngineFamily::Postgres,
        4 => cobalt_core::EngineFamily::Bacpac,
        KUSTO_INDEX => cobalt_core::EngineFamily::Kusto,
        QUACK_INDEX => cobalt_core::EngineFamily::Quack,
        _ => cobalt_core::EngineFamily::Tds,
    }
}

pub const SSH_AUTH_LABELS: &[&str] = &["SSH agent", "Key file", "Password"];

pub fn ssh_auth_index(a: &cobalt_core::SshAuth) -> usize {
    match a {
        cobalt_core::SshAuth::Agent => 0,
        cobalt_core::SshAuth::Key { .. } => 1,
        cobalt_core::SshAuth::Password => 2,
    }
}

/// Drop what belongs to other settings: a trusted key belongs to its server, a saved secret to its
/// server, account and way to sign in (a password must not go to another server).
fn forget_others(ssh: &mut cobalt_core::SshOptions, trusted: Option<&(String, u16)>, saved: Option<&cobalt_core::SshOptions>) {
    if trusted.is_none_or(|(h, p)| (h, *p) != (&ssh.host, ssh.port)) {
        ssh.host_key = None;
    }
    let same = saved.is_some_and(|s| (&s.host, s.port, &s.user, &s.auth) == (&ssh.host, ssh.port, &ssh.user, &ssh.auth));
    if !same || ssh.auth == cobalt_core::SshAuth::Agent {
        ssh.secret = None;
    }
}

/// The SSH settings in the dialog, checked; the typed secret is in `typed`. `None` = no tunnel.
pub fn ssh_from_dialog(d: &ConnectionDialog) -> Result<Option<cobalt_core::SshOptions>, String> {
    use cobalt_core::SshAuth;
    // 1 and 2 are files; Kusto and a DuckDB server speak HTTP
    if !d.use_ssh || matches!(d.engine_index, 1 | 2 | KUSTO_INDEX | QUACK_INDEX) {
        return Ok(None);
    }
    let mut ssh = d.ssh.clone();
    ssh.host = ssh.host.trim().to_string();
    ssh.user = ssh.user.trim().to_string();
    if ssh.host.is_empty() {
        return Err("Enter the SSH server's name.".into());
    }
    if ssh.user.is_empty() {
        return Err("Enter the SSH user name.".into());
    }
    ssh.port = match d.ssh_port.trim() {
        "" => 22,
        p => p.parse().ok().filter(|p| *p > 0).ok_or("The SSH port is a number from 1 to 65535.")?,
    };
    if let SshAuth::Key { path } = &mut ssh.auth {
        *path = d.ssh_key_path.trim().to_string();
        if path.is_empty() {
            return Err("Choose the SSH key file.".into());
        }
    }
    forget_others(&mut ssh, d.ssh_trusted.as_ref(), d.profile.options.ssh.as_ref());
    if ssh.auth != SshAuth::Agent && !d.ssh_secret.is_empty() {
        ssh.typed = Some(Secret::new(d.ssh_secret.clone()));
    }
    if ssh.auth == SshAuth::Password && ssh.typed.is_none() && ssh.secret.is_none() {
        return Err("Enter the SSH password.".into());
    }
    Ok(Some(ssh))
}

/// Save the connection dialog (validates, persists secrets, upserts profile). Returns the profile.
pub fn save_connection_dialog(state: &mut AppState, cx: &Ctx) -> Option<ConnectionProfile> {
    let Dialog::Connection(d) = &mut state.dialog else { return None };
    if d.profile.server.trim().is_empty() {
        d.error = Some(("Server is required.".into(), None));
        return None;
    }
    let mut p = d.profile.clone();
    p.server = p.server.trim().to_string();
    p.engine = engine_of(d);
    if p.is_file() {
        // a file connection: no port, no credentials, the path is the server
        d.auth_index = 7;
        p.port = None;
        p.database = None;
        let bacpac = p.engine == cobalt_core::EngineFamily::Bacpac;
        if bacpac {
            p.options.create_if_missing = false;
        }
        if !p.options.create_if_missing && !std::path::Path::new(&p.server).exists() {
            d.error = Some((format!("{} does not exist{}.", p.server, if bacpac { "" } else { " (tick Create if missing to make a new database)" }), None));
            return None;
        }
    }
    p.port = if p.is_file() { None } else { d.port_text.trim().parse().ok() };
    p.database = p.database.as_ref().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    p.name = p.name.as_ref().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    p.group = if d.group_index == 0 { None } else { state.library.groups.get(d.group_index - 1).map(|g| g.id) };
    p.color = d.color_index.and_then(|i| Color::PALETTE.get(i).copied());
    let mut auth = auth_from_dialog(d);
    if let AuthMethod::SqlLogin { user, password } = &mut auth {
        if user.trim().is_empty() {
            d.error = Some(("User name is required for SQL Login.".into(), None));
            return None;
        }
        if d.remember_password {
            let r = SecretRef::for_profile(&p.id, "password");
            if !d.password.is_empty() {
                if let Err(e) = cx.secrets.set(&r, &Secret::new(d.password.clone())) {
                    cx.toast(ToastKind::Warning, format!("Password not saved to the OS keychain: {e}"));
                } else {
                    *password = Some(r);
                }
            } else if let AuthMethod::SqlLogin { password: Some(old), .. } = &d.profile.auth {
                *password = Some(old.clone());
            }
        } else {
            let _ = cx.secrets.delete(&SecretRef::for_profile(&p.id, "password"));
        }
    }
    if let AuthMethod::EntraServicePrincipal { secret, .. } = &mut auth {
        let r = SecretRef::for_profile(&p.id, "client_secret");
        if !d.sp_secret.is_empty() {
            if cx.secrets.set(&r, &Secret::new(d.sp_secret.clone())).is_ok() {
                *secret = Some(r);
            }
        } else if let AuthMethod::EntraServicePrincipal { secret: Some(old), .. } = &d.profile.auth {
            *secret = Some(old.clone());
        }
    }
    p.auth = auth;
    if p.engine == cobalt_core::EngineFamily::Postgres && !matches!(p.auth, AuthMethod::SqlLogin { .. }) {
        d.error = Some(("PostgreSQL connections sign in with a user name and password.".into(), None));
        return None;
    }
    if p.engine == cobalt_core::EngineFamily::Kusto {
        if let Err(e) = kusto_target(&mut p) {
            d.error = Some((e, None));
            return None;
        }
    }
    if p.engine == cobalt_core::EngineFamily::Quack {
        if let Err(e) = quack_target(&mut p) {
            d.error = Some((e, None));
            return None;
        }
    }
    if p.looks_like_fabric() && matches!(p.auth, AuthMethod::SqlLogin { .. } | AuthMethod::WindowsIntegrated) {
        d.error = Some(("Fabric endpoints require Microsoft Entra ID authentication.".into(), None));
        return None;
    }
    p.options.ssh = match ssh_from_dialog(d) {
        Ok(ssh) => ssh,
        Err(e) => {
            d.error = Some((e, None));
            return None;
        }
    };
    let ssh_secret = SecretRef::for_profile(&p.id, SSH_SECRET);
    match &mut p.options.ssh {
        Some(ssh) if ssh.typed.is_some() => match cx.secrets.set(&ssh_secret, ssh.typed.as_ref().unwrap_or(&Secret::default())) {
            Ok(()) => ssh.secret = Some(ssh_secret),
            Err(e) => cx.toast(ToastKind::Warning, format!("SSH password not saved to the OS keychain: {e}")),
        },
        Some(ssh) if ssh.secret.is_some() => {}
        _ => {
            let _ = cx.secrets.delete(&ssh_secret);
        }
    }
    if let Err(e) = cx.store.upsert_profile(&p) {
        d.error = Some((format!("Could not save: {e}"), None));
        return None;
    }
    // browsing goes on with the credentials it has, so another account or sign-in starts afresh
    let changed = state.library.profile(p.id).is_some_and(|old| old.auth != p.auth || old.server != p.server || old.options.ssh != p.options.ssh);
    if changed && state.library.server(p.id).creds.is_some() {
        disconnect_server(state, cx, p.id);
    }
    let Dialog::Connection(d) = &mut state.dialog else { return None };
    let after = d.connect_after_save.clone();
    let typed_password = d.password.clone();
    state.dialog = Dialog::None;
    load_library(state, cx);
    if let Some(purpose) = after {
        // use the typed password once even if not remembered
        if let (AuthMethod::SqlLogin { user, .. }, false) = (&p.auth, typed_password.is_empty()) {
            let creds = ResolvedCredentials::SqlLogin { user: user.clone(), password: Secret::new(typed_password) };
            finish_connect(state, cx, p.clone(), creds, purpose);
        } else {
            begin_connect(state, cx, p.clone(), purpose);
        }
    }
    Some(p)
}

/// Open a SQLite database file as a connection: the profile that already points at it, or a
/// new file connection saved to the library; then a query tab on it.
/// The built-in scratch database's fixed profile id.
pub const SCRATCH_PROFILE_ID: &str = "c0ba1700-5c7a-4c00-8000-000000000001";

pub fn scratch_profile_id() -> ProfileId {
    ProfileId::parse(SCRATCH_PROFILE_ID).unwrap_or_else(ProfileId::nil)
}

/// `scratch.sqlite` in the app data folder.
pub fn scratch_db_path(cx: &Ctx) -> PathBuf {
    cx.paths.data_dir.join("scratch.sqlite")
}

/// The scratch database is a file connection like any other, saved once under its fixed id
/// (so it is in the library after a restart, a library import or a wiped file).
pub fn ensure_scratch_profile(state: &mut AppState, cx: &Ctx) {
    let id = scratch_profile_id();
    let path = scratch_db_path(cx).to_string_lossy().to_string();
    match state.library.profile(id) {
        Some(p) if p.server == path => return,
        _ => {}
    }
    let mut p = ConnectionProfile::sqlite(path);
    p.id = id;
    p.name = Some("Scratch".into());
    p.options.create_if_missing = true;
    if let Err(e) = cx.store.upsert_profile(&p) {
        tracing::warn!(error = %e, "could not save the scratch database profile");
        return;
    }
    load_library(state, cx);
}

/// A query tab on the scratch database (made on first use).
pub fn open_scratch_tab(state: &mut AppState, cx: &Ctx) -> Option<usize> {
    ensure_scratch_profile(state, cx);
    let id = scratch_profile_id();
    state.library.profile(id)?;
    Some(new_query_tab(state, cx, Some(id), None, None, false))
}

/// Empty the scratch database: every tab on it is disconnected, the file (and its journal) is
/// deleted; the next connection makes it again.
pub fn empty_scratch(state: &mut AppState, cx: &Ctx) {
    let id = scratch_profile_id();
    let path = scratch_db_path(cx);
    let tabs: Vec<usize> = state.tabs.iter().enumerate().filter(|(_, t)| t.profile.as_ref().map(|p| p.id == id).unwrap_or(false)).map(|(i, _)| i).collect();
    for i in tabs {
        disconnect_tab(state, cx, i);
    }
    cx.session.send(Command::CloseMetadata { profile: id });
    state.library.servers.remove(&id);
    // the connections close on their own threads: give them a moment before the file goes
    let host = cx.host.clone();
    let toast_path = path.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        let mut err = None;
        for suffix in ["", "-journal", "-wal", "-shm"] {
            let p = PathBuf::from(format!("{}{suffix}", toast_path.display()));
            if p.exists() {
                if let Err(e) = std::fs::remove_file(&p) {
                    err = Some(format!("{}: {e}", p.display()));
                }
            }
        }
        if let Some(e) = err {
            tracing::warn!(error = %e, "emptying the scratch database");
        }
        host.request_repaint();
    });
    cx.toast(ToastKind::Success, "Scratch database emptied.");
}

/// "Copy to SQLite file…" on a server table: a tab selecting the table, run straight to a
/// SQLite file through the Run to File dialog (the table name is the target table).
pub fn table_to_sqlite(state: &mut AppState, cx: &Ctx, profile: ProfileId, obj: &ObjectRef) {
    table_to_file(state, cx, profile, obj, "sqlite");
}

/// "Copy to … file…": the table into a SQLite (`sqlite`) or DuckDB (`duckdb`) file.
pub fn table_to_file(state: &mut AppState, cx: &Ctx, profile: ProfileId, obj: &ObjectRef, ext: &str) {
    let target = quoted_object(state.library.profile(profile), obj);
    // every row, past the 500,000 a query returns by itself
    let kusto = state.library.profile(profile).is_some_and(|p| p.engine == cobalt_core::EngineFamily::Kusto);
    let sql = if kusto { format!("set notruncation;\n{target}") } else { format!("SELECT *\nFROM {target}") };
    let label = if ext == "duckdb" { "DuckDB" } else { "SQLite" };
    let idx = new_query_tab(state, cx, Some(profile), Some(obj.database.clone()), Some((format!("{} to {label}", obj.name), sql)), false);
    open_run_to_file(state, cx, idx, RunMode::All);
    if let Dialog::Export(d) = &mut state.dialog {
        d.format_index = format_index(ext);
        let dir = std::path::Path::new(&d.path).parent().map(|p| p.to_path_buf()).unwrap_or_default();
        let db = if obj.database.is_empty() { "export".to_string() } else { obj.database.clone() };
        d.path = dir.join(format!("{}.{ext}", db.replace(|c: char| !c.is_alphanumeric() && c != '_' && c != '-', "_"))).to_string_lossy().to_string();
        d.sqlite_table = obj.name.clone();
    }
}

pub fn open_sqlite_database(state: &mut AppState, cx: &Ctx, path: &std::path::Path, create: bool) -> Option<usize> {
    open_file_database(state, cx, path, create, Some(cobalt_core::EngineFamily::Sqlite))
}

/// Open a database file as a connection (made when missing with `create`): a SQLite or DuckDB
/// file, told apart by its header; `engine` decides for a new file (SQLite when not given).
pub fn open_file_database(state: &mut AppState, cx: &Ctx, path: &std::path::Path, create: bool, engine: Option<cobalt_core::EngineFamily>) -> Option<usize> {
    let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let path_text = canon.to_string_lossy().trim_start_matches(r"\\?\").to_string();
    let exists = canon.exists();
    if !create && !exists {
        cx.toast(ToastKind::Error, format!("{} does not exist", path.display()));
        return None;
    }
    let engine = if exists && std::fs::metadata(&canon).map(|m| m.len() > 0).unwrap_or(false) {
        if cobalt_driver::duckdb::is_duckdb_file(&canon) {
            cobalt_core::EngineFamily::DuckDb
        } else if cobalt_driver::sqlite::is_sqlite_file(&canon) {
            cobalt_core::EngineFamily::Sqlite
        } else if cobalt_local::bacpac::is_bacpac_file(&canon) {
            if !cx.settings.features.bacpac {
                cx.toast(ToastKind::Info, "Bacpac files are turned off (Settings › Advanced › Features).");
                return None;
            }
            cobalt_core::EngineFamily::Bacpac
        } else {
            cx.toast(ToastKind::Error, format!("{} is not a SQLite or DuckDB database, or a bacpac", path.display()));
            return None;
        }
    } else {
        engine.unwrap_or(cobalt_core::EngineFamily::Sqlite)
    };
    let existing = state.library.profiles.iter().find(|p| p.is_file() && std::fs::canonicalize(&p.server).map(|c| c == canon).unwrap_or(p.server == path_text)).map(|p| p.id);
    let id = match existing {
        Some(id) => id,
        None => {
            let mut p = match engine {
                cobalt_core::EngineFamily::DuckDb => ConnectionProfile::duckdb(path_text),
                cobalt_core::EngineFamily::Bacpac => ConnectionProfile::bacpac(path_text),
                _ => ConnectionProfile::sqlite(path_text),
            };
            p.options.create_if_missing = create;
            if let Err(e) = cx.store.upsert_profile(&p) {
                cx.toast(ToastKind::Error, format!("Could not save the connection: {e}"));
                return None;
            }
            load_library(state, cx);
            p.id
        }
    };
    Some(new_query_tab(state, cx, Some(id), None, None, false))
}

/// *Open SQLite database…* / *New SQLite database…*: the file picker, then `open_sqlite_database`.
/// The file picker for a database file: any SQLite or DuckDB file, or a bacpac, to open, or a new file of
/// `engine` to create.
pub fn pick_file_database(state: &mut AppState, cx: &Ctx, create: bool, engine: Option<cobalt_core::EngineFamily>) {
    let duck = engine == Some(cobalt_core::EngineFamily::DuckDb);
    let dialog = if create && duck {
        rfd::FileDialog::new().add_filter("DuckDB databases", &["duckdb", "ddb", "db"]).add_filter("All files", &["*"])
    } else if create {
        rfd::FileDialog::new().add_filter("SQLite databases", &["sqlite", "db", "sqlite3", "db3"]).add_filter("All files", &["*"])
    } else {
        rfd::FileDialog::new().add_filter("Database files (SQLite, DuckDB, bacpac)", &["sqlite", "db", "sqlite3", "db3", "duckdb", "ddb", "bacpac"]).add_filter("All files", &["*"])
    };
    let path = if create { dialog.set_file_name(if duck { "new.duckdb" } else { "new.sqlite" }).save_file() } else { dialog.pick_file() };
    if let Some(p) = path {
        open_file_database(state, cx, &p, create, engine);
    }
}

/// What a bacpac's **Check file** runs.
const CHECK_FILE: &str = "-- Reads every row of every table. The report on the Messages tab has no names\n-- or data from the file, so you can share it.\nCHECK FILE";

/// Where the DuckDB library is installed (the app's local data folder).
pub fn duckdb_root(cx: &Ctx) -> PathBuf {
    cx.paths.local_data_dir.clone()
}

/// `[schema].[name]` for T-SQL, `"name"` for a file database (`"schema"."name"` when a DuckDB
/// object sits outside `main`), `"schema"."name"` on PostgreSQL.
pub fn quoted_object(profile: Option<&ConnectionProfile>, obj: &cobalt_core::ObjectRef) -> String {
    if profile.is_some_and(|p| p.engine == cobalt_core::EngineFamily::Kusto) {
        return cobalt_sql::kql::object_source(obj);
    }
    if profile.map(|p| p.engine.double_quotes()).unwrap_or(false) {
        let q = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
        let pg = profile.map(|p| matches!(p.engine, cobalt_core::EngineFamily::Postgres | cobalt_core::EngineFamily::Bacpac)).unwrap_or(false);
        if obj.schema.is_empty() || (!pg && obj.schema == "main") || profile.map(|p| p.engine == cobalt_core::EngineFamily::Sqlite).unwrap_or(true) {
            q(&obj.name)
        } else {
            format!("{}.{}", q(&obj.schema), q(&obj.name))
        }
    } else {
        obj.bracketed()
    }
}

/// What can be signed in to Entra: the connections, open Fabric items and the Fabric panel.
fn signed_in_ids(state: &AppState) -> Vec<ProfileId> {
    state.library.profiles.iter().chain(&state.library.ephemeral).map(|p| p.id).chain(state.fabric.slot).collect()
}

pub fn delete_profile(state: &mut AppState, cx: &Ctx, id: ProfileId) {
    let _ = cx.secrets.delete(&SecretRef::for_profile(&id, SSH_SECRET));
    let _ = cx.secrets.delete(&SecretRef::for_profile(&id, "password"));
    let others = signed_in_ids(state);
    let _ = cx.resolver.forget(&id, &others);
    if let Err(e) = cx.store.delete_profile(id) {
        cx.toast(ToastKind::Error, format!("Delete failed: {e}"));
    }
    cx.session.send(Command::CloseMetadata { profile: id });
    state.library.servers.remove(&id);
    load_library(state, cx);
}

pub fn save_group(state: &mut AppState, cx: &Ctx, g: &ServerGroup) {
    if let Err(e) = cx.store.upsert_group(g) {
        cx.toast(ToastKind::Error, format!("Could not save group: {e}"));
    }
    state.library.expanded_groups.insert(g.id);
    load_library(state, cx);
}

pub fn delete_group(state: &mut AppState, cx: &Ctx, id: GroupId) {
    if let Err(e) = cx.store.delete_group(id, None) {
        cx.toast(ToastKind::Error, format!("Could not delete group: {e}"));
    }
    load_library(state, cx);
}

pub fn move_profile(state: &mut AppState, cx: &Ctx, id: ProfileId, group: Option<GroupId>) {
    if let Some(mut p) = state.library.profile(id).cloned() {
        p.group = group;
        let _ = cx.store.upsert_profile(&p);
        load_library(state, cx);
    }
}

/// Drag and drop in the Servers tree: `id` lands just before `before`, in `before`'s group
/// (ungrouped when `before` is), the rest of that group keeping its order.
pub fn place_profile(state: &mut AppState, cx: &Ctx, id: ProfileId, before: ProfileId) {
    if id == before {
        return;
    }
    let Some(target) = state.library.profile(before).cloned() else { return };
    // a group that no longer exists shows as ungrouped
    let group = target.group.filter(|g| state.library.group(*g).is_some());
    let in_group = |p: &ConnectionProfile| p.group.filter(|g| state.library.group(*g).is_some()) == group;
    let mut ids: Vec<ProfileId> = state.library.profiles.iter().filter(|p| in_group(p) && p.id != id).map(|p| p.id).collect();
    let at = ids.iter().position(|x| *x == before).unwrap_or(ids.len());
    ids.insert(at, id);
    if let Err(e) = cx.store.reorder_profiles(group, &ids) {
        cx.toast(ToastKind::Error, format!("Could not move the connection: {e}"));
    }
    load_library(state, cx);
}

/// Drag and drop in the Servers tree: group `id` lands just before `before`, among `before`'s
/// siblings (moving under `before`'s parent when they differ). A group never moves under
/// itself.
pub fn place_group(state: &mut AppState, cx: &Ctx, id: GroupId, before: GroupId) {
    if id == before {
        return;
    }
    let Some(target) = state.library.group(before).cloned() else { return };
    // `before` inside `id` would make `id` its own descendant
    let mut cur = target.parent;
    while let Some(g) = cur {
        if g == id {
            return;
        }
        cur = state.library.group(g).and_then(|x| x.parent);
    }
    let moving = state.library.group(id).cloned();
    if moving.as_ref().map(|g| g.parent != target.parent).unwrap_or(false) {
        if let Err(e) = cx.store.move_group(id, target.parent) {
            cx.toast(ToastKind::Error, format!("Could not move the group: {e}"));
            return;
        }
    }
    let mut ids: Vec<GroupId> = state.library.groups.iter().filter(|g| g.parent == target.parent && g.id != id).map(|g| g.id).collect();
    let at = ids.iter().position(|x| *x == before).unwrap_or(ids.len());
    ids.insert(at, id);
    if let Err(e) = cx.store.reorder_groups(&ids) {
        cx.toast(ToastKind::Error, format!("Could not reorder the groups: {e}"));
    }
    load_library(state, cx);
}

// ---------------------------------------------------------------------------------------------
// Connecting
// ---------------------------------------------------------------------------------------------

/// The keychain entry of a profile's SSH password or key passphrase.
const SSH_SECRET: &str = "ssh";

/// The first connection through an SSH server: learn its host key, then go on in `on_host_key`.
/// Nothing is sent to a server whose key isn't trusted.
fn ask_host_key(cx: &Ctx, profile: ConnectionProfile, creds: ResolvedCredentials, purpose: ConnectPurpose) {
    let Some(ssh) = profile.options.ssh.clone() else { return };
    let tx = cx.auth_tx.clone();
    let host = cx.host.clone();
    let timeout = std::time::Duration::from_secs(profile.options.connect_timeout_secs.max(5) as u64);
    cx.session.spawn(async move {
        let (host_key, result) = match cobalt_driver::ssh::host_key(&ssh, timeout).await {
            Ok(k) => (Some(k), Ok(creds)),
            Err(e) => (None, Err(format!("{e}{}", e.hint().map(|h| format!("\n{h}")).unwrap_or_default()))),
        };
        let _ = tx.send(AuthDone { purpose, profile, result, host_key });
        host.request_repaint();
    });
}

/// A host key arrived: go on if the user's `known_hosts` lists it, else ask.
pub fn on_host_key(state: &mut AppState, cx: &Ctx, done: AuthDone, key: cobalt_driver::ssh::HostKey) {
    let AuthDone { purpose, profile, result, .. } = done;
    let Ok(creds) = result else { return };
    let testing = matches!(purpose, ConnectPurpose::TestOnly);
    if testing && !matches!(state.dialog, Dialog::Connection(_)) {
        // the form was closed while its test ran
        return;
    }
    // another connection of the same profile may have been answered meanwhile
    let answered = state.library.profile(profile.id).and_then(|p| p.options.ssh.as_ref()).is_some_and(|s| s.host_key.as_ref() == Some(&key.pin()));
    if key.known || answered {
        return trust_host_key(state, cx, profile, creds, purpose, &key);
    }
    let form = match std::mem::take(&mut state.dialog) {
        Dialog::None => None,
        Dialog::Connection(d) if testing => Some(d),
        other => {
            // one question at a time
            state.dialog = other;
            let at = profile.options.ssh.as_ref().map(|s| s.address()).unwrap_or_default();
            return connect_failed(state, purpose, format!("The SSH server {at} isn't trusted yet. Connect again to see its key."));
        }
    };
    state.dialog = Dialog::HostKey { profile: Box::new(profile), creds, purpose, key, form };
}

/// Pin the key (in the saved profile and the open form) and connect.
fn trust_host_key(state: &mut AppState, cx: &Ctx, mut profile: ConnectionProfile, creds: ResolvedCredentials, purpose: ConnectPurpose, key: &cobalt_driver::ssh::HostKey) {
    let Some(ssh) = &mut profile.options.ssh else { return };
    ssh.host_key = Some(key.pin());
    let (host, port) = (ssh.host.clone(), ssh.port);
    if let (ConnectPurpose::TestOnly, Dialog::Connection(d)) = (&purpose, &mut state.dialog) {
        // saved with the form
        d.ssh.host_key = Some(key.pin());
        d.ssh_trusted = Some((host, port));
    } else if let Some(mut saved) = state.library.profile(profile.id).cloned() {
        if let Some(s) = saved.options.ssh.as_mut().filter(|s| (&s.host, s.port) == (&host, port)) {
            s.host_key = Some(key.pin());
            if let Err(e) = cx.store.upsert_profile(&saved) {
                cx.toast(ToastKind::Warning, format!("Could not save the SSH server's key: {e}"));
            }
            load_library(state, cx);
        }
    }
    finish_connect(state, cx, profile, creds, purpose);
}

/// The host key dialog's answer.
pub fn answer_host_key(state: &mut AppState, cx: &Ctx, trust: bool) {
    let Dialog::HostKey { profile, creds, purpose, key, form } = std::mem::take(&mut state.dialog) else { return };
    if let Some(d) = form {
        state.dialog = Dialog::Connection(d);
    }
    if trust {
        trust_host_key(state, cx, *profile, creds, purpose, &key);
    } else {
        connect_failed(state, purpose, "The SSH server's key was not trusted, so nothing was sent to it.".into());
    }
}

/// Start resolving credentials for `profile`, then connect for `purpose`.
pub fn begin_connect(state: &mut AppState, cx: &Ctx, profile: ConnectionProfile, purpose: ConnectPurpose) {
    if let ConnectPurpose::Tab { tab, .. } = &purpose {
        if let Some(t) = state.tab_mut(*tab) {
            t.conn = ConnState::Connecting;
            t.profile = Some(profile.clone());
        }
    }
    match &profile.auth {
        AuthMethod::None => finish_connect(state, cx, profile.clone(), ResolvedCredentials::None, purpose),
        AuthMethod::SqlLogin { user, password } => {
            let stored = password.as_ref().and_then(|r| cx.secrets.get(r).ok().flatten());
            match stored {
                Some(pw) => finish_connect(state, cx, profile.clone(), ResolvedCredentials::SqlLogin { user: user.clone(), password: pw }, purpose),
                None => {
                    state.dialog = Dialog::Password { profile, password: String::new(), remember: false, purpose, error: None };
                }
            }
        }
        AuthMethod::WindowsIntegrated => finish_connect(state, cx, profile, ResolvedCredentials::WindowsIntegrated, purpose),
        AuthMethod::EntraInteractive { .. } | AuthMethod::EntraDeviceCode { .. } | AuthMethod::AzureCli { .. } | AuthMethod::EntraServicePrincipal { .. } | AuthMethod::ManagedIdentity { .. } => {
            if matches!(profile.auth, AuthMethod::EntraInteractive { .. } | AuthMethod::EntraDeviceCode { .. }) && cx.settings.connections.effective_entra_client_id().is_empty() {
                let msg = "No Entra client ID is configured. Set one in Settings › Connections (or use Azure CLI authentication after `az login`).";
                cx.toast(ToastKind::Error, msg);
                if let ConnectPurpose::Tab { tab, .. } = &purpose {
                    if let Some(t) = state.tab_mut(*tab) {
                        t.conn = ConnState::Failed { error: msg.into(), hint: None };
                    }
                }
                return;
            }
            let cancel = Arc::new(AtomicBool::new(false));
            let device = Arc::new(parking_lot::Mutex::new(None));
            let url = Arc::new(parking_lot::Mutex::new(None));
            let message = match &profile.auth {
                AuthMethod::EntraInteractive { .. } => "Complete the sign-in in your browser…".to_string(),
                AuthMethod::EntraDeviceCode { .. } => "Requesting a device code…".to_string(),
                AuthMethod::AzureCli { .. } => "Asking Azure CLI for a token…".to_string(),
                _ => "Acquiring token…".to_string(),
            };
            state.dialog = Dialog::AuthWaiting { profile: profile.clone(), purpose: purpose.clone(), message, device: device.clone(), url: url.clone(), cancel: cancel.clone(), started: Instant::now() };
            let resolver = cx.resolver.clone();
            let tx = cx.auth_tx.clone();
            let host = cx.host.clone();
            let prompter = UiPrompter { cancel, device, url, host: host.clone() };
            let p2 = profile.clone();
            cx.session.spawn(async move {
                let step = diag::step("sign-in");
                step.word("with", p2.auth.label());
                let result = resolver.resolve(&p2, &prompter).await.map_err(|e| {
                    step.fails("sign-in", None);
                    let hint = e.hint().map(|h| format!(" — {h}")).unwrap_or_default();
                    format!("{e}{hint}")
                });
                drop(step);
                let _ = tx.send(AuthDone { purpose, profile: p2, result, host_key: None });
                host.request_repaint();
            });
        }
    }
}

/// The session runtime's silent credential refresh (see `session::CredRefresher`): SQL login and
/// Windows auth pass through; an Entra token still valid for a couple of minutes passes through;
/// an expired one is renewed from the stored refresh token (interactive/device-code profiles),
/// re-fetched from Azure CLI, or re-issued with the client secret. `COBALT_TEST_EXPIRED_TOKENS=1`
/// treats every token as expired (dev).
pub fn cred_refresher(resolver: Arc<CredentialResolver>) -> crate::session::CredRefresher {
    Arc::new(move |profile: ConnectionProfile, creds: ResolvedCredentials| {
        let resolver = resolver.clone();
        Box::pin(async move {
            let ResolvedCredentials::EntraToken { expires_at, .. } = &creds else { return Ok(creds) };
            let force = std::env::var("COBALT_TEST_EXPIRED_TOKENS").map(|v| !v.is_empty() && v != "0").unwrap_or(false);
            let margin = chrono::Duration::seconds(120);
            let valid = expires_at.map(|t| t - margin > chrono::Utc::now()).unwrap_or(true);
            if valid && !force {
                return Ok(creds);
            }
            tracing::info!(profile = %profile.id, forced = force, "Entra token expired; refreshing silently");
            match &profile.auth {
                AuthMethod::EntraInteractive { tenant, .. } | AuthMethod::EntraDeviceCode { tenant } => {
                    // the account too: the connection may have been changed to another one since
                    let hint = if let AuthMethod::EntraInteractive { account_hint, .. } = &profile.auth { account_hint.as_deref() } else { None };
                    match resolver.account_token_silent(profile.id, &resolver.resource_for(&profile), tenant.as_deref(), hint).await {
                        Ok(Some(ts)) => Ok(ResolvedCredentials::EntraToken { token: ts.access.token, expires_at: Some(ts.access.expires_at) }),
                        Ok(None) => Err("the sign-in has expired; sign in again".to_string()),
                        Err(e) => Err(e.to_string()),
                    }
                }
                AuthMethod::AzureCli { .. } | AuthMethod::EntraServicePrincipal { .. } | AuthMethod::ManagedIdentity { .. } => resolver.resolve(&profile, &cobalt_auth::HeadlessPrompter::new()).await.map_err(|e| e.to_string()),
                _ => Ok(creds),
            }
        })
    })
}

pub fn on_auth_done(state: &mut AppState, cx: &Ctx, done: AuthDone) {
    if matches!(state.dialog, Dialog::AuthWaiting { .. }) {
        state.dialog = Dialog::None;
    }
    match done.result {
        Ok(creds) => finish_connect(state, cx, done.profile, creds, done.purpose),
        Err(e) => {
            if !e.contains("cancelled") {
                let what = if e.starts_with("SSH tunnel") { "Could not connect" } else { "Sign-in failed" };
                cx.toast(ToastKind::Error, format!("{what}: {e}"));
            }
            connect_failed(state, done.purpose, e);
        }
    }
}

/// Show a failure to connect where the connection was wanted.
fn connect_failed(state: &mut AppState, purpose: ConnectPurpose, e: String) {
    match purpose {
        ConnectPurpose::Tab { tab, .. } => {
            if let Some(t) = state.tab_mut(tab) {
                t.conn = ConnState::Failed { error: e, hint: None };
            }
        }
        ConnectPurpose::Tree { profile } => {
            let node = state.library.server(profile);
            node.databases = Loadable::Failed(e);
            node.expanded = true;
        }
        ConnectPurpose::TestOnly => {
            if let Dialog::Connection(d) = &mut state.dialog {
                d.testing = false;
                d.test_result = Some(Err(e));
            }
        }
    }
}

/// Password dialog → connect.
pub fn submit_password(state: &mut AppState, cx: &Ctx) {
    let Dialog::Password { profile, password, remember, purpose, .. } = std::mem::take(&mut state.dialog) else { return };
    let AuthMethod::SqlLogin { user, .. } = &profile.auth else { return };
    let mut profile = profile.clone();
    if remember {
        let r = SecretRef::for_profile(&profile.id, "password");
        if cx.secrets.set(&r, &Secret::new(password.clone())).is_ok() {
            profile.auth = AuthMethod::SqlLogin { user: user.clone(), password: Some(r) };
            let _ = cx.store.upsert_profile(&profile);
            if let Some(p) = state.library.profile_mut(profile.id) {
                *p = profile.clone();
            }
        }
    }
    finish_connect(state, cx, profile.clone(), ResolvedCredentials::SqlLogin { user: user.clone(), password: Secret::new(password) }, purpose);
}

pub fn finish_connect(state: &mut AppState, cx: &Ctx, profile: ConnectionProfile, creds: ResolvedCredentials, purpose: ConnectPurpose) {
    if profile.options.ssh.as_ref().is_some_and(|s| s.host_key.is_none()) {
        if let ConnectPurpose::Tab { tab, .. } = &purpose {
            if let Some(t) = state.tab_mut(*tab) {
                t.profile = Some(profile.clone());
                t.conn = ConnState::Connecting;
            }
        }
        return ask_host_key(cx, profile, creds, purpose);
    }
    let _ = cx.store.touch_profile(profile.id);
    match purpose {
        ConnectPurpose::Tab { tab, database } => {
            if let Some(t) = state.tab_mut(tab) {
                t.profile = Some(profile.clone());
                t.creds = Some(creds.clone());
                t.conn = ConnState::Connecting;
                let db = database.or_else(|| profile.database.clone());
                cx.session.send(Command::Connect { tab, profile: profile.clone(), creds: creds.clone(), database: db });
            }
            // also keep creds for the tree so browsing works without a second prompt; always the
            // newest ones, so a metadata session opened later does not start from a stale token
            state.library.server(profile.id).creds = Some(creds);
        }
        ConnectPurpose::Tree { profile: pid } => {
            let node = state.library.server(pid);
            node.creds = Some(creds);
            node.expanded = true;
            node.databases = Loadable::NotLoaded;
            request_meta(state, cx, pid, MetadataRequest::Probe, MetaPurpose::Tree);
            let req = request_meta(state, cx, pid, MetadataRequest::ListDatabases, MetaPurpose::Tree);
            if req.is_some() {
                state.library.server(pid).databases = Loadable::Loading;
            }
            // an Import dialog waiting on this connection for its target table's columns
            let waiting = matches!(&state.dialog, Dialog::Import(d) if d.existing && d.existing_columns.is_loading() && state.tabs.get(d.tab_index).and_then(|t| t.profile.as_ref()).map(|p| p.id == pid).unwrap_or(false));
            if waiting {
                import_request_existing_columns(state, cx);
            }
        }
        ConnectPurpose::TestOnly => {
            let driver = cx.session.driver();
            let tx = cx.auth_tx.clone();
            let host = cx.host.clone();
            cx.session.spawn(async move {
                let res = driver.connect(&profile, &creds, ConnectionRole::Metadata).await;
                let result = match res {
                    Ok(mut c) => {
                        let msg = format!("Connected: {} ({})", c.engine().short_label(), c.engine().version);
                        let _ = c.close().await;
                        Ok(ResolvedCredentials::SqlLogin { user: msg, password: Secret::default() })
                    }
                    Err(e) => Err(format!("{e}{}", e.hint().map(|h| format!("\n{h}")).unwrap_or_default())),
                };
                let _ = tx.send(AuthDone { purpose: ConnectPurpose::TestOnly, profile, result, host_key: None });
                host.request_repaint();
            });
        }
    }
}

/// Test-connection result arrives through `on_auth_done` with purpose TestOnly and a
/// synthetic `SqlLogin{user: message}` — unpack it here.
pub fn on_test_result(state: &mut AppState, cx: &Ctx, done: &AuthDone) -> bool {
    if !matches!(done.purpose, ConnectPurpose::TestOnly) {
        return false;
    }
    if let Dialog::Connection(d) = &mut state.dialog {
        d.testing = false;
        d.test_result = Some(match &done.result {
            Ok(ResolvedCredentials::SqlLogin { user, .. }) => Ok(user.clone()),
            Ok(_) => Ok("Connected.".into()),
            Err(e) => Err(e.clone()),
        });
    }
    if let Err(e) = &done.result {
        crate::azure::offer_rule(state, cx, done.profile.clone(), ConnectPurpose::TestOnly, e);
    }
    true
}

/// A Kusto profile as the dialog has it, with the address taken apart and a sign-in that fits it.
fn kusto_target(p: &mut ConnectionProfile) -> Result<(), String> {
    let address = cobalt_driver::kusto::Address::parse(&p.server).map_err(|e| match e {
        cobalt_driver::DriverError::Connect(e) => e,
        e => e.to_string(),
    })?;
    // `https://cluster/database`, as other tools show it
    if p.database.is_none() {
        p.database = address.database;
    }
    p.server = address.base;
    p.port = None;
    // an emulator has no accounts
    if address.loopback {
        p.auth = AuthMethod::None;
    } else if matches!(p.auth, AuthMethod::SqlLogin { .. } | AuthMethod::WindowsIntegrated | AuthMethod::None) {
        return Err("Kusto connections sign in with Microsoft Entra.".into());
    }
    Ok(())
}

/// A DuckDB server's profile, with `quack:host:port` taken apart.
fn quack_target(p: &mut ConnectionProfile) -> Result<(), String> {
    let a = cobalt_driver::duckdb::quack::Address::parse(&p.server, p.port)?;
    p.server = a.host;
    p.port = Some(a.port);
    p.database = None;
    Ok(())
}

pub fn test_connection(state: &mut AppState, cx: &Ctx) {
    let Dialog::Connection(d) = &mut state.dialog else { return };
    let mut p = d.profile.clone();
    p.engine = engine_of(d);
    p.port = if p.is_file() { None } else { d.port_text.trim().parse().ok() };
    p.auth = auth_from_dialog(d);
    if p.engine == cobalt_core::EngineFamily::Kusto {
        if let Err(e) = kusto_target(&mut p) {
            d.test_result = Some(Err(e));
            return;
        }
    }
    if p.engine == cobalt_core::EngineFamily::Quack {
        if let Err(e) = quack_target(&mut p) {
            d.test_result = Some(Err(e));
            return;
        }
    }
    p.options.ssh = match ssh_from_dialog(d) {
        Ok(ssh) => ssh,
        Err(e) => {
            d.test_result = Some(Err(e));
            return;
        }
    };
    d.testing = true;
    d.test_result = None;
    if let AuthMethod::SqlLogin { user, .. } = &p.auth {
        let pw = if d.password.is_empty() {
            match &d.profile.auth {
                AuthMethod::SqlLogin { password: Some(r), .. } => cx.secrets.get(r).ok().flatten().unwrap_or_default(),
                _ => Secret::default(),
            }
        } else {
            Secret::new(d.password.clone())
        };
        let creds = ResolvedCredentials::SqlLogin { user: user.clone(), password: pw };
        finish_connect(state, cx, p, creds, ConnectPurpose::TestOnly);
    } else {
        begin_connect(state, cx, p, ConnectPurpose::TestOnly);
    }
}

/// Close a server's browsing session and forget its credentials and what it listed.
fn disconnect_server(state: &mut AppState, cx: &Ctx, id: ProfileId) {
    cx.session.send(Command::CloseMetadata { profile: id });
    let node = state.library.server(id);
    node.creds = None;
    node.databases = Loadable::NotLoaded;
    node.db_nodes.clear();
    node.expanded = false;
}

pub fn disconnect_tab(state: &mut AppState, cx: &Ctx, idx: usize) {
    if state.tabs.get(idx).map(|t| t.spark.is_some()).unwrap_or(false) {
        return crate::sparkq::disconnect(state, idx);
    }
    if let Some(t) = state.tabs.get_mut(idx) {
        cx.session.send(Command::Disconnect { tab: t.id });
        t.conn = ConnState::Disconnected;
        t.creds = None;
        // a run that waited for the connection doesn't start with a later one
        t.pending_run = None;
    }
}

// ---------------------------------------------------------------------------------------------
// Metadata
// ---------------------------------------------------------------------------------------------

pub fn request_meta(state: &mut AppState, cx: &Ctx, profile: ProfileId, kind: MetadataRequest, purpose: MetaPurpose) -> Option<RequestId> {
    let p = state.library.profile(profile).cloned()?;
    let creds = state.library.server(profile).creds.clone();
    let creds = match creds {
        Some(c) => c,
        None => {
            // not connected for metadata yet → connect first (the request is re-issued by the caller on expand)
            begin_connect(state, cx, p, ConnectPurpose::Tree { profile });
            return None;
        }
    };
    let req = cx.session.new_request();
    state.pending_meta.insert(req, PendingMeta { kind: kind.clone(), purpose });
    cx.session.send(Command::Metadata { req, profile: p, creds, kind });
    Some(req)
}

/// Values completion reads per column: at most this many distinct values …
pub const COMPLETION_VALUES: usize = 100;
/// … from the first this-many rows, so the cost stays bounded on a large table.
pub const COMPLETION_VALUES_SCAN: usize = 10_000;

/// Load the column values editor tabs asked for (`EditorState::values_request`) over the
/// profile's metadata connection; the answer lands in `MetaPurpose::CompletionValues`.
pub fn completion_values(state: &mut AppState, cx: &Ctx) {
    if !cx.settings.editor.completion_values {
        for t in state.tabs.iter_mut() {
            t.editor.values_request = None;
        }
        return;
    }
    let wanted: Vec<(TabId, ProfileId, cobalt_sql::ValueColumn)> = state
        .tabs
        .iter_mut()
        .filter_map(|t| {
            let vc = t.editor.values_request.take()?;
            let p = t.profile.as_ref()?.id;
            Some((t.id, p, vc))
        })
        .collect();
    for (tab, profile, vc) in wanted {
        let Some(t) = state.tab_mut(tab) else { continue };
        if t.editor.values_loading.contains(&vc.key) || t.editor.column_values.contains_key(&vc.key) {
            continue;
        }
        t.editor.values_loading.insert(vc.key.clone());
        let key = vc.key.clone();
        let req = MetadataRequest::SampleValues { obj: vc.object, column: vc.column, names: vc.names, limit: COMPLETION_VALUES, scan: COMPLETION_VALUES_SCAN };
        if request_meta(state, cx, profile, req, MetaPurpose::CompletionValues { tab, key: key.clone() }).is_none() {
            // not connected for metadata yet: forget the ask; the next keystroke asks again
            if let Some(t) = state.tab_mut(tab) {
                t.editor.values_loading.remove(&key);
            }
        }
    }
}

/// The Local sidebar's actions.
pub fn local_action(state: &mut AppState, cx: &Ctx, a: crate::actions::LocalAction) {
    use crate::actions::LocalAction as A;
    match a {
        A::Query(name) => tree_action(state, cx, TreeAction::LocalQuery(name)),
        A::Explore(name) => tree_action(state, cx, TreeAction::LocalExplore(name)),
        A::Diff(name) => tree_action(state, cx, TreeAction::LocalDiff(name)),
        A::Reveal(name) => tree_action(state, cx, TreeAction::LocalReveal(name)),
        A::Rename(name) => tree_action(state, cx, TreeAction::LocalRename(name)),
        A::Toggle(name) => tree_action(state, cx, TreeAction::LocalToggle(name)),
        A::InsertName(name) => tree_action(state, cx, TreeAction::InsertIntoEditor(crate::localq::quote(&name))),
        A::CopyName(name) => tree_action(state, cx, TreeAction::CopyText(name)),
        A::Forget(name) => state.dialog = Dialog::ConfirmForgetLocal { name },
        A::SaveScratch(name) => {
            let short = name.rsplit('.').next().unwrap_or(&name).to_string();
            state.dialog = Dialog::SaveScratch { from: crate::state::ScratchFrom::Table(name), name: cobalt_local::sanitize_name(&short) };
        }
        A::Refresh => crate::localq::refresh_all_catalogs(state, cx),
        A::RegisterFile => {
            if let Some(p) = rfd::FileDialog::new().add_filter("Data files", &["parquet", "csv", "tsv", "txt", "psv", "jsonl", "ndjson", "json", "arrow", "feather", "ipc"]).add_filter("All files", &["*"]).pick_file() {
                if let Err(e) = crate::localq::open_file_table(state, cx, &p) {
                    cx.toast(ToastKind::Error, e);
                }
            }
        }
        A::RegisterDelta => {
            if let Some(p) = rfd::FileDialog::new().pick_folder() {
                if let Err(e) = crate::localq::open_file_table(state, cx, &p) {
                    cx.toast(ToastKind::Error, e);
                }
            }
        }
    }
}

/// Forget / delete a local table after the confirmation.
pub fn forget_local_table(state: &mut AppState, cx: &Ctx, name: &str) {
    match cx.local.forget(name) {
        Ok(()) => {
            cx.toast(ToastKind::Info, format!("{name} forgotten"));
            crate::localq::refresh_all_catalogs(state, cx);
        }
        Err(e) => cx.toast(ToastKind::Error, e),
    }
}

pub fn tree_action(state: &mut AppState, cx: &Ctx, action: TreeAction) {
    match action {
        TreeAction::NewConnection { group } => open_connection_dialog(state, cx, None, group, None),
        TreeAction::OpenSqlite => pick_file_database(state, cx, false, None),
        TreeAction::NewGroup => {
            let next = Color::PALETTE[state.library.groups.len() % Color::PALETTE.len()];
            state.dialog = Dialog::Group { group: ServerGroup::new("", next), is_new: true };
        }
        TreeAction::EditGroup(id) => {
            if let Some(g) = state.library.group(id).cloned() {
                state.dialog = Dialog::Group { group: g, is_new: false };
            }
        }
        TreeAction::DeleteGroup(id) => state.dialog = Dialog::ConfirmDeleteGroup { group: id },
        TreeAction::EditProfile(id) => open_connection_dialog(state, cx, Some(id), None, None),
        TreeAction::DeleteProfile(id) => state.dialog = Dialog::ConfirmDeleteProfile { profile: id },
        TreeAction::EmptyScratch => state.dialog = Dialog::ConfirmEmptyScratch,
        TreeAction::CopyToSqlite { profile, obj } => table_to_sqlite(state, cx, profile, &obj),
        TreeAction::CopyToDuckDb { profile, obj } => table_to_file(state, cx, profile, &obj, "duckdb"),
        TreeAction::EditData { profile, obj } => crate::editq::open_table(state, cx, profile, &obj),
        TreeAction::LocalQuerySqlite { profile, obj } => {
            if let Some((path, engine)) = state.library.profile(profile).map(|p| (PathBuf::from(&p.server), p.engine)) {
                let r = match engine {
                    cobalt_core::EngineFamily::DuckDb => crate::localq::open_duckdb_table(state, cx, &path, &obj),
                    cobalt_core::EngineFamily::Bacpac => crate::localq::open_bacpac_table(state, cx, &path, &obj),
                    _ => crate::localq::open_sqlite_table(state, cx, &path, &obj.name),
                };
                if let Err(e) = r {
                    cx.toast(ToastKind::Error, e);
                }
            }
        }
        TreeAction::CheckBacpac(id) => {
            let i = new_query_tab(state, cx, Some(id), None, Some(("Check file".into(), CHECK_FILE.into())), true);
            state.active_tab = Some(i);
        }
        TreeAction::ConnectServer(id) => {
            if let Some(p) = state.library.profile(id).cloned() {
                begin_connect(state, cx, p, ConnectPurpose::Tree { profile: id });
            }
        }
        TreeAction::DisconnectServer(id) => disconnect_server(state, cx, id),
        TreeAction::RefreshServer(id) => {
            let node = state.library.server(id);
            node.db_nodes.clear();
            node.databases = Loadable::NotLoaded;
            if request_meta(state, cx, id, MetadataRequest::ListDatabases, MetaPurpose::Tree).is_some() {
                state.library.server(id).databases = Loadable::Loading;
            }
        }
        TreeAction::ToggleGroupBySchema(id) => {
            let node = state.library.server(id);
            node.group_by_schema = !node.group_by_schema;
        }
        TreeAction::ToggleSystemDbs(id) => {
            let node = state.library.server(id);
            node.show_system_dbs = !node.show_system_dbs;
        }
        TreeAction::ExpandDatabase { profile, database } | TreeAction::RefreshDatabase { profile, database } => {
            let _ = cx.store.invalidate_catalog(profile, Some(&database));
            if request_meta(state, cx, profile, MetadataRequest::ListObjects { database: database.clone() }, MetaPurpose::Tree).is_some() {
                let dbn = state.library.server(profile).db_nodes.entry(database).or_default();
                dbn.objects = Loadable::Loading;
                dbn.columns.clear();
                dbn.keys.clear();
                dbn.indexes.clear();
                dbn.parameters.clear();
            }
        }
        TreeAction::LoadTableStats { profile, obj } => {
            if request_meta(state, cx, profile, MetadataRequest::TableStats { obj: obj.clone() }, MetaPurpose::Tree).is_some() {
                let dbn = state.library.server(profile).db_nodes.entry(obj.database.clone()).or_default();
                dbn.stats.insert(obj.object_id.unwrap_or(0), Loadable::Loading);
            }
        }
        TreeAction::LoadObjectChildren { profile, obj, sub } => {
            let kind = match sub {
                SubFolder::Columns => MetadataRequest::ListColumns { obj: obj.clone() },
                SubFolder::Keys => MetadataRequest::ListKeys { obj: obj.clone() },
                SubFolder::Indexes => MetadataRequest::ListIndexes { obj: obj.clone() },
                SubFolder::Parameters => MetadataRequest::ListParameters { obj: obj.clone() },
            };
            if request_meta(state, cx, profile, kind, MetaPurpose::Tree).is_some() {
                let dbn = state.library.server(profile).db_nodes.entry(obj.database.clone()).or_default();
                let oid = obj.object_id.unwrap_or(0);
                match sub {
                    SubFolder::Columns => {
                        dbn.columns.insert(oid, Loadable::Loading);
                    }
                    SubFolder::Keys => {
                        dbn.keys.insert(oid, Loadable::Loading);
                    }
                    SubFolder::Indexes => {
                        dbn.indexes.insert(oid, Loadable::Loading);
                    }
                    SubFolder::Parameters => {
                        dbn.parameters.insert(oid, Loadable::Loading);
                    }
                }
            }
        }
        TreeAction::Dashboard(profile) => crate::dashboard::open_home(state, cx, profile),
        TreeAction::NewQuery { profile, database } => {
            new_query_tab(state, cx, Some(profile), database, None, false);
        }
        TreeAction::SparkQuery(entry) => {
            let (binding, names) = match entry {
                Some(e) => (Some(crate::sparkq::binding_for(&e)), Some((e.workspace_name.clone(), Some(e.lakehouse_name.clone())))),
                None => (None, None),
            };
            crate::sparkq::new_tab(state, cx, binding, names, None);
        }
        TreeAction::LocalQuery(name) => {
            let text = name.as_ref().map(|n| format!("SELECT *\nFROM {}\nLIMIT 100", crate::localq::quote(n)));
            let run = text.is_some();
            let i = crate::localq::new_tab(state, cx, text);
            state.active_tab = Some(i);
            if run {
                crate::localq::run(state, cx, i, RunMode::All);
            }
        }
        TreeAction::LocalReveal(name) => {
            let tab = cx.local.tables().into_iter().find(|t| t.name == name).and_then(|t| match t.source {
                cobalt_local::TableSource::Result { tab, .. } => Some(tab),
                _ => None,
            });
            if let Some(tab) = tab {
                if let Some(i) = state.tabs.iter().position(|t| t.id.to_string() == tab) {
                    state.active_tab = Some(i);
                }
            }
        }
        TreeAction::LocalRename(name) => state.dialog = Dialog::RenameLocalTable { to: name.clone(), name },
        TreeAction::LocalExplore(name) => {
            if let Err(e) = crate::exploreq::new_local_tab(state, cx, &name, None) {
                cx.toast(ToastKind::Warning, e);
            }
        }
        TreeAction::LocalDiff(name) => crate::localq::open_diff_dialog(state, cx, Some(name)),
        TreeAction::LocalDeleteScratch(name) => state.dialog = Dialog::ConfirmForgetLocal { name },
        TreeAction::Explore { profile, obj } => {
            crate::exploreq::new_sql_tab(state, cx, profile, obj.database.clone(), obj.schema.clone(), obj.name.clone());
        }
        TreeAction::LocalToggleRoot => state.local_root_expanded = !state.local_root_expanded,
        TreeAction::LocalToggle(name) => {
            if !state.local_expanded.remove(&name) {
                state.local_expanded.insert(name);
            }
        }
        TreeAction::TabularAdd => crate::tabular_root::edit_dialog(state, None),
        TreeAction::TabularEdit(id) => crate::tabular_root::edit_dialog(state, Some(id)),
        TreeAction::TabularRemove(id) => crate::tabular_root::remove_profile(state, cx, id),
        TreeAction::TabularToggleRoot => state.tabular.expanded = !state.tabular.expanded,
        TreeAction::TabularToggle(id) => {
            if !state.tabular.expanded_profiles.remove(&id) {
                state.tabular.expanded_profiles.insert(id);
                crate::tabular_root::load_catalogs(state, cx, id, false);
            }
        }
        TreeAction::TabularRefresh(id) => crate::tabular_root::load_catalogs(state, cx, id, true),
        TreeAction::TabularToggleModel(id, model) => {
            let key = (id, model.clone());
            if !state.tabular.expanded_models.remove(&key) {
                state.tabular.expanded_models.insert(key);
                if let Some(target) = state.tabular.profile(id).map(|p| p.target_for(&model)) {
                    state.model_tree_expanded.insert(format!("{}/tables", target.key()));
                    crate::tabularq::ensure_catalog(state, cx, &target);
                }
            }
        }
        TreeAction::TabularQuery(id, model) => {
            crate::tabular_root::query_tab(state, cx, id, &model);
        }
        TreeAction::TabularExplore(id, model) => {
            crate::tabular_root::explore_tab(state, cx, id, &model);
        }
        TreeAction::Model(a) => crate::fabric::model_action(state, cx, a),
        TreeAction::SparkChoose => state.dialog = Dialog::SparkLakehouse { tab_index: None, workspace: None },
        TreeAction::SparkSession(start) => {
            // the active Spark tab or notebook lends its binding; otherwise a plain session
            let bound = state.active_tab.filter(|&i| state.tabs[i].spark.is_some() || state.tabs[i].notebook.as_deref().map(|nb| nb.kernel == NotebookKernel::Spark).unwrap_or(false));
            if start {
                if let Some(i) = bound {
                    if matches!(crate::notebook::ensure_session(state, cx, i), Ok(false)) {
                        state.spark_start_tab = Some(state.tabs[i].id); // retried by sparkq::tick
                    }
                } else if let Err(crate::kernel::StartError::NotProvisioned) = crate::kernel::start(&mut state.kernel, cx.settings, cx.paths, cx.host, None) {
                    cx.toast(ToastKind::Warning, crate::kernel::not_installed_text(cx.settings));
                    state.settings_open = true;
                    state.settings_scroll_to = Some("Spark runtime");
                }
            } else {
                crate::kernel::stop(&mut state.kernel);
            }
        }
        TreeAction::SelectTop { profile, obj } => {
            let n = cx.settings.execution.select_top_n;
            let cols = state.library.servers.get(&profile).and_then(|s| s.db_nodes.get(&obj.database)).and_then(|d| d.columns.get(&obj.object_id.unwrap_or(0))).and_then(|l| l.get()).cloned();
            let file = state.library.profile(profile).map(|p| p.engine.double_quotes()).unwrap_or(false);
            // a bacpac has no values for computed columns
            let bacpac = state.library.profile(profile).is_some_and(|p| p.engine == cobalt_core::EngineFamily::Bacpac);
            let cols = cols.map(|c| c.into_iter().filter(|c| !bacpac || !c.is_computed).collect::<Vec<_>>());
            let target = quoted_object(state.library.profile(profile), &obj);
            let kusto = state.library.profile(profile).is_some_and(|p| p.engine == cobalt_core::EngineFamily::Kusto);
            let sql = if kusto {
                format!("{target}\n| take {n}")
            } else if file {
                let qc = |c: &str| format!("\"{}\"", c.replace('"', "\"\""));
                match cols {
                    Some(cols) if !cols.is_empty() => format!("SELECT\n    {}\nFROM {target}\nLIMIT {n}", cols.iter().map(|c| qc(&c.name)).collect::<Vec<_>>().join(",\n    ")),
                    _ => format!("SELECT *\nFROM {target}\nLIMIT {n}"),
                }
            } else {
                match cols {
                    Some(cols) if !cols.is_empty() => format!("SELECT TOP ({n})\n    {}\nFROM {target}", cols.iter().map(|c| quote_ident(&c.name)).collect::<Vec<_>>().join(",\n    ")),
                    _ => format!("SELECT TOP ({n}) *\nFROM {target}"),
                }
            };
            let title = if obj.schema.is_empty() { format!("{} (top {n})", obj.name) } else { format!("{}.{} (top {n})", obj.schema, obj.name) };
            new_query_tab(state, cx, Some(profile), Some(obj.database.clone()), Some((title, sql)), true);
        }
        TreeAction::Script { profile, obj, kind } => {
            let title = format!("{}.{} ({:?})", obj.schema, obj.name, kind).to_uppercase();
            request_meta(state, cx, profile, MetadataRequest::Script { obj: obj.clone(), kind }, MetaPurpose::ScriptToTab { title, profile, database: obj.database.clone(), run: false });
        }
        TreeAction::CopyText(s) => {
            cx.host.copy_text(s);
            state.flash("Copied");
        }
        TreeAction::InsertIntoEditor(s) => insert_at_cursor(state, &s),
        TreeAction::ImportFile { profile, database } => {
            // a tab on that database; the dialog opens once it is connected
            let idx = new_query_tab(state, cx, Some(profile), Some(database), None, false);
            if let Some(t) = state.tabs.get_mut(idx) {
                if t.conn.is_connected() {
                    open_import_dialog(state, cx, idx, None);
                } else {
                    t.pending_import = true;
                }
            }
        }
        TreeAction::ExtractDacpac { profile, database } => crate::dacpac::extract(state, cx, profile, &database, None),
        TreeAction::ExportBacpac { profile, database } => crate::bacpac::export(state, cx, profile, &database, None),
        TreeAction::ImportBacpac { profile, database } => crate::bacpac::import(state, cx, profile, database.as_deref(), None),
        TreeAction::PublishDacpac { profile, database } => crate::dacpac::publish(state, cx, profile, &database, None),
        TreeAction::QueryStore { profile, database, view } => crate::querystore::view_tab(state, cx, profile, &database, view),
        TreeAction::MoveProfile { profile, group } => move_profile(state, cx, profile, group),
        TreeAction::PlaceProfile { profile, before } => place_profile(state, cx, profile, before),
        TreeAction::PlaceGroup { group, before } => place_group(state, cx, group, before),
    }
}

pub fn insert_at_cursor(state: &mut AppState, s: &str) {
    if state.active_tab.is_none() {
        state.new_tab();
    }
    if let Some(t) = state.active_mut() {
        let byte = char_to_byte(&t.text, t.editor.cursor);
        let after = t.editor.cursor + s.chars().count();
        t.editor.pending_edit = Some(PendingEdit::Replace { start: byte, end: byte, text: s.to_string(), cursor_after: Some(after) });
    }
}

// ---------------------------------------------------------------------------------------------
// Tabs
// ---------------------------------------------------------------------------------------------

/// Open a new tab (optionally with text) connected to `profile`/`database`; optionally run it.
pub fn new_query_tab(state: &mut AppState, cx: &Ctx, profile: Option<ProfileId>, database: Option<String>, content: Option<(String, String)>, run_after: bool) -> usize {
    let idx = state.new_tab();
    let tab_id = state.tabs[idx].id;
    if let Some((title, text)) = content {
        let t = &mut state.tabs[idx];
        t.title = title;
        t.custom_title = true;
        t.text = text;
        t.mark_saved();
    }
    state.tabs[idx].editor.request_focus = true;
    if let Some(pid) = profile.and_then(|id| state.library.profile(id).cloned()) {
        state.tabs[idx].pending_run = if run_after { Some(RunMode::All) } else { None };
        // reuse the tree's credentials when we have them
        let creds = state.library.servers.get(&pid.id).and_then(|s| s.creds.clone());
        match creds {
            Some(c) => finish_connect(state, cx, pid, c, ConnectPurpose::Tab { tab: tab_id, database }),
            None => begin_connect(state, cx, pid, ConnectPurpose::Tab { tab: tab_id, database }),
        }
    }
    idx
}

pub fn close_tab(state: &mut AppState, cx: &Ctx, idx: usize, force: bool) {
    let Some(t) = state.tabs.get(idx) else { return };
    if t.is_dirty() && !force && (t.is_notebook() || t.is_dashboard() || !t.text.trim().is_empty()) {
        state.dialog = Dialog::ConfirmClose { tab_index: idx };
        return;
    }
    crate::dashboard::close(state, cx, idx);
    let mut t = state.tabs.remove(idx);
    cx.session.send(Command::Disconnect { tab: t.id });
    crate::localq::on_tab_closed(cx, &t);
    crate::kernel::drop_context(&mut state.kernel, t.id);
    if t.spark.is_some() || t.notebook.as_deref().map(|nb| nb.kernel == NotebookKernel::Spark).unwrap_or(false) {
        crate::notebook::on_spark_notebook_closed(state, cx);
    }
    // keep a restorable snapshot
    let text = if t.is_notebook() { snapshot_document(&mut t, cx.settings.notebooks.max_output_rows, &state.formatter).unwrap_or_default() } else { t.text.clone() };
    let mut snap = TabSnapshot::new(t.id, t.title.clone(), text);
    snap.profile_id = t.profile.as_ref().map(|p| p.id);
    snap.database = snapshot_database(&t);
    snap.cursor = t.editor.cursor;
    snap.results_side = t.results_side.unwrap_or(false);
    snap.file_path = t.file_path.clone();
    let _ = cx.store.save_tab(&snap);
    let _ = cx.store.close_tab(t.id);
    state.recently_closed_count += 1;
    // the group hands over to the neighbouring tab; an emptied group goes
    state.layout.remove_tab(t.id);
    state.active_tab = state.layout.active_tab().and_then(|id| state.tab_index(id));
}

/// Move a tab within or between strips, or into a new group (`Target::Split`). An index of
/// `usize::MAX` means the end of the strip.
pub fn move_tab(state: &mut AppState, tab: TabId, target: crate::layout::Target) {
    use crate::layout::Target;
    let pins: std::collections::HashSet<TabId> = state.tabs.iter().filter(|t| t.pinned).map(|t| t.id).collect();
    let target = match target {
        Target::Strip { group, index } if index == usize::MAX => Target::Strip { group, index: state.layout.group_tabs(group).len() },
        t => t,
    };
    if state.layout.move_tab(tab, target, &|t| pins.contains(&t)) {
        state.active_tab = state.layout.active_tab().and_then(|id| state.tab_index(id));
        state.focus = Focus::Editor;
        if let Some(i) = state.active_tab {
            state.tabs[i].editor.request_focus = true;
        }
    }
}

/// Close every unpinned tab of a group (the dirty ones are confirmed together).
pub fn close_group(state: &mut AppState, cx: &Ctx, gid: crate::layout::GroupId) {
    let victims: Vec<TabId> = state.layout.group_tabs(gid).into_iter().filter(|id| state.tab_index(*id).map(|i| !state.tabs[i].pinned).unwrap_or(false)).collect();
    close_many(state, cx, victims);
}

/// Close these tabs: clean ones at once, dirty ones after one confirmation for all of them.
pub fn close_many(state: &mut AppState, cx: &Ctx, victims: Vec<TabId>) {
    let dirty: Vec<String> = victims.iter().filter_map(|id| state.tab_index(*id).map(|i| &state.tabs[i])).filter(|t| t.is_dirty() && (t.is_notebook() || t.is_dashboard() || !t.text.trim().is_empty())).map(|t| t.title.clone()).collect();
    if victims.is_empty() {
        return;
    }
    if dirty.is_empty() {
        close_tabs(state, cx, &victims);
    } else {
        state.dialog = Dialog::ConfirmCloseMany { tab_ids: victims, dirty };
    }
}

/// Close these tabs without asking (the caller confirmed the dirty ones); pinned tabs stay.
pub fn close_tabs(state: &mut AppState, cx: &Ctx, ids: &[TabId]) {
    for id in ids {
        if let Some(idx) = state.tab_index(*id) {
            if !state.tabs[idx].pinned {
                close_tab(state, cx, idx, true);
            }
        }
    }
}

pub fn reopen_closed_tab(state: &mut AppState, cx: &Ctx) {
    let Ok(list) = cx.store.recently_closed(1) else { return };
    let Some(snap) = list.into_iter().next() else { return };
    let _ = cx.store.restore_tab(snap.tab_id);
    let idx = state.new_tab();
    let t = &mut state.tabs[idx];
    t.id = snap.tab_id;
    t.title = snap.title;
    t.custom_title = true;
    t.text = snap.text;
    t.file_path = snap.file_path;
    t.editor.pending_edit = Some(PendingEdit::SetCursor(snap.cursor));
    t.results_side = if snap.results_side { Some(true) } else { None };
    let is_nb = t.file_path.as_ref().map(|p| crate::notebook::is_notebook_path(p)).unwrap_or(false) || cobalt_notebook::Notebook::looks_like_ipynb(&t.text);
    if is_nb && crate::notebook::restore_from_snapshot(t) {
        if let Some(nb) = t.notebook.as_deref_mut() {
            nb.dirty = true; // closed without saving: still unsaved
        }
        t.snapshot_hash = hash_text("");
        if let Some(pid) = snap.profile_id.and_then(|id| state.library.profile(id).cloned()) {
            state.tabs[idx].profile = Some(pid);
            state.tabs[idx].last_database = snap.database;
        }
        return;
    }
    t.mark_saved();
    let tab_id = t.id;
    if let Some(l) = snap.database.as_deref().and_then(crate::localq::from_snapshot) {
        t.local = Some(l);
        return;
    }
    if let Some(sp) = snap.database.as_deref().and_then(crate::sparkq::from_snapshot) {
        t.spark = Some(sp);
        return;
    }
    if let Some((target, spec)) = snap.database.as_deref().and_then(crate::exploreq::from_snapshot) {
        t.tabular = Some(crate::state::TabularTab::new(target.clone()));
        crate::exploreq::restore(t, spec);
        crate::exploreq::retitle(t);
        crate::tabularq::ensure_catalog(state, cx, &target);
        return;
    }
    if let Some(spec) = snap.database.as_deref().and_then(crate::exploreq::from_sql_snapshot) {
        let database = spec.source.as_ref().and_then(|s| s.sql_table()).map(|(_, db, _, _)| db.to_string());
        crate::exploreq::restore(t, spec);
        crate::exploreq::retitle(t);
        if let Some(pid) = snap.profile_id.and_then(|id| state.library.profile(id).cloned()) {
            begin_connect(state, cx, pid, ConnectPurpose::Tab { tab: tab_id, database });
        }
        return;
    }
    if let Some(tt) = snap.database.as_deref().and_then(crate::tabularq::from_snapshot) {
        let target = tt.target.clone();
        t.tabular = Some(tt);
        crate::tabularq::ensure_catalog(state, cx, &target);
        return;
    }
    if let Some(pid) = snap.profile_id.and_then(|id| state.library.profile(id).cloned()) {
        begin_connect(state, cx, pid, ConnectPurpose::Tab { tab: tab_id, database: snap.database });
    }
}

/// The notebook document for a hot-exit snapshot: the Fabric item it came from rides along in
/// `metadata.cobalt` so the binding survives a restart (stripped again on restore).
pub(crate) fn snapshot_document(t: &mut EditorTab, max_rows: u64, fmt: &cobalt_results::CellFormatter) -> Option<String> {
    let mut doc = crate::notebook::document(t, max_rows, fmt)?;
    if let Some(fi) = &t.fabric_item {
        let mut c = serde_json::Map::new();
        c.insert("fabric_item".into(), serde_json::json!({"id": fi.item.id, "workspace_id": fi.item.workspace_id, "display_name": fi.item.display_name, "item_type": fi.item.item_type, "platform": fi.platform}));
        doc.metadata.insert("cobalt".into(), serde_json::Value::Object(c));
    }
    Some(doc.to_ipynb())
}

/// What a snapshot keeps in `database`: what a Spark, Explore, DAX or local tab is bound to, else
/// the database the tab is on, or goes to when it connects.
fn snapshot_database(t: &EditorTab) -> Option<String> {
    crate::sparkq::snapshot_binding(t).or_else(|| crate::exploreq::snapshot_binding(t)).or_else(|| crate::tabularq::snapshot_binding(t)).or_else(|| crate::localq::snapshot_binding(t)).or_else(|| t.reconnect_database())
}

/// Persist unsaved tab contents (hot exit). Cheap: only tabs whose text changed since the last snapshot.
pub fn snapshot_tabs(state: &mut AppState, cx: &Ctx, force: bool) {
    let fmt = state.formatter.clone();
    let max_rows = cx.settings.notebooks.max_output_rows;
    for t in &mut state.tabs {
        let text = if t.is_notebook() {
            if !force && !t.is_dirty() && t.snapshot_hash != hash_text("") {
                continue;
            }
            match snapshot_document(t, max_rows, &fmt) {
                Some(text) => text,
                None => continue,
            }
        } else {
            t.text.clone()
        };
        let h = hash_text(&text);
        if force || h != t.snapshot_hash {
            let mut snap = TabSnapshot::new(t.id, t.title.clone(), text);
            snap.profile_id = t.profile.as_ref().map(|p| p.id);
            snap.database = snapshot_database(t);
            snap.cursor = t.editor.cursor;
            snap.results_side = t.results_side.unwrap_or(false);
    snap.results_side = t.results_side.unwrap_or(false);
            snap.file_path = t.file_path.clone();
            if cx.store.save_tab(&snap).is_ok() {
                t.snapshot_hash = h;
            }
        }
    }
    // the editor groups (which tabs sit where, the splits) go with the tabs
    if (force || state.layout.generation() != state.layout_saved_generation) && cx.store.set_kv("layout", &state.layout.to_json()).is_ok() {
        state.layout_saved_generation = state.layout.generation();
    }
    state.last_hot_exit_save = Instant::now();
}

pub fn restore_tabs(state: &mut AppState, cx: &Ctx) {
    let Ok(open) = cx.store.load_open_tabs() else { return };
    let mut restored_models: Vec<cobalt_core::tabular::TabularTarget> = Vec::new();
    for snap in open {
        let idx = state.new_tab();
        let t = &mut state.tabs[idx];
        t.id = snap.tab_id;
        t.title = snap.title;
        t.custom_title = !(t.title.starts_with("SQLQuery_") || t.title.starts_with("SparkSQL_") || t.title.starts_with("DAX_") || t.title.starts_with("Explore_") || snap.database.as_deref().map(|d| d.starts_with("explore")).unwrap_or(false));
        if let Some(n) = t.title.strip_prefix("SQLQuery_").or_else(|| t.title.strip_prefix("SparkSQL_")).or_else(|| t.title.strip_prefix("DAX_")).or_else(|| t.title.strip_prefix("Explore_")).and_then(|r| r.split([' ', '·']).next()).and_then(|n| n.parse::<usize>().ok()) {
            t.untitled_index = n;
            state.next_untitled = state.next_untitled.max(n + 1);
        }
        if let Some(l) = snap.database.as_deref().and_then(crate::localq::from_snapshot) {
            t.local = Some(l);
        }
        if let Some(sp) = snap.database.as_deref().and_then(crate::sparkq::from_snapshot) {
            t.spark = Some(sp);
        }
        if let Some((target, spec)) = snap.database.as_deref().and_then(crate::exploreq::from_snapshot) {
            restored_models.push(target.clone());
            t.tabular = Some(crate::state::TabularTab::new(target));
            crate::exploreq::restore(t, spec);
        } else if let Some(spec) = snap.database.as_deref().and_then(crate::exploreq::from_sql_snapshot) {
            t.last_database = spec.source.as_ref().and_then(|s| s.sql_table()).map(|(_, db, _, _)| db.to_string());
            crate::exploreq::restore(t, spec);
        } else if let Some(tt) = snap.database.as_deref().and_then(crate::tabularq::from_snapshot) {
            restored_models.push(tt.target.clone());
            t.tabular = Some(tt);
        } else if t.local.is_none() && t.spark.is_none() {
            t.last_database = snap.database;
        }
        t.text = snap.text;
        t.file_path = snap.file_path.clone();
        t.editor.cursor = snap.cursor;
        t.results_side = if snap.results_side { Some(true) } else { None };
        t.snapshot_hash = hash_text(&t.text);
        let is_nb = snap.file_path.as_ref().map(|p| crate::notebook::is_notebook_path(p)).unwrap_or(false) || cobalt_notebook::Notebook::looks_like_ipynb(&t.text);
        if is_nb && crate::notebook::restore_from_snapshot(t) {
            // dirty unless the file on disk has the same document
            let same = snap.file_path.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|disk| cobalt_notebook::Notebook::parse(&disk).ok()).map(|disk| t.notebook.as_ref().map(|nb| nb.nb == disk).unwrap_or(false)).unwrap_or(false);
            if let Some(nb) = t.notebook.as_deref_mut() {
                nb.dirty = !same;
            }
        } else if let Some(path) = &snap.file_path {
            if let Ok(disk) = std::fs::read_to_string(path) {
                if disk == t.text {
                    t.mark_saved();
                }
            }
        }
        // remember which profile it was on; connect lazily on first run, to the same database
        if let Some(p) = snap.profile_id.and_then(|id| state.library.profile(id).cloned()) {
            t.profile = Some(p);
            t.pending_run = None;
        }
    }
    // the saved editor groups; tabs the layout does not name join the active group at the end
    let ids: Vec<TabId> = state.tabs.iter().map(|t| t.id).collect();
    if let Ok(Some(json)) = cx.store.get_kv::<String>("layout") {
        if let Some(l) = crate::layout::Layout::from_json(&json, &ids) {
            state.layout = l;
        }
    }
    state.layout.sync(&ids, true);
    state.active_tab = state.layout.active_tab().and_then(|id| state.tab_index(id)).or(if state.tabs.is_empty() { None } else { Some(0) });
    state.layout_saved_generation = 0;
    for target in restored_models {
        crate::tabularq::ensure_catalog(state, cx, &target);
    }
}

/// Open a file; a preview (a single click in the Files sidebar) reuses the active group's
/// preview tab, when there is one that was not edited or run, and marks the tab as a preview.
pub fn open_file_as(state: &mut AppState, cx: &Ctx, path: PathBuf, preview: bool) {
    if let Some(i) = state.tabs.iter().position(|t| t.file_path.as_ref() == Some(&path)) {
        state.active_tab = Some(i);
        if !preview {
            state.tabs[i].preview = false; // a double-click keeps it
        }
        return;
    }
    // everything that is not text opens the way a drop does: a data file as a local table, a
    // database file as a connection, a workbook in the import dialog, a Spark / DAX query in
    // its own tab kind
    match crate::drop::classify(&path) {
        crate::drop::DropAction::Query { kind: crate::drop::QueryKind::Unknown | crate::drop::QueryKind::TSql, .. } | crate::drop::DropAction::Unsupported | crate::drop::DropAction::Folder => {}
        _ => {
            crate::drop::drop_files(state, cx, std::slice::from_ref(&path));
            return;
        }
    }
    let plain = !cobalt_core::DashboardFile::is_dashboard_path(&path) && !cobalt_core::explore::ExploreSpec::is_explore_path(&path) && !crate::notebook::is_notebook_path(&path) && !path.extension().map(|e| e.eq_ignore_ascii_case("sqlplan")).unwrap_or(false);
    if !(preview && plain && cx.settings.appearance.preview_tabs) {
        return open_file(state, cx, Some(path));
    }
    let gid = state.layout.active_group();
    let reuse = state.layout.group_tabs(gid).into_iter().filter_map(|id| state.tab_index(id)).find(|i| state.tabs[*i].preview && !state.tabs[*i].is_dirty() && state.tabs[*i].run.is_none());
    match reuse {
        Some(i) => {
            crate::drop::load_into_tab(state, cx, i, &path);
            state.tabs[i].preview = true;
            state.active_tab = Some(i);
        }
        None => {
            let before = state.tabs.len();
            open_file(state, cx, Some(path));
            if state.tabs.len() > before {
                if let Some(i) = state.active_tab {
                    state.tabs[i].preview = true;
                }
            }
        }
    }
}

/// The table a tab's result reads, when its query is a single-table SELECT on a connection.
fn result_table(t: &EditorTab) -> Option<cobalt_core::ObjectRef> {
    let p = t.profile.as_ref()?;
    if t.spark.is_some() || t.tabular.is_some() || t.local.is_some() {
        return None;
    }
    let (schema, name) = crate::editq::single_table_parts(&t.run.as_ref()?.script)?;
    let schema = schema.unwrap_or_else(|| p.engine.default_schema().to_string());
    let database = t.conn.database().map(str::to_string).or_else(|| p.database.clone()).unwrap_or_else(|| "main".into());
    Some(cobalt_core::ObjectRef { database, schema, name, kind: cobalt_core::ObjectKind::Table, object_id: None })
}

/// Ask for the foreign keys of a result's table (both ways), once per result set.
pub fn load_links(state: &mut AppState, cx: &Ctx, idx: usize, set: usize) {
    let Some(t) = state.tabs.get(idx) else { return };
    let Some(run) = t.run.as_ref() else { return };
    if run.result_sets.get(set).map(|v| v.links.is_some()).unwrap_or(true) {
        return;
    }
    let (tab, run_id) = (t.id, run.id);
    let Some(obj) = result_table(t) else {
        if let Some(v) = state.tabs[idx].run.as_mut().and_then(|r| r.result_sets.get_mut(set)) {
            v.links = Some(Loadable::Failed("the query does not read a single table".into()));
        }
        return;
    };
    let Some(pid) = t.profile.as_ref().map(|p| p.id) else { return };
    state.pending_link_table.insert((tab, set), obj.clone());
    if let Some(v) = state.tabs[idx].run.as_mut().and_then(|r| r.result_sets.get_mut(set)) {
        v.links = Some(Loadable::Loading);
    }
    if request_meta(state, cx, pid, MetadataRequest::TableLinks { obj }, MetaPurpose::GridLinks { tab, run: run_id, set }).is_none() {
        // not connected for metadata yet: the next menu or form opening asks again
        if let Some(v) = state.tabs[idx].run.as_mut().and_then(|r| r.result_sets.get_mut(set)) {
            v.links = None;
        }
    }
}

/// Open the referenced row behind a foreign key, or the related rows of another table, in a
/// new query tab on the same connection and database (run).
pub fn open_link(state: &mut AppState, cx: &Ctx, idx: usize, set: usize, row: usize, link: crate::results::rowform::LinkKind) {
    use crate::results::filters::SqlFlavor;
    let fmt = state.formatter.clone();
    let Some(t) = state.tabs.get(idx) else { return };
    let Some(v) = t.run.as_ref().and_then(|r| r.result_sets.get(set)) else { return };
    let Some(Loadable::Loaded(links)) = v.links.as_ref().map(|l| match l { Loadable::Loaded(x) => Loadable::Loaded(x.clone()), _ => Loadable::NotLoaded }) else {
        cx.toast(ToastKind::Info, "The table's keys are still loading; try again in a moment.");
        return;
    };
    let Some(p) = t.profile.clone() else { return };
    let flavor = match p.engine {
        cobalt_core::EngineFamily::Tds => SqlFlavor::TSql,
        cobalt_core::EngineFamily::Postgres => SqlFlavor::Ansi { pg: true },
        _ => SqlFlavor::Ansi { pg: false },
    };
    let plain = cobalt_export::export_formatter(&fmt);
    let rs = v.rs.clone();
    let value = |name: &str| -> Option<Option<String>> {
        let c = rs.columns.iter().position(|c| c.name.eq_ignore_ascii_case(name))?;
        Some(if rs.is_null(row, c) { None } else { Some(rs.cell_text(row, c, &plain).to_string()) })
    };
    match crate::results::rowform::link_sql(&links, &link, &value, &rs.columns, flavor, p.engine == cobalt_core::EngineFamily::Tds) {
        Ok((target, sql)) => {
            let database = if p.is_file() { None } else { t.conn.database().map(str::to_string) };
            new_query_tab(state, cx, Some(p.id), database, Some((target.name.clone(), sql)), true);
        }
        Err(e) => cx.toast(ToastKind::Warning, e),
    }
}

/// Top values: a filter on one display value (replacing other filters on that column when
/// keeping, adding to them when hiding).
pub fn top_value_filter(state: &mut AppState, cx: &Ctx, idx: usize, set: usize, column: usize, value: String, exclude: bool) {
    let Some(v) = state.tabs.get(idx).and_then(|t| t.run.as_ref()).and_then(|r| r.result_sets.get(set)) else { return };
    let mut spec = v.grid.view.clone();
    if !exclude {
        spec.filters.retain(|f| f.column != column);
    }
    spec.filters.push(cobalt_results::ColumnFilter { column, op: if exclude { cobalt_results::FilterOp::NotEquals(value) } else { cobalt_results::FilterOp::Equals(value) } });
    results_action(state, cx, idx, crate::actions::ResultsAction::ApplyView { set, spec });
    // the counts follow the new view
    if let Some(v) = state.tabs.get_mut(idx).and_then(|t| t.run.as_mut()).and_then(|r| r.result_sets.get_mut(set)) {
        if v.grid.top_values.is_some() {
            crate::results::filters::open_top_values(v, column);
        }
    }
}

/// The filter builder: its conditions as the grid's view, or written into the query's WHERE
/// clause and run (the grid's own filters are cleared then: the server did the work).
pub fn apply_builder(state: &mut AppState, cx: &Ctx, idx: usize, set: usize, to_query: bool) {
    use crate::results::filters::{add_where, where_condition, SqlFlavor};
    let Some(t) = state.tabs.get(idx) else { return };
    let Some(v) = t.run.as_ref().and_then(|r| r.result_sets.get(set)) else { return };
    let Some(b) = v.grid.builder.clone() else { return };
    if !to_query {
        let spec = b.to_view(&v.grid.view);
        results_action(state, cx, idx, crate::actions::ResultsAction::ApplyView { set, spec });
        return;
    }
    let flavor = match t.profile.as_ref().map(|p| p.engine) {
        Some(cobalt_core::EngineFamily::Tds) => SqlFlavor::TSql,
        Some(cobalt_core::EngineFamily::Postgres) => SqlFlavor::Ansi { pg: true },
        Some(_) => SqlFlavor::Ansi { pg: false },
        None => SqlFlavor::Backtick,
    };
    let script = t.run.as_ref().map(|r| r.script.clone()).unwrap_or_default();
    let result = where_condition(&b, &v.rs.columns, flavor).ok_or_else(|| "Add a condition first.".to_string()).and_then(|cond| add_where(&script, &cond));
    match result {
        Ok(sql) => {
            let t = &mut state.tabs[idx];
            if let Some(v) = t.run.as_mut().and_then(|r| r.result_sets.get_mut(set)) {
                if let Some(b) = v.grid.builder.as_mut() {
                    b.error = None;
                    b.open = false;
                }
            }
            t.text = sql;
            run_sql(state, cx, idx, RunMode::All);
        }
        Err(e) => {
            if let Some(b) = state.tabs[idx].run.as_mut().and_then(|r| r.result_sets.get_mut(set)).and_then(|v| v.grid.builder.as_mut()) {
                b.error = Some(e);
            }
        }
    }
}

/// Keep a finished run in the tab's history (one with result sets or an error; an empty
/// command run is not worth a chip), newest first, evicting the oldest unstarred beyond
/// `PAST_RUNS_KEPT`.
pub fn keep_past_run(t: &mut EditorTab, run: RunView) {
    if run.is_live() || (run.result_sets.is_empty() && !run.has_error()) || run.export_target.is_some() {
        return;
    }
    // by time, newest first: the run that goes back may be older than the ones kept (it was an
    // earlier run brought into view)
    let at = t.past_runs.iter().position(|p| p.run.started_at <= run.started_at).unwrap_or(t.past_runs.len());
    t.past_runs.insert(at, crate::state::PastRun { run, starred: false });
    while t.past_runs.iter().filter(|p| !p.starred).count() > crate::state::PAST_RUNS_KEPT {
        if let Some(i) = t.past_runs.iter().rposition(|p| !p.starred) {
            t.past_runs.remove(i);
        }
    }
}

/// Swap an earlier run into view; the one that was in view goes back among the earlier runs at
/// its own time (the strip, [`crate::state::EditorTab::run_chips`], keeps its order).
pub fn show_past_run(state: &mut AppState, idx: usize, i: usize) {
    let Some(t) = state.tabs.get_mut(idx) else { return };
    if t.is_running() || i >= t.past_runs.len() {
        return;
    }
    let past = t.past_runs.remove(i);
    let starred = past.starred;
    if let Some(cur) = t.run.replace(past.run) {
        // the run that was current goes back in at the same place, keeping the order by time
        // with its star: a starred run stays starred when another one is shown
        t.past_runs.push(crate::state::PastRun { run: cur, starred: t.current_run_starred });
        t.past_runs.sort_by(|a, b| b.run.started_at.cmp(&a.run.started_at));
    }
    t.current_run_starred = starred;
    t.results_visible = true;
}

pub fn open_file(state: &mut AppState, cx: &Ctx, path: Option<PathBuf>) {
    let path = match path {
        Some(p) => p,
        None => match rfd::FileDialog::new()
            .add_filter("Everything Cobalt opens", &["sql", "ipynb", "py", "sqlplan", "csv", "tsv", "txt", "parquet", "pq", "arrow", "feather", "ipc", "jsonl", "ndjson", "json", "xlsx", "xlsm", "xls", "sqlite", "db", "duckdb", "bacpac", "dax", "hql"])
            .add_filter("SQL and notebooks", &["sql", "ipynb", "py"])
            .add_filter("Data files", &["csv", "tsv", "txt", "parquet", "pq", "arrow", "feather", "ipc", "jsonl", "ndjson", "xlsx", "xlsm", "xls"])
            .add_filter("Database files", &["sqlite", "db", "sqlite3", "db3", "duckdb", "ddb", "bacpac"])
            .add_filter("Execution plan", &["sqlplan"])
            .add_filter("All files", &["*"])
            .pick_file()
        {
            // picked by hand: the file opens as what it is (a CSV as a local table, a database
            // file as a connection), the way a drop or the Files sidebar would open it
            Some(p) => return open_file_as(state, cx, p, false),
            None => return,
        },
    };
    if cobalt_core::DashboardFile::is_dashboard_path(&path) {
        crate::dashboard::open_path(state, cx, path);
        return;
    }
    if cobalt_core::explore::ExploreSpec::is_explore_path(&path) {
        crate::exploreq::open_path(state, cx, &path);
        return;
    }
    if path.extension().map(|e| e.eq_ignore_ascii_case("sqlplan")).unwrap_or(false) {
        open_plan_file(state, cx, path);
        return;
    }
    if crate::notebook::open_path(state, cx, path.clone()) {
        return;
    }
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            let text = text.strip_prefix('\u{feff}').map(str::to_string).unwrap_or(text);
            if let Some(i) = state.tabs.iter().position(|t| t.file_path.as_ref() == Some(&path)) {
                state.active_tab = Some(i);
                return;
            }
            let idx = state.new_tab();
            let t = &mut state.tabs[idx];
            t.title = path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "file.sql".into());
            t.custom_title = true;
            t.text = text;
            t.file_path = Some(path);
            t.mark_saved();
            t.editor.request_focus = true;
        }
        Err(e) => cx.toast(ToastKind::Error, format!("Could not open file: {e}")),
    }
}

pub fn open_plan_file(state: &mut AppState, cx: &Ctx, path: PathBuf) {
    match std::fs::read_to_string(&path) {
        Ok(xml) => {
            let idx = state.new_tab();
            let t = &mut state.tabs[idx];
            t.title = path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "plan.sqlplan".into());
            t.custom_title = true;
            let mut run = RunView::new(RunId(0));
            run.state = RunViewState::Done;
            let mut pv = PlanView::new(xml);
            pv.statement_index = 0;
            run.plans.push(pv);
            t.run = Some(run);
            t.results_tab = ResultsTab::Plan;
            t.results_fraction = 0.9;
            t.text = "-- Execution plan opened from file. Query text is inside the plan.".into();
            t.mark_saved();
        }
        Err(e) => cx.toast(ToastKind::Error, format!("Could not open plan: {e}")),
    }
}

pub fn save_file(state: &mut AppState, cx: &Ctx, idx: usize, save_as: bool) {
    let Some(t) = state.tabs.get(idx) else { return };
    if t.is_notebook() {
        return crate::notebook::save(state, cx, idx, save_as);
    }
    if t.is_dashboard() {
        return crate::dashboard::save(state, cx, idx, save_as);
    }
    if t.is_explore() {
        crate::exploreq::save(state, cx, idx, save_as);
        return;
    }
    let path = match (&t.file_path, save_as) {
        (Some(p), false) => p.clone(),
        _ => {
            let mut dlg = rfd::FileDialog::new().add_filter("SQL", &["sql"]).set_file_name(format!("{}.sql", t.title.trim_end_matches(".sql")));
            if let Some(dir) = cx.settings.export.last_dir.as_ref() {
                dlg = dlg.set_directory(dir);
            }
            match dlg.save_file() {
                Some(p) => p,
                None => return,
            }
        }
    };
    let t = &mut state.tabs[idx];
    match std::fs::write(&path, &t.text) {
        Ok(()) => {
            t.file_path = Some(path.clone());
            t.title = path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or(t.title.clone());
            t.custom_title = true;
            t.mark_saved();
            state.flash(format!("Saved {}", path.display()));
        }
        Err(e) => cx.toast(ToastKind::Error, format!("Save failed: {e}")),
    }
}

// ---------------------------------------------------------------------------------------------
// Running
// ---------------------------------------------------------------------------------------------

/// The dialect of a connection's own SQL.
pub fn dialect_of(engine: cobalt_core::EngineFamily) -> cobalt_sql::Dialect {
    use cobalt_core::EngineFamily;
    match engine {
        EngineFamily::Tds => cobalt_sql::Dialect::TSql,
        EngineFamily::Sqlite => cobalt_sql::Dialect::Sqlite,
        EngineFamily::DuckDb | EngineFamily::Quack => cobalt_sql::Dialect::DuckDb,
        EngineFamily::Postgres => cobalt_sql::Dialect::Postgres,
        EngineFamily::Bacpac => cobalt_sql::Dialect::Local,
        EngineFamily::Kusto => cobalt_sql::Dialect::Kql,
    }
}

/// On a connection with the read-only guard, the first statement of `script` that writes.
pub fn guarded_write(p: &ConnectionProfile, script: &str) -> Option<String> {
    p.read_only_guard.then(|| cobalt_sql::readonly::first_write(script, dialect_of(p.engine))).flatten()
}

/// The statement at a caret: its bytes and line. In KQL, the query or command (blank lines
/// separate them).
pub fn statement_at(text: &str, cursor: usize, syntax: crate::editor_text::Syntax) -> Option<(usize, usize, u32)> {
    if syntax == crate::editor_text::Syntax::Kql {
        return cobalt_sql::kql::block_at(text, cursor).map(|b| (b.start, b.end, b.line));
    }
    cobalt_sql::statements::statement_at_in_script(text, cursor).map(|s| (s.start, s.end, s.line))
}

/// The text a run mode executes: every selection (multi-cursor) in document order, the whole
/// text when none, or the statement under the caret; with the editor line it starts on.
pub(crate) fn script_for(t: &EditorTab, mode: RunMode) -> Option<(String, u32)> {
    let (script, start_line) = match mode {
        RunMode::All | RunMode::EstimatedPlan | RunMode::Selection => crate::editor_text::selected_script(t).unwrap_or_else(|| (t.text.clone(), 1)),
        // Ctrl+Enter: the selection when there is one (as F5), else the statement under the caret
        RunMode::Current => match crate::editor_text::selected_script(t) {
            Some(sel) => sel,
            None => {
                let cursor = char_to_byte(&t.text, t.editor.cursor);
                match statement_at(&t.text, cursor, t.syntax()) {
                    Some((start, end, line)) => (t.text[start..end].to_string(), line),
                    None => (t.text.clone(), 1),
                }
            }
        },
    };
    if script.trim().is_empty() {
        return None;
    }
    Some((script, start_line))
}

/// The editor bytes a run covers, as [`script_for`] picks them (None for several selections).
fn run_range(t: &EditorTab, mode: RunMode) -> Option<(usize, usize)> {
    let sels: Vec<_> = t.editor.cursors.sels.iter().filter(|s| !s.is_empty()).collect();
    match sels.len() {
        0 => {}
        1 => return Some((char_to_byte(&t.text, sels[0].min()), char_to_byte(&t.text, sels[0].max()))),
        _ => return None,
    }
    match mode {
        RunMode::Current => {
            let cursor = char_to_byte(&t.text, t.editor.cursor);
            Some(statement_at(&t.text, cursor, t.syntax()).map(|(start, end, _)| (start, end)).unwrap_or((0, t.text.len())))
        }
        _ => Some((0, t.text.len())),
    }
}

/// Where the `-- cobalt` scan of a run starts: the run's own start, or the start of the
/// comment lines directly above it when it starts a line.
fn views_base(text: &str, start: usize) -> usize {
    let line_start = text[..start].rfind('\n').map(|p| p + 1).unwrap_or(0);
    if !text[line_start..start].trim().is_empty() {
        return start;
    }
    let mut base = line_start;
    while base > 0 {
        let prev = text[..base - 1].rfind('\n').map(|p| p + 1).unwrap_or(0);
        if text[prev..base - 1].trim_start().starts_with("--") || text[prev..].trim_start().starts_with("//") {
            base = prev;
        } else {
            break;
        }
    }
    base
}

/// The `-- cobalt` directives (and KQL's `render`) a run of `t` applies, as the settings allow:
/// (views, base offset in the editor text).
fn run_views(t: &EditorTab, mode: RunMode, editor: &cobalt_core::settings::EditorSettings) -> Option<(Arc<cobalt_sql::directives::ScriptViews>, usize, usize)> {
    use crate::editor_text::Syntax;
    let comments = editor.view_directives_apply;
    let render = t.syntax() == Syntax::Kql && editor.kql_render && t.text.contains("render");
    // a chart that `render` drew can be changed, and the change is written as a comment
    // with no line in the script yet, the first view change adds one
    let add = editor.view_directives_write && editor.view_directives_add && t.text.len() <= VIEWS_ADD_MAX;
    if t.syntax() == Syntax::Dax || t.explore.is_some() || !((comments && (add || t.text.contains("cobalt"))) || render) {
        return None;
    }
    let (start, end) = run_range(t, mode)?;
    let base = views_base(&t.text, start);
    let mut views = cobalt_sql::directives::scan(&t.text[base..end], t.syntax().dialect());
    views.retain(comments, render);
    Some((Arc::new(views), base, end))
}

/// A longer script is a data load more than a query: it gets no first `-- cobalt` line.
const VIEWS_ADD_MAX: usize = 1 << 20;

/// How long a view change waits before it is written into the script.
const VIEWS_DEBOUNCE: Duration = Duration::from_millis(500);

/// Write view changes made in the results (chart, pivot, formats, layout) back into the active
/// tab's script as `-- cobalt` lines, one change per call, after a short debounce. Nothing is
/// written once the text has changed since the run (or the last write-back).
pub fn write_views(state: &mut AppState, cx: &Ctx) {
    use cobalt_sql::directives::{rewrite_block, scan, set_layout};
    if !cx.settings.editor.view_directives_apply || !cx.settings.editor.view_directives_write {
        return;
    }
    let Some(t) = state.active_tab.and_then(|i| state.tabs.get_mut(i)) else { return };
    if t.notebook.is_some() || t.spark.is_some() || t.tabular.is_some() || t.local.is_some() || t.explore.is_some() {
        return;
    }
    let dialect = t.syntax().dialect();
    let Some(r) = t.run.as_mut() else { return };
    let Some(views) = r.views.clone() else { return };
    if r.views_hash != hash_text(&t.text) || r.views_end > t.text.len() {
        return;
    }
    // the first difference: (set index, verb index, statement, set number, new line)
    let mut change = None;
    for (i, v) in r.result_sets.iter().enumerate() {
        let (Some((stmt, set)), Some(written)) = (v.bound, v.written.as_ref()) else { continue };
        let now = v.directive_lines(set);
        if let Some(k) = (0..3).find(|&k| now[k] != written[k]) {
            change = Some((i, k, stmt, set, now[k].clone()));
            break;
        }
    }
    // the layout line belongs to a whole-script run
    let whole = r.views_base == 0 && r.views_end == t.text.len();
    let layout_change = whole && change.is_none() && r.layout != r.layout_written;
    if change.is_none() && !layout_change {
        r.views_dirty = None;
        return;
    }
    let since = *r.views_dirty.get_or_insert_with(Instant::now);
    if since.elapsed() < VIEWS_DEBOUNCE {
        cx.host.request_repaint_after(VIEWS_DEBOUNCE);
        return;
    }
    r.views_dirty = None;
    let (base, end) = (r.views_base, r.views_end);
    let slice = &t.text[base..end];
    let edit = match &change {
        Some((_, k, stmt, set, line)) => rewrite_block(slice, &views, *stmt, crate::state::ResultSetView::VERBS[*k], *set, line.as_deref()),
        None => set_layout(slice, &views, Some(r.layout)),
    };
    // the baseline moves even when the text already says it
    match &change {
        Some((i, k, _, _, line)) => {
            if let Some(w) = r.result_sets[*i].written.as_mut() {
                w[*k] = line.clone();
            }
        }
        None => r.layout_written = r.layout,
    }
    let Some(mut edit) = edit else { return };
    let has_lines = |v: &cobalt_sql::directives::ScriptViews| v.layout.is_some() || v.statements.iter().flat_map(|s| &s.directives).any(|d| !matches!(d.verb, cobalt_sql::directives::Verb::Render(_)));
    let whole_script = scan(&t.text, dialect);
    if let Some((_, _, stmt, _, _)) = &change {
        let s = &views.statements[*stmt];
        // a selected part of a statement (a subquery) has no place for a line that a run would read
        if s.directives.is_empty() && whole_script.statement_at(base + s.range.0).is_none() {
            return;
        }
    }
    // a selection that starts within a line: the comment gets a line of its own
    let line_start = t.text[..base].rfind('\n').map_or(0, |p| p + 1);
    if edit.range == (0, 0) && !t.text[line_start..base].trim().is_empty() {
        edit.text.insert(0, '\n');
    }
    if !has_lines(&whole_script) {
        // the first time Cobalt ever does this, say what the new line is
        const KV_TOLD: &str = "told.view_line";
        if cx.store.get_kv::<bool>(KV_TOLD).ok().flatten() != Some(true) {
            let _ = cx.store.set_kv(KV_TOLD, &true);
            let undo = if cfg!(target_os = "macos") { "Cmd+Z" } else { "Ctrl+Z" };
            cx.toast(ToastKind::Info, format!("Cobalt added a comment to the script, so this view comes back when you run it. {undo} removes it. To stop this, go to Settings > Editor."));
        }
    }
    let (start, stop) = (base + edit.range.0, base + edit.range.1);
    let delta = edit.text.len() as isize - (stop - start) as isize;
    // the caret stays on the same text
    let caret = char_to_byte(&t.text, t.editor.cursors.primary().head);
    let caret = if caret >= stop { (caret as isize + delta) as usize } else if caret > start { start } else { caret };
    t.editor.undoable = true;
    t.text.replace_range(start..stop, &edit.text);
    let c = crate::editor_text::byte_to_char(&t.text, caret);
    t.editor.cursors.set_single(crate::editor_core::Sel::cursor(c));
    t.editor.cursor = c;
    let new_end = (end as isize + delta) as usize;
    let mut now = scan(&t.text[base..new_end], dialect);
    now.retain(true, cx.settings.editor.kql_render);
    r.views = Some(Arc::new(now));
    r.views_end = new_end;
    r.views_hash = hash_text(&t.text);
    cx.host.request_repaint();
}

pub fn run(state: &mut AppState, cx: &Ctx, idx: usize, mode: RunMode) {
    let Some(t) = state.tabs.get_mut(idx) else { return };
    if let Some(nb) = t.notebook.as_deref() {
        let tab = t.id;
        if !nb.queue.is_empty() {
            // a (re)connect completed: carry on with the queued cells
            return crate::notebook::pump(state, cx, tab, false);
        }
        let cells: Vec<usize> = match mode {
            RunMode::All => (0..nb.cells.len()).collect(),
            _ => vec![nb.selected],
        };
        return crate::notebook::run_cells(state, cx, idx, cells);
    }
    if t.spark.is_some() {
        return crate::sparkq::run(state, cx, idx, mode);
    }
    if t.local.is_some() {
        return crate::localq::run(state, cx, idx, mode);
    }
    if t.explore.is_some() {
        return crate::exploreq::run(state, cx, idx);
    }
    if t.tabular.is_some() {
        return crate::tabularq::run(state, cx, idx, mode);
    }
    run_sql(state, cx, idx, mode)
}

/// The plain run on the tab's SQL connection, with no routing by tab kind (an Explore over a
/// SQL table runs its generated T-SQL through here).
pub fn run_sql(state: &mut AppState, cx: &Ctx, idx: usize, mode: RunMode) {
    let Some(t) = state.tabs.get_mut(idx) else { return };
    if t.is_running() {
        return;
    }
    if mode == RunMode::EstimatedPlan && !t.has_estimated_plans() {
        cx.toast(ToastKind::Info, "This connection can't show an estimated plan.");
        return;
    }
    t.last_run_mode = Some(mode);
    // Edit Data runs its own text (the save script, then the query again) in place of the editor's
    let overridden = t.script_override.is_some();
    let Some((mut script, start_line)) = t.script_override.take().map(|s| (s, 1)).or_else(|| script_for(t, mode)) else { return };
    let views = if !overridden { run_views(t, mode, &cx.settings.editor) } else { None };
    // the parameter strip's values go in (a DECLARE on the batch's first line, or literals)
    if !overridden && cx.settings.editor.parameter_strip {
        let dialect = t.syntax().dialect();
        if !cobalt_sql::params::find(&script, dialect).is_empty() {
            let values: Vec<(String, Option<String>)> = t.editor.param_values.iter().map(|(k, v)| (k.clone(), Some(v.clone()))).collect();
            script = cobalt_sql::params::bind(&script, dialect, &values);
        }
    }
    let tab_id = t.id;
    // need a connection?
    if !t.conn.is_connected() {
        t.pending_run = Some(mode);
        if matches!(t.conn, ConnState::Connecting) {
            // already on its way (a tab opened from the tree, a reconnect): the run follows the connection
            return;
        }
        match t.profile.clone() {
            Some(p) => {
                let db = t.reconnect_database();
                begin_connect(state, cx, p, ConnectPurpose::Tab { tab: tab_id, database: db });
            }
            None => state.dialog = Dialog::ChangeConnection { tab_index: idx },
        }
        return;
    }
    let mut opts = t.exec.clone().with_defaults(&cx.settings.execution.session);
    opts.row_cap = cx.settings.execution.row_cap;
    opts.text_plans = !cx.settings.features.engine_plan_graphs;
    if opts.timeout_secs == 0 {
        opts.timeout_secs = cx.settings.execution.command_timeout_secs;
    }
    // Engines without SET STATISTICS XML (Fabric Warehouse, Synapse) silently run without a plan.
    let actual_supported = t.conn.capabilities().map(|c| c.actual_plans).unwrap_or(true);
    opts.plan = match mode {
        RunMode::EstimatedPlan => PlanMode::Estimated,
        _ if t.actual_plan && actual_supported => PlanMode::Actual,
        _ => PlanMode::None,
    };
    if let Some(p) = &t.profile {
        if mode != RunMode::EstimatedPlan {
            if let Some(stmt) = guarded_write(p, &script) {
                state.dialog = Dialog::ConfirmWrite { tab_index: idx, statement_preview: stmt, script, opts, start_line };
                return;
            }
        }
    }
    execute(state, cx, idx, script, opts, start_line);
    if let Some(t) = state.tabs.get_mut(idx) {
        let hash = hash_text(&t.text);
        if let (Some((views, base, end)), Some(r)) = (views, t.run.as_mut()) {
            r.layout = views.layout.unwrap_or_default();
            r.layout_written = r.layout;
            r.views = Some(views);
            r.views_base = base;
            r.views_end = end;
            r.views_hash = hash;
        }
    }
}

pub fn execute(state: &mut AppState, cx: &Ctx, idx: usize, script: String, mut opts: ExecOptions, start_line: u32) {
    let Some(t) = state.tabs.get_mut(idx) else { return };
    let job = t.pending_export.take();
    if job.is_some() {
        opts.plan = PlanMode::None; // plans have no place in a file
    }
    let run_id = cx.session.new_run();
    // the finished run moves to the tab's history strip (not an Edit Data save: its run comes back)
    if t.edit_resume.is_none() {
        if let Some(prev) = t.run.take() {
            let starred = std::mem::take(&mut t.current_run_starred);
            keep_past_run(t, prev);
            if starred {
                if let Some(p) = t.past_runs.first_mut() {
                    p.starred = true;
                }
            }
        }
    }
    let mut view = RunView::new(run_id);
    view.export_target = job.as_ref().map(|j| j.display_target());
    view.script_hash = hash_text(&t.text);
    view.script = script.clone();
    // history
    if cx.settings.history.capture {
        let mut e = NewHistoryEntry::new(t.profile.as_ref().map(|p| p.display_name()).unwrap_or_default(), script.clone());
        e.profile_id = t.profile.as_ref().map(|p| p.id);
        e.database = t.conn.database().map(str::to_string);
        e.tab_id = Some(t.id);
        view.history_id = cx.store.add_history(&e).ok();
    }
    t.run = Some(view);
    t.results_visible = true;
    t.results_tab = if opts.plan == PlanMode::Estimated { ResultsTab::Plan } else { ResultsTab::Results };
    t.pending_run = None;
    let tab_id = t.id;
    let sink = job.map(|j| spawn_run_export(state, cx, Some(tab_id), *j));
    cx.session.send(Command::Run { tab: tab_id, run: run_id, script, opts, start_line, sink, reconnect: cx.settings.connections.reconnect_on_run });
    state.history.loaded = false;
}

pub fn cancel(state: &mut AppState, cx: &Ctx, idx: usize) {
    if state.tabs.get(idx).map(|t| t.is_notebook()).unwrap_or(false) {
        return crate::notebook::cancel(state, cx, idx);
    }
    if state.tabs.get(idx).map(|t| t.spark.is_some()).unwrap_or(false) {
        return crate::sparkq::cancel(state, cx, idx);
    }
    if state.tabs.get(idx).map(|t| t.local.is_some()).unwrap_or(false) {
        return crate::localq::cancel(state, cx, idx);
    }
    if state.tabs.get(idx).map(|t| t.tabular.is_some()).unwrap_or(false) {
        return crate::tabularq::cancel(state, cx, idx);
    }
    if let Some(t) = state.tabs.get_mut(idx) {
        if let Some(r) = &mut t.run {
            if r.is_live() {
                r.state = RunViewState::Cancelling;
                cx.session.send(Command::Cancel { tab: t.id });
            }
        }
    }
}

pub fn fetch_more(state: &mut AppState, cx: &Ctx, idx: usize, rows: Option<u64>) {
    if state.tabs.get(idx).map(|t| t.local.is_some()).unwrap_or(false) {
        return crate::localq::fetch_more(state, cx, idx, rows);
    }
    if let Some(t) = state.tabs.get_mut(idx) {
        if let Some(r) = &mut t.run {
            if r.state == RunViewState::Paused {
                r.state = RunViewState::Running;
                r.paused_set = None;
                // resume the timer from where it was frozen
                r.started = Instant::now().checked_sub(r.elapsed).unwrap_or_else(Instant::now);
            }
        }
        cx.session.send(Command::FetchMore { tab: t.id, rows });
    }
}

pub fn change_database(state: &mut AppState, cx: &Ctx, idx: usize, db: String) {
    if let Some(t) = state.tabs.get(idx) {
        // Engines without `USE` (SQL database in Fabric, Azure SQL DB) switch by reconnecting.
        let can_use = t.conn.capabilities().map(|c| c.multiple_databases).unwrap_or(true);
        if t.conn.is_connected() && can_use {
            cx.session.send(Command::ChangeDatabase { tab: t.id, database: db });
        } else if let Some(p) = t.profile.clone() {
            let tab = t.id;
            begin_connect(state, cx, p, ConnectPurpose::Tab { tab, database: Some(db) });
        }
    }
}

/// After events are applied: side effects that need the store/session.
pub fn handle_followups(state: &mut AppState, cx: &Ctx, followups: Vec<Followup>) {
    for f in followups {
        match f {
            Followup::ConnectRefused { profile, purpose, error } => crate::azure::offer_rule(state, cx, *profile, purpose, &error),
            Followup::LoadTabDatabases(tab) => {
                if let Some(t) = state.tab_mut(tab) {
                    let Some(p) = t.profile.clone() else { continue };
                    t.databases = Loadable::NotLoaded;
                    if state.library.server(p.id).creds.is_none() {
                        if let Some(c) = state.tab_mut(tab).and_then(|t| t.creds.clone()) {
                            state.library.server(p.id).creds = Some(c);
                        }
                    }
                    let req = request_meta(state, cx, p.id, MetadataRequest::ListDatabases, MetaPurpose::TabDatabases { tab });
                    if let (Some(_), Some(t)) = (req, state.tab_mut(tab)) {
                        t.databases = Loadable::Loading;
                    }
                    // update the title and run anything queued
                    if let Some(t) = state.tab_mut(tab) {
                        if !t.custom_title {
                            if t.explore.is_some() {
                                crate::exploreq::retitle(t);
                            } else if let Some(p) = t.profile.as_ref().filter(|p| p.is_file()) {
                                t.title = format!("SQLQuery_{} · {}", t.untitled_index, p.display_name());
                            } else if let Some(db) = t.conn.database() {
                                t.title = format!("SQLQuery_{} · {}", t.untitled_index, db);
                            }
                        }
                    }
                    if let Some(idx) = state.tab_index(tab) {
                        if let Some(mode) = state.tabs[idx].pending_run.take() {
                            run(state, cx, idx, mode);
                        }
                        if std::mem::take(&mut state.tabs[idx].pending_import) {
                            let file = state.tabs[idx].pending_import_file.take();
                            open_import_dialog(state, cx, idx, file);
                        }
                    }
                }
            }
            Followup::LoadCatalog(tab, database) => {
                let Some(p) = state.tab_mut(tab).and_then(|t| t.profile.clone()) else { continue };
                // cache first
                if let Ok(Some((cat, when))) = cx.store.get_catalog(p.id, &database) {
                    let fresh = (chrono::Utc::now() - when).num_minutes() < 30 && (cat.format >= cobalt_core::CATALOG_FORMAT || !cx.settings.features.catalog_foreign_keys);
                    if let Some(t) = state.tab_mut(tab) {
                        t.catalog = Some(Arc::new(cat));
                        t.catalog_database = Some(database.clone());
                    }
                    if fresh {
                        continue;
                    }
                }
                request_meta(state, cx, p.id, MetadataRequest::LoadCatalog { database: database.clone(), foreign_keys: cx.settings.features.catalog_foreign_keys }, MetaPurpose::Catalog { tab, database });
            }
            Followup::ReloadCatalog(tab, database) => {
                let Some(p) = state.tab_mut(tab).and_then(|t| t.profile.clone()) else { continue };
                request_meta(state, cx, p.id, MetadataRequest::LoadCatalog { database: database.clone(), foreign_keys: cx.settings.features.catalog_foreign_keys }, MetaPurpose::Catalog { tab, database });
            }
            Followup::FinishHistory { history_id, elapsed, rows, cancelled, failed, error } => {
                if let Some(id) = history_id {
                    let status = if cancelled {
                        HistoryStatus::Cancelled
                    } else if failed {
                        HistoryStatus::Error
                    } else {
                        HistoryStatus::Success
                    };
                    let _ = cx.store.finish_history(id, chrono::Utc::now(), Some(elapsed.as_millis() as u64), Some(rows), status, error.as_deref());
                    state.history.loaded = false;
                }
            }
            Followup::CacheCatalog { profile, database, catalog } => {
                let _ = cx.store.put_catalog(profile, &database, &catalog);
            }
            Followup::OpenScriptTab { title, sql, profile, database, run: run_after } => {
                new_query_tab(state, cx, Some(profile), Some(database), Some((title, sql)), run_after);
            }
            Followup::DacpacRead { id, result } => crate::dacpac::on_read(state, cx, id, result),
            Followup::Toast(kind, msg) => cx.toast(kind, msg),
            Followup::RefreshDatabase { profile, database } => {
                // only when the tree already shows that database (otherwise nothing to refresh)
                let shown = state.library.servers.get(&profile).map(|n| n.creds.is_some() && n.db_nodes.contains_key(&database)).unwrap_or(false);
                if shown {
                    tree_action(state, cx, TreeAction::RefreshDatabase { profile, database });
                }
            }
            Followup::Reconnect(tab) => {
                if let Some(t) = state.tab_mut(tab) {
                    if let Some(p) = t.profile.clone() {
                        let db = t.reconnect_database();
                        begin_connect(state, cx, p, ConnectPurpose::Tab { tab, database: db });
                    }
                }
            }
            Followup::NotebookPump(tab, failed) => crate::notebook::pump(state, cx, tab, failed),
            Followup::EditSaved { tab, ok } => crate::editq::after_save(state, cx, tab, ok),
            Followup::EditReopen { tab, set } => crate::editq::reopen(state, cx, tab, set),
            Followup::ReconnectDefault(tab) => {
                if let Some(p) = state.tab_mut(tab).and_then(|t| t.profile.clone()) {
                    begin_connect(state, cx, p, ConnectPurpose::Tab { tab, database: None });
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Import Data (flat file → table)
// ---------------------------------------------------------------------------------------------

/// Open the Import Data dialog for a connected tab. Without `path`, ask for the file first.
pub fn open_import_dialog(state: &mut AppState, cx: &Ctx, idx: usize, path: Option<PathBuf>) {
    let Some(t) = state.tabs.get(idx) else { return };
    let connected = t.conn.is_connected();
    let _ = cx;
    let path = match path {
        Some(p) => p,
        None => match rfd::FileDialog::new().add_filter("Data files", &["csv", "tsv", "txt", "parquet", "pq", "arrow", "feather", "ipc"]).add_filter("All files", &["*"]).pick_file() {
            Some(p) => p,
            None => return,
        },
    };
    let mut d = ImportDialog {
        tab_index: idx,
        source: ImportSource::File,
        path: path.to_string_lossy().to_string(),
        destination: if connected { 0 } else { 1 },
        delimiter: String::new(),
        has_header: true,
        inspection: None,
        inspect_error: None,
        columns: Vec::new(),
        schema_name: state.tabs.get(idx).and_then(|t| t.profile.as_ref()).map(|p| p.engine.default_schema()).unwrap_or("dbo").to_string(),
        table_name: cobalt_import::table_name_from(&path),
        existing: false,
        existing_columns: Loadable::NotLoaded,
        want_existing_columns: false,
        running: false,
        rows_done: 0,
        started: None,
        result: None,
        cancel: Arc::new(AtomicBool::new(false)),
    };
    inspect_import(&mut d);
    state.dialog = Dialog::Import(Box::new(d));
}

fn import_format(d: &ImportDialog) -> cobalt_import::FileFormat {
    let sniffed = cobalt_import::FileFormat::sniff(std::path::Path::new(&d.path));
    match sniffed {
        cobalt_import::FileFormat::Csv { delimiter, .. } => {
            let delim = match d.delimiter.trim() {
                "" => delimiter,
                "\\t" | "tab" => b'\t',
                s => s.bytes().next().unwrap_or(delimiter),
            };
            cobalt_import::FileFormat::Csv { delimiter: delim, has_header: d.has_header }
        }
        other => other,
    }
}

/// (Re)read the file's shape into the dialog.
pub fn inspect_import(d: &mut ImportDialog) {
    let format = import_format(d);
    if let cobalt_import::FileFormat::Csv { delimiter, .. } = &format {
        if d.delimiter.trim().is_empty() {
            d.delimiter = if *delimiter == b'\t' { "\\t".into() } else { (*delimiter as char).to_string() };
        }
    }
    match cobalt_import::inspect(std::path::Path::new(&d.path), &format, 1000, 12) {
        Ok(ins) => {
            d.columns = ins.columns.iter().map(|c| ImportColumnEdit { name: c.name.clone(), sql_type: c.sql_type.to_string(), nullable: c.nullable, include: true, source: format!("{:?}", c.arrow) }).collect();
            d.inspection = Some(ins);
            d.inspect_error = None;
            if d.existing {
                d.want_existing_columns = true;
            }
        }
        Err(e) => {
            d.inspection = None;
            d.inspect_error = Some(e.to_string());
        }
    }
}

/// Existing-table mode: fetch the target table's columns through the tab's connection.
pub fn import_request_existing_columns(state: &mut AppState, cx: &Ctx) {
    let Dialog::Import(d) = &mut state.dialog else { return };
    d.want_existing_columns = false;
    let Some(t) = state.tabs.get(d.tab_index) else { return };
    let (Some(p), Some(db)) = (t.profile.clone(), t.conn.database().map(str::to_string)) else { return };
    let obj = ObjectRef { database: db, schema: d.schema_name.trim().to_string(), name: d.table_name.trim().to_string(), kind: ObjectKind::Table, object_id: None };
    match request_meta(state, cx, p.id, MetadataRequest::ListColumns { obj }, MetaPurpose::ImportColumns) {
        Some(_) => {
            if let Dialog::Import(d) = &mut state.dialog {
                d.existing_columns = Loadable::Loading;
            }
        }
        None => {
            // the tree connection is being opened: the request goes out again when it is (finish_connect)
            if let Dialog::Import(d) = &mut state.dialog {
                d.existing_columns = Loadable::Loading;
            }
        }
    }
}

/// The included columns as `ColumnInfo` (names and SQL types as edited) plus their source indexes.
fn import_columns(d: &ImportDialog, kusto: bool) -> Result<(Vec<ColumnInfo>, Vec<usize>), String> {
    let mut columns: Vec<ColumnInfo> = Vec::new();
    let mut indexes: Vec<usize> = Vec::new();
    for (i, c) in d.columns.iter().enumerate() {
        if !c.include {
            continue;
        }
        let name = c.name.trim().to_string();
        if name.is_empty() {
            return Err(format!("Column {} has no name.", i + 1));
        }
        // Kusto's own names first: its `decimal` and `real` aren't SQL Server's
        let Some(ty) = kusto.then(|| cobalt_sql::kql::parse_type(&c.sql_type)).flatten().or_else(|| cobalt_import::parse_sql_type(&c.sql_type)) else {
            if kusto {
                return Err(format!("Column {name}: type \"{}\" is not recognised (try string, int, long, real, decimal, datetime, timespan, bool, guid, dynamic).", c.sql_type));
            }
            return Err(format!("Column {name}: type \"{}\" is not recognised (try int, bigint, nvarchar(100), decimal(18,2), date, datetime2, bit…).", c.sql_type));
        };
        columns.push(ColumnInfo::new(name, ty, c.nullable, columns.len()));
        indexes.push(i);
    }
    if columns.is_empty() {
        return Err("Include at least one column.".into());
    }
    Ok((columns, indexes))
}

/// Import dialog → "File or lakehouse": hand the file spec to the export dialog, which owns the
/// target choice (format, path or OneLake, Delta mode) and starts the stream.
pub fn open_import_export(state: &mut AppState, cx: &Ctx) {
    let Dialog::Import(d) = &mut state.dialog else { return };
    let Some(ins) = d.inspection.clone() else {
        d.result = Some(Err("Nothing to import: the file could not be read.".into()));
        return;
    };
    let (columns, indexes) = match import_columns(d, false) {
        Ok(v) => v,
        Err(e) => {
            d.result = Some(Err(e));
            return;
        }
    };
    let spec = ImportSpec { path: PathBuf::from(d.path.trim()), format: import_format(d), schema: ins.schema.clone(), indexes, columns };
    let idx = d.tab_index;
    let stem = spec.path.file_stem().map(|s| s.to_string_lossy().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| "import".into());
    open_export_dialog(state, cx, idx, 0, false);
    if let Dialog::Export(e) = &mut state.dialog {
        let ext = FORMAT_LABELS[e.format_index].1;
        let dir = std::path::Path::new(&e.path).parent().map(|p| p.to_path_buf()).unwrap_or_default();
        e.path = dir.join(if ext == "delta" { stem.clone() } else { format!("{stem}.{ext}") }).to_string_lossy().to_string();
        e.onelake_name = stem.clone();
        e.sqlite_table = stem;
        e.import = Some(spec);
    }
}

/// Arrow type a column is cast to on its way out: the SQL type's Arrow type, except that strings
/// and binaries keep the width the file used (same rule as the bulk-insert cast).
fn import_target_type(sql: &SqlType, src: &arrow::datatypes::DataType) -> arrow::datatypes::DataType {
    use arrow::datatypes::DataType as D;
    let target = sql.arrow_type();
    match (&target, src) {
        (D::Utf8 | D::LargeUtf8, D::Utf8 | D::LargeUtf8 | D::Utf8View) => src.clone(),
        (D::Binary | D::LargeBinary, D::Binary | D::LargeBinary | D::BinaryView) => src.clone(),
        _ => target,
    }
}

/// Export dialog in import mode: read the file on a thread and stream it, as one result set,
/// through the same export pipeline Run to File uses (every format, local or OneLake).
pub fn start_import_export(state: &mut AppState, cx: &Ctx) {
    let Dialog::Export(mut d) = std::mem::take(&mut state.dialog) else { return };
    let Some(spec) = d.import.clone() else {
        state.dialog = Dialog::Export(d);
        return;
    };
    let Some(job) = build_export_job(state, cx, &mut d) else {
        state.dialog = Dialog::Export(d);
        return;
    };
    let cancel = d.cancel.clone();
    cancel.store(false, Ordering::Relaxed);
    d.running = true;
    d.result = None;
    d.progress = None;
    let sink = spawn_run_export(state, cx, None, job);
    state.dialog = Dialog::Export(d);
    let ImportSpec { path, format, schema, indexes, columns } = spec;
    std::thread::Builder::new()
        .name("cobalt-import-reader".into())
        .spawn(move || {
            use crate::session::SinkMsg;
            let tx = sink.tx;
            let iter = match cobalt_import::open_batches(&path, &format, schema.clone(), cobalt_import::BATCH_ROWS) {
                Ok(it) => it,
                Err(e) => {
                    let _ = tx.send(SinkMsg::Failed(e.to_string()));
                    let _ = tx.send(SinkMsg::RunEnd);
                    return;
                }
            };
            let targets: Vec<arrow::datatypes::DataType> = columns.iter().zip(&indexes).map(|(c, &i)| import_target_type(&c.sql_type, schema.field(i).data_type())).collect();
            let out_schema = Arc::new(arrow::datatypes::Schema::new(columns.iter().zip(&targets).map(|(c, t)| arrow::datatypes::Field::new(c.name.clone(), t.clone(), true)).collect::<Vec<_>>()));
            if tx.send(SinkMsg::SetStart { index: 0, columns: columns.clone(), schema: out_schema.clone() }).is_err() {
                return;
            }
            // a value that doesn't fit its column stops the import; it never becomes NULL on its own
            let strict = arrow::compute::CastOptions { safe: false, ..Default::default() };
            let mut failed: Option<String> = None;
            for b in iter {
                if cancel.load(Ordering::Relaxed) {
                    failed = Some("cancelled".into());
                    break;
                }
                let batch = b.and_then(|b| cobalt_import::project(&b, &indexes)).map_err(|e| e.to_string()).and_then(|b| {
                    let mut arrays = Vec::with_capacity(targets.len());
                    for ((col, target), src) in columns.iter().zip(&targets).zip(b.columns()) {
                        let arr = if src.data_type() == target { src.clone() } else { arrow::compute::cast_with_options(src, target, &strict).map_err(|e| format!("column {}: cannot convert {:?} to {}: {e}", col.name, src.data_type(), col.sql_type))? };
                        arrays.push(arr);
                    }
                    arrow::array::RecordBatch::try_new(out_schema.clone(), arrays).map_err(|e| e.to_string())
                });
                match batch {
                    Ok(b) => {
                        if tx.send(SinkMsg::Batch(b)).is_err() {
                            return;
                        }
                    }
                    Err(e) => {
                        failed = Some(e);
                        break;
                    }
                }
            }
            match failed {
                Some(e) => {
                    let _ = tx.send(SinkMsg::Failed(e));
                }
                None => {
                    let _ = tx.send(SinkMsg::SetEnd);
                }
            }
            let _ = tx.send(SinkMsg::RunEnd);
        })
        .ok();
}

/// Validate the dialog, start the reader thread and hand the import to the tab's session actor.
pub fn start_import(state: &mut AppState, cx: &Ctx) {
    let Dialog::Import(d) = &mut state.dialog else { return };
    if d.destination == 1 && matches!(d.source, ImportSource::File) {
        open_import_export(state, cx);
        return;
    }
    let source = d.source.clone();
    let ins = match (&source, d.inspection.clone()) {
        (ImportSource::File, None) => {
            d.result = Some(Err("Nothing to import: the file could not be read.".into()));
            return;
        }
        (_, ins) => ins,
    };
    let table_name = d.table_name.trim().to_string();
    let file_target = state.tabs.get(d.tab_index).and_then(|t| t.profile.as_ref()).map(|p| p.is_file()).unwrap_or(false);
    let kusto_target = state.tabs.get(d.tab_index).is_some_and(|t| t.is_kusto());
    let pg_target = state.tabs.get(d.tab_index).and_then(|t| t.profile.as_ref()).map(|p| p.engine == cobalt_core::EngineFamily::Postgres).unwrap_or(false);
    let schema_name = {
        let s = d.schema_name.trim().to_string();
        if pg_target && s.is_empty() { "public".to_string() } else { s }
    };
    if table_name.is_empty() || (schema_name.is_empty() && !file_target && !kusto_target) {
        d.result = Some(Err(if file_target || kusto_target { "Give the target table a name." } else { "Give the target table a schema and a name." }.into()));
        return;
    }
    let (columns, indexes) = match import_columns(d, kusto_target) {
        Ok(v) => v,
        Err(e) => {
            d.result = Some(Err(e));
            return;
        }
    };
    let Some(t) = state.tabs.get(d.tab_index) else { return };
    if !t.conn.is_connected() {
        d.result = Some(Err("The tab is not connected.".into()));
        return;
    }
    if t.profile.as_ref().is_some_and(|p| p.engine == cobalt_core::EngineFamily::Quack) {
        d.result = Some(Err("Cobalt doesn't load files into a DuckDB server yet. Choose the local engine, or another connection.".into()));
        return;
    }
    let tab_id = t.id;
    let col_defs: Vec<(String, SqlType, bool)> = columns.iter().map(|c| (c.name.clone(), c.sql_type.clone(), c.nullable)).collect();
    let duck_target = state.tabs.get(d.tab_index).and_then(|t| t.profile.as_ref()).map(|p| p.engine == cobalt_core::EngineFamily::DuckDb).unwrap_or(false);
    let create_sql = if d.existing {
        None
    } else if kusto_target {
        Some(cobalt_sql::kql::create_table(&table_name, &col_defs))
    } else if duck_target {
        Some(cobalt_duckdb::create_table_sql(&cobalt_duckdb::quote(&table_name), &col_defs))
    } else if file_target {
        Some(cobalt_sqlite::create_table_sql(&table_name, &col_defs))
    } else if pg_target {
        Some(cobalt_driver::postgres::create_table_sql(&schema_name, &table_name, &col_defs))
    } else {
        Some(cobalt_import::create_table_sql(&schema_name, &table_name, &col_defs))
    };
    let table = if kusto_target {
        cobalt_sql::kql::quote_name(&table_name)
    } else if file_target {
        cobalt_sqlite::quote(&table_name)
    } else if pg_target {
        format!("{}.{}", cobalt_driver::postgres::q(&schema_name), cobalt_driver::postgres::q(&table_name))
    } else {
        format!("[{}].[{}]", schema_name.replace(']', "]]"), table_name.replace(']', "]]"))
    };
    let format = import_format(d);
    let path = PathBuf::from(d.path.trim());
    let schema = ins.map(|i| i.schema.clone());
    d.running = true;
    d.result = None;
    d.rows_done = 0;
    d.started = Some(Instant::now());
    let cancel = d.cancel.clone();
    cancel.store(false, Ordering::Relaxed);
    // reader thread: file (or result set) → Arrow batches → bounded channel → session actor
    let (tx, rx) = std::sync::mpsc::sync_channel::<std::result::Result<arrow::array::RecordBatch, String>>(4);
    let cancel2 = cancel.clone();
    std::thread::Builder::new()
        .name("cobalt-import-reader".into())
        .spawn(move || {
            let iter: Box<dyn Iterator<Item = std::result::Result<arrow::array::RecordBatch, String>>> = match &source {
                ImportSource::File => match cobalt_import::open_batches(&path, &format, schema.unwrap_or_else(|| Arc::new(arrow::datatypes::Schema::empty())), cobalt_import::BATCH_ROWS) {
                    Ok(it) => Box::new(it.map(|b| b.map_err(|e| e.to_string()))),
                    Err(e) => {
                        let _ = tx.send(Err(e.to_string()));
                        return;
                    }
                },
                ImportSource::Results { rs, .. } => {
                    let rs = rs.clone();
                    let batches: Vec<std::result::Result<arrow::array::RecordBatch, String>> = rs.view_batches(cobalt_import::BATCH_ROWS).map(|b| b.map_err(|e| e.to_string())).collect();
                    Box::new(batches.into_iter())
                }
            };
            for b in iter {
                if cancel2.load(Ordering::Relaxed) {
                    break;
                }
                let item = b.and_then(|b| cobalt_import::project(&b, &indexes).map_err(|e| e.to_string()));
                let stop = item.is_err();
                if tx.send(item).is_err() || stop {
                    break;
                }
            }
        })
        .ok();
    cx.session.send(Command::Import { tab: tab_id, table, create_sql, columns, rx, cancel });
}

// ---------------------------------------------------------------------------------------------
// Results
// ---------------------------------------------------------------------------------------------

pub fn results_action(state: &mut AppState, cx: &Ctx, idx: usize, action: ResultsAction) {
    match action {
        ResultsAction::FetchMore { rows } => fetch_more(state, cx, idx, rows),
        ResultsAction::RerunUncapped => {
            if state.tabs.get(idx).map(|t| t.tabular.is_some()).unwrap_or(false) {
                crate::tabularq::rerun_uncapped(state, cx, idx)
            } else if state.tabs.get(idx).map(|t| t.local.is_some()).unwrap_or(false) {
                crate::localq::rerun_uncapped(state, cx, idx)
            } else {
                crate::sparkq::rerun_uncapped(state, cx, idx)
            }
        }
        ResultsAction::Cancel => cancel(state, cx, idx),
        ResultsAction::Copy { set, kind } => copy_cells(state, cx, idx, set, kind),
        ResultsAction::Export { set, selection_only } => open_export_dialog(state, cx, idx, set, selection_only),
        ResultsAction::ApplyView { set, spec } => {
            // the staged edits are keyed by visible row: the view stays put until they are saved or dropped
            let pending = state.tabs.get(idx).and_then(|t| t.run.as_ref()).and_then(|r| r.result_sets.get(set)).and_then(|v| v.edits.as_ref()).map(|e| e.pending_count() > 0).unwrap_or(false);
            if pending {
                cx.toast(ToastKind::Warning, "Save or discard the pending changes before sorting or filtering the grid.");
            } else {
                apply_view(state, cx, idx, set, spec);
            }
        }
        ResultsAction::OpenViewer { set, row, col } => {
            if let Some(v) = state.tabs.get_mut(idx).and_then(|t| t.run.as_mut()).and_then(|r| r.result_sets.get_mut(set)) {
                v.grid.viewer = Some((row, col));
            }
        }
        ResultsAction::OpenCellAsQuery { set, row, col } => {
            let Some(t) = state.tabs.get(idx) else { return };
            let Some(v) = t.run.as_ref().and_then(|r| r.result_sets.get(set)) else { return };
            let cobalt_results::CellValue::Text(text) = v.rs.cell_value(row, col) else { return };
            // Query Insights keeps its command text with quotes doubled
            let insights = matches!(v.rs.columns.get(col).map(|c| c.name.as_str()), Some("command" | "last_run_command"));
            let text = if insights { crate::studio::undouble_quotes(&text) } else { text };
            let profile = t.profile.as_ref().map(|p| p.id);
            let db = t.conn.database().map(str::to_string);
            let title = text.split_whitespace().take(4).collect::<Vec<_>>().join(" ");
            new_query_tab(state, cx, profile, db, Some((format!("Query · {}", title.chars().take(40).collect::<String>()), text)), false);
        }
        ResultsAction::OpenRecord { set, row, col } => {
            if let Some(v) = state.tabs.get_mut(idx).and_then(|t| t.run.as_mut()).and_then(|r| r.result_sets.get_mut(set)) {
                v.grid.viewer = Some((row, col));
                v.grid.viewer_record = true;
            }
        }
        ResultsAction::JumpToLine(line) => {
            if let Some(t) = state.tabs.get_mut(idx) {
                let byte = t.text.split_inclusive('\n').take(line.saturating_sub(1) as usize).map(|l| l.len()).sum::<usize>();
                let c = byte_to_char(&t.text, byte);
                t.editor.pending_edit = Some(PendingEdit::SetCursor(c));
                state.focus = Focus::Editor;
            }
        }
        ResultsAction::PopOut { set } => pop_out_result(state, idx, set),
        ResultsAction::OpenInExcel { set, selection_only } => open_in_excel(state, cx, idx, set, selection_only),
        ResultsAction::ShowPastRun(i) => show_past_run(state, idx, i),
        ResultsAction::TransformCells { set, transform } => {
            let n = crate::editq::transform_cells(state, idx, set, transform);
            if n == 0 {
                cx.toast(ToastKind::Info, "Nothing to change: select editable cells (identity, computed and key columns stay as they are).");
            }
        }
        ResultsAction::LoadLinks { set } => load_links(state, cx, idx, set),
        ResultsAction::OpenLink { set, row, link } => open_link(state, cx, idx, set, row, link),
        ResultsAction::OpenStoredPlan { set, row, compare } => crate::querystore::ask(state, cx, idx, set, row, compare),
        ResultsAction::TopValueFilter { set, column, value, exclude } => top_value_filter(state, cx, idx, set, column, value, exclude),
        ResultsAction::ApplyBuilder { set, to_query } => apply_builder(state, cx, idx, set, to_query),
        ResultsAction::StarRun(i) => {
            if let Some(t) = state.tabs.get_mut(idx) {
                match i {
                    None => t.current_run_starred = !t.current_run_starred,
                    Some(i) => {
                        if let Some(p) = t.past_runs.get_mut(i) {
                            p.starred = !p.starred;
                        }
                    }
                }
            }
        }
        ResultsAction::ForgetPastRun(i) => {
            if let Some(t) = state.tabs.get_mut(idx) {
                if i < t.past_runs.len() {
                    t.past_runs.remove(i);
                }
            }
        }
        ResultsAction::ClearPastRuns => {
            if let Some(t) = state.tabs.get_mut(idx) {
                t.past_runs.retain(|p| p.starred);
            }
        }
        ResultsAction::SetFormat { set, columns, format } => {
            if let Some(v) = state.tabs.get_mut(idx).and_then(|t| t.run.as_mut()).and_then(|r| r.result_sets.get_mut(set)) {
                for c in columns {
                    match format {
                        Some(f) => {
                            v.grid.formats.insert(c, f);
                        }
                        None => {
                            v.grid.formats.remove(&c);
                        }
                    }
                }
            }
            // an Explore's matrix is built with the formats: again
            if let Some(ex) = state.tabs.get_mut(idx).and_then(|t| t.explore.as_deref_mut()) {
                ex.pivot_built_for = None;
            }
        }
        ResultsAction::SetTotals { set, kind } => {
            if let Some(v) = state.tabs.get_mut(idx).and_then(|t| t.run.as_mut()).and_then(|r| r.result_sets.get_mut(set)) {
                v.grid.totals = kind.map(|k| crate::state::TotalsRow { kind: k, generation: v.rs.generation(), values: crate::results::profile::totals(&v.rs, k) });
            }
        }
        ResultsAction::Profile { set } => {
            let fmt = state.formatter.clone();
            if let Some(v) = state.tabs.get_mut(idx).and_then(|t| t.run.as_mut()).and_then(|r| r.result_sets.get_mut(set)) {
                let stale = v.profile.as_ref().map(|p| p.generation != v.rs.generation()).unwrap_or(true);
                if stale {
                    v.profile = Some(crate::results::profile::profile(&v.rs, &fmt));
                } else if let Some(p) = v.profile.as_mut() {
                    p.open = true;
                }
            }
        }
        ResultsAction::SaveAsTable { set, selection_only } => open_results_to_table(state, cx, idx, set, selection_only),
        ResultsAction::EditBegin { set } => {
            if let Err(e) = crate::editq::begin(state, cx, idx, set) {
                cx.toast(ToastKind::Warning, e);
            }
        }
        ResultsAction::EditSave { set } => crate::editq::save(state, cx, idx, set),
        ResultsAction::EditDiscard { set, off } => crate::editq::discard(state, idx, set, off),
        ResultsAction::QueryLocally { set } => crate::localq::query_result(state, cx, idx, set),
        ResultsAction::ExploreLocally { set } => crate::exploreq::explore_result(state, cx, idx, set),
        ResultsAction::SaveLocally { set } => {
            let name = state.tabs.get(idx).map(|t| cobalt_local::sanitize_name(t.title.split(" · ").next().unwrap_or(&t.title))).unwrap_or_default();
            state.dialog = Dialog::SaveScratch { from: crate::state::ScratchFrom::Result { tab_index: idx, set }, name };
        }
        ResultsAction::DiffLocally { set } => {
            let a = state.tabs.get(idx).map(|t| t.id).and_then(|id| crate::localq::table_for_result(cx, id, set));
            crate::localq::open_diff_dialog(state, cx, a);
        }
        ResultsAction::PinToDashboard { set } => crate::dashboard::open_pin_dialog(state, cx, idx, set),
        ResultsAction::CaptureChart { set, purpose } => {
            let tab = state.tabs[idx].id;
            let rect = state.tabs.get(idx).and_then(|t| t.run.as_ref()).and_then(|r| r.result_sets.get(set)).and_then(|v| v.chart.as_ref()).and_then(|c| c.rect);
            match rect {
                Some(rect) => {
                    state.pending_capture = Some(crate::state::PendingCapture { tab, set, rect, purpose, requested: false });
                    cx.host.request_repaint();
                }
                None => cx.toast(ToastKind::Warning, "The chart has not been drawn yet."),
            }
        }
    }
}


/// "Save results as table": the Import dialog fed by a result set (or its selection), loading
/// into a new or existing table on any connected tab's database (defaults to this tab).
pub fn open_results_to_table(state: &mut AppState, cx: &Ctx, idx: usize, set: usize, selection_only: bool) {
    let Some(t) = state.tabs.get(idx) else { return };
    let Some(v) = t.run.as_ref().and_then(|r| r.result_sets.get(set)) else { return };
    let rs = if selection_only && !matches!(v.grid.selection, Selection::None | Selection::All) {
        match subset(&v.rs, &v.grid.selection) {
            Ok(r) => r,
            Err(e) => {
                cx.toast(ToastKind::Error, e);
                return;
            }
        }
    } else {
        v.rs.clone()
    };
    let title = t.title.split(" · ").next().unwrap_or("results").to_string();
    let target = if t.conn.is_connected() { Some(idx) } else { state.tabs.iter().position(|t| t.conn.is_connected()) };
    let target = match target {
        Some(t) => t,
        None => {
            // nothing connected: the built-in scratch database takes the rows
            let Some(t) = open_scratch_tab(state, cx) else { return };
            t
        }
    };
    let label = format!("{title} · result set {} · {} rows", set + 1, fmt_count(rs.visible_count() as u64));
    let table_name = format!("{}_{}", title.replace(|c: char| !c.is_alphanumeric() && c != '_', "_"), set + 1);
    let columns: Vec<ImportColumnEdit> = rs
        .columns
        .iter()
        .enumerate()
        .map(|(i, c)| ImportColumnEdit { name: c.name.clone(), sql_type: c.sql_type.to_string(), nullable: c.nullable, include: true, source: rs.schema.fields().get(i).map(|f| format!("{:?}", f.data_type())).unwrap_or_default() })
        .collect();
    state.dialog = Dialog::Import(Box::new(ImportDialog {
        tab_index: target,
        source: ImportSource::Results { rs, label },
        path: String::new(),
        destination: 0,
        delimiter: String::new(),
        has_header: true,
        inspection: None,
        inspect_error: None,
        columns,
        schema_name: state.tabs.get(target).and_then(|t| t.profile.as_ref()).map(|p| p.engine.default_schema()).unwrap_or("dbo").to_string(),
        table_name,
        existing: false,
        existing_columns: Loadable::NotLoaded,
        want_existing_columns: false,
        running: false,
        rows_done: 0,
        started: None,
        result: None,
        cancel: Arc::new(AtomicBool::new(false)),
    }));
}

pub const FILES_ROOT_KEY: &str = "pref:files_root";

/// Files sidebar actions.
pub fn files_action(state: &mut AppState, cx: &Ctx, a: crate::actions::FilesAction) {
    use crate::actions::FilesAction as A;
    match a {
        A::PickRoot => {
            let mut dlg = rfd::FileDialog::new();
            if let Some(r) = &state.files.root {
                dlg = dlg.set_directory(r);
            }
            if let Some(dir) = dlg.pick_folder() {
                let _ = cx.store.fabric_cache_put(FILES_ROOT_KEY, &dir.to_string_lossy());
                state.files.root = Some(dir);
                state.files.cache.clear();
                state.files.expanded.clear();
            }
        }
        A::SetRoot(dir) => {
            let _ = cx.store.fabric_cache_put(FILES_ROOT_KEY, &dir.to_string_lossy());
            state.files.root = Some(dir);
            state.files.cache.clear();
            state.files.expanded.clear();
            state.files.filter.clear();
        }
        A::CloseRoot => {
            let _ = cx.store.fabric_cache_put(FILES_ROOT_KEY, "");
            state.files.root = None;
            state.files.cache.clear();
            state.files.expanded.clear();
            state.files.filter.clear();
        }
        A::Refresh => state.files.cache.clear(),
        A::Open(p, preview) => open_file_as(state, cx, p, preview),
        A::OpenText(p) => open_file(state, cx, Some(p)),
        A::Import(p) => crate::drop::import_into_active(state, cx, &p),
        A::Query(p) => {
            if let Err(e) = crate::localq::open_file_table(state, cx, &p) {
                cx.toast(ToastKind::Warning, e);
            }
        }
        A::NewFile(dir) => {
            if let Some(p) = rfd::FileDialog::new().set_directory(&dir).add_filter("SQL", &["sql"]).set_file_name("query.sql").save_file() {
                if !p.exists() {
                    if let Err(e) = std::fs::write(&p, "") {
                        cx.toast(ToastKind::Error, format!("Could not create {}: {e}", p.display()));
                        return;
                    }
                }
                state.files.cache.clear();
                open_file(state, cx, Some(p));
            }
        }
        A::NewNotebook(dir) => {
            if let Some(p) = rfd::FileDialog::new().set_directory(&dir).add_filter("Notebook", &["ipynb"]).set_file_name("notebook.ipynb").save_file() {
                if !p.exists() {
                    let lang = if cx.settings.notebooks.default_language.eq_ignore_ascii_case("pyspark") { cobalt_notebook::CellLanguage::Python } else { cobalt_notebook::CellLanguage::Sql };
                    let mut nb = cobalt_notebook::Notebook::new(lang);
                    nb.cells.push(cobalt_notebook::Cell::code(""));
                    if let Err(e) = std::fs::write(&p, nb.to_ipynb()) {
                        cx.toast(ToastKind::Error, format!("Could not create {}: {e}", p.display()));
                        return;
                    }
                }
                state.files.cache.clear();
                open_file(state, cx, Some(p));
            }
        }
        A::Reveal(p) => {
            let target = if p.is_dir() { p.clone() } else { p.parent().map(|d| d.to_path_buf()).unwrap_or(p.clone()) };
            if let Err(e) = open::that(&target) {
                cx.toast(ToastKind::Error, format!("Could not open {}: {e}", target.display()));
            }
        }
    }
}

/// A query shortcut (Alt+F1 = sp_help…): `{sel}` becomes the selection or the word at the caret,
/// single quotes doubled; the SQL runs in the active tab without touching the editor text.
pub fn run_query_shortcut(state: &mut AppState, cx: &Ctx, template: &str) {
    let Some(idx) = state.active_tab else { return };
    let Some(t) = state.tabs.get(idx) else { return };
    if !t.conn.is_connected() {
        cx.toast(ToastKind::Warning, "Connect the tab first.");
        return;
    }
    if t.is_running() {
        cx.toast(ToastKind::Warning, "A query is already running in this tab.");
        return;
    }
    let sel = match crate::editor_text::selected_script(t) {
        Some((s, _)) => s.trim().to_string(),
        None => {
            let chars: Vec<char> = t.text.chars().collect();
            let (a, b) = crate::editor_core::word_at(&chars, t.editor.cursors.primary().head);
            chars[a..b].iter().collect::<String>()
        }
    };
    if template.contains("{sel}") && sel.is_empty() {
        cx.toast(ToastKind::Warning, "Select an object name (or put the caret on one) first.");
        return;
    }
    let sql = template.replace("{sel}", &sel.replace('\'', "''"));
    let opts = t.exec.clone().with_defaults(&cx.settings.execution.session);
    execute(state, cx, idx, sql, opts, 1);
    state.tabs[idx].results_tab = ResultsTab::Results;
}

/// `snippets.toml` next to settings.toml: `[[snippet]]` tables with `prefix`, `label` and `body`
/// (VS Code tab-stop syntax: `${1:placeholder}`, `$0`). A commented template is written when the
/// file does not exist. Returns the snippets and the file's modification time.
pub fn load_user_snippets(paths: &AppPaths) -> (Vec<cobalt_sql::snippets::UserSnippet>, Option<std::time::SystemTime>) {
    #[derive(serde::Deserialize)]
    struct SnippetFile {
        #[serde(default)]
        snippet: Vec<cobalt_sql::snippets::UserSnippet>,
    }
    let path = paths.config_dir.join("snippets.toml");
    if !path.exists() {
        let _ = std::fs::create_dir_all(&paths.config_dir);
        let template = "# Cobalt SQL Works — your snippets. Reloaded automatically when saved.\n\
# Type the prefix in the editor and accept the suggestion; Tab moves between ${n:placeholders}, $0 is the final caret.\n\
#\n\
# [[snippet]]\n\
# prefix = \"topn\"\n\
# label = \"SELECT TOP (n) with ORDER BY\"\n\
# body = \"SELECT TOP (${1:100}) *\\nFROM ${2:table}\\nORDER BY ${3:column} DESC$0\"\n";
        let _ = std::fs::write(&path, template);
    }
    let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    match toml::from_str::<SnippetFile>(&text) {
        Ok(f) => (f.snippet.into_iter().filter(|s| !s.prefix.trim().is_empty() && !s.body.is_empty()).collect(), mtime),
        Err(e) => {
            tracing::warn!(path = %path.display(), error = %e, "snippets.toml could not be parsed");
            (Vec::new(), mtime)
        }
    }
}

/// Open in Excel's folder is Cobalt's own. A workbook goes once nobody has written to it for a day;
/// one that Excel has open can't be deleted on Windows, and goes another time.
pub fn remove_old_workbooks(dir: &std::path::Path) {
    let day = std::time::Duration::from_secs(24 * 3600);
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        let old = e.metadata().is_ok_and(|m| m.is_file() && m.modified().is_ok_and(|t| t.elapsed().is_ok_and(|a| a > day)));
        if old && path.extension().is_some_and(|x| x == "xlsx") {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// The result set (or its selection) as a temporary .xlsx, opened with the system's handler.
pub fn open_in_excel(state: &mut AppState, cx: &Ctx, idx: usize, set: usize, selection_only: bool) {
    let Some(t) = state.tabs.get(idx) else { return };
    let Some(v) = t.run.as_ref().and_then(|r| r.result_sets.get(set)) else { return };
    let rs = if selection_only && !matches!(v.grid.selection, Selection::None | Selection::All) {
        match subset(&v.rs, &v.grid.selection) {
            Ok(r) => r,
            Err(e) => {
                cx.toast(ToastKind::Error, e);
                return;
            }
        }
    } else {
        v.rs.clone()
    };
    let base = t.title.split(" · ").next().unwrap_or("results").replace(|c: char| !c.is_alphanumeric() && c != '_' && c != '-', "_");
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
    let dir = std::env::temp_dir().join("cobalt-excel");
    let path = dir.join(format!("{base}-{}-{nanos}.xlsx", set + 1));
    let opts = cobalt_export::ExportOptions::from_settings(&cx.settings.export);
    let fmt = state.formatter.clone().with_max_chars(0);
    let tx = cx.export_tx.clone();
    let host = cx.host.clone();
    cx.toast(ToastKind::Info, format!("Opening {} rows in Excel…", fmt_count(rs.visible_count() as u64)));
    std::thread::Builder::new()
        .name("cobalt-open-excel".into())
        .spawn(move || {
            let _ = std::fs::create_dir_all(&dir);
            remove_old_workbooks(&dir);
            let mut progress = |_: cobalt_export::Progress| true;
            let result = cobalt_export::export_to_file(&rs, cobalt_export::Format::Excel, &path, &opts, &fmt, &mut progress)
                .map_err(|e| e.to_string())
                .and_then(|s| {
                    // COBALT_NO_OPEN=1: write the file but do not launch the viewer (agent tests)
                    if std::env::var_os("COBALT_NO_OPEN").is_some() {
                        return Ok(format!("Wrote {} rows to {}", fmt_count(s.rows as u64), path.display()));
                    }
                    open::that(&path).map(|_| format!("Opened {} rows in Excel ({})", fmt_count(s.rows as u64), path.display())).map_err(|e| format!("Could not open {}: {e}", path.display()))
                });
            let _ = tx.send(ExportDone { result, tab: None, path: None });
            host.request_repaint();
        })
        .ok();
}

pub fn apply_view(state: &mut AppState, cx: &Ctx, idx: usize, set: usize, spec: cobalt_results::ViewSpec) {
    let Some(v) = state.tabs.get_mut(idx).and_then(|t| t.run.as_mut()).and_then(|r| r.result_sets.get_mut(set)) else { return };
    v.grid.view = spec.clone();
    v.grid.selection = Selection::None;
    v.grid.anchor = None;
    let rs = v.rs.clone();
    if rs.row_count() < 100_000 {
        if let Err(e) = rs.apply_view(spec) {
            cx.toast(ToastKind::Error, format!("Filter failed: {e}"));
        }
    } else {
        v.grid.applying_view = true;
        let host = cx.host.clone();
        cx.session.handle().spawn_blocking(move || {
            if let Err(e) = rs.apply_view(spec) {
                tracing::error!(error = %e, "apply_view failed");
            }
            host.request_repaint();
        });
    }
}

pub fn copy_cells(state: &mut AppState, cx: &Ctx, idx: usize, set: usize, kind: CopyKind) {
    let Some(t) = state.tabs.get(idx) else { return };
    let Some(v) = t.run.as_ref().and_then(|r| r.result_sets.get(set)) else { return };
    let sel = if v.grid.selection == Selection::None { Selection::All } else { v.grid.selection.clone() };
    let count = sel.cell_count(v.rs.visible_count(), v.rs.column_count());
    if count > 5_000_000 {
        cx.toast(ToastKind::Warning, "That's more than 5 million cells — use Save results as… instead.");
        return;
    }
    let table = guess_table_name(&t.text).unwrap_or_default();
    let opts = copy::CopyOptions { fmt: &state.formatter.clone().with_max_chars(0), null_as: &cx.settings.results.copy_null_as, table_name: &table };
    if let Some(text) = copy::build(&v.rs, &sel, kind, &opts) {
        cx.host.copy_text(text);
        state.flash(format!("Copied {} cell{}", fmt_count(count as u64), if count == 1 { "" } else { "s" }));
    }
}

fn guess_table_name(sql: &str) -> Option<String> {
    let lower = sql.to_ascii_lowercase();
    let pos = lower.find(" from ")? + 6;
    let rest = sql[pos..].trim_start();
    let name: String = rest.chars().take_while(|c| !c.is_whitespace() && *c != ';' && *c != '(' && *c != ',').collect();
    if name.is_empty() { None } else { Some(name) }
}

pub fn pop_out_result(state: &mut AppState, idx: usize, set: usize) {
    let Some(t) = state.tabs.get_mut(idx) else { return };
    let Some(r) = t.run.as_ref() else { return };
    let Some(v) = r.result_sets.get(set) else { return };
    let rs = v.rs.clone();
    let title = format!("{} · result {}", t.title.split(" · ").next().unwrap_or("Result"), set + 1);
    let new_idx = state.new_tab();
    let nt = &mut state.tabs[new_idx];
    nt.title = title;
    nt.custom_title = true;
    nt.text = String::new();
    let mut run = RunView::new(RunId(0));
    run.state = RunViewState::Done;
    run.result_sets.push(ResultSetView::new(rs, false));
    nt.run = Some(run);
    nt.results_fraction = 0.95;
    nt.mark_saved();
}

// ---------------------------------------------------------------------------------------------
// Export
// ---------------------------------------------------------------------------------------------

pub const FORMAT_LABELS: &[(&str, &str)] = &[
    ("CSV", "csv"),
    ("TSV", "tsv"),
    ("Excel workbook", "xlsx"),
    ("JSON", "json"),
    ("JSON Lines", "jsonl"),
    ("XML", "xml"),
    ("Markdown table", "md"),
    ("Parquet", "parquet"),
    ("Arrow IPC (Feather)", "arrow"),
    ("Delta Lake table (folder)", "delta"),
    ("SQLite database (table)", "sqlite"),
    ("DuckDB database (table)", "duckdb"),
];

/// [`FORMAT_LABELS`] index of a format by extension.
pub fn format_index(ext: &str) -> usize {
    FORMAT_LABELS.iter().position(|(_, e)| *e == ext).unwrap_or(0)
}



/// The export options for the SQLite format: table `index` 0 keeps the name, later result sets
/// get `_2`, `_3`…; mode 0 = create, 1 = replace, 2 = append.
pub fn sqlite_options(table: &str, mode: usize, index: usize) -> cobalt_export::SqliteOptions {
    let table = table.trim();
    let table = if index == 0 || table.is_empty() { table.to_string() } else { format!("{table}_{}", index + 1) };
    let mode = match mode {
        1 => cobalt_export::SqliteMode::Replace,
        2 => cobalt_export::SqliteMode::Append,
        _ => cobalt_export::SqliteMode::Create,
    };
    cobalt_export::SqliteOptions { table, mode }
}

pub fn open_export_dialog(state: &mut AppState, cx: &Ctx, idx: usize, set: usize, selection_only: bool) {
    let Some(t) = state.tabs.get(idx) else { return };
    let base = t.title.split(" · ").next().unwrap_or("results").replace(|c: char| !c.is_alphanumeric() && c != '_' && c != '-', "_");
    let dir = cx.settings.export.last_dir.clone().or_else(|| directories::UserDirs::new().and_then(|u| u.download_dir().map(|d| d.to_string_lossy().to_string()))).unwrap_or_default();
    let format_index = cx.settings.export.last_format.as_deref().and_then(|f| FORMAT_LABELS.iter().position(|(_, e)| *e == f)).unwrap_or(0);
    let ext = FORMAT_LABELS[format_index].1;
    let path = std::path::Path::new(&dir).join(if ext == "delta" { base.clone() } else { format!("{base}.{ext}") }).to_string_lossy().to_string();
    state.dialog = Dialog::Export(Box::new(ExportDialog {
        tab_index: idx,
        set_index: set,
        format_index,
        path,
        selection_only,
        delta_mode: 0,
        delta_partition: String::new(),
        destination: 0,
        onelake_item: cx.store.fabric_cache_get(LAST_LAKEHOUSE_KEY).ok().flatten().map(|(v, _)| v).filter(|v| !v.is_empty()),
        onelake_name: String::new(),
        onelake_schema: String::new(),
        csv_delimiter: cx.settings.export.csv_delimiter.clone(),
        csv_headers: cx.settings.export.csv_include_headers,
        json_lines: cx.settings.export.json_lines,
        running: false,
        progress: None,
        result: None,
        cancel: Arc::new(AtomicBool::new(false)),
        run_mode: None,
        import: None,
        sqlite_table: base,
        sqlite_mode: 0,
    }));
}

/// "Run to File…": the export dialog in run mode for the tab's script (selection or all).
pub fn open_run_to_file(state: &mut AppState, cx: &Ctx, idx: usize, mode: RunMode) {
    if state.tabs.get(idx).map(|t| t.is_running()).unwrap_or(true) {
        cx.toast(ToastKind::Warning, "A query is already running in this tab.");
        return;
    }
    open_export_dialog(state, cx, idx, 0, false);
    if let Dialog::Export(d) = &mut state.dialog {
        d.run_mode = Some(mode);
    }
}

/// Build the export job from the dialog's target fields (format, path or OneLake, Delta
/// options), recording the last format/folder. On a validation error the message lands in
/// `d.result` and `None` comes back.
fn build_export_job(state: &mut AppState, cx: &Ctx, d: &mut ExportDialog) -> Option<ExportJob> {
    let (_, ext) = FORMAT_LABELS[d.format_index];
    let mut settings = cx.settings.export.clone();
    settings.csv_delimiter = d.csv_delimiter.clone();
    settings.csv_include_headers = d.csv_headers;
    settings.json_lines = d.json_lines;
    let onelake = if d.destination == 1 {
        let Some(item_id) = d.onelake_item.clone() else {
            d.result = Some(Err("Choose a lakehouse.".into()));
            return None;
        };
        let name = d.onelake_name.trim().trim_matches('/').to_string();
        if name.is_empty() || name.contains(['\\', ':']) {
            d.result = Some(Err(if ext == "delta" { "Give the table a name." } else { "Give the file a name." }.into()));
            return None;
        }
        let Some(item) = state.fabric.item(&item_id).cloned() else {
            d.result = Some(Err("That lakehouse is no longer listed; refresh the Fabric panel.".into()));
            return None;
        };
        let Some(slot) = state.fabric.slot else {
            d.result = Some(Err("Sign in to Fabric first (Fabric panel).".into()));
            return None;
        };
        let _ = cx.store.fabric_cache_put(LAST_LAKEHOUSE_KEY, &item.id);
        let mut schema = d.onelake_schema.trim().trim_matches('/').to_string();
        if schema.is_empty() {
            if let Some(default) = state.fabric.details.get(&item_id).and_then(|d| d.get()).and_then(|t| t.default_schema.clone()) {
                schema = default;
            }
        }
        Some(OneLakeJob { item, name, schema, slot, tenant: cx.settings.connections.entra_default_tenant.clone(), hint: state.fabric.account.as_ref().map(|a| a.username.clone()) })
    } else {
        if d.path.trim().is_empty() {
            d.result = Some(Err("Choose a file path.".into()));
            return None;
        }
        None
    };
    state.settings_patch.push(SettingsPatch::LastExportFormat(ext.to_string()));
    let job = ExportJob {
        ext: ext.to_string(),
        path: d.path.trim().to_string(),
        delta_mode: d.delta_mode,
        delta_partition: d.delta_partition.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
        sqlite_table: d.sqlite_table.clone(),
        sqlite_mode: d.sqlite_mode,
        duckdb_root: duckdb_root(cx),
        settings,
        fmt: state.formatter.clone().with_max_chars(0),
        onelake,
    };
    if job.onelake.is_none() {
        if let Some(parent) = std::path::Path::new(&job.path).parent() {
            state.settings_patch.push(SettingsPatch::LastExportDir(parent.to_string_lossy().to_string()));
        }
    }
    Some(job)
}

/// Validate the Run to File dialog, stash the target on the tab and start the run.
pub fn start_run_export(state: &mut AppState, cx: &Ctx) {
    let Dialog::Export(mut d) = std::mem::take(&mut state.dialog) else { return };
    let Some(mode) = d.run_mode else {
        state.dialog = Dialog::Export(d);
        return;
    };
    let idx = d.tab_index;
    let Some(t) = state.tabs.get(idx) else {
        state.dialog = Dialog::Export(d);
        return;
    };
    if t.is_running() {
        d.result = Some(Err("A query is already running in this tab.".into()));
        state.dialog = Dialog::Export(d);
        return;
    }
    let Some(job) = build_export_job(state, cx, &mut d) else {
        state.dialog = Dialog::Export(d);
        return;
    };
    state.tabs[idx].pending_export = Some(Box::new(job));
    state.dialog = Dialog::None;
    run(state, cx, idx, mode);
    // nothing to run (empty script)? don't leave the target armed for the next plain run
    if state.tabs[idx].run.as_ref().map(|r| !r.is_live()).unwrap_or(true) && state.tabs[idx].pending_run.is_none() && !matches!(state.dialog, Dialog::ConfirmWrite { .. })
        && state.tabs[idx].pending_export.take().is_some() {
            cx.toast(ToastKind::Warning, "Nothing to run.");
        }
}

/// OneLake accepts an Azure Storage token; when the registration lacks that permission the Fabric
/// API token (with OneLake.ReadWrite.All) works too. Silent first, then the browser as a last resort.
pub(crate) async fn onelake_token(resolver: Arc<CredentialResolver>, slot: ProfileId, tenant: Option<String>, hint: Option<String>, prompter: UiPrompter) -> Result<String, String> {
    use cobalt_auth::provider::{FABRIC_API_RESOURCE, ONELAKE_RESOURCE};
    // the Azure Storage audience is what the OneLake data plane (DFS/ABFS, the JVM) accepts; the
    // Fabric API token only serves the blob path exports take, so it is a last resort here
    if let Ok(Some(ts)) = resolver.resource_token_silent(slot, ONELAKE_RESOURCE, tenant.as_deref()).await {
        return Ok(ts.access.token.expose().to_string());
    }
    if let Ok(Some(ts)) = resolver.resource_token_silent(slot, FABRIC_API_RESOURCE, tenant.as_deref()).await {
        if ts.access.scope.split(' ').any(|s| s.contains("OneLake")) {
            return Ok(ts.access.token.expose().to_string());
        }
    }
    match resolver.onelake_token(slot, tenant.as_deref(), hint.as_deref(), &prompter).await {
        Ok(ts) => Ok(ts.access.token.expose().to_string()),
        Err(e) => Err(format!("OneLake sign-in failed: {e}. Add the delegated permission Azure Storage › user_impersonation (or Power BI Service › OneLake.ReadWrite.All) to the app registration and sign in again.")),
    }
}

/// The Azure Storage token the local Spark session's JVM needs (ABFS refuses the Fabric API
/// audience): silently when possible, otherwise through the browser. No Fabric-token fallback.
pub(crate) async fn onelake_storage_token(resolver: Arc<CredentialResolver>, slot: ProfileId, tenant: Option<String>, hint: Option<String>, prompter: UiPrompter) -> Result<String, String> {
    use cobalt_auth::provider::ONELAKE_RESOURCE;
    if let Ok(Some(ts)) = resolver.resource_token_silent(slot, ONELAKE_RESOURCE, tenant.as_deref()).await {
        return Ok(ts.access.token.expose().to_string());
    }
    match resolver.onelake_token(slot, tenant.as_deref(), hint.as_deref(), &prompter).await {
        Ok(ts) => Ok(ts.access.token.expose().to_string()),
        Err(e) => Err(format!("OneLake sign-in failed: {e}. The Spark session needs an Azure Storage token (delegated permission Azure Storage › user_impersonation on the app registration); sign in again on the Fabric panel.")),
    }
}

/// Start the export thread for a run-to-export and return the sink the session actor feeds.
pub(crate) fn spawn_run_export(state: &mut AppState, cx: &Ctx, tab: Option<TabId>, job: ExportJob) -> crate::session::RunSink {
    use crate::session::{RunSink, SinkMsg};
    let (tx, rx) = std::sync::mpsc::sync_channel::<SinkMsg>(8);
    let mut rx = rx;
    let progress_cell = Arc::new(parking_lot::Mutex::new((0usize, 0usize)));
    state.export_progress = Some(progress_cell.clone());
    let host = cx.host.clone();
    let done_tx = cx.export_tx.clone();
    // OneLake needs a token: fetch it on the session runtime while the query starts
    let token_rx = job.onelake.as_ref().map(|o| {
        let (ttx, trx) = tokio::sync::oneshot::channel::<Result<String, String>>();
        let prompter = UiPrompter { cancel: Arc::new(AtomicBool::new(false)), device: Arc::new(parking_lot::Mutex::new(None)), url: Arc::new(parking_lot::Mutex::new(None)), host: host.clone() };
        let resolver = cx.resolver.clone();
        let (slot, tenant, hint) = (o.slot, o.tenant.clone(), o.hint.clone());
        cx.session.spawn(async move {
            let _ = ttx.send(onelake_token(resolver, slot, tenant, hint, prompter).await);
        });
        trx
    });
    std::thread::Builder::new()
        .name("cobalt-run-export".into())
        .spawn(move || {
            // whatever happens (including a panic in a writer), the run must learn the outcome
            struct DoneGuard {
                tx: Sender<ExportDone>,
                tab: Option<TabId>,
                host: crate::host::Host,
                result: Option<Result<String, String>>,
                path: Option<PathBuf>,
            }
            impl Drop for DoneGuard {
                fn drop(&mut self) {
                    let result = self.result.take().unwrap_or_else(|| Err("the export thread stopped unexpectedly".into()));
                    let _ = self.tx.send(ExportDone { result, tab: self.tab, path: self.path.take() });
                    self.host.request_repaint();
                }
            }
            let local_path = if job.onelake.is_none() { Some(job.local_path(0)) } else { None };
            let mut guard = DoneGuard { tx: done_tx, tab, host: host.clone(), result: None, path: local_path };
            let started = Instant::now();
            let token = match token_rx {
                Some(trx) => match trx.blocking_recv() {
                    Ok(Ok(t)) => Some(t),
                    Ok(Err(e)) => {
                        guard.result = Some(Err(e));
                        return;
                    }
                    Err(_) => {
                        guard.result = Some(Err("OneLake sign-in did not complete.".into()));
                        return;
                    }
                },
                None => None,
            };
            let host2 = host.clone();
            let pc = progress_cell.clone();
            let mut progress = move |p: cobalt_export::Progress| -> bool {
                *pc.lock() = (p.rows_done, p.rows_total);
                host2.request_repaint();
                true
            };
            let mut lines: Vec<String> = Vec::new();
            let mut error: Option<String> = None;
            let mut sets = 0usize;
            loop {
                match rx.recv().ok() {
                    Some(SinkMsg::SetStart { index, columns, schema }) => {
                        sets += 1;
                        match run_export_set(&job, token.as_deref(), index, columns, schema, &mut rx, &mut progress) {
                            Ok(line) => lines.push(line),
                            Err(e) => {
                                error = Some(e);
                                break;
                            }
                        }
                    }
                    Some(SinkMsg::Failed(m)) => {
                        error = Some(m);
                        break;
                    }
                    Some(SinkMsg::RunEnd) | None => break,
                    Some(SinkMsg::Batch(_)) | Some(SinkMsg::SetEnd) => {}
                }
            }
            // dropping `rx` here tells the actor to stop streaming if it is still running
            drop(rx);
            let _ = sets;
            let result = match error {
                None if lines.is_empty() && tab.is_none() => Err("The file produced no rows to write.".into()),
                None if lines.is_empty() => Err("The query produced no result set to export.".into()),
                None => Ok(if lines.len() == 1 { lines.remove(0) } else { format!("{} ({:.1}s total)", lines.join("; "), started.elapsed().as_secs_f32()) }),
                Some(e) if e == "cancelled" && lines.is_empty() => Err("Export cancelled; the partial output was removed.".into()),
                Some(e) if e == "cancelled" => Err(format!("Export cancelled; the partial output was removed. Earlier result sets were written: {}", lines.join("; "))),
                Some(e) if lines.is_empty() => Err(e),
                Some(e) => Err(format!("{e} — earlier result sets were written: {}", lines.join("; "))),
            };
            guard.result = Some(result);
        })
        .ok();
    RunSink { tx, preview_rows: RUN_EXPORT_PREVIEW_ROWS }
}

/// Write one streamed result set to the job's target (blocking; called on the export thread).
fn run_export_set(
    job: &ExportJob,
    token: Option<&str>,
    index: usize,
    columns: Vec<ColumnInfo>,
    schema: arrow::datatypes::SchemaRef,
    rx: &mut std::sync::mpsc::Receiver<crate::session::SinkMsg>,
    progress: &mut (dyn FnMut(cobalt_export::Progress) -> bool + Send),
) -> Result<String, String> {
    use crate::session::SinkMsg;
    use cobalt_export::{Source, StreamItem, StreamSource};
    let started = Instant::now();
    let rx: &mut std::sync::mpsc::Receiver<SinkMsg> = rx; // a unique borrow moves into the closure (Receiver is Send, not Sync)
    let source = Source::Stream(StreamSource::new(columns, schema, move || match rx.recv().ok() {
        Some(SinkMsg::Batch(b)) => StreamItem::Batch(b),
        Some(SinkMsg::SetEnd) => StreamItem::End,
        Some(SinkMsg::Failed(m)) => StreamItem::Failed(m),
        Some(SinkMsg::RunEnd) | None => StreamItem::Failed("the query ended before the result set was complete".into()),
        Some(SinkMsg::SetStart { .. }) => StreamItem::Failed("unexpected result set boundary".into()),
    }));
    let ext = job.ext.as_str();
    let size = |b: u64| humansize::format_size(b, humansize::DECIMAL);
    match &job.onelake {
        None => {
            let path = job.local_path(index);
            if ext == "delta" {
                let opts = job.delta_options(None);
                cobalt_export_delta::write_delta_source_blocking(&source, &path, &opts, progress)
                    .map(|s| format!("Wrote {} rows to Delta table {} in {:.1}s", fmt_count(s.rows as u64), path.display(), started.elapsed().as_secs_f32()))
                    .map_err(|e| e.to_string())
            } else {
                let format = cobalt_export::Format::from_extension(ext).unwrap_or(cobalt_export::Format::Csv);
                let opts = job.export_options(index);
                let shown = if ext == "sqlite" || ext == "duckdb" { let t = if ext == "duckdb" { opts.duckdb.table.clone() } else { opts.sqlite.table.clone() }; format!("table {} in {}", if t.is_empty() { path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default() } else { t }, path.display()) } else { path.display().to_string() };
                cobalt_export::export_source_to_file(&source, format, &path, &opts, &job.fmt, progress)
                    .map(|s| format!("Wrote {} rows ({}) to {shown} in {:.1}s", fmt_count(s.rows as u64), size(s.bytes), started.elapsed().as_secs_f32()))
                    .map_err(|e| e.to_string())
            }
        }
        Some(o) => {
            let token = token.ok_or_else(|| "no OneLake token".to_string())?;
            let name = job.onelake_name(index);
            let relative = if ext == "delta" {
                if o.schema.is_empty() { format!("Tables/{name}") } else { format!("Tables/{}/{name}", o.schema) }
            } else {
                format!("Files/{name}")
            };
            let shown = if ext == "delta" && !o.schema.is_empty() { format!("{}.{name}", o.schema) } else { name.clone() };
            let target = cobalt_export_delta::RemoteTarget::onelake(&o.item.workspace_id, &o.item.id, &relative, token).map_err(|e| e.to_string())?;
            let lh_name = o.item.display_name.clone();
            if ext == "delta" {
                let opts = job.delta_options(Some(name.clone()));
                cobalt_export_delta::write_delta_remote_source_blocking(&source, &target, &opts, progress)
                    .map(|s| format!("Wrote {} rows to {lh_name}/Tables/{shown} in {:.1}s", fmt_count(s.rows as u64), started.elapsed().as_secs_f32()))
                    .map_err(|e| e.to_string())
            } else {
                // stream to a local temp file, then upload it as one object
                let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
                let path = std::env::temp_dir().join(format!("cobalt-onelake-{}-{nanos}.{ext}", std::process::id()));
                let format = cobalt_export::Format::from_extension(ext).unwrap_or(cobalt_export::Format::Csv);
                let opts = job.export_options(index);
                let r = cobalt_export::export_source_to_file(&source, format, &path, &opts, &job.fmt, progress).map_err(|e| e.to_string()).and_then(|s| {
                    cobalt_export_delta::upload_file_blocking(&target, &path).map(|bytes| (s.rows, bytes)).map_err(|e| e.to_string())
                });
                let _ = std::fs::remove_file(&path);
                r.map(|(rows, bytes)| format!("Wrote {} rows ({}) to {lh_name}/Files/{name} in {:.1}s", fmt_count(rows as u64), size(bytes), started.elapsed().as_secs_f32()))
            }
        }
    }
}

pub fn start_export(state: &mut AppState, cx: &Ctx) {
    let Dialog::Export(d) = &mut state.dialog else { return };
    let Some(t) = state.tabs.get(d.tab_index) else { return };
    let Some(v) = t.run.as_ref().and_then(|r| r.result_sets.get(d.set_index)) else { return };
    let rs = v.rs.clone();
    let selection = if d.selection_only { Some(v.grid.selection.clone()) } else { None };
    let (_, ext) = FORMAT_LABELS[d.format_index];
    let onelake = if d.destination == 1 {
        let Some(item_id) = d.onelake_item.clone() else {
            d.result = Some(Err("Choose a lakehouse.".into()));
            return;
        };
        let name = d.onelake_name.trim().trim_matches('/').to_string();
        if name.is_empty() || name.contains(['\\', ':']) {
            d.result = Some(Err(if ext == "delta" { "Give the table a name." } else { "Give the file a name." }.into()));
            return;
        }
        let Some(item) = state.fabric.item(&item_id).cloned() else {
            d.result = Some(Err("That lakehouse is no longer listed; refresh the Fabric panel.".into()));
            return;
        };
        let Some(slot) = state.fabric.slot else {
            d.result = Some(Err("Sign in to Fabric first (Fabric panel).".into()));
            return;
        };
        let _ = cx.store.fabric_cache_put(LAST_LAKEHOUSE_KEY, &item.id);
        // default to the lakehouse's schema when it is schema-enabled and none was typed
        let mut schema = d.onelake_schema.trim().trim_matches('/').to_string();
        if schema.is_empty() {
            if let Some(default) = state.fabric.details.get(&item_id).and_then(|d| d.get()).and_then(|t| t.default_schema.clone()) {
                schema = default;
            }
        }
        Some((item, name, slot, schema))
    } else {
        None
    };
    let path = if onelake.is_some() {
        // scratch file for non-Delta formats; Delta writes straight to OneLake
        std::env::temp_dir().join(format!("cobalt-onelake-{}.{}", uuid::Uuid::new_v4(), if ext == "delta" { "delta" } else { &ext }))
    } else {
        PathBuf::from(d.path.trim())
    };
    if path.as_os_str().is_empty() {
        d.result = Some(Err("Choose a file path.".into()));
        return;
    }
    state.settings_patch.push(SettingsPatch::LastExportFormat(ext.to_string()));
    d.running = true;
    d.result = None;
    d.progress = Some((0, rs.visible_count()));
    let cancel = d.cancel.clone();
    cancel.store(false, Ordering::Relaxed);
    let mut settings = cx.settings.export.clone();
    settings.csv_delimiter = d.csv_delimiter.clone();
    settings.csv_include_headers = d.csv_headers;
    settings.json_lines = d.json_lines;
    let delta_mode = d.delta_mode;
    let delta_partition: Vec<String> = d.delta_partition.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    let sqlite = sqlite_options(&d.sqlite_table, d.sqlite_mode, 0);
    let sqlite2 = sqlite.clone();
    let duck = cobalt_export::DuckDbOptions { table: sqlite.table.clone(), mode: sqlite.mode, lib_root: duckdb_root(cx) };
    let duck2 = duck.clone();
    let fmt = state.formatter.clone().with_max_chars(0);
    let tx = cx.export_tx.clone();
    let host = cx.host.clone();
    let ext = ext.to_string();
    let progress_cell = Arc::new(parking_lot::Mutex::new((0usize, rs.visible_count())));
    let pc = progress_cell.clone();
    state.export_progress = Some(progress_cell);
    // For a selection, materialize the selected rows/cols into a temporary ResultSet.
    let rs = match selection {
        Some(sel) if sel != Selection::None && sel != Selection::All => match subset(&rs, &sel) {
            Ok(r) => r,
            Err(e) => {
                d.running = false;
                d.result = Some(Err(e));
                return;
            }
        },
        _ => rs,
    };
    if let Some((item, name, slot, schema)) = onelake {
        // OneLake: get a storage token on the session runtime, then write from a blocking thread.
        let resolver = cx.resolver.clone();
        let tenant = cx.settings.connections.entra_default_tenant.clone();
        let hint = state.fabric.account.as_ref().map(|a| a.username.clone());
        let host2 = host.clone();
        let tx2 = tx.clone();
        let (ws_id, lh_id, lh_name) = (item.workspace_id.clone(), item.id.clone(), item.display_name.clone());
        let fmt2 = fmt.clone();
        let settings2 = settings.clone();
        let ext2 = ext.clone();
        let rs2 = rs.clone();
        let pc2 = pc.clone();
        let cancel2 = cancel.clone();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let prompter = UiPrompter { cancel: cancel_flag, device: Arc::new(parking_lot::Mutex::new(None)), url: Arc::new(parking_lot::Mutex::new(None)), host: host.clone() };
        cx.session.spawn(async move {
            // OneLake accepts an Azure Storage token; when the registration lacks that permission
            // the Fabric API token (with OneLake.ReadWrite.All) works too. Silent first, then the
            // browser as a last resort.
            use cobalt_auth::provider::{FABRIC_API_RESOURCE, ONELAKE_RESOURCE};
            let mut token: Option<String> = None;
            if let Ok(Some(ts)) = resolver.resource_token_silent(slot, ONELAKE_RESOURCE, tenant.as_deref()).await {
                token = Some(ts.access.token.expose().to_string());
            } else if let Ok(Some(ts)) = resolver.resource_token_silent(slot, FABRIC_API_RESOURCE, tenant.as_deref()).await {
                if ts.access.scope.split(' ').any(|s| s.contains("OneLake")) {
                    token = Some(ts.access.token.expose().to_string());
                }
            }
            let token = match token {
                Some(t) => t,
                None => match resolver.onelake_token(slot, tenant.as_deref(), hint.as_deref(), &prompter).await {
                    Ok(ts) => ts.access.token.expose().to_string(),
                    Err(e) => {
                        let _ = tx2.send(ExportDone { result: Err(format!("OneLake sign-in failed: {e}. Add the delegated permission Azure Storage › user_impersonation (or Power BI Service › OneLake.ReadWrite.All) to the app registration and sign in again.")), tab: None, path: None });
                        host2.request_repaint();
                        return;
                    }
                },
            };
            // schema-enabled lakehouses keep Delta tables under Tables/<schema>/<table>
            let relative = if ext2 == "delta" {
                if schema.is_empty() { format!("Tables/{name}") } else { format!("Tables/{schema}/{name}") }
            } else {
                format!("Files/{name}")
            };
            let shown = if ext2 == "delta" && !schema.is_empty() { format!("{schema}.{name}") } else { name.clone() };
            let target = match cobalt_export_delta::RemoteTarget::onelake(&ws_id, &lh_id, &relative, &token) {
                Ok(t) => t,
                Err(e) => {
                    let _ = tx2.send(ExportDone { result: Err(e.to_string()), tab: None, path: None });
                    host2.request_repaint();
                    return;
                }
            };
            let host3 = host2.clone();
            let result = tokio::task::spawn_blocking(move || {
                let started = Instant::now();
                let mut progress = |p: cobalt_export::Progress| -> bool {
                    *pc2.lock() = (p.rows_done, p.rows_total);
                    host3.request_repaint();
                    !cancel2.load(Ordering::Relaxed)
                };
                if ext2 == "delta" {
                    let mode = match delta_mode {
                        1 => cobalt_export_delta::DeltaMode::Overwrite,
                        2 => cobalt_export_delta::DeltaMode::Append,
                        _ => cobalt_export_delta::DeltaMode::Create,
                    };
                    let opts = cobalt_export_delta::DeltaOptions { mode, partition_columns: delta_partition, table_name: Some(name.clone()), description: None };
                    cobalt_export_delta::write_delta_remote_blocking(&rs2, &target, &opts, &mut progress)
                        .map(|s| format!("Wrote {} rows to {lh_name}/Tables/{shown} in {:.1}s", fmt_count(s.rows as u64), started.elapsed().as_secs_f32()))
                        .map_err(|e| e.to_string())
                } else {
                    let format = cobalt_export::Format::from_extension(&ext2).unwrap_or(cobalt_export::Format::Csv);
                    let mut opts = cobalt_export::ExportOptions::from_settings(&settings2);
                    opts.sqlite = sqlite2;
                    opts.duckdb = duck2;
                    let r = cobalt_export::export_to_file(&rs2, format, &path, &opts, &fmt2, &mut progress).map_err(|e| e.to_string()).and_then(|s| {
                        cobalt_export_delta::upload_file_blocking(&target, &path).map(|bytes| (s.rows, bytes)).map_err(|e| e.to_string())
                    });
                    let _ = std::fs::remove_file(&path);
                    r.map(|(rows, bytes)| format!("Wrote {} rows ({}) to {lh_name}/Files/{name} in {:.1}s", fmt_count(rows as u64), humansize::format_size(bytes, humansize::DECIMAL), started.elapsed().as_secs_f32()))
                }
            })
            .await
            .unwrap_or_else(|e| Err(format!("export thread failed: {e}")));
            let _ = tx2.send(ExportDone { result, tab: None, path: None });
            host2.request_repaint();
        });
        return;
    }
    std::thread::Builder::new()
        .name("cobalt-export".into())
        .spawn(move || {
            let started = Instant::now();
            let mut progress = |p: cobalt_export::Progress| -> bool {
                *pc.lock() = (p.rows_done, p.rows_total);
                host.request_repaint();
                !cancel.load(Ordering::Relaxed)
            };
            let result: Result<String, String> = if ext == "delta" {
                let mode = match delta_mode {
                    1 => cobalt_export_delta::DeltaMode::Overwrite,
                    2 => cobalt_export_delta::DeltaMode::Append,
                    _ => cobalt_export_delta::DeltaMode::Create,
                };
                let opts = cobalt_export_delta::DeltaOptions { mode, partition_columns: delta_partition, table_name: None, description: None };
                cobalt_export_delta::write_delta_blocking(&rs, &path, &opts, &mut progress).map(|s| format!("Wrote {} rows to Delta table {} in {:.1}s", fmt_count(s.rows as u64), path.display(), started.elapsed().as_secs_f32())).map_err(|e| e.to_string())
            } else {
                let format = cobalt_export::Format::from_extension(&ext).unwrap_or(cobalt_export::Format::Csv);
                let mut opts = cobalt_export::ExportOptions::from_settings(&settings);
                opts.sqlite = sqlite;
                opts.duckdb = duck;
                let shown = if ext == "sqlite" || ext == "duckdb" { let t = if ext == "duckdb" { opts.duckdb.table.clone() } else { opts.sqlite.table.clone() }; format!("table {} in {}", if t.is_empty() { path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default() } else { t }, path.display()) } else { path.display().to_string() };
                cobalt_export::export_to_file(&rs, format, &path, &opts, &fmt, &mut progress).map(|s| format!("Wrote {} rows ({}) to {shown} in {:.1}s", fmt_count(s.rows as u64), humansize::format_size(s.bytes, humansize::DECIMAL), started.elapsed().as_secs_f32())).map_err(|e| e.to_string())
            };
            let _ = tx.send(ExportDone { result, tab: None, path: Some(path) });
            host.request_repaint();
        })
        .ok();
}

fn subset(rs: &Arc<cobalt_results::ResultSet>, sel: &Selection) -> Result<Arc<cobalt_results::ResultSet>, String> {
    let (rows, cols) = sel.resolve(rs.visible_count(), rs.column_count()).ok_or("empty selection")?;
    let batch = rs.view_to_single_batch().map_err(|e| e.to_string())?;
    let row_idx = arrow::array::UInt32Array::from((*rows.start()..=*rows.end()).map(|r| r as u32).collect::<Vec<_>>());
    let col_idx: Vec<usize> = cols.collect();
    let columns: Vec<cobalt_core::ColumnInfo> = col_idx.iter().enumerate().map(|(i, &c)| { let mut ci = rs.columns[c].clone(); ci.ordinal = i; ci }).collect();
    let arrays = col_idx.iter().map(|&c| arrow::compute::take(batch.column(c), &row_idx, None)).collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
    let schema = Arc::new(arrow::datatypes::Schema::new(col_idx.iter().map(|&c| rs.schema.field(c).clone()).collect::<Vec<_>>()));
    let b = arrow::array::RecordBatch::try_new(schema, arrays).map_err(|e| e.to_string())?;
    Ok(cobalt_results::ResultSet::from_batches(0, columns, vec![b]))
}

/// Settings > Results > Open file after save. COBALT_NO_OPEN=1 only logs it (the check scripts).
fn open_saved(cx: &Ctx, path: &std::path::Path) {
    tracing::info!(path = %path.display(), "opening the exported file");
    if std::env::var_os("COBALT_NO_OPEN").is_some() {
        return;
    }
    if let Err(e) = open::that(path) {
        cx.toast(ToastKind::Error, format!("Could not open {}: {e}", path.display()));
    }
}

pub fn on_export_done(state: &mut AppState, cx: &Ctx, done: ExportDone) {
    state.export_progress = None;
    if let (true, Ok(_), Some(p)) = (cx.settings.export.open_after_save, &done.result, &done.path) {
        open_saved(cx, p);
    }
    if let Some(tab) = done.tab {
        // run-to-export: the outcome belongs to the run, not to a dialog
        if let Some(r) = state.tab_mut(tab).and_then(|t| t.run.as_mut()) {
            let (text, is_error) = match &done.result {
                Ok(m) => (m.clone(), false),
                Err(e) => (format!("Export failed: {e}"), true),
            };
            let path = if is_error { None } else { done.path.clone() };
            r.messages.push(MessageLine { text, is_error, is_batch_header: false, line: None, path });
        }
        match done.result {
            Ok(m) => cx.toast(ToastKind::Success, m),
            Err(e) => cx.toast(ToastKind::Error, e),
        }
        return;
    }
    if let Dialog::Export(d) = &mut state.dialog {
        d.running = false;
        d.progress = None;
        d.result = Some(done.result.clone());
        if let Ok(msg) = &done.result {
            cx.toast(ToastKind::Success, msg.clone());
            if let Some(parent) = std::path::Path::new(d.path.trim()).parent() {
                state.settings_patch.push(SettingsPatch::LastExportDir(parent.to_string_lossy().to_string()));
            }
        }
    } else {
        match done.result {
            Ok(m) => cx.toast(ToastKind::Success, m),
            Err(e) => cx.toast(ToastKind::Error, e),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// History
// ---------------------------------------------------------------------------------------------

pub fn refresh_history(state: &mut AppState, cx: &Ctx) {
    let q = HistoryQuery { text: if state.history.query.trim().is_empty() { None } else { Some(state.history.query.trim().to_string()) }, starred_only: state.history.starred_only, limit: 300, ..Default::default() };
    match cx.store.search_history(&q) {
        Ok(rows) => {
            state.history.entries = rows
                .into_iter()
                .map(|e| HistoryRow {
                    id: e.id,
                    sql: e.sql,
                    server: e.server,
                    database: e.database,
                    started: e.started_at,
                    duration_ms: e.duration_ms.map(|d| d as i64),
                    rows: e.rows.map(|r| r as i64),
                    status: e.status.as_str().to_string(),
                    error: e.error,
                    starred: e.starred,
                    profile_id: e.profile_id,
                    agent: e.agent,
                })
                .collect();
            state.history.loaded = true;
        }
        Err(e) => cx.toast(ToastKind::Error, format!("History: {e}")),
    }
}

pub fn import_ads(state: &mut AppState, cx: &Ctx, path: &str) -> Result<String, String> {
    let json = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let import = cobalt_store::parse_ads_settings_detailed(&json).map_err(|e| e.to_string())?;
    let summary = cx.store.import_library(&import.library, true).map_err(|e| e.to_string())?;
    load_library(state, cx);
    Ok(format!("Imported {} group{} and {} connection{}{}", summary.groups, if summary.groups == 1 { "" } else { "s" }, summary.profiles, if summary.profiles == 1 { "" } else { "s" }, if import.skipped.is_empty() { String::new() } else { format!("; skipped {} non-SQL Server connection(s)", import.skipped.len()) }))
}

/// Write every group and connection (never passwords or secrets) to a JSON file.
pub fn export_connections(state: &mut AppState, cx: &Ctx, path: &std::path::Path) {
    let _ = state;
    let result = cx.store.export_library().and_then(|l| l.to_json().map(|j| (l.profiles.len(), j))).map_err(|e| e.to_string()).and_then(|(n, json)| std::fs::write(path, json).map(|_| n).map_err(|e| e.to_string()));
    match result {
        Ok(n) => cx.toast(ToastKind::Success, format!("Exported {n} connection{} to {} (passwords are never included).", if n == 1 { "" } else { "s" }, path.display())),
        Err(e) => cx.toast(ToastKind::Error, format!("Export failed: {e}")),
    }
}

/// Merge groups and connections from a JSON file written by Export Connections.
pub fn import_connections(state: &mut AppState, cx: &Ctx, path: &std::path::Path) {
    let result = std::fs::read_to_string(path)
        .map_err(|e| e.to_string())
        .and_then(|json| cobalt_store::LibraryExport::from_json(&json).map_err(|e| e.to_string()))
        .and_then(|lib| cx.store.import_library(&lib, true).map_err(|e| e.to_string()));
    match result {
        Ok(summary) => {
            load_library(state, cx);
            cx.toast(ToastKind::Success, format!("Imported {} group{} and {} connection{}. Passwords are not carried over; you will be asked on first connect.", summary.groups, if summary.groups == 1 { "" } else { "s" }, summary.profiles, if summary.profiles == 1 { "" } else { "s" }));
        }
        Err(e) => cx.toast(ToastKind::Error, format!("Import failed: {e}")),
    }
}

pub fn maintenance(state: &mut AppState, cx: &Ctx) {
    let _ = cx.store.prune_history(cx.settings.history.retention_days, cx.settings.history.max_entries);
    let _ = cx.store.prune_closed_tabs(50);
    let _ = state;
}

#[cfg(test)]
mod launch_tests {
    use super::LaunchArgs;

    fn parse(s: &str) -> Option<LaunchArgs> {
        LaunchArgs::parse(s.split_whitespace().map(str::to_string))
    }

    #[test]
    fn nothing_asked() {
        assert!(parse("").is_none());
    }

    #[test]
    fn files_and_connection() {
        let l = parse("a.sql b.sqlplan -S local -d cobalt_test").unwrap();
        assert_eq!(l.files.len(), 2);
        assert_eq!(l.server.as_deref(), Some("local"));
        assert_eq!(l.database.as_deref(), Some("cobalt_test"));
    }

    #[test]
    fn launch_files_become_full_paths() {
        let args = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        let here = std::env::current_dir().unwrap();
        let out = LaunchArgs::absolute(args("a.sql -S sales-dev -d shop --other"));
        assert_eq!(out[0], here.join("a.sql").to_string_lossy());
        assert_eq!(out[1..], args("-S sales-dev -d shop --other")[..]);
    }

    #[test]
    fn sqlcmd_style_glued_flags_and_file_urls() {
        let l = parse("-Smyserver -Dmydb file:///tmp/x.sql --bogus").unwrap();
        assert_eq!(l.server.as_deref(), Some("myserver"));
        assert_eq!(l.database.as_deref(), Some("mydb"));
        assert_eq!(l.files[0].to_string_lossy(), "/tmp/x.sql");
    }
}

/// Handle a History pane action.
pub fn history_action(state: &mut AppState, cx: &Ctx, a: crate::actions::HistoryAction) {
    use crate::actions::HistoryAction as H;
    match a {
        H::Refresh => refresh_history(state, cx),
        H::OpenInTab(id) | H::Run(id) => {
            let run = matches!(a, H::Run(_));
            if let Some(e) = state.history.entries.iter().find(|e| e.id == id).cloned() {
                let title = format!("History {}", e.started.with_timezone(&chrono::Local).format("%m-%d %H:%M"));
                let profile = e.profile_id.filter(|p| state.library.profile(*p).is_some());
                new_query_tab(state, cx, profile, e.database.clone(), Some((title, e.sql.clone())), run && profile.is_some());
            }
        }
        H::Star(id, on) => {
            let _ = cx.store.set_starred(id, on);
            state.history.loaded = false;
        }
        H::Delete(id) => {
            let _ = cx.store.delete_history(id);
            state.history.loaded = false;
        }
        H::ClearAll => {
            let _ = cx.store.clear_history(true);
            state.history.loaded = false;
        }
        H::Copy(s) => {
            cx.host.copy_text(s);
            state.flash("Copied");
        }
    }
}

/// When a history entry ran: "just now", "12 min ago", "3 h ago", "2 d ago", else the local date.
pub fn history_time_ago(t: chrono::DateTime<chrono::Utc>) -> String {
    let d = chrono::Utc::now() - t;
    if d.num_seconds() < 60 {
        "just now".into()
    } else if d.num_minutes() < 60 {
        format!("{} min ago", d.num_minutes())
    } else if d.num_hours() < 24 {
        format!("{} h ago", d.num_hours())
    } else if d.num_days() < 7 {
        format!("{} d ago", d.num_days())
    } else {
        t.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string()
    }
}

#[cfg(test)]
mod ssh_tests {
    use super::*;
    use cobalt_core::{SshAuth, SshOptions};

    #[test]
    fn a_secret_and_a_trusted_key_stay_with_their_server() {
        let saved = SshOptions { host: "a".into(), user: "u".into(), auth: SshAuth::Password, secret: Some(SecretRef { key: "k".into() }), host_key: Some("pin".into()), ..Default::default() };
        let trusted = Some(("a".to_string(), 22));
        let after = |edit: &dyn Fn(&mut SshOptions)| {
            let mut s = saved.clone();
            edit(&mut s);
            forget_others(&mut s, trusted.as_ref(), Some(&saved));
            (s.host_key.is_some(), s.secret.is_some())
        };
        assert_eq!(after(&|_| {}), (true, true));
        assert_eq!(after(&|s| s.host = "b".into()), (false, false));
        assert_eq!(after(&|s| s.port = 2222), (false, false));
        assert_eq!(after(&|s| s.user = "v".into()), (true, false));
        assert_eq!(after(&|s| s.auth = SshAuth::Key { path: "f".into() }), (true, false));
    }
}
