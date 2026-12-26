//! Fabric explorer: state, async loading against the Fabric REST API, and the operations the
//! panel can trigger (open, pin, save to Servers). The REST client lives in `cobalt-fabric`;
//! tokens come from `cobalt-auth` on the panel's own sign-in (the "account slot").

use crate::ops::{self, Ctx, UiPrompter};
use crate::state::{AppState, ConnectPurpose, Dialog, Loadable, SidebarView, ToastKind};
use cobalt_auth::provider::{admin_consent_url, missing_fabric_scopes, FABRIC_API_RESOURCE, FABRIC_REQUIRED_SCOPES};
use cobalt_auth::EntraAccount;
use cobalt_core::*;
use cobalt_fabric::{Capacity, FabricClient, FabricError, SqlItem, SqlItemKind, SqlTarget, Workspace};
use crate::actions::TreeAction;
use cobalt_store::FabricPin;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Instant;

const KV_ACCOUNT_SLOT: &str = "fabric.account_profile";
const CACHE_WORKSPACES: &str = "fabric:workspaces";
/// Workspaces/items older than this are refreshed in the background when the panel opens.
const STALE_SECS: i64 = 15 * 60;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FabricStatus {
    SignedOut,
    SigningIn,
    Ready,
    Error(String),
}

#[derive(Default)]
pub struct FabricState {
    pub status: Option<FabricStatus>,
    pub account: Option<EntraAccount>,
    /// The Entra profile whose refresh token serves the Fabric API.
    pub slot: Option<ProfileId>,
    pub workspaces: Loadable<Vec<Workspace>>,
    pub items: HashMap<String, Loadable<Vec<SqlItem>>>,
    /// Notebook items per workspace (loaded with the SQL items).
    pub notebooks: HashMap<String, Loadable<Vec<cobalt_fabric::FabricItem>>>,
    /// Semantic model items per workspace (loaded with the SQL items).
    pub semantic_models: HashMap<String, Loadable<Vec<cobalt_fabric::FabricItem>>>,
    /// Semantic model items whose model explorer is open under their row.
    pub expanded_models: HashSet<String>,
    /// The workspace's folders (loaded with the items); items hang under them by `folder_id`.
    pub folders: HashMap<String, Vec<cobalt_fabric::Folder>>,
    /// Folder ids open in the tree.
    pub expanded_folders: HashSet<String>,
    pub details: HashMap<String, Loadable<SqlTarget>>,
    pub expanded: HashSet<String>,
    pub pins: Vec<FabricPin>,
    pub recent: Vec<FabricPin>,
    pub capacities: HashMap<String, Capacity>,
    /// Items whose inline object explorer is open.
    pub expanded_items: HashSet<String>,
    /// Item ids waiting for their detail before the explorer opens.
    pub expand_after_detail: HashSet<String>,
    /// SQL-endpoint items waiting for a sibling's detail to learn the workspace host.
    pub endpoint_after_detail: HashMap<String, Vec<String>>,
    pub search: String,
    pub last_refresh: Option<Instant>,
    pub loaded_once: bool,
    /// Item ids for which "open a tab" is queued until the detail arrives.
    pub open_after_detail: HashSet<String>,
    /// What a queued open puts in the tab and runs (Query Insights).
    pub open_content: HashMap<String, (String, String)>,
    /// Item ids for which "save to servers" is queued until the detail arrives.
    pub save_after_detail: HashSet<String>,
    /// Required Fabric permissions the current sign-in does not carry (older consent).
    pub missing_scopes: Vec<String>,
    /// A call came back 403 InsufficientScopes: the sign-in needs a consent round.
    pub needs_consent: bool,
    /// After Sign out, the next sign-in must go through the browser (no cached token).
    pub force_interactive: bool,
    /// Shown when Entra said the tenant needs an administrator to approve the permissions.
    pub admin_consent_url: Option<String>,
    /// Notebook items whose definition is being fetched (spinner on the row).
    pub opening: HashSet<String>,
    /// A Fabric Studio report in progress: (title, done, total).
    pub studio: Option<(String, usize, usize)>,
    /// SQL endpoint drift checks by lakehouse item id.
    pub drift: HashMap<String, DriftJob>,
    /// Lakehouse ids whose drift check waits for the item's detail.
    pub drift_after_detail: HashSet<String>,
}

/// A drift check: the Delta side (from OneLake) and the SQL side (the endpoint's catalog).
pub struct DriftJob {
    pub title: String,
    pub profile: ProfileId,
    pub database: String,
    pub delta: Option<Result<Arc<DatabaseCatalog>, String>>,
    pub sql: Option<Result<DatabaseCatalog, String>>,
    pub requested: bool,
    pub started: Instant,
}

impl FabricState {
    pub fn consent_needed(&self) -> bool {
        self.needs_consent || !self.missing_scopes.is_empty()
    }
    /// "Item.ReadWrite.All (open and save notebooks), …" for the banner.
    pub fn missing_scopes_text(&self) -> String {
        let parts: Vec<String> = self.missing_scopes.iter().map(|m| match FABRIC_REQUIRED_SCOPES.iter().find(|(n, _)| n == m) {
            Some((_, what)) => format!("{m} ({what})"),
            None => m.clone(),
        }).collect();
        parts.join(", ")
    }
}

impl FabricState {
    pub fn status(&self) -> FabricStatus {
        self.status.clone().unwrap_or(FabricStatus::SignedOut)
    }
    pub fn workspace(&self, id: &str) -> Option<&Workspace> {
        self.workspaces.get().and_then(|w| w.iter().find(|w| w.id == id))
    }
    pub fn item(&self, id: &str) -> Option<&SqlItem> {
        self.items.values().filter_map(|l| l.get()).flatten().find(|i| i.id == id)
    }
    pub fn is_pinned(&self, item_id: &str) -> bool {
        self.pins.iter().any(|p| p.item_id == item_id)
    }
    /// The SQL analytics endpoint item that belongs to a SQL database (same name, same workspace).
    pub fn endpoint_child(&self, db: &SqlItem) -> Option<&SqlItem> {
        self.items.get(&db.workspace_id).and_then(|l| l.get()).and_then(|v| v.iter().find(|i| i.kind == SqlItemKind::SqlEndpoint && i.display_name == db.display_name))
    }
    /// The datawarehouse host shared by a workspace's SQL endpoints, from any loaded detail.
    pub fn workspace_endpoint_host(&self, workspace_id: &str) -> Option<String> {
        self.items.get(workspace_id).and_then(|l| l.get()).and_then(|v| {
            v.iter().filter(|i| matches!(i.kind, SqlItemKind::Lakehouse | SqlItemKind::Warehouse | SqlItemKind::MirroredDatabase | SqlItemKind::MirroredWarehouse)).find_map(|i| self.details.get(&i.id).and_then(|d| d.get()).map(|t| t.server.clone()))
        })
    }
    /// Profile id of an item's inline explorer, when it has been created.
    pub fn explorer_profile(&self, item_id: &str) -> ProfileId {
        ephemeral_id(item_id)
    }
}

/// Results from the background tasks.
pub enum FabricEvent {
    Azure(crate::azure::AzureEvent),
    Dacpac(crate::dacpac::DacpacEvent),
    Bacpac(crate::bacpac::BacpacEvent),
    SignedIn { slot: ProfileId, account: EntraAccount, scope: String },
    SignInFailed(String),
    NeedSignIn,
    Workspaces(Result<Vec<Workspace>, String>),
    Account(EntraAccount),
    Items { workspace_id: String, result: Result<Vec<SqlItem>, String> },
    Detail { item_id: String, result: Result<SqlTarget, String> },
    Capacities(Vec<Capacity>),
    Notebooks { workspace_id: String, result: Result<Vec<cobalt_fabric::FabricItem>, String> },
    SemanticModels { workspace_id: String, result: Result<Vec<cobalt_fabric::FabricItem>, String> },
    /// The workspace's folders (an empty list when the listing failed: items show at the root).
    Folders { workspace_id: String, folders: Vec<cobalt_fabric::Folder> },
    /// A semantic model's catalog (tables, columns, measures, relationships) by target key.
    ModelCatalog { key: String, result: Result<std::sync::Arc<cobalt_core::tabular::ModelCatalog>, String> },
    /// The DAX functions a model reports (`INFO.FUNCTIONS()`).
    DaxFunctions { key: String, result: Result<Vec<cobalt_tabular::DaxFunction>, String> },
    /// Explore: the distinct values of a column for the filter picker (by model key).
    ExploreDistinct { key: String, table: String, column: String, result: Result<Vec<String>, String> },
    /// A result set saved as a scratch table (`Ok(name)`).
    LocalScratch { result: Result<String, String> },
    /// A lakehouse Delta table opened from OneLake as a local table (`Ok(name)`).
    LocalOneLake { result: Result<String, String> },
    /// Analysis Services root: a profile's catalogs (models).
    TabularCatalogs { profile: uuid::Uuid, result: Result<Vec<String>, String> },
    /// A drift check's Delta side.
    DriftDelta { item_id: String, result: Result<Arc<DatabaseCatalog>, String> },
    /// A Fabric Studio report's progress (items done of total).
    StudioProgress { title: String, done: usize, total: usize },
    /// A Fabric Studio report is ready: a tab with these result sets.
    Report { title: String, note: String, result: Result<Vec<std::sync::Arc<cobalt_results::ResultSet>>, String> },
    /// The profile dialog's Test outcome.
    TabularTest { profile: uuid::Uuid, result: Result<String, String> },
    /// A notebook item's definition arrived (open it, or open a copy).
    NotebookDefinition { item: cobalt_fabric::FabricItem, copy: bool, result: Result<cobalt_fabric::ItemDefinition, String> },
    NotebookSaved { tab: cobalt_core::TabId, result: Result<(), String> },
    /// The OneLake token needed before a Fabric-bound Spark session can start.
    OneLakeToken(Result<(), String>),
    /// Lakehouse pane: the tables of a lakehouse (from OneLake's `Tables/` layout).
    PaneTables { lakehouse_id: String, result: Result<Vec<cobalt_fabric::OneLakeTable>, String>, source: &'static str, elapsed_ms: u64 },
        /// A Spark SQL tab's completion catalog: the lakehouse's tables and the columns read from
    /// their Delta logs.
    SparkCatalog { lakehouse_id: String, result: Result<std::sync::Arc<cobalt_core::DatabaseCatalog>, String>, source: &'static str, elapsed_ms: u64 },
    /// Lakehouse pane: one `Files/` folder (`path` relative to `Files/`, `""` = root).
    PaneFiles { lakehouse_id: String, path: String, result: Result<Vec<crate::state::FileEntry>, String> },
}

/// What the panel asks for.
#[derive(Clone, Debug)]
pub enum FabricAction {
    SignIn,
    SignOut,
    Refresh,
    ToggleWorkspace(String),
    /// A folder row in a workspace: open or close it.
    ToggleFolder(String),
    Open { item_id: String },
    TogglePin { item_id: String },
    SaveToServers { item_id: String },
    CopyConnectionString { item_id: String },
    OpenInPortal { item_id: String },
    Search(String),
    /// Toggle the inline object explorer under an item.
    ToggleItem { item_id: String },
    /// Open the export dialog for the active tab's results with this lakehouse preselected.
    ExportHere { item_id: String },
    /// A Spark SQL query tab bound to this lakehouse.
    SparkQuery { item_id: String },
    /// An action from the inline object explorer.
    Tree(TreeAction),
    /// Open a notebook item as a tab bound to it (`copy` = a detached local notebook).
    OpenNotebook { item_id: String, copy: bool },
    /// Run the browser flow with `prompt=consent` so new app permissions can be approved.
    GrantPermissions,
    /// A DAX query tab on a semantic model.
    DaxQuery { item_id: String },
    /// Toggle the model explorer under a semantic model's row.
    ToggleModel { item_id: String },
    /// An Explore (pivot builder) tab on a semantic model.
    Explore { item_id: String },
    /// An action from a model explorer row.
    Model(crate::actions::ModelAction),
    /// Fabric Studio: every item of a workspace (None = every workspace) as a result set.
    Inventory { workspace: Option<String> },
    /// Fabric Studio: what the workspace's items use, from their definitions.
    Lineage { workspace: String },
    /// Fabric Studio: a lakehouse's Delta tables against its SQL analytics endpoint.
    Drift { item_id: String },
    /// Fabric Studio: the CU use of the workspace's capacity.
    CapacityUsage { workspace: String },
    /// Fabric Studio: a query tab over the item's Query Insights views, run at once.
    Insights { item_id: String, kind: crate::studio::Insights },
}

pub(crate) fn fabric_error_text(e: &FabricError) -> String {
    match e {
        FabricError::Api { code, .. } if code == "InsufficientScopes" => "Fabric refused this call: the sign-in lacks a permission Cobalt now needs (InsufficientScopes). Use Grant permissions on the Fabric panel.".into(),
        FabricError::Unauthorized(_) => "Fabric rejected the token; sign in again.".into(),
        other => other.to_string(),
    }
}

fn tenant_hint(cx: &Ctx) -> Option<String> {
    cx.settings.connections.entra_default_tenant.clone()
}

// ---------------------------------------------------------------------------------------------
// Entry points
// ---------------------------------------------------------------------------------------------

/// Called when the panel becomes visible: restore pins and cache, then refresh if stale.
pub fn on_panel_shown(state: &mut AppState, cx: &Ctx) {
    if state.fabric.loaded_once {
        return;
    }
    state.fabric.loaded_once = true;
    state.fabric.pins = cx.store.fabric_pins().unwrap_or_default();
    state.fabric.recent = cx.store.fabric_recent(6).unwrap_or_default();
    state.fabric.slot = cx.store.get_kv::<String>(KV_ACCOUNT_SLOT).ok().flatten().and_then(|s| ProfileId::parse(&s));
    if let Some(slot) = state.fabric.slot.filter(|s| state.library.profile(*s).is_some()) {
        // up to 0.19 the panel used a connection's own sign-in, and replaced it
        let own = own_slot(cx, slot);
        let _ = cx.store.set_kv(KV_ACCOUNT_SLOT, &own.to_string());
        state.fabric.slot = Some(own);
    }
    let mut stale = true;
    if let Ok(Some((json, fetched))) = cx.store.fabric_cache_get(CACHE_WORKSPACES) {
        if let Ok(ws) = serde_json::from_str::<Vec<Workspace>>(&json) {
            state.fabric.workspaces = Loadable::Loaded(ws);
            stale = (chrono::Utc::now() - fetched).num_seconds() > STALE_SECS;
        }
    }
    if state.fabric.slot.is_some() {
        state.fabric.status = Some(FabricStatus::Ready);
        if stale || !matches!(state.fabric.workspaces, Loadable::Loaded(_)) {
            load_workspaces(state, cx);
        }
        load_items_for_pins(state, cx);
        crate::tabularq::ensure_all(state, cx);
    } else {
        // no account yet: try any Entra profile silently before asking the user
        state.fabric.status = Some(FabricStatus::SignedOut);
        try_silent_adopt(state, cx);
    }
}

/// Load the items of every workspace holding a pinned or recent item, so those rows resolve (and
/// open) without the user expanding their workspace first. No-op for workspaces already loading.
fn load_items_for_pins(state: &mut AppState, cx: &Ctx) {
    let mut ids: Vec<String> = Vec::new();
    for p in state.fabric.pins.iter().chain(state.fabric.recent.iter()) {
        let known = state.fabric.workspace(&p.workspace_id).is_some();
        let needs = state.fabric.items.get(&p.workspace_id).map(|l| l.needs_load()).unwrap_or(true);
        if known && needs && !ids.contains(&p.workspace_id) {
            ids.push(p.workspace_id.clone());
        }
    }
    for id in ids {
        load_items(state, cx, &id);
    }
}

/// Make sure every workspace's items are loaded (the export dialog lists lakehouses from them).
pub fn ensure_lakehouses_loaded(state: &mut AppState, cx: &Ctx) {
    on_panel_shown(state, cx);
    let ws: Vec<String> = state.fabric.workspaces.get().map(|w| w.iter().map(|w| w.id.clone()).collect()).unwrap_or_default();
    for id in ws {
        if state.fabric.items.get(&id).map(|l| l.needs_load() || matches!(l, Loadable::Failed(_))).unwrap_or(true) {
            load_items(state, cx, &id);
        }
    }
}

pub fn action(state: &mut AppState, cx: &Ctx, a: FabricAction) {
    match a {
        FabricAction::SignIn => sign_in(state, cx),
        FabricAction::SignOut => sign_out(state, cx),
        FabricAction::Inventory { workspace } => inventory(state, cx, workspace),
        FabricAction::Lineage { workspace } => lineage(state, cx, workspace),
        FabricAction::CapacityUsage { workspace } => capacity_usage(state, cx, workspace),
        FabricAction::Insights { item_id, kind } => {
            let name = state.fabric.item(&item_id).map(|i| i.display_name.clone()).unwrap_or_default();
            state.fabric.open_content.insert(item_id.clone(), (format!("{} · {name}", kind.title()), kind.sql().to_string()));
            match state.fabric.details.get(&item_id).and_then(|d| d.get()).cloned() {
                Some(target) => open_item(state, cx, &item_id, target),
                None => {
                    state.fabric.open_after_detail.insert(item_id.clone());
                    load_detail(state, cx, &item_id);
                }
            }
        }
        FabricAction::Drift { item_id } => match state.fabric.details.get(&item_id).and_then(|d| d.get()).cloned() {
            Some(target) => drift(state, cx, &item_id, target),
            None => {
                state.fabric.drift_after_detail.insert(item_id.clone());
                load_detail(state, cx, &item_id);
            }
        },
        FabricAction::Refresh => {
            state.fabric.items.clear();
            state.fabric.details.clear();
            load_workspaces(state, cx);
        }
        FabricAction::ToggleFolder(id) => {
            if !state.fabric.expanded_folders.remove(&id) {
                state.fabric.expanded_folders.insert(id);
            }
        }
        FabricAction::ToggleWorkspace(id) => {
            if !state.fabric.expanded.remove(&id) {
                state.fabric.expanded.insert(id.clone());
                if state.fabric.items.get(&id).map(|l| l.needs_load() || matches!(l, Loadable::Failed(_))).unwrap_or(true) {
                    load_items(state, cx, &id);
                }
            }
        }
        FabricAction::Open { item_id } => {
            match state.fabric.details.get(&item_id).and_then(|d| d.get()).cloned() {
                Some(target) => open_item(state, cx, &item_id, target),
                None => {
                    state.fabric.open_after_detail.insert(item_id.clone());
                    load_detail(state, cx, &item_id);
                }
            }
        }
        FabricAction::TogglePin { item_id } => toggle_pin(state, cx, &item_id),
        FabricAction::OpenNotebook { item_id, copy } => open_notebook(state, cx, &item_id, copy),
        FabricAction::GrantPermissions => grant_permissions(state, cx),
        FabricAction::SaveToServers { item_id } => match state.fabric.details.get(&item_id).and_then(|d| d.get()).cloned() {
            Some(target) => save_to_servers(state, cx, &item_id, target),
            None => {
                state.fabric.save_after_detail.insert(item_id.clone());
                load_detail(state, cx, &item_id);
            }
        },
        FabricAction::CopyConnectionString { item_id } => match state.fabric.details.get(&item_id).and_then(|d| d.get()) {
            Some(t) if state.fabric.item(&item_id).is_some_and(|i| i.kind.is_kusto()) => {
                let base = t.server.trim_end_matches('/');
                cx.host.copy_text(if t.database.is_empty() { base.to_string() } else { format!("{base}/{}", t.database) });
                cx.toast(ToastKind::Success, "Address copied.");
            }
            Some(t) => {
                cx.host.copy_text(format!("Server={};Database={};Authentication=Active Directory Interactive;Encrypt=True", t.server, t.database));
                cx.toast(ToastKind::Success, "Connection string copied.");
            }
            None => {
                load_detail(state, cx, &item_id);
                cx.toast(ToastKind::Info, "Fetching connection details… try again in a moment.");
            }
        },
        FabricAction::OpenInPortal { item_id } => {
            if let Some(item) = state.fabric.item(&item_id).cloned() {
                if item.kind.is_kusto() {
                    // the address of the item's own page isn't documented; its workspace's page has it
                    cobalt_auth::entra::open_in_browser(&format!("https://app.fabric.microsoft.com/groups/{}", item.workspace_id));
                    return;
                }
                let seg = match item.kind {
                    SqlItemKind::Warehouse => "warehouses",
                    SqlItemKind::Lakehouse => "lakehouses",
                    SqlItemKind::SqlDatabase => "sqldatabases",
                    SqlItemKind::MirroredDatabase => "mirroreddatabases",
                    SqlItemKind::MirroredWarehouse => "mirroredwarehouses",
                    _ => "items",
                };
                cobalt_auth::entra::open_in_browser(&format!("https://app.fabric.microsoft.com/groups/{}/{}/{}", item.workspace_id, seg, item.id));
            }
        }
        FabricAction::Search(s) => state.fabric.search = s,
        FabricAction::ToggleItem { item_id } => {
            if state.fabric.expanded_items.remove(&item_id) {
                return;
            }
            state.fabric.expanded_items.insert(item_id.clone());
            match state.fabric.details.get(&item_id).and_then(|d| d.get()).cloned() {
                Some(target) => ensure_item_explorer(state, cx, &item_id, target),
                None => {
                    state.fabric.expand_after_detail.insert(item_id.clone());
                    load_detail(state, cx, &item_id);
                }
            }
        }
        FabricAction::ExportHere { item_id } => export_here(state, cx, &item_id),
        FabricAction::SparkQuery { item_id } => {
            let Some(item) = state.fabric.item(&item_id).cloned() else { return };
            let ws_name = state.fabric.workspace(&item.workspace_id).map(|w| w.display_name.clone()).unwrap_or_default();
            let binding = crate::state::NotebookFabric { workspace_id: item.workspace_id.clone(), lakehouse_id: Some(item.id.clone()), write_mode: "sandbox".into(), preload: false };
            crate::sparkq::new_tab(state, cx, Some(binding), Some((ws_name, Some(item.display_name.clone()))), None);
        }
        FabricAction::Tree(a) => ops::tree_action(state, cx, a),
        FabricAction::DaxQuery { item_id } => {
            let Some(item) = state.fabric.semantic_model(&item_id).cloned() else { return };
            let target = state.fabric.model_target(&item);
            crate::tabularq::new_tab(state, cx, target, None);
        }
        FabricAction::Explore { item_id } => {
            let Some(item) = state.fabric.semantic_model(&item_id).cloned() else { return };
            let target = state.fabric.model_target(&item);
            crate::exploreq::new_tab(state, cx, target, None, None);
        }
        FabricAction::ToggleModel { item_id } => {
            if state.fabric.expanded_models.remove(&item_id) {
                return;
            }
            state.fabric.expanded_models.insert(item_id.clone());
            let Some(item) = state.fabric.semantic_model(&item_id).cloned() else { return };
            let target = state.fabric.model_target(&item);
            state.model_tree_expanded.insert(format!("{}/tables", target.key()));
            crate::tabularq::ensure_catalog(state, cx, &target);
        }
        FabricAction::Model(a) => model_action(state, cx, a),
    }
}

/// A model explorer row's request.
pub fn model_action(state: &mut AppState, cx: &Ctx, a: crate::actions::ModelAction) {
    use crate::actions::ModelAction as M;
    match a {
        M::Query { target, text, run } => {
            crate::tabularq::open_query(state, cx, target, text, run);
        }
        M::Explore { target, spec } => {
            crate::exploreq::new_tab(state, cx, target, spec.map(|b| *b), None);
        }
        M::Insert { target, text } => crate::tabularq::insert_or_open(state, cx, target, &text),
        M::Copy(s) => {
            cx.host.copy_text(s);
            cx.toast(ToastKind::Success, "Copied.");
        }
        M::Refresh { target } => crate::tabularq::load_catalog(state, cx, &target, true),
        M::ToggleHidden => state.model_show_hidden = !state.model_show_hidden,
        M::ToggleNode(id) => {
            if !state.model_tree_expanded.remove(&id) {
                state.model_tree_expanded.insert(id);
            }
        }
    }
}

/// Make the inline explorer's profile exist and connected (metadata connection), like expanding a
/// server in the Servers tree.
fn ensure_item_explorer(state: &mut AppState, cx: &Ctx, item_id: &str, target: SqlTarget) {
    if !target.is_ready() {
        cx.toast(ToastKind::Warning, "The SQL endpoint is still provisioning.");
        state.fabric.expanded_items.remove(item_id);
        return;
    }
    let Some(profile) = ephemeral_profile(state, cx, item_id, &target) else { return };
    let id = profile.id;
    if state.library.profile(id).is_none() {
        state.library.ephemeral.push(profile);
    }
    let node = state.library.server(id);
    node.expanded = true;
    let connected = node.creds.is_some();
    let needs = node.databases.needs_load();
    if !connected {
        ops::tree_action(state, cx, TreeAction::ConnectServer(id));
    } else if needs {
        ops::tree_action(state, cx, TreeAction::RefreshServer(id));
    }
}

fn export_here(state: &mut AppState, cx: &Ctx, item_id: &str) {
    let Some(idx) = state.active_tab else {
        cx.toast(ToastKind::Warning, "Run a query first, then export its results here.");
        return;
    };
    let has_results = state.tabs[idx].run.as_ref().map(|r| r.result_sets.iter().any(|s| !s.is_plan)).unwrap_or(false);
    if !has_results {
        cx.toast(ToastKind::Warning, "The active tab has no results to export yet.");
        return;
    }
    load_detail(state, cx, item_id);
    ops::open_export_dialog(state, cx, idx, 0, false);
    if let Dialog::Export(d) = &mut state.dialog {
        d.destination = 1;
        d.onelake_item = Some(item_id.to_string());
        d.onelake_schema.clear();
        if let Some(i) = ops::FORMAT_LABELS.iter().position(|(_, e)| *e == "delta") {
            d.format_index = i;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Sign-in
// ---------------------------------------------------------------------------------------------

/// A slot of the panel's own, signed in to the account a connection uses.
fn own_slot(cx: &Ctx, connection: ProfileId) -> ProfileId {
    let slot = ProfileId::new();
    cx.resolver.share(&connection, slot);
    slot
}

/// Without a slot yet: see whether any Entra profile's refresh token already carries Fabric
/// consent. Silent; the panel takes the first account that works.
fn try_silent_adopt(state: &mut AppState, cx: &Ctx) {
    let candidates: Vec<ProfileId> = state
        .library
        .profiles
        .iter()
        .filter(|p| matches!(p.auth, AuthMethod::EntraInteractive { .. } | AuthMethod::EntraDeviceCode { .. }))
        .filter(|p| cx.resolver.is_remembered(&p.id))
        .map(|p| p.id)
        .collect();
    if candidates.is_empty() {
        return;
    }
    let resolver = cx.resolver.clone();
    let tx = cx.fabric_tx.clone();
    let host = cx.host.clone();
    let tenant = tenant_hint(cx);
    cx.session.spawn(async move {
        for id in candidates {
            if let Ok(Some(ts)) = resolver.resource_token_silent(id, FABRIC_API_RESOURCE, tenant.as_deref()).await {
                let slot = ProfileId::new();
                resolver.share(&id, slot);
                let _ = tx.send(FabricEvent::SignedIn { slot, account: ts.account, scope: ts.access.scope });
                host.request_repaint();
                return;
            }
        }
        let _ = tx.send(FabricEvent::NeedSignIn);
        host.request_repaint();
    });
}

pub fn sign_in(state: &mut AppState, cx: &Ctx) {
    if cx.settings.connections.effective_entra_client_id().is_empty() {
        cx.toast(ToastKind::Error, "No Entra client ID is configured (Settings › Connections).");
        return;
    }
    // the panel's own slot, never a connection's: another account may be picked here
    let slot = state.fabric.slot.unwrap_or_default();
    let hint = state.fabric.account.as_ref().map(|a| a.username.clone());
    state.fabric.status = Some(FabricStatus::SigningIn);

    let cancel = Arc::new(AtomicBool::new(false));
    let device = Arc::new(parking_lot::Mutex::new(None));
    let url = Arc::new(parking_lot::Mutex::new(None));
    let mut placeholder = ConnectionProfile::new("api.fabric.microsoft.com", AuthMethod::EntraInteractive { tenant: tenant_hint(cx), account_hint: hint.clone() });
    placeholder.name = Some("Microsoft Fabric".into());
    state.dialog = Dialog::AuthWaiting {
        profile: placeholder,
        purpose: ConnectPurpose::TestOnly,
        message: "Complete the Fabric sign-in in your browser… (consent covers SQL and Fabric)".into(),
        device: device.clone(),
        url: url.clone(),
        cancel: cancel.clone(),
        started: Instant::now(),
    };
    let prompter = UiPrompter { cancel, device, url, host: cx.host.clone() };
    let resolver = cx.resolver.clone();
    let tx = cx.fabric_tx.clone();
    let host = cx.host.clone();
    let tenant = tenant_hint(cx);
    let force = std::mem::take(&mut state.fabric.force_interactive);
    cx.session.spawn(async move {
        let r = if force {
            resolver.interactive_token(slot, FABRIC_API_RESOURCE, tenant.as_deref(), hint.as_deref(), false, &prompter).await
        } else {
            resolver.fabric_api_token(slot, tenant.as_deref(), hint.as_deref(), &prompter).await
        };
        let ev = match r {
            Ok(ts) => FabricEvent::SignedIn { slot, account: ts.account, scope: ts.access.scope },
            Err(e) => FabricEvent::SignInFailed(format!("{e}")),
        };
        let _ = tx.send(ev);
        host.request_repaint();
    });
}

/// The browser flow with `prompt=consent`: Entra shows the permissions screen again, including
/// anything the app registration gained since the first sign-in. Needed because a refresh token
/// only ever yields the permissions consented at the time it was issued.
pub fn grant_permissions(state: &mut AppState, cx: &Ctx) {
    if cx.settings.connections.effective_entra_client_id().is_empty() {
        cx.toast(ToastKind::Error, "No Entra client ID is configured (Settings › Connections).");
        return;
    }
    let slot = state.fabric.slot.unwrap_or_default();
    let hint = state.fabric.account.as_ref().map(|a| a.username.clone());
    state.fabric.status = Some(FabricStatus::SigningIn);
    state.fabric.admin_consent_url = None;
    let cancel = Arc::new(AtomicBool::new(false));
    let device = Arc::new(parking_lot::Mutex::new(None));
    let url = Arc::new(parking_lot::Mutex::new(None));
    let mut placeholder = ConnectionProfile::new("api.fabric.microsoft.com", AuthMethod::EntraInteractive { tenant: tenant_hint(cx), account_hint: hint.clone() });
    placeholder.name = Some("Microsoft Fabric".into());
    state.dialog = Dialog::AuthWaiting {
        profile: placeholder,
        purpose: ConnectPurpose::TestOnly,
        message: "Approve the permissions in your browser… If the page says an administrator must approve, use the admin consent link on the Fabric panel afterwards.".into(),
        device: device.clone(),
        url: url.clone(),
        cancel: cancel.clone(),
        started: Instant::now(),
    };
    let prompter = UiPrompter { cancel, device, url, host: cx.host.clone() };
    let resolver = cx.resolver.clone();
    let tx = cx.fabric_tx.clone();
    let host = cx.host.clone();
    let tenant = tenant_hint(cx);
    cx.session.spawn(async move {
        let r = resolver.interactive_token(slot, FABRIC_API_RESOURCE, tenant.as_deref(), hint.as_deref(), true, &prompter).await;
        let ev = match r {
            Ok(ts) => FabricEvent::SignedIn { slot, account: ts.account, scope: ts.access.scope },
            Err(e) => FabricEvent::SignInFailed(format!("{e}")),
        };
        let _ = tx.send(ev);
        host.request_repaint();
    });
}

/// A 403 InsufficientScopes anywhere means the sign-in predates a permission the app now
/// needs: show the Grant permissions banner.
fn note_scope_error(state: &mut AppState, e: &str) {
    if e.contains("InsufficientScopes") {
        state.fabric.needs_consent = true;
    }
}

fn sign_out(state: &mut AppState, cx: &Ctx) {
    // the next sign-in goes through the browser (and can pick another account or approve new
    // permissions); the account itself stays signed in while a saved connection uses it
    if let Some(slot) = state.fabric.slot {
        let connections: Vec<ProfileId> = state.library.profiles.iter().map(|p| p.id).collect();
        let _ = cx.resolver.forget(&slot, &connections);
    }
    let _ = cx.store.set_kv(KV_ACCOUNT_SLOT, &"");
    let _ = cx.store.fabric_cache_clear();
    state.fabric = FabricState { pins: std::mem::take(&mut state.fabric.pins), loaded_once: true, status: Some(FabricStatus::SignedOut), force_interactive: true, ..Default::default() };
}

// ---------------------------------------------------------------------------------------------
// Loading
// ---------------------------------------------------------------------------------------------

/// A Fabric API token for the slot, silently; `None` → the caller reports `NeedSignIn`.
async fn token(resolver: &cobalt_auth::CredentialResolver, slot: ProfileId, tenant: Option<&str>) -> Result<(String, EntraAccount), Option<String>> {
    match resolver.resource_token_silent(slot, FABRIC_API_RESOURCE, tenant).await {
        Ok(Some(ts)) => Ok((ts.access.token.expose().to_string(), ts.account)),
        Ok(None) => Err(None),
        Err(e) => Err(Some(e.to_string())),
    }
}

pub fn load_workspaces(state: &mut AppState, cx: &Ctx) {
    let Some(slot) = state.fabric.slot else {
        state.fabric.status = Some(FabricStatus::SignedOut);
        return;
    };
    if !matches!(state.fabric.workspaces, Loadable::Loaded(_)) {
        state.fabric.workspaces = Loadable::Loading;
    }
    let resolver = cx.resolver.clone();
    let tx = cx.fabric_tx.clone();
    let host = cx.host.clone();
    let tenant = tenant_hint(cx);
    cx.session.spawn(async move {
        let ev = match token(&resolver, slot, tenant.as_deref()).await {
            Ok((tok, account)) => {
                let _ = tx.send(FabricEvent::Account(account));
                FabricEvent::Workspaces(FabricClient::new(tok).list_workspaces().await.map_err(|e| fabric_error_text(&e)))
            }
            Err(None) => FabricEvent::NeedSignIn,
            Err(Some(e)) => FabricEvent::Workspaces(Err(e)),
        };
        let _ = tx.send(ev);
        host.request_repaint();
    });
}

/// Fabric Studio: the inventory of one workspace, or of every workspace in the panel.
pub fn inventory(state: &mut AppState, cx: &Ctx, workspace: Option<String>) {
    let Some(slot) = state.fabric.slot else { return cx.toast(ToastKind::Warning, "Sign in to Fabric first.") };
    let all: Vec<Workspace> = state.fabric.workspaces.get().cloned().unwrap_or_default();
    let targets: Vec<Workspace> = match &workspace {
        Some(id) => all.into_iter().filter(|w| &w.id == id).collect(),
        None => all,
    };
    if targets.is_empty() {
        return cx.toast(ToastKind::Warning, "No workspaces loaded yet.");
    }
    let title = match (&workspace, targets.first()) {
        (Some(_), Some(w)) => format!("Inventory · {}", w.display_name),
        _ => "Inventory · every workspace".to_string(),
    };
    // the capacities behind these workspaces, when Capacity.Read.All lists them
    let mut caps: Vec<String> = Vec::new();
    for w in &targets {
        if let Some(c) = w.capacity_id.as_ref().and_then(|id| state.fabric.capacities.get(id)) {
            let line = if c.state.is_empty() { format!("{} ({})", c.display_name, c.sku) } else { format!("{} ({}, {})", c.display_name, c.sku, c.state) };
            if !caps.contains(&line) {
                caps.push(line);
            }
        }
    }
    let caps = if caps.is_empty() { String::new() } else { format!("\n-- Capacity: {}.", caps.join("; ")) };
    state.fabric.studio = Some((title.clone(), 0, targets.len()));
    cx.toast(ToastKind::Info, format!("{title}: listing items…"));
    let resolver = cx.resolver.clone();
    let tx = cx.fabric_tx.clone();
    let host = cx.host.clone();
    let tenant = tenant_hint(cx);
    cx.session.spawn(async move {
        let result = async {
            let tok = token(&resolver, slot, tenant.as_deref()).await.map_err(|e| e.unwrap_or_else(|| "sign in again".into()))?.0;
            let client = FabricClient::new(tok);
            let mut rows: Vec<Vec<String>> = Vec::new();
            for w in &targets {
                let listed = async {
                    let items = client.list_items(&w.id, None).await?;
                    let folders = client.list_folders(&w.id).await.unwrap_or_default();
                    Ok::<_, FabricError>((items, folders))
                }
                .await
                .map_err(|e| fabric_error_text(&e));
                rows.extend(crate::studio::inventory_rows(&w.display_name, listed));
            }
            let n = rows.len();
            Ok::<_, String>((vec![crate::studio::table(&crate::studio::INVENTORY_COLUMNS, rows)], n))
        }
        .await;
        let (result, note) = match result {
            Ok((sets, n)) => (Ok(sets), format!("-- {title}: {n} items in {} workspace{}. Right-click the grid to copy as Markdown, or use Save results as….{caps}", targets.len(), if targets.len() == 1 { "" } else { "s" })),
            Err(e) => (Err(e), String::new()),
        };
        let _ = tx.send(FabricEvent::Report { title, note, result });
        host.request_repaint();
    });
}

/// Fabric Studio: lineage of a workspace's items, from their definitions (read with
/// `getDefinition`, four at a time). References resolve against this workspace's items and every
/// other workspace's items already listed in the panel.
pub fn lineage(state: &mut AppState, cx: &Ctx, workspace: String) {
    let Some(slot) = state.fabric.slot else { return cx.toast(ToastKind::Warning, "Sign in to Fabric first.") };
    let Some(ws) = state.fabric.workspace(&workspace).cloned() else { return };
    let names: HashMap<String, String> = state.fabric.workspaces.get().map(|v| v.iter().map(|w| (w.id.clone(), w.display_name.clone())).collect()).unwrap_or_default();
    // items of other workspaces the panel has listed (SQL items, notebooks, semantic models)
    let mut others: Vec<(String, cobalt_fabric::FabricItem)> = Vec::new();
    for (wid, l) in &state.fabric.items {
        if *wid == workspace {
            continue;
        }
        let wn = names.get(wid).cloned().unwrap_or_default();
        for i in l.get().into_iter().flatten() {
            others.push((wn.clone(), cobalt_fabric::FabricItem { id: i.id.clone(), workspace_id: i.workspace_id.clone(), display_name: i.display_name.clone(), description: String::new(), item_type: serde_json::to_value(i.kind).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default(), folder_id: None }));
        }
        for m in [&state.fabric.notebooks, &state.fabric.semantic_models] {
            for i in m.get(wid).and_then(|l| l.get()).into_iter().flatten() {
                others.push((wn.clone(), i.clone()));
            }
        }
    }
    let title = format!("Lineage · {}", ws.display_name);
    state.fabric.studio = Some((title.clone(), 0, 0));
    cx.toast(ToastKind::Info, format!("{title}: reading item definitions…"));
    let resolver = cx.resolver.clone();
    let tx = cx.fabric_tx.clone();
    let host = cx.host.clone();
    let tenant = tenant_hint(cx);
    cx.session.spawn(async move {
        let result = async {
            let tok = token(&resolver, slot, tenant.as_deref()).await.map_err(|e| e.unwrap_or_else(|| "sign in again".into()))?.0;
            let client = FabricClient::new(tok);
            let items = client.list_items(&ws.id, None).await.map_err(|e| fabric_error_text(&e))?;
            let mut all = others;
            // no workspace name means this one
            all.extend(items.iter().map(|i| (String::new(), i.clone())));
            let known = crate::studio::known_items(&all);
            let readable: Vec<cobalt_fabric::FabricItem> = items.iter().filter(|i| crate::studio::DEFINITION_TYPES.contains(&i.item_type.as_str())).cloned().collect();
            let mut edges: Vec<Vec<String>> = Vec::new();
            let mut unread: Vec<Vec<String>> = Vec::new();
            let total = readable.len();
            let mut done = 0usize;
            let _ = tx.send(FabricEvent::StudioProgress { title: title.clone(), done, total });
            host.request_repaint();
            for chunk in readable.chunks(8) {
                // a definition is a long-running operation; one that hangs doesn't hold the rest
                let defs = futures_util::future::join_all(chunk.iter().map(|i| tokio::time::timeout(std::time::Duration::from_secs(90), client.get_item_definition(&ws.id, &i.id, None)))).await;
                done += chunk.len();
                let _ = tx.send(FabricEvent::StudioProgress { title: title.clone(), done, total });
                host.request_repaint();
                for (i, d) in chunk.iter().zip(defs) {
                    let d = d.unwrap_or_else(|_| Err(FabricError::Decode("no answer within 90 seconds".into())));
                    match d {
                        Ok(def) => {
                            let rows = crate::studio::lineage_rows(i, &def, &known, &items);
                            if rows.is_empty() {
                                unread.push(vec![i.display_name.clone(), i.item_type.clone(), String::new(), String::new(), String::new(), String::new(), "uses no item Cobalt knows".into()]);
                            }
                            edges.extend(rows);
                        }
                        Err(e) => unread.push(vec![i.display_name.clone(), i.item_type.clone(), String::new(), String::new(), String::new(), String::new(), format!("definition not readable: {}", fabric_error_text(&e))]),
                    }
                }
            }
            let (n_edges, n_items) = (edges.len(), readable.len());
            let n_failed = unread.iter().filter(|r| r[6].starts_with("definition not readable")).count();
            edges.sort();
            edges.extend(unread);
            Ok::<_, String>((vec![crate::studio::table(&crate::studio::LINEAGE_COLUMNS, edges)], n_edges, n_items, n_failed))
        }
        .await;
        let (result, note) = match result {
            Ok((sets, e, n, failed)) => (Ok(sets), format!("-- {title}: {e} references found in the definitions of {n} items (notebooks, pipelines, reports, semantic models…). Definitions Cobalt couldn't read: {failed}.\n-- To see what uses an item, select it in the graph. For the table, close the graph: items that use nothing, or whose definition couldn't be read, are listed after the references.")),
            Err(e) => (Err(e), String::new()),
        };
        let _ = tx.send(FabricEvent::Report { title, note, result });
        host.request_repaint();
    });
}

/// Fabric Studio: CU use of the workspace's capacity, from the Capacity Metrics app.
fn capacity_usage(state: &mut AppState, cx: &Ctx, workspace: String) {
    let Some(slot) = state.fabric.slot else { return cx.toast(ToastKind::Warning, "Sign in to Fabric first.") };
    let Some(ws) = state.fabric.workspace(&workspace).cloned() else { return };
    let all: Vec<Workspace> = state.fabric.workspaces.get().cloned().unwrap_or_default();
    let title = format!("Capacity usage · {}", ws.display_name);
    state.fabric.studio = Some((title.clone(), 0, 0));
    cx.toast(ToastKind::Info, format!("{title}: asking the Capacity Metrics app…"));
    let auth = crate::session::TabularAuth { resolver: cx.resolver.clone(), slot: Some(slot), tenant: tenant_hint(cx), basic: None, anonymous: false, force_xmla: false };
    let tx = cx.fabric_tx.clone();
    let host = cx.host.clone();
    cx.session.spawn(async move {
        let result = async {
            let tok = token(&auth.resolver, slot, auth.tenant.as_deref()).await.map_err(|e| e.unwrap_or_else(|| "sign in again".into()))?.0;
            let power_bi = crate::session::tabular::powerbi_token(&auth).await?;
            crate::capacity::usage(&FabricClient::new(tok), &cobalt_tabular::PowerBiClient::new(power_bi), &ws, &all).await
        }
        .await;
        // a reason is a report too: it stays on screen, where a toast would go away
        let (sets, note) = match result {
            Ok(u) => (u.sets, format!("{}\n{}", crate::capacity::comment(&format!("{}, the last 14 days: each day, then the 50 items that used the most, from every workspace on it.", u.capacity)), crate::capacity::comment(&format!("From the Capacity Metrics app in {}. Figures run 10 to 15 minutes behind. Microsoft doesn't support reading them this way.", u.source)))),
            Err(e) => (Vec::new(), crate::capacity::comment(&e)),
        };
        let _ = tx.send(FabricEvent::Report { title, note, result: Ok(sets) });
        host.request_repaint();
    });
}

/// Fabric Studio: compare a lakehouse's Delta tables with its SQL analytics endpoint. The Delta
/// side comes from OneLake; the SQL side over the inline explorer's metadata connection, which
/// [`studio_tick`] asks for once it is connected.
fn drift(state: &mut AppState, cx: &Ctx, item_id: &str, target: SqlTarget) {
    let Some(slot) = state.fabric.slot else { return };
    let Some(item) = state.fabric.item(item_id).cloned() else { return };
    if state.fabric.drift.contains_key(item_id) {
        return cx.toast(ToastKind::Info, "That drift check is already running.");
    }
    ensure_item_explorer(state, cx, item_id, target);
    let pid = state.fabric.explorer_profile(item_id);
    let Some(database) = state.library.profile(pid).and_then(|p| p.database.clone()) else { return };
    let title = format!("Drift · {}", item.display_name);
    state.fabric.studio = Some((title.clone(), 0, 0));
    state.fabric.drift.insert(item_id.to_string(), DriftJob { title, profile: pid, database, delta: None, sql: None, requested: false, started: Instant::now() });
    let resolver = cx.resolver.clone();
    let tx = cx.fabric_tx.clone();
    let host = cx.host.clone();
    let tenant = tenant_hint(cx);
    let (ws, lh, name, id) = (item.workspace_id.clone(), item.id.clone(), item.display_name.clone(), item_id.to_string());
    cx.session.spawn(async move {
        let result = delta_catalog(&resolver, slot, tenant.as_deref(), &ws, &lh, &name).await.map(|(c, _)| Arc::new(c));
        let _ = tx.send(FabricEvent::DriftDelta { item_id: id, result });
        host.request_repaint();
    });
    studio_tick(state, cx);
}

/// Each frame: drift checks ask for the endpoint's catalog once connected, and become a report
/// once both sides are in.
pub fn studio_tick(state: &mut AppState, cx: &Ctx) {
    if state.fabric.drift.is_empty() {
        return;
    }
    let ids: Vec<String> = state.fabric.drift.keys().cloned().collect();
    for id in ids {
        let Some(j) = state.fabric.drift.get(&id) else { continue };
        let (pid, db, requested) = (j.profile, j.database.clone(), j.requested);
        if !requested && j.sql.is_none() {
            let node = state.library.server(pid);
            if node.creds.is_some() {
                if ops::request_meta(state, cx, pid, crate::session::MetadataRequest::LoadCatalog { database: db, foreign_keys: false }, crate::state::MetaPurpose::FabricDrift { item_id: id.clone() }).is_some() {
                    if let Some(j) = state.fabric.drift.get_mut(&id) {
                        j.requested = true;
                    }
                }
            } else if let Loadable::Failed(e) = &node.databases {
                let e = e.clone();
                if let Some(j) = state.fabric.drift.get_mut(&id) {
                    j.sql = Some(Err(e));
                }
            } else if state.fabric.drift.get(&id).is_some_and(|j| j.started.elapsed().as_secs() > 180) {
                if let Some(j) = state.fabric.drift.get_mut(&id) {
                    j.sql = Some(Err("the SQL endpoint didn't connect within 3 minutes".into()));
                }
            }
        }
        let done = state.fabric.drift.get(&id).is_some_and(|j| j.delta.is_some() && j.sql.is_some());
        if !done {
            continue;
        }
        let Some(j) = state.fabric.drift.remove(&id) else { continue };
        state.fabric.studio = None;
        match (j.delta.unwrap(), j.sql.unwrap()) {
            (Ok(delta), Ok(sql)) => {
                let rows = crate::studio::drift_rows(&delta, &sql);
                let n = delta.objects.len();
                let found = rows.iter().filter(|r| !r[0].is_empty() || !r[1].is_empty()).count();
                let note = format!("-- {}: {found} difference{} between the {n} Delta tables on OneLake and the SQL analytics endpoint.\n-- Text and date-time columns compare by kind (Delta string shows as varchar in the endpoint); nested types (struct, array, map) aren't endpoint columns.", j.title, if found == 1 { "" } else { "s" });
                let idx = crate::studio::report_tab(state, &j.title, &note, vec![crate::studio::table(&crate::studio::DRIFT_COLUMNS, rows)]);
                state.active_tab = Some(idx);
            }
            (Err(e), _) => cx.toast(ToastKind::Error, format!("{}: the Delta tables couldn't be read: {e}", j.title)),
            (_, Err(e)) => cx.toast(ToastKind::Error, format!("{}: the SQL endpoint's catalog couldn't be read: {e}", j.title)),
        }
    }
}

/// Capacity names/SKUs; silently skipped when the registration lacks `Capacity.Read.All`.
pub fn load_capacities(state: &mut AppState, cx: &Ctx) {
    let Some(slot) = state.fabric.slot else { return };
    let resolver = cx.resolver.clone();
    let tx = cx.fabric_tx.clone();
    let host = cx.host.clone();
    let tenant = tenant_hint(cx);
    cx.session.spawn(async move {
        if let Ok((tok, _)) = token(&resolver, slot, tenant.as_deref()).await {
            match FabricClient::new(tok).list_capacities().await {
                Ok(caps) => {
                    let _ = tx.send(FabricEvent::Capacities(caps));
                    host.request_repaint();
                }
                Err(e) => tracing::info!(error = %e, "capacity names unavailable (Capacity.Read.All not granted?)"),
            }
        }
    });
}

pub fn load_items(state: &mut AppState, cx: &Ctx, workspace_id: &str) {
    let Some(slot) = state.fabric.slot else { return };
    state.fabric.items.insert(workspace_id.to_string(), Loadable::Loading);
    let resolver = cx.resolver.clone();
    let tx = cx.fabric_tx.clone();
    let host = cx.host.clone();
    let tenant = tenant_hint(cx);
    let ws = workspace_id.to_string();
    state.fabric.notebooks.insert(workspace_id.to_string(), Loadable::Loading);
    state.fabric.semantic_models.insert(workspace_id.to_string(), Loadable::Loading);
    cx.session.spawn(async move {
        let (result, notebooks, models, folders) = match token(&resolver, slot, tenant.as_deref()).await {
            Ok((tok, _)) => {
                let client = FabricClient::new(tok);
                // one listing serves all three: SQL items, notebooks and semantic models
                match client.list_items(&ws, None).await {
                    Ok(all) => {
                        let nbs: Vec<cobalt_fabric::FabricItem> = all.iter().filter(|i| i.is_notebook()).cloned().collect();
                        let models: Vec<cobalt_fabric::FabricItem> = all.iter().filter(|i| i.is_semantic_model()).cloned().collect();
                        let sql = client.list_sql_items(&ws).await.map_err(|e| fabric_error_text(&e));
                        // the folders the items sit in; a failed listing means a flat workspace
                        let folders = match client.list_folders(&ws).await {
                            Ok(f) => f,
                            Err(e) => {
                                tracing::info!(workspace = %ws, error = %e, "fabric folders not listed");
                                Vec::new()
                            }
                        };
                        (sql, Ok(nbs), Ok(models), folders)
                    }
                    Err(e) => {
                        let t = fabric_error_text(&e);
                        (Err(t.clone()), Err(t.clone()), Err(t), Vec::new())
                    }
                }
            }
            Err(None) => {
                // the stored sign-in no longer refreshes: the panel asks for a sign-in instead of
                // showing cached rows that fail one by one
                let _ = tx.send(FabricEvent::NeedSignIn);
                (Err("Sign in to Fabric first.".into()), Err("Sign in to Fabric first.".into()), Err("Sign in to Fabric first.".into()), Vec::new())
            }
            Err(Some(e)) => (Err(e.clone()), Err(e.clone()), Err(e), Vec::new()),
        };
        let _ = tx.send(FabricEvent::Folders { workspace_id: ws.clone(), folders });
        let _ = tx.send(FabricEvent::Items { workspace_id: ws.clone(), result });
        let _ = tx.send(FabricEvent::Notebooks { workspace_id: ws.clone(), result: notebooks });
        let _ = tx.send(FabricEvent::SemanticModels { workspace_id: ws, result: models });
        host.request_repaint();
    });
}

impl FabricState {
    pub fn notebook(&self, item_id: &str) -> Option<&cobalt_fabric::FabricItem> {
        self.notebooks.values().filter_map(|l| l.get()).flatten().find(|i| i.id == item_id)
    }
    pub fn semantic_model(&self, item_id: &str) -> Option<&cobalt_fabric::FabricItem> {
        self.semantic_models.values().filter_map(|l| l.get()).flatten().find(|i| i.id == item_id)
    }
    /// The query target of a semantic model item.
    pub fn model_target(&self, item: &cobalt_fabric::FabricItem) -> cobalt_core::tabular::TabularTarget {
        let ws_name = self.workspace(&item.workspace_id).map(|w| w.display_name.clone()).unwrap_or_default();
        cobalt_core::tabular::TabularTarget::PowerBi { workspace_id: item.workspace_id.clone(), workspace_name: ws_name, dataset_id: item.id.clone(), model_name: item.display_name.clone() }
    }
    /// `(name, id)` of the lakehouses in a workspace, when loaded.
    pub fn lakehouses(&self, workspace_id: &str) -> Option<Vec<(String, String)>> {
        self.items.get(workspace_id).and_then(|l| l.get()).map(|v| v.iter().filter(|i| i.kind == SqlItemKind::Lakehouse).map(|i| (i.display_name.clone(), i.id.clone())).collect())
    }
}

/// Fetch a notebook's definition (ipynb, else the Git form) and open it.
pub fn open_notebook(state: &mut AppState, cx: &Ctx, item_id: &str, copy: bool) {
    let Some(slot) = state.fabric.slot else {
        cx.toast(ToastKind::Warning, "Sign in to Fabric first.");
        return;
    };
    let Some(item) = state.fabric.notebook(item_id).cloned() else { return };
    if !copy {
        if let Some(i) = state.tabs.iter().position(|t| t.fabric_item.as_ref().map(|f| f.item.id == item.id).unwrap_or(false) || t.notebook.as_deref().and_then(|nb| nb.loading.as_ref()).map(|l| l.item_id == item.id && !l.copy && !l.failed).unwrap_or(false)) {
            state.active_tab = Some(i);
            return;
        }
    }
    // the tab appears at once with a spinner; the definition fills it when it arrives
    crate::notebook::open_placeholder(state, cx, &item, copy);
    state.fabric.opening.insert(item.id.clone());
    let resolver = cx.resolver.clone();
    let tx = cx.fabric_tx.clone();
    let host = cx.host.clone();
    let tenant = tenant_hint(cx);
    cx.session.spawn(async move {
        let result = match token(&resolver, slot, tenant.as_deref()).await {
            Ok((tok, _)) => {
                let client = FabricClient::new(tok);
                match client.get_item_definition(&item.workspace_id, &item.id, Some("ipynb")).await {
                    Ok(d) => Ok(d),
                    Err(e1) => client.get_item_definition(&item.workspace_id, &item.id, None).await.map_err(|e2| format!("{} (ipynb form: {})", fabric_error_text(&e2), fabric_error_text(&e1))),
                }
            }
            Err(None) => Err("Sign in to Fabric first.".into()),
            Err(Some(e)) => Err(e),
        };
        let _ = tx.send(FabricEvent::NotebookDefinition { item, copy, result });
        host.request_repaint();
    });
}

/// The lakehouse's tables: Fabric's table API first (one call per schema, however many tables),
/// the DFS crawl of `Tables/` when the API is not available for this lakehouse. Says which.
async fn list_lakehouse_tables(token: &str, ws: &str, lh: &str) -> Result<(Vec<cobalt_fabric::OneLakeTable>, &'static str), String> {
    match cobalt_fabric::TableApiClient::new(token).list_tables(ws, lh).await {
        Ok(t) => Ok((t, "table API")),
        Err(api_err) => match cobalt_fabric::OneLakeClient::new(token).list_tables(ws, lh).await {
            Ok(t) => Ok((t, "OneLake listing")),
            Err(dfs_err) => Err(format!("{} (table API: {})", fabric_error_text(&dfs_err), fabric_error_text(&api_err))),
        },
    }
}

/// Lakehouse pane: list the tables of a lakehouse (storage token, no session needed).
pub fn load_pane_tables(state: &mut AppState, cx: &Ctx, workspace_id: &str, lakehouse_id: &str) {
    let Some(slot) = state.fabric.slot else { return };
    let resolver = cx.resolver.clone();
    let tx = cx.fabric_tx.clone();
    let host = cx.host.clone();
    let tenant = tenant_hint(cx);
    let (ws, lh) = (workspace_id.to_string(), lakehouse_id.to_string());
    cx.session.spawn(async move {
        let started = std::time::Instant::now();
        let (result, source) = match crate::onelake_tokens::fetch(&resolver, slot, tenant.as_deref()).await {
            Ok(tok) => match list_lakehouse_tables(&tok, &ws, &lh).await {
                Ok((t, source)) => (Ok(t), source),
                Err(e) => (Err(e), ""),
            },
            Err(e) => (Err(e), ""),
        };
        let _ = tx.send(FabricEvent::PaneTables { lakehouse_id: lh, result, source, elapsed_ms: started.elapsed().as_millis() as u64 });
        host.request_repaint();
    });
}

/// A lakehouse's tables and their columns: Fabric's table API when the lakehouse has it, else
/// OneLake's `Tables/` layout with each table's schema read from its Delta log. Also says which.
async fn delta_catalog(resolver: &cobalt_auth::CredentialResolver, slot: ProfileId, tenant: Option<&str>, ws: &str, lh: &str, name: &str) -> Result<(DatabaseCatalog, &'static str), String> {
    let tok = crate::onelake_tokens::fetch(resolver, slot, tenant).await?;
    let (tables, src) = list_lakehouse_tables(&tok, ws, lh).await?;
    let api = cobalt_fabric::TableApiClient::new(tok.clone());
    let dfs = cobalt_fabric::OneLakeClient::new(tok);
    let via_api = src == "table API";
    let mut cat = cobalt_core::DatabaseCatalog { database: name.to_string(), schemas: Vec::new(), objects: Vec::new(), columns: Default::default(), refreshed_at: Some(chrono::Utc::now()), foreign_keys: Vec::new(), format: 0 };
    for (i, t) in tables.iter().enumerate().take(400) {
        let schema = t.schema.clone().unwrap_or_default();
        if !schema.is_empty() && !cat.schemas.iter().any(|s| s == &schema) {
            cat.schemas.push(schema.clone());
        }
        let id = i as i32 + 1;
        cat.objects.push(cobalt_core::ObjectRef { database: name.to_string(), schema: schema.clone(), name: t.name.to_string(), kind: cobalt_core::ObjectKind::Table, object_id: Some(id) });
        let cols = if via_api {
            // the API's columns (a plain lakehouse's tables are listed under `dbo`)
            let api_schema = if schema.is_empty() { "dbo" } else { schema.as_str() };
            match api.get_table(ws, lh, api_schema, &t.name).await {
                Ok(Some(d)) => crate::sparkq::columns_from_fields(&d.columns.iter().map(|c| serde_json::json!({"name": c.name, "type": c.type_name, "nullable": c.nullable})).collect::<Vec<_>>()),
                _ => Vec::new(),
            }
        } else {
            // the newest metaData in the log, or the checkpoint's when the early commits
            // are gone (log cleanup): the same reader the LakeSail catalog uses
            crate::delta_schema::table_fields(&dfs, ws, &format!("{lh}/Tables/{}", t.rel_path())).await.map(|f| crate::sparkq::columns_from_fields(&f)).unwrap_or_default()
        };
        if !cols.is_empty() {
            cat.columns.insert(id, cols);
        }
    }
    Ok((cat, src))
}

/// A Spark SQL tab's completion catalog: the lakehouse's tables and their columns from Fabric's
/// table API (one call per table, the API's own column types), or, when the API is not
/// available for the lakehouse, from OneLake's `Tables/` layout with each table's schema read
/// from its Delta log. Nothing is mounted in the session.
pub fn load_spark_catalog(state: &mut AppState, cx: &Ctx, workspace_id: &str, lakehouse_id: &str, lakehouse_name: &str) {
    let Some(slot) = state.fabric.slot else { return };
    if !state.spark_catalog_loading.insert(lakehouse_id.to_string()) {
        return;
    }
    let resolver = cx.resolver.clone();
    let tx = cx.fabric_tx.clone();
    let host = cx.host.clone();
    let tenant = tenant_hint(cx);
    let (ws, lh, name) = (workspace_id.to_string(), lakehouse_id.to_string(), lakehouse_name.to_string());
    cx.session.spawn(async move {
        let started = std::time::Instant::now();
        let result = delta_catalog(&resolver, slot, tenant.as_deref(), &ws, &lh, &name).await;
        let source = result.as_ref().map(|(_, s)| *s).unwrap_or("");
        let result = result.map(|(c, _)| std::sync::Arc::new(c));
        let _ = tx.send(FabricEvent::SparkCatalog { lakehouse_id: lh, result, source, elapsed_ms: started.elapsed().as_millis() as u64 });
        host.request_repaint();
    });
}

/// Lakehouse pane: list one `Files/` folder of a lakehouse on OneLake.
pub fn load_pane_files(state: &mut AppState, cx: &Ctx, workspace_id: &str, lakehouse_id: &str, rel: &str) {
    let Some(slot) = state.fabric.slot else { return };
    let resolver = cx.resolver.clone();
    let tx = cx.fabric_tx.clone();
    let host = cx.host.clone();
    let tenant = tenant_hint(cx);
    let (ws, lh, rel) = (workspace_id.to_string(), lakehouse_id.to_string(), rel.trim_matches('/').to_string());
    cx.session.spawn(async move {
        let dir = if rel.is_empty() { format!("{lh}/Files") } else { format!("{lh}/Files/{rel}") };
        let result = match crate::onelake_tokens::fetch(&resolver, slot, tenant.as_deref()).await {
            Ok(tok) => cobalt_fabric::OneLakeClient::new(tok).list_dir(&ws, &dir).await.map(|v| v.into_iter().filter(|e| !e.name.starts_with('.')).map(|e| crate::state::FileEntry { name: e.name, is_dir: e.is_dir, size: e.size }).collect()).map_err(|e| fabric_error_text(&e)),
            Err(e) => Err(e),
        };
        let _ = tx.send(FabricEvent::PaneFiles { lakehouse_id: lh, path: rel, result });
        host.request_repaint();
    });
}

/// Fetch again for an existing placeholder tab (Retry).
pub fn open_notebook_again(state: &mut AppState, cx: &Ctx, item_id: &str, copy: bool) {
    let Some(slot) = state.fabric.slot else {
        crate::notebook::placeholder_failed(state, item_id, copy, "Sign in to Fabric first.".into());
        return;
    };
    let Some(item) = state.fabric.notebook(item_id).cloned() else {
        crate::notebook::placeholder_failed(state, item_id, copy, "The notebook is no longer listed in the workspace.".into());
        return;
    };
    state.fabric.opening.insert(item.id.clone());
    let resolver = cx.resolver.clone();
    let tx = cx.fabric_tx.clone();
    let host = cx.host.clone();
    let tenant = tenant_hint(cx);
    cx.session.spawn(async move {
        let result = match token(&resolver, slot, tenant.as_deref()).await {
            Ok((tok, _)) => {
                let client = FabricClient::new(tok);
                match client.get_item_definition(&item.workspace_id, &item.id, Some("ipynb")).await {
                    Ok(d) => Ok(d),
                    Err(e1) => client.get_item_definition(&item.workspace_id, &item.id, None).await.map_err(|e2| format!("{} (ipynb form: {})", fabric_error_text(&e2), fabric_error_text(&e1))),
                }
            }
            Err(None) => Err("Sign in to Fabric first.".into()),
            Err(Some(e)) => Err(e),
        };
        let _ = tx.send(FabricEvent::NotebookDefinition { item, copy, result });
        host.request_repaint();
    });
}

/// Write a notebook tab's document back to its Fabric item (`updateDefinition`).
pub fn save_notebook(state: &mut AppState, cx: &Ctx, idx: usize) {
    let Some(slot) = state.fabric.slot else {
        cx.toast(ToastKind::Warning, "Sign in to Fabric first.");
        return;
    };
    let fmt = state.formatter.clone();
    let Some(t) = state.tabs.get_mut(idx) else { return };
    let Some(fi) = t.fabric_item.clone() else { return };
    if fi.saving {
        return;
    }
    let Some(doc) = crate::notebook::document(t, cx.settings.notebooks.max_output_rows, &fmt) else { return };
    use base64::Engine;
    let payload = base64::engine::general_purpose::STANDARD.encode(doc.to_ipynb());
    let mut parts = vec![cobalt_fabric::DefinitionPart { path: "notebook-content.ipynb".into(), payload, payload_type: "InlineBase64".into() }];
    if let Some(p) = fi.platform.clone() {
        parts.push(p);
    }
    let def = cobalt_fabric::ItemDefinition { format: Some("ipynb".into()), parts };
    if let Some(f) = t.fabric_item.as_mut() {
        f.saving = true;
    }
    let tab = t.id;
    let resolver = cx.resolver.clone();
    let tx = cx.fabric_tx.clone();
    let host = cx.host.clone();
    let tenant = tenant_hint(cx);
    let (ws, id) = (fi.item.workspace_id.clone(), fi.item.id.clone());
    cx.session.spawn(async move {
        let result = match token(&resolver, slot, tenant.as_deref()).await {
            Ok((tok, _)) => FabricClient::new(tok).update_item_definition(&ws, &id, &def).await.map_err(|e| fabric_error_text(&e)),
            Err(None) => Err("Sign in to Fabric first.".into()),
            Err(Some(e)) => Err(e),
        };
        let _ = tx.send(FabricEvent::NotebookSaved { tab, result });
        host.request_repaint();
    });
}

/// Get (interactively if needed) the OneLake token a Fabric-bound Spark session relies on, then
/// report through `FabricEvent::OneLakeToken` so the kernel can start.
pub fn prepare_onelake(state: &mut AppState, cx: &Ctx, slot: ProfileId) {
    let prompter = ops::UiPrompter { cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)), device: Arc::new(parking_lot::Mutex::new(None)), url: Arc::new(parking_lot::Mutex::new(None)), host: cx.host.clone() };
    let resolver = cx.resolver.clone();
    let tx = cx.fabric_tx.clone();
    let host = cx.host.clone();
    let tenant = tenant_hint(cx);
    let hint = state.fabric.account.as_ref().map(|a| a.username.clone());
    state.flash("Checking OneLake access…");
    cx.session.spawn(async move {
        let result = ops::onelake_storage_token(resolver, slot, tenant, hint, prompter).await.map(|_| ());
        let _ = tx.send(FabricEvent::OneLakeToken(result));
        host.request_repaint();
    });
}

pub fn load_detail(state: &mut AppState, cx: &Ctx, item_id: &str) {
    let Some(slot) = state.fabric.slot else { return };
    let Some(item) = state.fabric.item(item_id).cloned() else { return };
    if item.kind == SqlItemKind::SqlEndpoint {
        // The endpoint item carries no properties; its host is the workspace's shared
        // datawarehouse host and its database is the item's name.
        if let Some(host) = state.fabric.workspace_endpoint_host(&item.workspace_id) {
            let target = SqlTarget { server: host, database: item.display_name.clone(), provisioning: None, onelake_tables_path: None, default_schema: None, collation: None };
            on_event(state, cx, FabricEvent::Detail { item_id: item_id.to_string(), result: Ok(target) });
        } else {
            let sibling = state.fabric.items.get(&item.workspace_id).and_then(|l| l.get()).and_then(|v| v.iter().find(|i| matches!(i.kind, SqlItemKind::Lakehouse | SqlItemKind::Warehouse | SqlItemKind::MirroredDatabase)).map(|i| i.id.clone()));
            match sibling {
                Some(sid) => {
                    state.fabric.endpoint_after_detail.entry(sid.clone()).or_default().push(item_id.to_string());
                    state.fabric.details.insert(item_id.to_string(), Loadable::Loading);
                    load_detail(state, cx, &sid);
                }
                None => {
                    state.fabric.details.insert(item_id.to_string(), Loadable::Failed("no SQL endpoint host known for this workspace".into()));
                }
            }
        }
        return;
    }
    if state.fabric.details.get(item_id).map(|d| d.is_loading()).unwrap_or(false) {
        return;
    }
    state.fabric.details.insert(item_id.to_string(), Loadable::Loading);
    let resolver = cx.resolver.clone();
    let tx = cx.fabric_tx.clone();
    let host = cx.host.clone();
    let tenant = tenant_hint(cx);
    let id = item_id.to_string();
    cx.session.spawn(async move {
        let result = match token(&resolver, slot, tenant.as_deref()).await {
            Ok((tok, _)) => FabricClient::new(tok).item_detail(&item).await.map(|d| d.target).map_err(|e| fabric_error_text(&e)),
            Err(None) => Err("Sign in to Fabric first.".into()),
            Err(Some(e)) => Err(e),
        };
        let _ = tx.send(FabricEvent::Detail { item_id: id, result });
        host.request_repaint();
    });
}

pub fn on_event(state: &mut AppState, cx: &Ctx, ev: FabricEvent) {
    match ev {
        FabricEvent::Azure(ev) => crate::azure::on_event(state, cx, ev),
        FabricEvent::Dacpac(ev) => crate::dacpac::on_event(state, cx, ev),
        FabricEvent::Bacpac(ev) => crate::bacpac::on_event(state, cx, ev),
        FabricEvent::DriftDelta { item_id, result } => {
            if let Some(j) = state.fabric.drift.get_mut(&item_id) {
                j.delta = Some(result);
            }
            studio_tick(state, cx);
        }
        FabricEvent::StudioProgress { title, done, total } => state.fabric.studio = Some((title, done, total)),
        FabricEvent::Report { title, note, result } => match result {
            Ok(sets) => {
                state.fabric.studio = None;
                let idx = crate::studio::report_tab(state, &title, &note, sets);
                state.active_tab = Some(idx);
                if cx.settings.features.result_graph {
                    for v in state.tabs[idx].run.iter_mut().flat_map(|r| r.result_sets.iter_mut()) {
                        v.graph = crate::studio::report_graph(&v.rs);
                    }
                }
            }
            Err(e) => {
                state.fabric.studio = None;
                cx.toast(ToastKind::Error, format!("{title}: {e}"));
            }
        },
        FabricEvent::SignedIn { slot, account, scope } => {
            if matches!(state.dialog, Dialog::AuthWaiting { .. }) {
                state.dialog = Dialog::None;
            }
            state.fabric.slot = Some(slot);
            state.fabric.account = Some(account);
            state.fabric.status = Some(FabricStatus::Ready);
            state.fabric.missing_scopes = missing_fabric_scopes(&scope).into_iter().map(str::to_string).collect();
            state.fabric.needs_consent = false;
            state.fabric.admin_consent_url = None;
            // notebooks waiting on the account (a Fabric-bound Spark session, a pending open)
            crate::notebook::pump_all_spark(state, cx);
            let _ = cx.store.set_kv(KV_ACCOUNT_SLOT, &slot.to_string());
            load_workspaces(state, cx);
            // listings that failed for want of a sign-in load again now
            let failed: Vec<String> = state.fabric.items.iter().filter(|(_, l)| matches!(l, Loadable::Failed(_))).map(|(k, _)| k.clone()).collect();
            for ws in failed {
                state.fabric.items.remove(&ws);
                if state.fabric.expanded.contains(&ws) {
                    load_items(state, cx, &ws);
                }
            }
            // DAX tabs restored before the sign-in get their model catalogs now
            crate::tabularq::ensure_all(state, cx);
        }
        FabricEvent::SignInFailed(e) => {
            if matches!(state.dialog, Dialog::AuthWaiting { .. }) {
                state.dialog = Dialog::None;
            }
            // AADSTS65001 / "needs admin approval": the tenant blocks user consent
            if e.contains("65001") || e.to_ascii_lowercase().contains("admin approval") || e.to_ascii_lowercase().contains("consent_required") {
                state.fabric.admin_consent_url = Some(admin_consent_url(cx.settings.connections.effective_entra_client_id(), tenant_hint(cx).as_deref()));
                state.fabric.needs_consent = true;
            }
            state.fabric.status = Some(if e.contains("ancelled") { if state.fabric.account.is_some() { FabricStatus::Ready } else { FabricStatus::SignedOut } } else { FabricStatus::Error(e) });
        }
        FabricEvent::Account(a) => {
            if a != EntraAccount::default() {
                state.fabric.account = Some(a);
            }
        }
        FabricEvent::Capacities(caps) => {
            state.fabric.capacities = caps.into_iter().map(|c| (c.id.clone(), c)).collect();
        }
        FabricEvent::NeedSignIn => {
            state.fabric.status = Some(FabricStatus::SignedOut);
            state.fabric.workspaces = Loadable::NotLoaded;
        }
        FabricEvent::Workspaces(result) => match result {
            Ok(ws) => {
                if let Ok(json) = serde_json::to_string(&ws) {
                    let _ = cx.store.fabric_cache_put(CACHE_WORKSPACES, &json);
                }
                // keep pin labels current
                for p in &state.fabric.pins {
                    if let Some(w) = ws.iter().find(|w| w.id == p.workspace_id) {
                        if w.display_name != p.workspace_name {
                            let _ = cx.store.fabric_pin_relabel(&p.item_id, &p.display_name, &w.display_name);
                        }
                    }
                }
                state.fabric.workspaces = Loadable::Loaded(ws);
                state.fabric.status = Some(FabricStatus::Ready);
                state.fabric.last_refresh = Some(Instant::now());
                state.fabric.pins = cx.store.fabric_pins().unwrap_or_default();
                // refresh items of workspaces already open
                let open: Vec<String> = state.fabric.expanded.iter().cloned().collect();
                for w in open {
                    load_items(state, cx, &w);
                }
                load_items_for_pins(state, cx);
                load_capacities(state, cx);
            }
            Err(e) => {
                if !matches!(state.fabric.workspaces, Loadable::Loaded(_)) {
                    state.fabric.workspaces = Loadable::Failed(e.clone());
                }
                state.fabric.status = Some(FabricStatus::Error(e));
            }
        },
        FabricEvent::Items { workspace_id, result } => {
            if let Err(e) = &result {
                note_scope_error(state, e);
            }
            state.fabric.items.insert(workspace_id, match result {
                Ok(v) => Loadable::Loaded(v),
                Err(e) => Loadable::Failed(e),
            });
            // notebooks waiting on lakehouse names for their Spark session
            crate::notebook::pump_all_spark(state, cx);
        }
        FabricEvent::Notebooks { workspace_id, result } => {
            state.fabric.notebooks.insert(workspace_id, match result {
                Ok(v) => Loadable::Loaded(v),
                Err(e) => Loadable::Failed(e),
            });
        }
        FabricEvent::SemanticModels { workspace_id, result } => {
            state.fabric.semantic_models.insert(workspace_id, match result {
                Ok(v) => Loadable::Loaded(v),
                Err(e) => Loadable::Failed(e),
            });
        }
        FabricEvent::Folders { workspace_id, folders } => {
            state.fabric.folders.insert(workspace_id, folders);
        }
        FabricEvent::ModelCatalog { key, result } => {
            if let Ok(c) = &result {
                for t in state.tabs.iter_mut().filter(|t| t.tabular.as_ref().map(|tt| tt.model_key() == key).unwrap_or(false)) {
                    t.model_catalog = Some(c.clone());
                }
            }
            state.model_catalogs.insert(key, match result {
                Ok(c) => Loadable::Loaded(c),
                Err(e) => Loadable::Failed(e),
            });
        }
        FabricEvent::TabularCatalogs { profile, result } => {
            state.tabular.catalogs.insert(profile, match result {
                Ok(v) => Loadable::Loaded(v),
                Err(e) => Loadable::Failed(e),
            });
        }
        FabricEvent::TabularTest { profile, result } => {
            if let Dialog::TabularProfile { draft, test, .. } = &mut state.dialog {
                if draft.id == profile {
                    *test = Some(match result {
                        Ok(s) => Loadable::Loaded(s),
                        Err(e) => Loadable::Failed(e),
                    });
                }
            }
        }
        FabricEvent::LocalScratch { result } => match result {
            Ok(name) => {
                cx.toast(ToastKind::Success, format!("Saved as {name}; it is back next session (Servers › Local)"));
                crate::localq::refresh_all_catalogs(state, cx);
            }
            Err(e) => cx.toast(ToastKind::Error, format!("Save as local table: {e}")),
        },
        FabricEvent::LocalOneLake { result } => match result {
            Ok(name) => {
                crate::localq::refresh_all_catalogs(state, cx);
                let text = format!("SELECT *\nFROM {}\nLIMIT 1000", crate::localq::quote(&name));
                let i = crate::localq::new_tab(state, cx, Some(text));
                state.tabs[i].title = format!("{name} · OneLake");
                state.tabs[i].custom_title = true;
                state.active_tab = Some(i);
                crate::localq::run(state, cx, i, crate::state::RunMode::All);
            }
            Err(e) => cx.toast(ToastKind::Error, format!("OneLake table: {e}")),
        },
        FabricEvent::ExploreDistinct { key, table, column, result } => {
            for t in state.tabs.iter_mut().filter(|t| t.tabular.as_ref().map(|tt| tt.model_key() == key).unwrap_or(false) || t.explore.as_ref().and_then(|e| e.spec.source.as_ref()).and_then(|s| s.local_table()).map(|lt| format!("local:{lt}") == key).unwrap_or(false)) {
                if let Some(ex) = t.explore.as_deref_mut() {
                    let v = match &result {
                        Ok(v) => Loadable::Loaded(v.clone()),
                        Err(e) => Loadable::Failed(e.clone()),
                    };
                    ex.distinct.insert((table.clone(), column.clone()), v);
                }
            }
        }
        FabricEvent::DaxFunctions { key, result } => {
            if let Ok(f) = result {
                let docs: Vec<cobalt_sql::dax::DaxFunctionDoc> = f.into_iter().map(|x| cobalt_sql::dax::DaxFunctionDoc { name: x.name, description: x.description, parameters: x.parameters }).collect();
                let docs = std::sync::Arc::new(docs);
                for t in state.tabs.iter_mut().filter(|t| t.tabular.as_ref().map(|tt| tt.model_key() == key).unwrap_or(false)) {
                    t.dax_functions = Some(docs.clone());
                }
                state.dax_functions.insert(key, docs);
            }
        }
        FabricEvent::NotebookDefinition { item, copy, result } => {
            state.fabric.opening.remove(&item.id);
            match result {
                Ok(def) => crate::notebook::install_from_fabric(state, cx, item, def, copy),
                Err(e) => {
                    let scopes = e.contains("InsufficientScopes");
                    if scopes {
                        state.fabric.needs_consent = true;
                        state.sidebar_visible = true;
                        state.sidebar_view = SidebarView::Fabric;
                    }
                    let msg = if scopes { "This sign-in predates the permission Cobalt needs for notebooks (Item.ReadWrite.All). Click Grant permissions on the Fabric panel, then retry.".to_string() } else { e };
                    crate::notebook::placeholder_failed(state, &item.id, copy, msg);
                }
            }
        }
        FabricEvent::NotebookSaved { tab, result } => {
            if let Some(t) = state.tab_mut(tab) {
                if let Some(f) = t.fabric_item.as_mut() {
                    f.saving = false;
                }
                match result {
                    Ok(()) => {
                        t.mark_saved();
                        let name = t.fabric_item.as_ref().map(|f| f.item.display_name.clone()).unwrap_or_default();
                        state.flash(format!("Saved {name} to Fabric"));
                    }
                    Err(e) if e.contains("InsufficientScopes") => {
                        state.fabric.needs_consent = true;
                        state.sidebar_visible = true;
                        state.sidebar_view = SidebarView::Fabric;
                        cx.toast(ToastKind::Warning, "Saving to Fabric failed: this sign-in predates the permission Cobalt needs (Item.ReadWrite.All). Click Grant permissions on the Fabric panel to approve it, then save again.");
                    }
                    Err(e) => cx.toast(ToastKind::Error, format!("Saving to Fabric failed: {e}")),
                }
            }
        }
        FabricEvent::SparkCatalog { lakehouse_id, result, source, elapsed_ms } => {
            state.spark_catalog_loading.remove(&lakehouse_id);
            match result {
                Ok(cat) => {
                    state.kernel.log.push_back(format!("cobalt: completion catalog of lakehouse {lakehouse_id}: {} tables, {} with columns, from the {source} in {elapsed_ms} ms", cat.objects.len(), cat.columns.len()));
                    state.spark_catalogs.insert(lakehouse_id.clone(), cat.clone());
                    for t in state.tabs.iter_mut() {
                        if t.spark.as_ref().and_then(|s| s.binding.as_ref()).and_then(|b| b.lakehouse_id.as_deref()) == Some(lakehouse_id.as_str()) {
                            t.catalog = Some(cat.clone());
                            t.catalog_database = Some(cat.database.clone());
                        }
                    }
                }
                Err(e) => state.kernel.log.push_back(format!("cobalt: completion catalog of lakehouse {lakehouse_id} not loaded: {e}")),
            }
        }
        FabricEvent::PaneTables { lakehouse_id, result, source, elapsed_ms } => {
            if let Ok(t) = &result {
                state.kernel.log.push_back(format!("cobalt: lakehouse {lakehouse_id}: {} tables listed from the {source} in {elapsed_ms} ms", t.len()));
            }
            let pane = &mut state.lakehouse_pane;
            if pane.selected.as_ref().map(|(_, _, id)| *id == lakehouse_id).unwrap_or(false) {
                pane.tables_loading = false;
                pane.tables = Some(result);
                pane.tables_source = source;
            }
        }
        FabricEvent::PaneFiles { lakehouse_id, path, result } => {
            let pane = &mut state.lakehouse_pane;
            if pane.selected.as_ref().map(|(_, _, id)| *id == lakehouse_id).unwrap_or(false) {
                pane.files_loading.remove(&path);
                pane.files.insert(path, result);
            }
        }
        FabricEvent::OneLakeToken(result) => {
            let Some(fabric) = state.kernel.pending_fabric_start.take() else { return };
            match result {
                Ok(()) => {
                    let fs = crate::kernel::FabricStart { fabric, resolver: cx.resolver.clone(), handle: cx.session.handle() };
                    match crate::kernel::start(&mut state.kernel, cx.settings, cx.paths, cx.host, Some(fs)) {
                        Ok(()) => {}
                        Err(crate::kernel::StartError::NotProvisioned) => cx.toast(ToastKind::Warning, "The local Spark runtime is not installed (Settings › Spark runtime)."),
                        Err(crate::kernel::StartError::NoJar) => cx.toast(ToastKind::Error, "The OneLake catalog jar is missing from the runtime environment; reinstall under Settings › Spark runtime."),
                        Err(crate::kernel::StartError::TokenServer(e)) => cx.toast(ToastKind::Error, format!("Could not start the OneLake token endpoint: {e}")),
                    }
                    crate::notebook::pump_all_spark(state, cx);
                }
                Err(e) => {
                    for t in state.tabs.iter_mut() {
                        if let Some(nb) = t.notebook.as_deref_mut() {
                            nb.queue.clear();
                        }
                    }
                    cx.toast(ToastKind::Error, e);
                }
            }
        }
        FabricEvent::Detail { item_id, result } => match result {
            Ok(target) => {
                state.fabric.details.insert(item_id.clone(), Loadable::Loaded(target.clone()));
                if let Some(endpoints) = state.fabric.endpoint_after_detail.remove(&item_id) {
                    for ep in endpoints {
                        state.fabric.details.remove(&ep);
                        load_detail(state, cx, &ep);
                    }
                }
                if state.fabric.expand_after_detail.remove(&item_id) {
                    ensure_item_explorer(state, cx, &item_id, target.clone());
                }
                if state.fabric.open_after_detail.remove(&item_id) {
                    open_item(state, cx, &item_id, target.clone());
                }
                if state.fabric.drift_after_detail.remove(&item_id) {
                    drift(state, cx, &item_id, target.clone());
                }
                if state.fabric.save_after_detail.remove(&item_id) {
                    save_to_servers(state, cx, &item_id, target);
                }
            }
            Err(e) => {
                state.fabric.open_content.remove(&item_id);
                state.fabric.drift_after_detail.remove(&item_id);
                state.fabric.open_after_detail.remove(&item_id);
                state.fabric.save_after_detail.remove(&item_id);
                state.fabric.expand_after_detail.remove(&item_id);
                state.fabric.expanded_items.remove(&item_id);
                state.fabric.details.insert(item_id, Loadable::Failed(e.clone()));
                cx.toast(ToastKind::Error, e);
            }
        },
    }
}

// ---------------------------------------------------------------------------------------------
// Opening items
// ---------------------------------------------------------------------------------------------

/// Deterministic profile id for a Fabric item, so reopening the same item reuses tabs' state,
/// credentials and history rows.
fn ephemeral_id(item_id: &str) -> ProfileId {
    ProfileId(uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_URL, format!("cobalt-fabric-item:{item_id}").as_bytes()))
}

/// Build the profile a query tab connects with, on the panel's account so no extra sign-in is
/// needed.
fn ephemeral_profile(state: &AppState, cx: &Ctx, item_id: &str, target: &SqlTarget) -> Option<ConnectionProfile> {
    let item = state.fabric.item(item_id)?.clone();
    let ws_name = state.fabric.workspace(&item.workspace_id).map(|w| w.display_name.clone()).unwrap_or_default();
    let (server, port) = match target.server.split_once(',') {
        Some((h, p)) => (h.to_string(), p.parse::<u16>().ok()),
        None => (target.server.clone(), None),
    };
    let mut p = ConnectionProfile::new(server, AuthMethod::EntraInteractive { tenant: tenant_hint(cx), account_hint: state.fabric.account.as_ref().map(|a| a.username.clone()) });
    p.id = ephemeral_id(item_id);
    p.port = port;
    p.database = Some(target.database.clone()).filter(|d| !d.is_empty());
    if item.kind.is_kusto() {
        p.engine = cobalt_core::EngineFamily::Kusto;
    }
    let label = if item.kind == SqlItemKind::SqlEndpoint { format!("{} (SQL endpoint)", item.display_name) } else { item.display_name.clone() };
    p.name = Some(if ws_name.is_empty() { label } else { format!("{label} · {ws_name}") });
    if let Some(slot) = state.fabric.slot {
        cx.resolver.share(&slot, p.id);
    }
    Some(p)
}

fn open_item(state: &mut AppState, cx: &Ctx, item_id: &str, target: SqlTarget) {
    if !target.is_ready() {
        cx.toast(ToastKind::Warning, format!("The SQL endpoint is still provisioning ({}).", target.provisioning.as_deref().unwrap_or("unknown")));
        return;
    }
    let Some(profile) = ephemeral_profile(state, cx, item_id, &target) else { return };
    let db = profile.database.clone();
    let id = profile.id;
    state.library.ephemeral.retain(|p| p.id != id);
    state.library.ephemeral.push(profile);
    // Query Insights: the tab comes with its SQL and runs once connected
    let content = state.fabric.open_content.remove(item_id);
    let run = content.is_some();
    ops::new_query_tab(state, cx, Some(id), db, content, run);
    if let Some(item) = state.fabric.item(item_id).cloned() {
        let ws_name = state.fabric.workspace(&item.workspace_id).map(|w| w.display_name.clone()).unwrap_or_default();
        let _ = cx.store.fabric_touch_recent(&FabricPin { workspace_id: item.workspace_id.clone(), item_id: item.id.clone(), item_kind: format!("{:?}", item.kind), display_name: item.display_name.clone(), workspace_name: ws_name, position: 0 });
        state.fabric.recent = cx.store.fabric_recent(6).unwrap_or_default();
    }
}

fn toggle_pin(state: &mut AppState, cx: &Ctx, item_id: &str) {
    if state.fabric.is_pinned(item_id) {
        let _ = cx.store.fabric_unpin(item_id);
    } else if let Some(item) = state.fabric.item(item_id).cloned() {
        let ws_name = state.fabric.workspace(&item.workspace_id).map(|w| w.display_name.clone()).unwrap_or_default();
        let pin = FabricPin { workspace_id: item.workspace_id.clone(), item_id: item.id.clone(), item_kind: format!("{:?}", item.kind), display_name: item.display_name.clone(), workspace_name: ws_name, position: 0 };
        let _ = cx.store.fabric_pin(&pin);
    }
    state.fabric.pins = cx.store.fabric_pins().unwrap_or_default();
}

fn save_to_servers(state: &mut AppState, cx: &Ctx, item_id: &str, target: SqlTarget) {
    let Some(mut profile) = ephemeral_profile(state, cx, item_id, &target) else { return };
    profile.id = ProfileId::new();
    // on the same account, so it connects silently too
    if let Some(slot) = state.fabric.slot {
        cx.resolver.share(&slot, profile.id);
    }
    ops::open_connection_dialog_from(state, cx, profile, true, None);
    state.sidebar_view = SidebarView::Servers;
}

/// A pin's or recent item's kind from its stored item type (`SqlItemKind::parse` plus the old
/// spellings).
pub fn pin_kind(p: &FabricPin) -> Option<SqlItemKind> {
    SqlItemKind::parse(&p.item_kind).or(match p.item_kind.as_str() {
        "SqlDatabase" => Some(SqlItemKind::SqlDatabase),
        "SqlEndpoint" => Some(SqlItemKind::SqlEndpoint),
        "KqlDatabase" => Some(SqlItemKind::KqlDatabase),
        _ => None,
    })
}

/// A workspace's folders and the items that belong in them (already filtered by the search box).
pub struct FolderContents<'a> {
    pub folders: &'a [cobalt_fabric::Folder],
    pub items: &'a [SqlItem],
    pub notebooks: &'a [cobalt_fabric::FabricItem],
    pub models: &'a [cobalt_fabric::FabricItem],
    /// A search is on: folders holding a match open by themselves.
    pub filtering: bool,
}

impl FolderContents<'_> {
    /// The folder an item hangs under: its `folder_id` when that folder is known, else the root.
    pub fn place<'b>(&self, folder_id: &'b Option<String>) -> Option<&'b str> {
        folder_id.as_deref().filter(|id| self.folders.iter().any(|f| f.id == *id))
    }
    pub fn has_items(&self, folder: Option<&str>) -> bool {
        self.items.iter().any(|i| self.place(&i.folder_id) == folder) || self.notebooks.iter().any(|i| self.place(&i.folder_id) == folder) || self.models.iter().any(|i| self.place(&i.folder_id) == folder)
    }
    /// Anything at all under `folder`, at any depth.
    pub fn has_descendants(&self, folder: &str) -> bool {
        self.has_items(Some(folder)) || self.folders.iter().filter(|f| f.parent_folder_id.as_deref() == Some(folder)).any(|f| self.has_descendants(&f.id))
    }
    pub fn count(&self, folder: &str) -> usize {
        let here = self.items.iter().filter(|i| self.place(&i.folder_id) == Some(folder)).count() + self.notebooks.iter().filter(|i| self.place(&i.folder_id) == Some(folder)).count() + self.models.iter().filter(|i| self.place(&i.folder_id) == Some(folder)).count();
        here + self.folders.iter().filter(|f| f.parent_folder_id.as_deref() == Some(folder)).map(|f| self.count(&f.id)).sum::<usize>()
    }
}

#[cfg(test)]
mod folder_tests {
    use super::*;

    fn folder(id: &str, name: &str, parent: Option<&str>) -> cobalt_fabric::Folder {
        cobalt_fabric::Folder { id: id.into(), display_name: name.into(), workspace_id: "w".into(), parent_folder_id: parent.map(str::to_string) }
    }
    fn item(name: &str, folder: Option<&str>) -> cobalt_fabric::FabricItem {
        cobalt_fabric::FabricItem { id: name.into(), workspace_id: "w".into(), display_name: name.into(), description: String::new(), item_type: "Notebook".into(), folder_id: folder.map(str::to_string) }
    }

    #[test]
    fn items_hang_under_known_folders_and_fall_back_to_the_root() {
        let folders = vec![folder("f1", "Finance", None), folder("f2", "Monthly", Some("f1")), folder("f3", "Empty", None)];
        let notebooks = vec![item("nb_root", None), item("nb_fin", Some("f1")), item("nb_month", Some("f2")), item("nb_gone", Some("deleted-folder"))];
        let c = FolderContents { folders: &folders, items: &[], notebooks: &notebooks, models: &[], filtering: false };
        assert_eq!(c.place(&notebooks[1].folder_id), Some("f1"));
        assert_eq!(c.place(&notebooks[3].folder_id), None, "an unknown folder id means the root");
        assert!(c.has_items(None) && c.has_items(Some("f1")) && c.has_items(Some("f2")) && !c.has_items(Some("f3")));
        assert!(c.has_descendants("f1") && !c.has_descendants("f3"));
        assert_eq!(c.count("f1"), 2, "Finance holds its own notebook and Monthly's");
        assert_eq!(c.count("f3"), 0);
    }
}
