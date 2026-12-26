//! The Servers tree flattened into rows, top to bottom, from the workbench state: the Local Spark,
//! Local and Analysis Services roots, then the connection library (groups, servers, databases)
//! with the object explorer under each database (folders, schemas, objects, columns, keys,
//! indexes, parameters). Clicks become the `TreeAction`s the egui tree raises.
//!
//! Accessible names are the egui tree's `widget_info` strings (`server: local`,
//! `database: cobalt_test`, `Table: dbo.Customers`, `column: id`, `local table x`).

use super::model::{self, ModelRow};
use cobalt_core::*;
use cobalt_driver::ScriptKind;
use cobalt_workbench::actions::TreeAction;
use cobalt_workbench::sparkq::{SparkEntry, SparkRoot};
use cobalt_workbench::state::{fmt_count, AppState, DbNode, Folder, Loadable, SubFolder};
use crate::kit::ph;
use std::collections::HashSet;

/// A colour from the theme (resolved when drawn) or a group's own colour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tint {
    Muted,
    Faint,
    Accent,
    Success,
    Warning,
    Error,
    Rgb(u8, u8, u8),
}

/// A local-engine table as the tree shows it (copied out of `cobalt_local::TableInfo`).
pub struct LocalTable {
    pub name: String,
    pub detail: String,
    pub is_result: bool,
    pub is_scratch: bool,
    pub live: bool,
    /// (name, type)
    pub columns: Vec<(String, String)>,
}

/// What the tree draws above the connection library, gathered by the caller each frame.
pub struct Roots<'a> {
    pub spark: &'a SparkRoot,
    pub spark_active: bool,
    pub local: &'a [LocalTable],
    pub local_active: bool,
    pub active_profile: Option<ProfileId>,
}

#[derive(Clone, Debug)]
pub enum RowKind {
    SparkRoot,
    SparkEntry(SparkEntry),
    SparkChoose,
    /// Plain local Spark; a single click opens a tab when there is nothing else to pick.
    SparkPlain { click_opens: bool },
    LocalRoot,
    LocalTable { name: String, is_result: bool, is_scratch: bool },
    LocalColumn,
    TabularRoot,
    /// Index into `state.tabular.profiles`.
    TabularServer(usize),
    TabularModel(usize, String),
    TabularAdd,
    /// A failed catalog list: the row carries a Retry button.
    TabularRetry(usize),
    Model(ModelRow),
    Group(GroupId),
    Server(ProfileId),
    Database { profile: ProfileId, database: String },
    Folder { profile: ProfileId, database: String, folder: Folder },
    /// A schema row: under Schemas (a leaf with Copy name), or a group-by-schema row that opens.
    Schema { profile: ProfileId, database: String, folder: Folder, schema: String, group: bool, forced: bool },
    Object { profile: ProfileId, obj: ObjectRef, expandable: bool },
    Sub { profile: ProfileId, obj: ObjectRef, sub: SubFolder },
    Column { name: String, kql: bool },
    Key { name: String },
    Index { name: String },
    Parameter,
    /// The database-wide object filter box (big databases).
    DbFilter { profile: ProfileId, database: String },
    /// A folder's own filter box (folder menu → Filter…).
    FolderFilter { profile: ProfileId, database: String, folder: Folder },
    /// The empty library's "Add a connection" button.
    AddConnection,
    /// Text: an error, a hint, nothing here.
    Note,
}

#[derive(Clone, Debug)]
pub struct Row {
    pub kind: RowKind,
    pub depth: usize,
    pub label: String,
    pub detail: Option<String>,
    pub icon: &'static str,
    pub icon_tint: Tint,
    pub label_tint: Option<Tint>,
    /// `Some(open)` for rows that open and close.
    pub expanded: Option<bool>,
    pub loading: bool,
    pub selected: bool,
    /// The server's (or its group's) colour.
    pub dot: Option<Tint>,
    /// A lock before the detail (read-only guard).
    pub lock: bool,
    pub tooltip: Option<String>,
    /// The accessible name (the egui `widget_info` label).
    pub a11y: String,
    /// A stable element id: the row's path in the tree.
    pub key: String,
}

impl Row {
    /// A row named `kind: label` (or just `label` when `kind` is empty), as egui's `tree_row`.
    pub fn new(kind: RowKind, depth: usize, icon: &'static str, label: impl Into<String>, a11y_kind: &str, parent: &str) -> Row {
        let label = label.into();
        let a11y = if a11y_kind.is_empty() { label.clone() } else { format!("{a11y_kind}: {label}") };
        let key = format!("{parent}/{a11y}");
        Row { kind, depth, label, detail: None, icon, icon_tint: Tint::Muted, label_tint: None, expanded: None, loading: false, selected: false, dot: None, lock: false, tooltip: None, a11y, key }
    }
    pub fn note(depth: usize, icon: &'static str, text: impl Into<String>, parent: &str) -> Row {
        Row::new(RowKind::Note, depth, icon, text, "", parent)
    }
    pub fn a11y(mut self, name: impl Into<String>) -> Row {
        self.a11y = name.into();
        self
    }
    pub fn detail(mut self, d: impl Into<String>) -> Row {
        self.detail = Some(d.into());
        self
    }
    pub fn detail_opt(mut self, d: Option<String>) -> Row {
        self.detail = d;
        self
    }
    pub fn tint(mut self, t: Tint) -> Row {
        self.icon_tint = t;
        self
    }
    pub fn open(mut self, open: bool) -> Row {
        self.expanded = Some(open);
        self
    }
    pub fn loading(mut self, l: bool) -> Row {
        self.loading = l;
        self
    }
    pub fn selected(mut self, s: bool) -> Row {
        self.selected = s;
        self
    }
    pub fn tip(mut self, t: impl Into<String>) -> Row {
        self.tooltip = Some(t.into());
        self
    }
}

/// Every visible row, top to bottom.
pub fn rows(state: &AppState, roots: &Roots<'_>) -> Vec<Row> {
    let lib = &state.library;
    let filter = lib.filter.trim().to_lowercase();
    let mut out = Vec::new();
    spark_root(state, roots, &filter, &mut out);
    local_root(state, roots, &filter, &mut out);
    tabular_root(state, &filter, &mut out);
    let matches = |p: &ConnectionProfile| filter.is_empty() || p.display_name().to_lowercase().contains(&filter) || p.server.to_lowercase().contains(&filter);
    // ungrouped first, then groups
    for p in lib.profiles.iter().filter(|p| p.group.is_none() || !lib.groups.iter().any(|g| Some(g.id) == p.group)) {
        if matches(p) {
            server(state, p, 0, roots.active_profile, "", &mut out);
        }
    }
    for g in lib.groups.iter().filter(|g| g.parent.is_none()) {
        group(state, g, 0, &filter, roots.active_profile, "", &mut out);
    }
    if lib.profiles.is_empty() && lib.groups.is_empty() {
        let mut r = Row::note(0, "", "No connections yet", "");
        r.label_tint = Some(Tint::Muted);
        out.push(r);
        out.push(Row::new(RowKind::AddConnection, 0, ph::PLUS, "Add a connection", "", ""));
        let mut r = Row::note(0, "", "or File › Import Azure Data Studio connections", "");
        r.label_tint = Some(Tint::Faint);
        out.push(r);
    }
    // element ids must be unique among siblings: a repeated path gets a suffix
    let mut seen = HashSet::new();
    for r in out.iter_mut() {
        if !seen.insert(r.key.clone()) {
            let mut n = 2;
            while !seen.insert(format!("{}#{n}", r.key)) {
                n += 1;
            }
            r.key = format!("{}#{n}", r.key);
        }
    }
    out
}

/// The Local Spark root: the session, then the lakehouses a Spark SQL tab can open on, plain
/// local Spark, and a chooser.
fn spark_root(state: &AppState, roots: &Roots<'_>, filter: &str, out: &mut Vec<Row>) {
    let spark = roots.spark;
    let open = state.spark_root_expanded || !filter.is_empty();
    let tint = if spark.ready { Tint::Success } else if spark.starting { Tint::Warning } else { Tint::Muted };
    let detail = spark.session.strip_prefix("Spark: ").or_else(|| spark.session.strip_prefix("Sail: ")).map(str::to_string).unwrap_or_else(|| spark.session.clone());
    out.push(Row::new(RowKind::SparkRoot, 0, ph::FIRE, "Local Spark", "server", "").tint(tint).detail(detail).open(open).loading(spark.starting).selected(roots.spark_active));
    if !open {
        return;
    }
    let parent = "/spark";
    let mut shown = 0;
    for e in &spark.entries {
        if !filter.is_empty() && !e.lakehouse_name.to_lowercase().contains(filter) && !e.workspace_name.to_lowercase().contains(filter) {
            continue;
        }
        shown += 1;
        let detail = if e.open > 0 { format!("{} · {} open", e.workspace_name, e.open) } else { e.workspace_name.clone() };
        let tip = format!("{} ({})\nDouble-click for a Spark SQL query tab on this lakehouse.", e.lakehouse_name, e.workspace_name);
        out.push(Row::new(RowKind::SparkEntry(e.clone()), 1, ph::DROP, e.lakehouse_name.clone(), "lakehouse", parent).tint(if e.open > 0 { Tint::Accent } else { Tint::Muted }).detail(detail).tip(tip));
    }
    if filter.is_empty() {
        if spark.entries.is_empty() {
            let label = if spark.signed_in { "No lakehouses yet" } else { "Sign in on the Fabric panel for lakehouses" };
            out.push(Row::note(1, ph::INFO, label, parent).tip("Lakehouses appear here when a Spark notebook or tab binds one, when they are pinned on the Fabric panel, or after they were used in a Spark SQL tab."));
        }
        out.push(Row::new(RowKind::SparkChoose, 1, ph::DOTS_THREE, "Choose a lakehouse…", "lakehouse", parent));
        let click_opens = shown == 0 && spark.entries.is_empty();
        out.push(Row::new(RowKind::SparkPlain { click_opens }, 1, ph::TERMINAL_WINDOW, "Plain local Spark", "lakehouse", parent).detail("no lakehouse").tip("Double-click for a Spark SQL tab with no lakehouse (temp views, paths, the session catalog)."));
    }
}

/// The Local root: the engine's tables (results of open tabs, files), each opening to its columns.
fn local_root(state: &AppState, roots: &Roots<'_>, filter: &str, out: &mut Vec<Row>) {
    let tables = roots.local;
    let open = state.local_root_expanded || !filter.is_empty();
    let detail = format!("{} table{} · DataFusion", tables.len(), if tables.len() == 1 { "" } else { "s" });
    out.push(Row::new(RowKind::LocalRoot, 0, ph::LIGHTNING, "Local", "server", "").tint(Tint::Accent).detail(detail).open(open).selected(roots.local_active));
    if !open {
        return;
    }
    let parent = "/local";
    if tables.is_empty() {
        out.push(Row::new(RowKind::Note, 1, ph::INFO, "No local tables yet", "note", parent).detail("run a query in any tab; its result lands here").a11y("local table none"));
        return;
    }
    for t in tables {
        if !filter.is_empty() && !t.name.to_lowercase().contains(filter) {
            continue;
        }
        let expanded = state.local_expanded.contains(&t.name);
        out.push(Row::new(RowKind::LocalTable { name: t.name.clone(), is_result: t.is_result, is_scratch: t.is_scratch }, 1, ph::TABLE, t.name.clone(), "table", parent).detail(t.detail.clone()).open(expanded).loading(t.live).a11y(format!("local table {}", t.name)));
        if expanded {
            let p = format!("{parent}/{}", t.name);
            for (c, ty) in &t.columns {
                out.push(Row::new(RowKind::LocalColumn, 2, ph::COLUMNS, c.clone(), "column", &p).detail(ty.clone()).a11y(format!("local column {}.{}", t.name, c)));
            }
        }
    }
}

/// The Analysis Services root: saved XMLA endpoints, each listing its models with the model
/// explorer under them.
fn tabular_root(state: &AppState, filter: &str, out: &mut Vec<Row>) {
    let root = &state.tabular;
    let open = root.expanded || !filter.is_empty();
    out.push(
        Row::new(RowKind::TabularRoot, 0, ph::CUBE, "Analysis Services", "server", "")
            .detail(root.profiles.len().to_string())
            .open(open)
            .tip("Semantic models over XMLA: Azure Analysis Services, SQL Server Analysis Services through its HTTP endpoint (msmdpump), Power BI workspaces. Fabric semantic models are on the Fabric panel."),
    );
    if !open {
        return;
    }
    for (i, p) in root.profiles.iter().enumerate() {
        if !filter.is_empty() && !p.name.to_lowercase().contains(filter) {
            continue;
        }
        let parent = format!("/tabular/{}", p.id);
        let expanded = root.expanded_profiles.contains(&p.id);
        let cats = root.catalogs.get(&p.id);
        let detail = match cats {
            Some(Loadable::Loaded(c)) => format!("{} · {} model{}", p.kind_label(), c.len(), if c.len() == 1 { "" } else { "s" }),
            _ => p.kind_label().to_string(),
        };
        out.push(Row::new(RowKind::TabularServer(i), 1, ph::CUBE, p.name.clone(), "tabular server", "/tabular").tint(Tint::Accent).detail(detail).open(expanded).loading(matches!(cats, Some(Loadable::Loading))).tip(p.target.connection_string()));
        if !expanded {
            continue;
        }
        match cats {
            Some(Loadable::Loaded(list)) => {
                if list.is_empty() {
                    out.push(Row::note(2, ph::INFO, "No models", &parent).tip("The endpoint answered with no catalogs the account can see."));
                }
                for m in list {
                    let m_open = root.expanded_models.contains(&(p.id, m.clone()));
                    let target = p.target_for(m);
                    let cat = state.model_catalogs.get(&target.key());
                    let detail = match cat {
                        Some(Loadable::Loaded(c)) => format!("{} tables · {} measures", c.tables.len(), c.measure_count()),
                        Some(Loadable::Loading) => "loading…".to_string(),
                        _ => "model".to_string(),
                    };
                    out.push(Row::new(RowKind::TabularModel(i, m.clone()), 2, ph::CUBE, m.clone(), "tabular model", &parent).detail(detail).open(m_open).loading(matches!(cat, Some(Loadable::Loading))).tip("Click: the model explorer. Double-click: a DAX / MDX query tab."));
                    if m_open {
                        model::rows(out, &target, cat, &state.model_tree_expanded, state.model_show_hidden, 3, &format!("{parent}/{m}"));
                    }
                }
            }
            Some(Loadable::Failed(e)) => {
                let mut r = Row::new(RowKind::TabularRetry(i), 2, ph::WARNING, e.lines().next().unwrap_or("").to_string(), "", &parent).tint(Tint::Warning).tip(e.clone());
                r.label_tint = Some(Tint::Warning);
                out.push(r);
            }
            _ => {}
        }
    }
    if root.profiles.is_empty() && filter.is_empty() {
        out.push(Row::new(RowKind::TabularAdd, 1, ph::PLUS, "Add an endpoint…", "", "/tabular").detail("Azure AS, SSAS over HTTP, Power BI"));
    }
}

fn group(state: &AppState, g: &ServerGroup, depth: usize, filter: &str, active: Option<ProfileId>, parent: &str, out: &mut Vec<Row>) {
    let lib = &state.library;
    let open = lib.expanded_groups.contains(&g.id) || !filter.is_empty();
    let members = lib.profiles.iter().filter(|p| p.group == Some(g.id)).count();
    let row = Row::new(RowKind::Group(g.id), depth, ph::FOLDER, g.name.clone(), "group", parent).tint(Tint::Rgb(g.color.0, g.color.1, g.color.2)).detail(members.to_string()).open(open);
    let path = row.key.clone();
    out.push(row);
    if !open {
        return;
    }
    for child in lib.groups.iter().filter(|c| c.parent == Some(g.id)) {
        group(state, child, depth + 1, filter, active, &path, out);
    }
    for p in lib.profiles.iter().filter(|p| p.group == Some(g.id)) {
        if filter.is_empty() || p.display_name().to_lowercase().contains(filter) || p.server.to_lowercase().contains(filter) {
            server(state, p, depth + 1, active, &path, out);
        }
    }
}

fn server(state: &AppState, p: &ConnectionProfile, depth: usize, active: Option<ProfileId>, parent: &str, out: &mut Vec<Row>) {
    let lib = &state.library;
    let node = lib.servers.get(&p.id);
    let expanded = node.map(|n| n.expanded).unwrap_or(false);
    let connected = node.map(|n| n.creds.is_some()).unwrap_or(false);
    let loading = node.map(|n| n.databases.is_loading()).unwrap_or(false);
    let engine = node.and_then(|n| n.engine.as_ref()).map(|e| e.short_label());
    let detail = match (p.read_only_guard, engine) {
        (true, Some(e)) => Some(format!("read-only · {e}")),
        (true, None) => Some("read-only".to_string()),
        (false, e) => e,
    };
    let icon = if p.is_file() {
        ph::FILE_SQL
    } else if p.engine == EngineFamily::Postgres {
        ph::HARD_DRIVES
    } else if p.engine == EngineFamily::Kusto || p.looks_like_fabric() || p.looks_like_azure() {
        ph::CLOUD
    } else {
        ph::HARD_DRIVES
    };
    let mut row = Row::new(RowKind::Server(p.id), depth, icon, p.display_name(), "server", parent).tint(if connected { Tint::Success } else { Tint::Muted }).detail_opt(detail).open(expanded).loading(loading).selected(active == Some(p.id));
    row.lock = p.read_only_guard;
    row.dot = lib.color_for(p).map(|c| Tint::Rgb(c.0, c.1, c.2));
    let path = row.key.clone();
    out.push(row);
    if !expanded {
        return;
    }
    let Some(node) = node else { return };
    match &node.databases {
        Loadable::Failed(e) => {
            let line = e.lines().next().unwrap_or("").to_string();
            let mut r = Row::new(RowKind::Note, depth + 1, ph::WARNING, line.clone(), "error", &path).tint(Tint::Error).a11y(format!("error: {} {line}", ph::WARNING)).tip(e.clone());
            r.label_tint = Some(Tint::Error);
            out.push(r);
        }
        Loadable::Loaded(dbs) => {
            for db in dbs.iter().filter(|d| node.show_system_dbs || !d.is_system) {
                database(state, p, db, node.engine.as_ref(), node.group_by_schema, depth + 1, &path, out);
            }
        }
        Loadable::NotLoaded | Loadable::Loading => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn database(state: &AppState, p: &ConnectionProfile, db: &DatabaseInfo, engine: Option<&EngineInfo>, group_by_schema: bool, depth: usize, parent: &str, out: &mut Vec<Row>) {
    let dbn = state.library.servers.get(&p.id).and_then(|n| n.db_nodes.get(&db.name));
    let expanded = dbn.map(|d| d.expanded).unwrap_or(false);
    let loading = dbn.map(|d| d.objects.is_loading()).unwrap_or(false);
    let detail = if db.state != "ONLINE" && !db.state.is_empty() { Some(db.state.clone()) } else if db.is_read_only { Some("read-only".to_string()) } else { None };
    let row = Row::new(RowKind::Database { profile: p.id, database: db.name.clone() }, depth, ph::DATABASE, db.name.clone(), "database", parent).tint(if db.is_system { Tint::Faint } else { Tint::Accent }).detail_opt(detail).open(expanded).loading(loading);
    let path = row.key.clone();
    out.push(row);
    if !expanded {
        return;
    }
    let Some(dbn) = dbn else { return };
    // a file database has no schemas: the engine's capabilities (or the family's, before the probe answers) decide
    let caps = engine.map(|e| e.capabilities).unwrap_or_else(|| match p.engine {
        EngineFamily::Sqlite => EngineKind::Sqlite.capabilities(),
        EngineFamily::DuckDb | EngineFamily::Quack => EngineKind::DuckDb.capabilities(),
        EngineFamily::Postgres => EngineKind::Postgres.capabilities(),
        EngineFamily::Bacpac => EngineKind::Bacpac.capabilities(),
        EngineFamily::Kusto => EngineKind::Kusto.capabilities(),
        EngineFamily::Tds => EngineKind::SqlServer.capabilities(),
    });
    let gbs = group_by_schema && caps.schemas;
    if let Loadable::Failed(e) = &dbn.objects {
        let msg = e.lines().next().unwrap_or("").to_string();
        let mut r = Row::new(RowKind::Note, depth + 1, ph::WARNING, msg, "error", &path).tint(Tint::Error).tip(e.clone());
        r.label_tint = Some(Tint::Error);
        out.push(r);
        return;
    }
    let mut folders = vec![Folder::Tables, Folder::Views];
    let kusto = p.engine == EngineFamily::Kusto;
    if kusto {
        folders.extend([Folder::Synonyms, Folder::TableFunctions]);
    } else if caps.procedures || caps.functions {
        folders.push(Folder::Programmability);
    }
    if caps.schemas {
        folders.push(Folder::Schemas);
    }
    if caps.synonyms {
        folders.push(Folder::Synonyms);
    }
    if caps.sequences {
        folders.push(Folder::Sequences);
    }
    if caps.table_types {
        folders.push(Folder::TableTypes);
    }
    // the filter box per database, when loaded and big
    if let Loadable::Loaded(objs) = &dbn.objects {
        if objs.len() > 40 {
            out.push(Row::new(RowKind::DbFilter { profile: p.id, database: db.name.clone() }, depth + 1, "", "Filter objects", "", &path));
        }
    }
    let at = At { profile: p.id, database: &db.name, path: &path, gbs, kusto };
    for f in folders {
        folder(dbn, &at, f, depth + 1, out);
    }
}

/// Where a folder sits: its connection, database and path in the tree.
struct At<'a> {
    profile: ProfileId,
    database: &'a str,
    path: &'a str,
    gbs: bool,
    kusto: bool,
}

impl At<'_> {
    fn label(&self, folder: Folder) -> &'static str {
        if self.kusto { kusto_folder(folder) } else { folder.label() }
    }
}

/// Kusto has other names for what fills some of the folders.
pub(crate) fn kusto_folder(folder: Folder) -> &'static str {
    match folder {
        Folder::Views => "Materialized views",
        Folder::Synonyms => "External tables",
        Folder::TableFunctions => "Functions",
        f => f.label(),
    }
}

fn folder(dbn: &DbNode, at: &At<'_>, folder: Folder, depth: usize, out: &mut Vec<Row>) {
    let objects: &[ObjectRef] = match &dbn.objects {
        Loadable::Loaded(o) => o,
        _ => &[],
    };
    let filter = dbn.filter.trim().to_lowercase();
    // this folder's own filter (context menu → Filter…), on top of the database-wide one
    let folder_filter = dbn.folder_filters.get(&folder).map(|f| f.trim().to_lowercase()).unwrap_or_default();
    let matches = |o: &ObjectRef| {
        let n = o.name.to_lowercase();
        let sch = o.schema.to_lowercase();
        (filter.is_empty() || n.contains(&filter) || sch.contains(&filter)) && (folder_filter.is_empty() || n.contains(&folder_filter) || sch.contains(&folder_filter) || format!("{sch}.{n}").contains(&folder_filter))
    };
    let expanded = dbn.expanded_folders.contains(&folder);
    let count = if folder == Folder::Programmability {
        None
    } else if folder == Folder::Schemas {
        Some(objects.iter().map(|o| &o.schema).collect::<HashSet<_>>().len())
    } else {
        Some(objects.iter().filter(|o| folder.kinds().contains(&o.kind)).count())
    };
    let shown = if folder_filter.is_empty() || folder == Folder::Programmability || folder == Folder::Schemas { None } else { Some(objects.iter().filter(|o| folder.kinds().contains(&o.kind) && matches(o)).count()) };
    let detail = match (shown, count) {
        (Some(s), Some(c)) => Some(format!("{s} of {c}")),
        (None, Some(c)) => Some(c.to_string()),
        _ => None,
    };
    let icon = match folder {
        Folder::Programmability => ph::CODE,
        Folder::Schemas => ph::FOLDERS,
        _ => ph::FOLDER_SIMPLE,
    };
    let row = Row::new(RowKind::Folder { profile: at.profile, database: at.database.to_string(), folder }, depth, icon, at.label(folder), "folder", at.path).tint(Tint::Warning).detail_opt(detail).open(expanded).loading(dbn.objects.is_loading());
    let path = row.key.clone();
    out.push(row);
    if !expanded {
        return;
    }
    let filterable = !matches!(folder, Folder::Programmability | Folder::Schemas);
    if filterable && dbn.filter_open.contains(&folder) {
        out.push(Row::new(RowKind::FolderFilter { profile: at.profile, database: at.database.to_string(), folder }, depth + 1, "", format!("Filter {}", at.label(folder).to_lowercase()), "", &path).a11y(format!("filter {}", folder.label().to_lowercase())));
    }
    let sub_at = At { profile: at.profile, database: at.database, path: &path, gbs: at.gbs, kusto: at.kusto };
    match folder {
        Folder::Programmability => {
            for sub in [Folder::Procedures, Folder::Functions] {
                self::folder(dbn, &sub_at, sub, depth + 1, out);
            }
        }
        Folder::Functions => {
            for sub in [Folder::TableFunctions, Folder::ScalarFunctions] {
                self::folder(dbn, &sub_at, sub, depth + 1, out);
            }
        }
        Folder::Schemas => {
            let mut schemas: Vec<&String> = objects.iter().map(|o| &o.schema).collect::<HashSet<_>>().into_iter().collect();
            schemas.sort();
            for s in schemas {
                if !filter.is_empty() && !s.to_lowercase().contains(&filter) {
                    continue;
                }
                out.push(Row::new(RowKind::Schema { profile: at.profile, database: at.database.to_string(), folder, schema: s.clone(), group: false, forced: false }, depth + 1, ph::FOLDER_SIMPLE, s.clone(), "schema", &path));
            }
        }
        _ => {
            let mut items: Vec<&ObjectRef> = objects.iter().filter(|o| folder.kinds().contains(&o.kind) && matches(o)).collect();
            items.sort_by(|a, b| a.schema.cmp(&b.schema).then(a.name.cmp(&b.name)));
            // objects without a schema (SQLite; DuckDB's main) list flat even when grouping is on
            if at.gbs && items.iter().any(|o| !o.schema.is_empty()) {
                // one row per schema; a filter opens every schema it matches into
                let mut schemas: Vec<String> = items.iter().map(|o| o.schema.clone()).collect();
                schemas.dedup();
                for schema in schemas {
                    let forced = !filter.is_empty() || !folder_filter.is_empty();
                    let open = forced || dbn.expanded_schemas.contains(&(folder, schema.clone()));
                    let n = items.iter().filter(|o| o.schema == schema).count();
                    let row = Row::new(RowKind::Schema { profile: at.profile, database: at.database.to_string(), folder, schema: schema.clone(), group: true, forced }, depth + 1, ph::FOLDER_SIMPLE, schema.clone(), "schema", &path).detail(n.to_string()).open(open);
                    let spath = row.key.clone();
                    out.push(row);
                    if open {
                        for obj in items.iter().filter(|o| o.schema == schema) {
                            object(dbn, at, obj, depth + 2, &spath, out);
                        }
                    }
                }
            } else {
                for obj in items {
                    object(dbn, at, obj, depth + 1, &path, out);
                }
            }
        }
    }
}

/// What Kusto calls an object.
pub(crate) fn kusto_label(kind: ObjectKind) -> &'static str {
    match kind {
        ObjectKind::View => "Materialized view",
        ObjectKind::Synonym => "External table",
        ObjectKind::TableFunction => "Function",
        k => k.label(),
    }
}

/// The objects whose rows open (to columns, keys, indexes or parameters).
pub fn expandable(kind: ObjectKind) -> bool {
    matches!(kind, ObjectKind::Table | ObjectKind::View | ObjectKind::Procedure | ObjectKind::TableFunction | ObjectKind::ScalarFunction | ObjectKind::TableType)
}

/// The objects with a Describe hover card (columns and types).
pub fn describable(kind: ObjectKind) -> bool {
    matches!(kind, ObjectKind::Table | ObjectKind::View | ObjectKind::TableType | ObjectKind::TableFunction)
}

/// The glyph of an object kind (as egui's `widgets::icon_for_object`).
pub fn icon_for_object(kind: ObjectKind) -> &'static str {
    use ObjectKind::*;
    match kind {
        Database => ph::DATABASE,
        Schema => ph::FOLDER_SIMPLE,
        Table => ph::TABLE,
        View => ph::EYE,
        Procedure => ph::GEAR_SIX,
        ScalarFunction | AggregateFunction | TableFunction => ph::FUNCTION,
        Synonym => ph::LINK,
        Sequence => ph::LIST_NUMBERS,
        TableType => ph::BRACKETS_CURLY,
        Column => ph::COLUMNS,
        Parameter => ph::AT,
        Index => ph::LIST_MAGNIFYING_GLASS,
        Key => ph::KEY,
        Constraint => ph::CHECK_SQUARE,
        Trigger => ph::LIGHTNING,
    }
}

fn object(dbn: &DbNode, at: &At<'_>, obj: &ObjectRef, depth: usize, parent: &str, out: &mut Vec<Row>) {
    let oid = obj.object_id.unwrap_or(0);
    let profile = at.profile;
    // an external table has columns; a synonym doesn't
    let can_open = expandable(obj.kind) || at.kusto && obj.kind == ObjectKind::Synonym;
    let expanded = dbn.expanded_objects.contains(&oid);
    let mut row = Row::new(RowKind::Object { profile, obj: obj.clone(), expandable: can_open }, depth, icon_for_object(obj.kind), obj.qualified(), if at.kusto { kusto_label(obj.kind) } else { obj.kind.label() }, parent);
    if can_open {
        row.expanded = Some(expanded);
    }
    let path = row.key.clone();
    out.push(row);
    if !expanded || !can_open {
        return;
    }
    let subs: &[SubFolder] = match obj.kind {
        _ if at.kusto && obj.kind != ObjectKind::TableFunction => &[SubFolder::Columns],
        ObjectKind::Table => &[SubFolder::Columns, SubFolder::Keys, SubFolder::Indexes],
        ObjectKind::View | ObjectKind::TableType => &[SubFolder::Columns],
        ObjectKind::Procedure | ObjectKind::ScalarFunction | ObjectKind::TableFunction => &[SubFolder::Parameters],
        _ => &[],
    };
    for &sub in subs {
        let open = dbn.expanded_subfolders.contains(&(oid, sub));
        let (label, loading, count) = match sub {
            SubFolder::Columns => ("Columns", dbn.columns.get(&oid).map(|l| l.is_loading()).unwrap_or(false), dbn.columns.get(&oid).and_then(|l| l.get()).map(|v| v.len())),
            SubFolder::Keys => ("Keys", dbn.keys.get(&oid).map(|l| l.is_loading()).unwrap_or(false), dbn.keys.get(&oid).and_then(|l| l.get()).map(|v| v.len())),
            SubFolder::Indexes => ("Indexes", dbn.indexes.get(&oid).map(|l| l.is_loading()).unwrap_or(false), dbn.indexes.get(&oid).and_then(|l| l.get()).map(|v| v.len())),
            SubFolder::Parameters => ("Parameters", dbn.parameters.get(&oid).map(|l| l.is_loading()).unwrap_or(false), dbn.parameters.get(&oid).and_then(|l| l.get()).map(|v| v.len())),
        };
        let row = Row::new(RowKind::Sub { profile, obj: obj.clone(), sub }, depth + 1, ph::FOLDER_SIMPLE, label, "folder", &path).tint(Tint::Warning).detail_opt(count.map(|c| c.to_string())).open(open).loading(loading);
        let spath = row.key.clone();
        out.push(row);
        if !open {
            continue;
        }
        let d = depth + 2;
        match sub {
            SubFolder::Columns => match dbn.columns.get(&oid) {
                Some(Loadable::Loaded(cols)) => {
                    for c in cols {
                        let detail = if at.kusto { cobalt_sql::kql::type_name(&c.sql_type) } else { format!("{}{}{}", c.sql_type, if c.nullable { ", null" } else { ", not null" }, if c.is_identity { ", identity" } else if c.is_computed { ", computed" } else { "" }) };
                        let (icon, tint) = if c.in_primary_key { (ph::KEY, Tint::Warning) } else { (ph::COLUMNS, Tint::Muted) };
                        out.push(Row::new(RowKind::Column { name: c.name.clone(), kql: at.kusto }, d, icon, c.name.clone(), "column", &spath).tint(tint).detail(detail));
                    }
                }
                Some(Loadable::Failed(e)) => {
                    let mut r = Row::new(RowKind::Note, d, ph::WARNING, e.clone(), "error", &spath).tint(Tint::Error);
                    r.label_tint = Some(Tint::Error);
                    out.push(r);
                }
                _ => {}
            },
            SubFolder::Keys => {
                if let Some(Loadable::Loaded(keys)) = dbn.keys.get(&oid) {
                    for k in keys {
                        let detail = match (&k.kind, &k.references) {
                            (KeyKind::ForeignKey, Some((t, cols))) => format!("› {}.{} ({})", t.schema, t.name, cols.join(", ")),
                            (KeyKind::Check, _) | (KeyKind::Default, _) => k.definition.clone().unwrap_or_default(),
                            _ => format!("({})", k.columns.join(", ")),
                        };
                        let icon = match k.kind {
                            KeyKind::PrimaryKey => ph::KEY,
                            KeyKind::ForeignKey => ph::LINK,
                            KeyKind::Unique => ph::FINGERPRINT,
                            KeyKind::Check => ph::CHECK_SQUARE,
                            KeyKind::Default => ph::EQUALS,
                        };
                        out.push(Row::new(RowKind::Key { name: k.name.clone() }, d, icon, k.name.clone(), "key", &spath).detail(detail));
                    }
                }
            }
            SubFolder::Indexes => {
                if let Some(Loadable::Loaded(idx)) = dbn.indexes.get(&oid) {
                    for i in idx {
                        let cols = i.key_columns.iter().map(|(n, desc)| if *desc { format!("{n} DESC") } else { n.clone() }).collect::<Vec<_>>().join(", ");
                        let mut detail = format!("{}{}{} ({cols})", if i.is_unique { "unique " } else { "" }, if i.is_clustered { "clustered" } else { "nonclustered" }, if i.is_primary_key { " PK" } else { "" });
                        if !i.included_columns.is_empty() {
                            detail.push_str(&format!(" include ({})", i.included_columns.join(", ")));
                        }
                        out.push(Row::new(RowKind::Index { name: i.name.clone() }, d, ph::LIST_MAGNIFYING_GLASS, i.name.clone(), "index", &spath).detail(detail));
                    }
                }
            }
            SubFolder::Parameters => {
                if let Some(Loadable::Loaded(params)) = dbn.parameters.get(&oid) {
                    for prm in params {
                        let detail = if at.kusto { cobalt_sql::kql::type_name(&prm.sql_type) } else { format!("{}{}", prm.sql_type, if prm.is_output { ", output" } else { "" }) };
                        out.push(Row::new(RowKind::Parameter, d, ph::AT, prm.name.clone(), "parameter", &spath).detail(detail));
                    }
                }
            }
        }
    }
}

/// `TreeAction::Script` for an object.
pub fn script(profile: ProfileId, obj: ObjectRef, kind: ScriptKind) -> TreeAction {
    TreeAction::Script { profile, obj, kind }
}

/// A single click: open or close the row, connecting or loading what it needs (as the egui tree).
pub fn click(state: &mut AppState, kind: &RowKind) -> Vec<TreeAction> {
    let mut actions = Vec::new();
    match kind {
        RowKind::SparkRoot => state.spark_root_expanded = !state.spark_root_expanded,
        RowKind::SparkChoose => actions.push(TreeAction::SparkChoose),
        RowKind::SparkPlain { click_opens: true } => actions.push(TreeAction::SparkQuery(None)),
        RowKind::LocalRoot => actions.push(TreeAction::LocalToggleRoot),
        RowKind::LocalTable { name, .. } => actions.push(TreeAction::LocalToggle(name.clone())),
        RowKind::TabularRoot => actions.push(TreeAction::TabularToggleRoot),
        RowKind::TabularServer(i) => {
            if let Some(p) = state.tabular.profiles.get(*i) {
                actions.push(TreeAction::TabularToggle(p.id));
            }
        }
        RowKind::TabularModel(i, m) => {
            if let Some(p) = state.tabular.profiles.get(*i) {
                actions.push(TreeAction::TabularToggleModel(p.id, m.clone()));
            }
        }
        RowKind::TabularAdd => actions.push(TreeAction::TabularAdd),
        RowKind::Model(m) => actions.extend(model::click(m).into_iter().map(TreeAction::Model)),
        RowKind::Group(id) => {
            let g = &mut state.library.expanded_groups;
            if !g.remove(id) {
                g.insert(*id);
            }
        }
        RowKind::Server(id) => {
            let node = state.library.servers.entry(*id).or_default();
            if node.expanded {
                node.expanded = false;
            } else {
                node.expanded = true;
                if node.creds.is_none() {
                    actions.push(TreeAction::ConnectServer(*id));
                } else if node.databases.needs_load() {
                    actions.push(TreeAction::RefreshServer(*id));
                }
            }
        }
        RowKind::Database { profile, database } => {
            let dbn = state.library.servers.entry(*profile).or_default().db_nodes.entry(database.clone()).or_default();
            dbn.expanded = !dbn.expanded;
            if dbn.expanded && dbn.objects.needs_load() {
                actions.push(TreeAction::ExpandDatabase { profile: *profile, database: database.clone() });
            }
        }
        RowKind::Folder { profile, database, folder } => {
            let dbn = state.library.servers.entry(*profile).or_default().db_nodes.entry(database.clone()).or_default();
            if !dbn.expanded_folders.remove(folder) {
                dbn.expanded_folders.insert(*folder);
            }
        }
        RowKind::Schema { profile, database, folder, schema, group: true, forced: false } => {
            let dbn = state.library.servers.entry(*profile).or_default().db_nodes.entry(database.clone()).or_default();
            let key = (*folder, schema.clone());
            if !dbn.expanded_schemas.remove(&key) {
                dbn.expanded_schemas.insert(key);
            }
        }
        RowKind::Object { profile, obj, expandable: true } => {
            let oid = obj.object_id.unwrap_or(0);
            let dbn = state.library.servers.entry(*profile).or_default().db_nodes.entry(obj.database.clone()).or_default();
            if !dbn.expanded_objects.remove(&oid) {
                dbn.expanded_objects.insert(oid);
            }
        }
        RowKind::Sub { profile, obj, sub } => {
            let oid = obj.object_id.unwrap_or(0);
            let dbn = state.library.servers.entry(*profile).or_default().db_nodes.entry(obj.database.clone()).or_default();
            let key = (oid, *sub);
            if !dbn.expanded_subfolders.remove(&key) {
                dbn.expanded_subfolders.insert(key);
                let needs = match sub {
                    SubFolder::Columns => dbn.columns.get(&oid).map(|l| l.needs_load()).unwrap_or(true),
                    SubFolder::Keys => dbn.keys.get(&oid).map(|l| l.needs_load()).unwrap_or(true),
                    SubFolder::Indexes => dbn.indexes.get(&oid).map(|l| l.needs_load()).unwrap_or(true),
                    SubFolder::Parameters => dbn.parameters.get(&oid).map(|l| l.needs_load()).unwrap_or(true),
                };
                if needs {
                    actions.push(TreeAction::LoadObjectChildren { profile: *profile, obj: obj.clone(), sub: *sub });
                }
            }
        }
        RowKind::AddConnection => actions.push(TreeAction::NewConnection { group: None }),
        _ => {}
    }
    actions
}

/// A double click's action, if the row has one (a new query, Select Top, insert a name…).
pub fn double_click(kind: &RowKind) -> Option<TreeAction> {
    Some(match kind {
        RowKind::SparkEntry(e) => TreeAction::SparkQuery(Some(e.clone())),
        RowKind::SparkPlain { .. } => TreeAction::SparkQuery(None),
        RowKind::LocalTable { name, .. } => TreeAction::LocalQuery(Some(name.clone())),
        RowKind::Server(id) => TreeAction::NewQuery { profile: *id, database: None },
        RowKind::Database { profile, database } => TreeAction::NewQuery { profile: *profile, database: Some(database.clone()) },
        RowKind::Object { profile, obj, .. } => match obj.kind {
            ObjectKind::Table | ObjectKind::View | ObjectKind::Synonym => TreeAction::SelectTop { profile: *profile, obj: obj.clone() },
            ObjectKind::Procedure => script(*profile, obj.clone(), ScriptKind::Execute),
            _ => script(*profile, obj.clone(), ScriptKind::Create),
        },
        RowKind::Column { name, kql } => TreeAction::InsertIntoEditor(if *kql { cobalt_sql::kql::quote_name(name) } else { quote_ident(name) }),
        RowKind::Model(m) => return model::double_click(m).map(TreeAction::Model),
        _ => return None,
    })
}

/// A double click that needs the tabular profile id (looked up by index).
pub fn double_click_in(state: &AppState, kind: &RowKind) -> Option<TreeAction> {
    match kind {
        RowKind::TabularModel(i, m) => state.tabular.profiles.get(*i).map(|p| TreeAction::TabularQuery(p.id, m.clone())),
        other => double_click(other),
    }
}

/// Row count and size of a table, for the Describe card.
pub fn stats_text(s: &TableStats) -> String {
    format!("{} row{} · {}", fmt_count(s.rows), if s.rows == 1 { "" } else { "s" }, cobalt_workbench::state::fmt_size(s.reserved_bytes))
}

