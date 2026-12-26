//! The dev agent's verbs: semantic actions so an agent can drive Cobalt end to end, shared by
//! every front end (cobalt-gpui's agent.rs speaks egui_agent's wire protocol). Compiled only with
//! the `agent` feature.
//!
//! Verbs (all take/return JSON):
//! - `state` → tabs, connections, run states
//! - `views {layout?: stacked|tabs|canvas, columns?, active?: <set>, set?, format?: {col: key|null}}` → the active tab's run: layout, and per result set its `-- cobalt` binding, chart, pivot and formats
//! - `lineage_sample {rows}`: open a Fabric lineage report with these rows, without signing in (the check scripts)
//! - `fabric_sample {account?, workspaces: [{name, sku?, region?, open?, items: [{name, type, folder?, pinned?}]}]}`: fill the Fabric panel with invented items, without signing in (the screenshots of the user guide)
//! - `azure_stand_in {base, token}`: read Azure's subscriptions and servers from another address, without signing in (the check scripts)
//! - `bacpac {action: export|import|start|stop|hide|show|state, profile?, database?, path?}`: export to a file or import one, without the file dialog; an import waits for `start`; `state` tells how far it is
//! - `dacpac {action: extract|publish|state, profile?, database?, path?}`: open either dialog on a file, without the file dialog; `state` tells what the open one shows
//! - `guard_profile {profile, on?}`: switch a connection's read-only guard; tabs already connected keep theirs
//! - `agents {allow?: profile, on?}`: let coding agents query a connection; returns who is connected and what they did
//! - `add_profile {name?, server, user, password, database?, trust_server_certificate?}` → profile id (SQL login; the password is stored in the OS keychain)
//! - `remove_profile {profile: <name or id>}` → deletes the connection from the library (every profile with that name)
//! - `edit {action: begin|off|set|insert|delete|undelete|save|discard|pending, set?, row?, col?, value?}` → Edit Data on the active tab's grid (the pending summary comes back)
//! - `table_to_sqlite {…, format?: sqlite|duckdb}` also writes DuckDB files; `local_sqlite {path, table}` / `local_duckdb {path, table, schema?}` → a database file's table as a local table (Local tab); `duckdb {action: status|install|remove}` → the DuckDB engine library; `open_scratch` → a tab on the scratch database; `table_to_sqlite {profile, database, table, schema?, path, mode?}` → Copy to SQLite file
//! - `connect {profile: <name or id>, database?}` → opens a new tab connected to that profile
//! - `open_query {text, connect?: <profile name>}` → new tab with text
//! - `spark_query {workspace?, lakehouse?, write_mode?, text?}` → a Spark SQL query tab (plain local Spark without a workspace)
//! - `dax_query {workspace, model, text?, run?}` → a DAX query tab on a semantic model (the Fabric panel's sign-in; `fabric_state` lists models once a workspace is expanded)
//! - `model {action: tree|refresh|functions, workspace, model}` → the model's catalog (tables, columns, measures, relationships) as JSON
//! - `explore {action: new|state|add|remove|agg|sort|top_n|subtotals|filter|remove_filter|run|dax|save|open|matrix, workspace?, model?, profile?, field?: "Table[Column]"|"[Measure]", well?: rows|columns|values|filters, agg?, index?, desc?, n?, on?, op?, values?, lo?, hi?, text?, path?}` → the Explore pivot builder (the active Explore tab unless `new`/`open`)
//! - `tabular_profile {action: add|list|remove|catalogs|test, id?, name?, kind?: asazure|http|powerbi, region?, server?, url?, workspace?, workspace_id?, model?, auth?: entra|basic|anonymous, user?, password?}` → the Servers tree's Analysis Services endpoints (XMLA); `dax_query {profile, model}` and `explore {action: new, profile, model}` open tabs on them
//! - `set_query {text}` (active tab), `run {mode?: all|current|selection|estimated_plan}`, `cancel`
//! - `break_connection` → the active tab treats its connection as dead at the next run (exercises idle reconnect)
//! - `wait_run {timeout_ms?}` → blocks the agent until the active tab's run finishes (polls via the app loop)
//! - `results {set?, offset?, limit?}` → rows of the active tab as JSON, `messages`
//! - `export {format, path, set?, table?, mode?: create|replace|append}` (table and mode for the sqlite format); `plan` → summary JSON; `copy {kind}`; `close_tab`; `command {id}` (any palette command id)
//! - `run_to_export {format, path | lakehouse, name, schema?, delta_mode?}` → runs the active tab's script straight into the target
//! - `library {action: export|import, path}` → connection library as JSON (no secrets)
//! - `import {path, table, schema?, existing?, delimiter?, header?, types?, exclude?, destination?: "file"}` → Import Data on the active tab; `import_start`, `import_state`
//! - `results_to_table {table, schema?, existing?, set?, target?: tab index, selection_only?}` → Save results as table through the target tab's connection
//! - `grid {action: totals|profile|find|find_state|chart|chart_state|format|cell|open_query, kind?, set?, text?, regex?, case?, word?, x?, y?, agg?, top_n?, bins?, stacked?, horizontal?, off?, column?, format?: auto|number[n]|currency[n]|percent[n]|compact, row?, col?}`; `files_root {path}`; `plan_view {text?, metric?: 0..5, heaviest_path?, minimap?, insights?, top_ops?, zoom?, finding?, compare?: past:N|file:PATH|off}` → the plan view state with its findings; `statistics {show?}` → SET STATISTICS IO/TIME parsed; `run {statistics: bool}` turns them on
//! - `import_to {format, path | lakehouse, name, schema?, delta_mode?}` → with the Import dialog open in file mode, write the file to that export target (any format, local or OneLake)
//! - `pointer {action: click|rclick|dblclick|tripleclick|drag|dbldrag|tripledrag|move, x, y, x2?, y2?, shift?, ctrl?, alt?}` → real mouse input in screenshot pixels
//! - `paste {text}` → a paste event (bypasses the OS clipboard); `state` tabs carry `cursors: [[anchor, head]…]`
//! - `notebook {action: new|open|save|cells|set_cell|add_cell|delete_cell|move_cell|set_kind|select|run|cancel|clear_outputs|export|md_edit, …}` → notebook tabs; `state` tabs carry `kind` and `cells`
//! - `runtime {action: status|install|smoke|cancel|remove|refresh|libraries}` → the Spark runtime manager (Settings → Spark runtime), status JSON incl. job progress and log tail
//! - `settings {set: {"spark.idle_minutes": 1, ...}}` → dotted-path settings patch, applied and saved
//! - `lakehouse_pane {action: show|state|select|expand|pull|remove_local|mount|discard|refresh|insert, path?, lakehouse?, table?, code?}` → the Lakehouse sidebar
//! - `kernel {action: status|start|stop|restart|interrupt|log}` → the local Spark session notebooks run PySpark cells on; `notebook {action: set_kernel, kernel: connection|spark}`
//!
//! Front-end verbs: `viewport`, `spin`, `perf`, `pointer`, `press`, `type_text`, `paste`, `focus`,
//! `fonts` and `complete` live with the front end (cobalt-gpui's agent.rs) because they
//! drive its window, input queue, focus, font loader or completion popup. The front end handles
//! those first and hands every other name to [`dispatch`]; what only it can do (palette commands,
//! toasts, settings it follows, grid focus) goes through [`Front`].

use crate::commands::{Command, COMMANDS};
use crate::ops::{self, Ctx};
use crate::state::{AppState, ConnState, Loadable, RunMode, RunViewState, ToastKind};
use crate::Workbench;
use cobalt_core::*;
use serde_json::{json, Value};

/// A verb's outcome; the names mirror egui_agent's so a front end converts one to one.
#[derive(Debug, Clone, PartialEq)]
pub enum ActionResult {
    /// Handled, with an optional payload.
    Ok(Option<Value>),
    /// The verb matched but its arguments did not.
    BadArgs(String),
    /// The verb was understood and refused.
    Rejected(String),
    /// Not a verb of this set.
    Unhandled,
}

impl ActionResult {
    /// Handled, no payload.
    pub fn ok() -> Self {
        ActionResult::Ok(None)
    }

    /// Handled, with `value` as the payload.
    pub fn with<T: serde::Serialize>(value: &T) -> Self {
        ActionResult::Ok(serde_json::to_value(value).ok())
    }
}

/// What only the front end can do for a verb.
pub trait Front {
    /// Run a palette command (the `command` verb, the kernel restart) the way a key press would.
    fn run_command(&mut self, wb: &mut Workbench, c: Command);
    /// "dark" or "light", for `state`.
    fn theme_name(&self) -> &'static str;
    /// The theme by its own name, and a few of the colours it draws with.
    fn look(&self) -> Value {
        Value::Null
    }
    /// Show toasts a verb raised.
    fn show_toasts(&mut self, list: Vec<(ToastKind, String)>);
    /// Save new settings (the `settings` verb) and follow the parts the front end owns (theme,
    /// fonts, keymap, zoom).
    fn apply_settings(&mut self, wb: &mut Workbench, new: Settings) {
        wb.apply_settings(new);
    }
    /// Give a result grid the keyboard focus, as a click would (`select_cell`). `set_index`
    /// counts every result set of the run, plans included.
    fn focus_grid(&mut self, _tab: TabId, _run: RunId, _set_index: usize) {}
    /// Font packs served by system fonts this session, for `state`.
    fn font_packs(&self) -> Vec<&'static str> {
        Vec::new()
    }
}

/// Fill the Fabric panel as a sign-in would, with what the caller made up.
fn fabric_sample(f: &mut crate::fabric::FabricState, account: String, list: &[Value]) {
    use cobalt_fabric::{Capacity, FabricItem, Folder, SqlItem, SqlItemKind, Workspace, WorkspaceKind};
    let text = |v: &Value, k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_string);
    *f = Default::default();
    f.status = Some(crate::fabric::FabricStatus::Ready);
    f.account = Some(cobalt_auth::EntraAccount { username: account, name: None, tenant_id: None, home_account_id: None });
    f.loaded_once = true;
    f.last_refresh = Some(std::time::Instant::now());
    let mut workspaces = Vec::new();
    for (n, w) in list.iter().enumerate() {
        let (id, name) = (format!("ws-{n}"), text(w, "name").unwrap_or_default());
        let capacity_id = text(w, "sku").map(|sku| {
            let c = format!("cap-{n}");
            f.capacities.insert(c.clone(), Capacity { id: c.clone(), display_name: format!("{name} capacity"), sku, region: text(w, "region").unwrap_or_default(), state: "Active".into() });
            c
        });
        let (mut sql, mut notebooks, mut models, mut folders) = (Vec::new(), Vec::new(), Vec::new(), Vec::<Folder>::new());
        for (i, item) in w.get("items").and_then(|i| i.as_array()).into_iter().flatten().enumerate() {
            let (item_id, item_name, kind) = (format!("ws-{n}-{i}"), text(item, "name").unwrap_or_default(), text(item, "type").unwrap_or_default());
            let folder_id = text(item, "folder").map(|folder| match folders.iter().find(|x| x.display_name == folder) {
                Some(x) => x.id.clone(),
                None => {
                    let x = format!("ws-{n}-folder-{}", folders.len());
                    f.expanded_folders.insert(x.clone());
                    folders.push(Folder { id: x.clone(), display_name: folder, workspace_id: id.clone(), parent_folder_id: None });
                    x
                }
            });
            if item.get("pinned").and_then(|p| p.as_bool()).unwrap_or(false) {
                f.pins.push(cobalt_store::FabricPin { workspace_id: id.clone(), item_id: item_id.clone(), item_kind: kind.clone(), display_name: item_name.clone(), workspace_name: name.clone(), position: f.pins.len() as i64 });
            }
            if let Some(kind) = SqlItemKind::parse(&kind) {
                sql.push(SqlItem { id: item_id, workspace_id: id.clone(), display_name: item_name, description: String::new(), kind, folder_id });
            } else {
                let to = if kind == "SemanticModel" { &mut models } else { &mut notebooks };
                to.push(FabricItem { id: item_id, workspace_id: id.clone(), display_name: item_name, description: String::new(), item_type: kind, folder_id });
            }
        }
        f.items.insert(id.clone(), Loadable::Loaded(sql));
        f.notebooks.insert(id.clone(), Loadable::Loaded(notebooks));
        f.semantic_models.insert(id.clone(), Loadable::Loaded(models));
        f.folders.insert(id.clone(), folders);
        if w.get("open").and_then(|o| o.as_bool()).unwrap_or(false) {
            f.expanded.insert(id.clone());
        }
        workspaces.push(Workspace { id, display_name: name, description: String::new(), kind: WorkspaceKind::Workspace, capacity_id, capacity_region: text(w, "region"), api_endpoint: None });
    }
    f.workspaces = Loadable::Loaded(workspaces);
}

/// Everything `state` (and the snapshot) reports: tabs, runs, layout, profiles, dialog, kernel.
pub fn state_json(wb: &Workbench, front: &dyn Front) -> Value {
    let tabs: Vec<Value> = wb
        .state
        .tabs
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let run = t.run.as_ref().map(|r| {
                json!({
                    "state": format!("{:?}", r.state).to_lowercase(),
                    "result_sets": r.result_sets.iter().filter(|s| !s.is_plan).map(|s| json!({"rows": s.rs.row_count(), "visible_rows": s.rs.visible_count(), "columns": s.rs.columns.iter().map(|c| json!({"name": c.name, "type": c.sql_type.to_string()})).collect::<Vec<_>>(), "state": s.rs.state(), "selection": format!("{:?}", s.grid.selection)})).collect::<Vec<_>>(),
                    "messages": r.messages.iter().map(|m| json!({"text": m.text, "error": m.is_error})).collect::<Vec<_>>(),
                    "plans": r.plans.len(),
                    "elapsed_ms": if r.is_live() { r.started.elapsed().as_millis() } else { r.elapsed.as_millis() },
                    "total_rows": r.total_rows,
                    "paused": r.paused_set,
                    "batch_times": r.batch_times.iter().map(|(line, d, failed)| json!({"line": line, "ms": d.map(|d| d.as_millis()), "failed": failed})).collect::<Vec<_>>(),
                })
            });
            let cells = t.notebook.as_deref().map(|nb| nb.cells.iter().enumerate().map(|(ci, c)| {
                let cell = &nb.nb.cells[ci];
                json!({
                    "index": ci,
                    "id": c.id,
                    "kind": cell.kind.as_str(),
                    "language": nb.nb.cell_language(cell).label(),
                    "source": cell.source,
                    "cursors": c.editor.cursors.sels.iter().map(|s| json!([s.anchor, s.head])).collect::<Vec<_>>(),
                    "execution_count": cell.execution_count,
                    "selected": nb.selected == ci,
                    "cell_kernel": if nb.kernel == crate::state::NotebookKernel::Spark { "spark" } else { "connection" },
                    "md_editing": c.md_editing,
                    "cached": c.cached,
                    "queued": nb.is_queued(&c.id),
                    "parameters": cell.is_parameters(),
                    "pip_packages": c.pip_packages,
                    "charts": c.run.as_ref().map(|r| r.result_sets.iter().enumerate().filter_map(|(k, v)| v.chart.as_ref().map(|ch| json!({"set": k, "kind": ch.spec.kind.key(), "x": ch.spec.x, "y": ch.spec.y, "kept": ch.png.is_some()}))).collect::<Vec<_>>()),
                    "saved_charts": cell.chart_specs().len(),
                    "run": c.run.as_ref().map(|r| json!({
                        "state": format!("{:?}", r.state).to_lowercase(),
                        "result_sets": r.result_sets.iter().filter(|s| !s.is_plan).map(|s| json!({"rows": s.rs.row_count(), "visible_rows": s.rs.visible_count(), "columns": s.rs.columns.iter().map(|c| c.name.clone()).collect::<Vec<_>>()})).collect::<Vec<_>>(),
                        "messages": r.messages.iter().filter(|m| !m.is_batch_header).map(|m| json!({"text": m.text, "error": m.is_error})).collect::<Vec<_>>(),
                    })),
                    "extra_outputs": c.extra_outputs.len(),
                })
            }).collect::<Vec<_>>());
            json!({
                "index": i,
                "id": t.id.to_string(),
                "title": t.title, "preview": t.preview, "results_side": t.results_side,
                "kind": if t.is_notebook() { "notebook" } else if t.is_dashboard() { "dashboard" } else if t.spark.is_some() { "spark" } else if t.is_explore() { "explore" } else if t.is_tabular() { "dax" } else { "query" },
                "explore": t.explore.as_deref().map(|e| json!({
                    "spec": e.spec,
                    "summary": crate::exploreq::describe(&e.spec),
                    "dax": e.dax.as_ref().map(|q| q.text.clone()),
                    "dax_error": e.dax_error,
                    "dirty": e.dirty,
                    "auto_run": e.auto_run,
                    "matrix": e.matrix,
                    "pivot": e.pivot.as_ref().map(|p| json!({"rows": p.row_keys.len(), "cols": p.col_keys.len(), "values": p.value_names, "row_key_names": p.row_key_names, "truncated": p.truncated, "error": p.error,
                        "first_rows": p.row_keys.iter().take(5).enumerate().map(|(r, k)| json!({"key": k.labels, "subtotal": k.subtotal_level, "cells": (0..p.column_count()).map(|c| p.cell(r, c / p.value_names.len().max(1), c % p.value_names.len().max(1)).map(|x| x.text.to_string())).collect::<Vec<_>>()})).collect::<Vec<_>>(),
                        "col_keys": p.col_keys.iter().take(12).map(|k| k.labels.clone()).collect::<Vec<_>>()})),
                    "filter_editor": e.filter_editor.as_ref().map(|f| json!({"table": f.table, "column": f.column, "op": f.op})),
                    "distinct": e.distinct.iter().map(|((t, c), l)| (format!("{t}[{c}]"), match l { crate::state::Loadable::Loaded(v) => json!({"state": "loaded", "count": v.len(), "first": v.iter().take(5).cloned().collect::<Vec<_>>()}), crate::state::Loadable::Loading => json!({"state": "loading"}), crate::state::Loadable::Failed(e) => json!({"state": "failed", "error": e}), _ => json!({"state": "not_loaded"}) })).collect::<serde_json::Map<String, Value>>(),
                })),
                "local": t.local.as_ref().map(|l| json!({"running": t.is_running(), "notes": l.notes, "file": l.file, "diff": l.diff.as_ref().map(|d| json!({"a": d.spec.a, "b": d.spec.b, "keys": d.spec.keys, "counts": d.counts.as_ref().map(|c| &c.1), "class": d.class}))})),
                "tabular": t.tabular.as_ref().map(|tt| json!({"target": tt.target, "model": tt.target.model(), "host": tt.target.host_label(), "last_limit": tt.last_limit, "force_xmla": tt.force_xmla, "transport_setting": wb.settings.semantic.transport.clone(), "transport": tt.transport, "profile": tt.profile.map(|p| p.to_string()), "catalog": match wb.state.model_catalogs.get(&tt.model_key()) { Some(crate::state::Loadable::Loaded(c)) => json!({"tables": c.tables.len(), "measures": c.measure_count(), "columns": c.column_count(), "expressions_hidden": c.expressions_hidden}), Some(crate::state::Loadable::Loading) => json!("loading"), Some(crate::state::Loadable::Failed(e)) => json!({"error": e}), _ => Value::Null }})),
                "spark": t.spark.as_ref().map(|s| json!({"workspace_id": s.binding.as_ref().map(|b| b.workspace_id.clone()), "lakehouse_id": s.binding.as_ref().and_then(|b| b.lakehouse_id.clone()), "write_mode": s.binding.as_ref().map(|b| b.write_mode.clone()), "workspace_name": s.workspace_name, "lakehouse_name": s.lakehouse_name, "pending_run": t.pending_run.map(|m| format!("{m:?}"))})),
                "file_path": t.file_path.as_ref().map(|p| p.to_string_lossy().to_string()),
                "cells": cells,
                "selected_cell": t.notebook.as_deref().map(|nb| nb.selected),
                "kernel": t.notebook.as_deref().map(|nb| if nb.kernel == crate::state::NotebookKernel::Spark { "spark" } else { "connection" }),
                "lakehouse": t.notebook.as_deref().and_then(|nb| nb.fabric.as_ref()).map(|b| json!({"workspace_id": b.workspace_id, "lakehouse_id": b.lakehouse_id, "write_mode": b.write_mode, "preload": b.preload})),
                "fabric_item": t.fabric_item.as_ref().map(|fi| json!({"id": fi.item.id, "name": fi.item.display_name, "workspace_id": fi.item.workspace_id, "saving": fi.saving})),
                "active": wb.state.active_tab == Some(i),
                "dirty": t.is_dirty(),
                "profile": t.profile.as_ref().map(|p| p.display_name()),
                "connection": match &t.conn {
                    ConnState::Disconnected => json!("disconnected"),
                    ConnState::Connecting => json!("connecting"),
                    ConnState::Connected { engine, spid, database } => json!({"engine": engine.short_label(), "version": engine.version, "spid": spid, "database": database}),
                    ConnState::Failed { error, hint } => json!({"failed": error, "hint": hint}),
                },
                "databases": match &t.databases {
                    Loadable::Loaded(d) => json!(d.len()),
                    Loadable::Loading => json!("loading"),
                    Loadable::Failed(e) => json!({"failed": e}),
                    Loadable::NotLoaded => json!(null),
                },
                "text": t.text,
                "cursor": t.editor.cursor,
                // the highlighted statement (absent while the editor isn't focused or it's off)
                "statement": t.editor.statement_range.and_then(|(s, e)| t.text.get(s..e)),
                "selection_summary": crate::results::summary::cached_summary(t),
                "cursors": t.editor.cursors.sels.iter().map(|s| json!([s.anchor, s.head])).collect::<Vec<_>>(),
                "primary": t.editor.cursors.primary,
                "actual_plan": t.actual_plan,
                "catalog_objects": t.catalog.as_ref().map(|c| c.objects.len()),
                "catalog_columns": t.catalog.as_ref().map(|c| c.columns.values().map(|v| v.len()).sum::<usize>()),
                "text_plan_sections": t.run.as_ref().and_then(|r| r.text_plan.as_ref()).map(|p| p.iter().map(|(t, _)| t.clone()).collect::<Vec<_>>()),
                "text_plan": t.run.as_ref().and_then(|r| r.text_plan.as_ref()).map(|p| p.iter().map(|(t, b)| json!({"title": t, "body": b})).collect::<Vec<_>>()),
                "capped": t.run.as_ref().map(|r| r.capped),
                "run": run,
            })
        })
        .collect();
    json!({
        "tabs": tabs,
        "layout": layout_json(&wb.state),
        "active_tab": wb.state.active_tab,
        "profiles": wb.state.library.profiles.iter().map(|p| json!({"id": p.id.to_string(), "name": p.display_name(), "server": p.server, "auth": p.auth.label(), "database": p.database})).collect::<Vec<_>>(),
        "groups": wb.state.library.groups.iter().map(|g| json!({"id": g.id.to_string(), "name": g.name})).collect::<Vec<_>>(),
        "dialog": if wb.state.dialog.is_open() { dialog_name(&wb.state.dialog).to_string() } else { "none".into() },
        "kernel": kernel_json(&wb.state.kernel),
        "toasts": wb.state.recent_toasts.iter().cloned().collect::<Vec<_>>(),
        "sidebar": format!("{:?}", wb.state.sidebar_view),
        "font_packs": front.font_packs(),
        "local_tables": wb.local.tables(),
        "theme": front.theme_name(),
        "look": front.look(),
    })
}

/// Run `f` with the state and a `Ctx`, then show the toasts it raised.
fn with_ctx<R>(wb: &mut Workbench, front: &mut dyn Front, f: impl FnOnce(&mut AppState, &Ctx) -> R) -> R {
    let (r, toasts) = wb.with_cx(f);
    front.show_toasts(toasts);
    r
}

/// A connection profile by id, name or server.
pub fn find_profile(wb: &Workbench, key: &str) -> Option<ConnectionProfile> {
    wb.state.library.profiles.iter().find(|p| p.id.to_string() == key || p.display_name().eq_ignore_ascii_case(key) || p.server.eq_ignore_ascii_case(key)).cloned()
}

pub fn dialog_name(d: &crate::state::Dialog) -> &'static str {
    use crate::state::Dialog::*;
    match d {
        None => "none",
        ConfirmFabricSave { .. } => "confirm_fabric_save",
        Connection(_) => "connection",
        HostKey { .. } => "host_key",
        AzureBrowse { .. } => "azure_browse",
        Firewall(_) => "firewall",
        Extract(_) => "extract_dacpac",
        Publish(_) => "publish_dacpac",
        Bacpac => "bacpac",
        Password { .. } => "password",
        AuthWaiting { .. } => "auth_waiting",
        Group { .. } => "group",
        ConfirmClose { .. } => "confirm_close",
        ConfirmCloseMany { .. } => "confirm_close_many",
        RunWithParameters { .. } => "run_with_parameters",
        TileEditor { .. } => "tile_editor",
        TabularProfile { .. } => "tabular_profile",
        PinTile { .. } => "pin_tile",
        ConfirmDeleteProfile { .. } => "confirm_delete_profile",
        ConfirmEmptyScratch => "confirm_empty_scratch",
        ConfirmDeleteGroup { .. } => "confirm_delete_group",
        ConfirmWrite { .. } => "confirm_write",
        Export(_) => "export",
        Import(_) => "import",
        ChangeConnection { .. } => "change_connection",
        ExecOptions { .. } => "exec_options",
        Rename { .. } => "rename",
        SparkLakehouse { .. } => "spark_lakehouse",
        ChooseModel { .. } => "choose_model",
        RenameLocalTable { .. } => "rename_local_table",
        DiffSetup { .. } => "diff_setup",
        SaveScratch { .. } => "save_scratch",
        ConfirmForgetLocal { .. } => "confirm_forget_local",
        AdsImport { .. } => "ads_import",
        UpdateAvailable { .. } => "update_available",
        Diagnostics => "diagnostics",
    }
}

pub fn kernel_json(k: &crate::kernel::KernelUi) -> Value {
    use crate::kernel::KernelState as K;
    let (state, since, info) = match &k.state {
        K::Stopped => ("stopped", None, None),
        K::Starting { since } => ("starting", Some(since.elapsed().as_secs()), None),
        K::Ready { info, since } => ("ready", Some(since.elapsed().as_secs()), Some(info.clone())),
        K::Failed(_) => ("failed", None, None),
    };
    json!({
        "state": state,
        "error": if let K::Failed(e) = &k.state { Some(e.clone()) } else { None },
        "uptime_s": since,
        "busy": k.busy.as_ref().map(|(t, c)| json!({"tab": t.to_string(), "cell": c})),
        "waiting": k.waiting.len(),
        "profile": k.profile,
        "engine": k.engine.key(),
        "engine_version": k.engine_version,
        "info": info,
        "log_tail": k.log.iter().rev().take(20).cloned().collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>(),
        "fabric": k.fabric.as_ref().map(|f| json!({"workspace_id": f.workspace_id, "workspace": f.workspace_name, "lakehouses": f.lakehouses, "default_lakehouse": f.default_lakehouse, "write_mode": f.write_mode})),
        "pending_fabric_start": k.pending_fabric_start.is_some(),
        "control": k.control.is_some(),
        "native_arrow": k.native_arrow,
        "features": k.features.iter().cloned().collect::<Vec<_>>(),
        "contexts": k.contexts.len(),
        "idle_s": k.idle().as_secs(),
        "last_call": k.last_call,
        "interrupting": k.interrupting.map(|t| t.elapsed().as_secs()),
        "last_interrupt": k.last_interrupt.as_ref().map(|(s, r)| json!({"secs": s, "result": r})),
        "protocol_version": if let K::Ready { info, .. } = &k.state { info.get("protocol_version").cloned() } else { None },
        "token_requests": k.token_requests(),
        "token_error": k.token_error(),
        "catalog": k.sail_catalog.as_ref().map(|c| json!({"url": c.url, "requests": c.requests.load(std::sync::atomic::Ordering::Relaxed), "upstream_calls": c.upstream_calls.load(std::sync::atomic::Ordering::Relaxed), "last_error": c.last_error.lock().clone(), "lakehouses": c.lakehouses().iter().map(|l| l.name.clone()).collect::<Vec<_>>()})),
    })
}

/// Apply the agent's chart arguments to a result set (`off` removes the chart) and answer with
/// its state. Shared by `grid {action: chart}` and `notebook {action: chart}`.
pub fn apply_chart_args(v: &mut crate::state::ResultSetView, args: Option<&Value>, fmt: &cobalt_results::CellFormatter) -> Result<Value, String> {
    let flag = |k: &str| args.and_then(|a| a.get(k)).and_then(|b| b.as_bool());
    if flag("off") == Some(true) {
        v.chart = None;
        return Ok(json!({"on": false}));
    }
    let rs = v.rs.clone();
    let c = v.chart.get_or_insert_with(|| crate::state::ChartView::new(cobalt_results::chart::default_spec(&rs, &[])));
    if let Some(k) = arg_str(args, "kind") {
        match cobalt_core::ChartKind::parse(&k) {
            Some(k) => c.spec.kind = k,
            None => return Err(format!("unknown chart kind {k:?} (bar, histogram, line, area, scatter, pie, donut)")),
        }
    }
    if let Some(x) = args.and_then(|a| a.get("x")) {
        c.spec.x = match x {
            Value::Null => None,
            Value::String(s) if s.is_empty() || s == "row" || s == "row number" => None,
            Value::String(s) => Some(s.clone()),
            other => Some(other.to_string()),
        };
    }
    if let Some(y) = args.and_then(|a| a.get("y")) {
        c.spec.y = match y {
            Value::Array(a) => a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
            Value::String(s) => vec![s.clone()],
            Value::Null => Vec::new(),
            _ => c.spec.y.clone(),
        };
    }
    if let Some(s) = arg_str(args, "series") {
        c.spec.series = Some(s).filter(|s| !s.is_empty());
    }
    if let Some(a) = arg_str(args, "agg") {
        match cobalt_core::Agg::parse(&a) {
            Some(a) => c.spec.agg = a,
            None => return Err(format!("unknown aggregation {a:?} (none, sum, count, avg, min, max, count_distinct)")),
        }
    }
    if let Some(t) = args.and_then(|a| a.get("top_n")) {
        c.spec.top_n = t.as_u64().map(|n| n as usize);
    }
    if let Some(t) = args.and_then(|a| a.get("bins")) {
        c.spec.bins = t.as_u64().map(|n| n as usize);
    }
    if let Some(b) = flag("stacked") {
        c.spec.stacked = b;
    }
    if let Some(b) = flag("horizontal") {
        c.spec.horizontal = b;
    }
    if c.spec.y.is_empty() && c.spec.agg != cobalt_core::Agg::Count {
        c.spec.agg = cobalt_core::Agg::Count;
    }
    crate::results::chart::ensure_data(v, fmt);
    Ok(chart_state_json(v))
}

/// A result set's chart for the agent: the spec and a summary of the data (first 50 points).
pub fn chart_state_json(v: &crate::state::ResultSetView) -> Value {
    match &v.chart {
        None => json!({"on": false}),
        Some(c) => {
            let data = c.data.as_ref().map(|d| {
                json!({
                    "points": d.points(), "total_rows": d.total_rows, "distinct_x": d.distinct_x, "has_other": d.has_other, "error": d.error,
                    "x_kind": format!("{:?}", d.x_kind).to_lowercase(), "x_name": d.x_name,
                    "x": (0..d.points().min(50)).map(|i| d.x_label(i)).collect::<Vec<_>>(),
                    "series": d.series.iter().map(|s| json!({"name": s.name, "values": s.values.iter().take(50).map(|v| if v.is_nan() { Value::Null } else { json!(v) }).collect::<Vec<_>>(), "len": s.values.len()})).collect::<Vec<_>>(),
                    "build_ms": c.build_ms,
                })
            });
            json!({"on": true, "spec": serde_json::to_value(&c.spec).unwrap_or(Value::Null), "data": data, "rect": c.rect.map(|r| [r.min.x, r.min.y, r.max.x, r.max.y])})
        }
    }
}

pub fn arg_str(args: Option<&Value>, key: &str) -> Option<String> {
    args.and_then(|a| a.get(key)).and_then(|v| v.as_str()).map(str::to_string)
}

/// A saved Analysis Services profile by id or name.
pub fn find_tabular_profile(wb: &Workbench, key: &str) -> Option<uuid::Uuid> {
    wb.state.tabular.profiles.iter().find(|p| p.id.to_string() == key || p.name.eq_ignore_ascii_case(key)).map(|p| p.id)
}

pub fn arg_bool(args: Option<&Value>, key: &str) -> Option<bool> {
    args.and_then(|a| a.get(key)).and_then(|v| v.as_bool())
}

pub fn arg_usize(args: Option<&Value>, key: &str) -> Option<usize> {
    args.and_then(|a| a.get(key)).and_then(|v| v.as_u64()).map(|v| v as usize)
}

/// Run one verb. `Unhandled` for a name this set does not know (a front end's own verbs).
pub fn dispatch(wb: &mut Workbench, front: &mut dyn Front, verb: &str, args: Option<&Value>) -> ActionResult {
    match verb {
        "state" => ActionResult::with(&state_json(wb, front)),
        "remove_profile" => {
            let Some(key) = arg_str(args, "profile").or_else(|| arg_str(args, "name")) else { return ActionResult::BadArgs("profile is required".into()) };
            let ids: Vec<_> = wb.state.library.profiles.iter().filter(|p| p.id.to_string() == key || p.display_name().eq_ignore_ascii_case(&key)).map(|p| p.id).collect();
            if ids.is_empty() {
                return ActionResult::BadArgs(format!("no profile named {key}"));
            }
            let n = ids.len();
            with_ctx(wb, front, |s, cx| {
                for id in ids {
                    ops::delete_profile(s, cx, id);
                }
            });
            ActionResult::with(&json!({"removed": n}))
        }
        "bacpac" => {
            use crate::bacpac::{self as b, Phase};
            let action = arg_str(args, "action").unwrap_or_default();
            match action.as_str() {
                "state" => {}
                "export" | "import" => {
                    let Some(p) = arg_str(args, "profile").and_then(|k| find_profile(wb, &k)) else { return ActionResult::BadArgs("profile is required".into()) };
                    let (database, Some(path)) = (arg_str(args, "database"), arg_str(args, "path")) else { return ActionResult::BadArgs("path is required".into()) };
                    if action == "export" && database.is_none() {
                        return ActionResult::BadArgs("database is required".into());
                    }
                    with_ctx(wb, front, |s, cx| match (action.as_str(), &database) {
                        ("export", Some(d)) => b::export(s, cx, p.id, d, Some(path.into())),
                        _ => b::import(s, cx, p.id, database.as_deref(), Some(path.into())),
                    });
                }
                "start" => with_ctx(wb, front, b::start),
                "stop" => b::stop(&mut wb.state),
                "hide" => b::close(&mut wb.state),
                "show" if wb.state.bacpac.is_some() => wb.state.dialog = crate::state::Dialog::Bacpac,
                "show" => {}
                _ => return ActionResult::BadArgs("action is export, import, start, stop, hide, show, or state".into()),
            }
            ActionResult::with(&match &wb.state.bacpac {
                None => json!({"phase": "none"}),
                Some(j) => {
                    let mut v = match &j.phase {
                        Phase::Reading => json!({"phase": "reading"}),
                        Phase::Ask => json!({"phase": "ask", "tables": j.file.as_ref().map(|f| f.tables.len())}),
                        Phase::Running => json!({"phase": "running"}),
                        Phase::Stopping => json!({"phase": "stopping"}),
                        Phase::Exported(x) => json!({"phase": "done", "tables": x.tables, "rows": x.rows, "size": x.size, "left_out": x.left_out, "notes": x.notes}),
                        Phase::Imported(x) => json!({"phase": "done", "tables": x.tables, "rows": x.rows, "failed": x.failed.iter().map(|f| format!("{}: {}", f.what, f.error)).collect::<Vec<_>>(), "notes": x.notes}),
                        Phase::Failed(e) => json!({"phase": "failed", "error": e}),
                    };
                    v["database"] = json!(j.database);
                    v["progress"] = json!(j.progress().0);
                    v["seconds"] = json!(j.elapsed().as_secs_f32());
                    v
                }
            })
        }
        "dacpac" => {
            let action = arg_str(args, "action").unwrap_or_default();
            if action != "state" {
                let Some(p) = arg_str(args, "profile").and_then(|k| find_profile(wb, &k)) else { return ActionResult::BadArgs("profile is required".into()) };
                let (Some(database), Some(path)) = (arg_str(args, "database"), arg_str(args, "path")) else { return ActionResult::BadArgs("database and path are required".into()) };
                with_ctx(wb, front, |s, cx| match action.as_str() {
                    "extract" => crate::dacpac::extract(s, cx, p.id, &database, Some(path.into())),
                    _ => crate::dacpac::publish(s, cx, p.id, &database, Some(path.into())),
                });
            }
            use crate::dacpac::ExtractPhase as E;
            ActionResult::with(&match &wb.state.dialog {
                crate::state::Dialog::Extract(d) => match &d.phase {
                    E::Reading => json!({"phase": "reading"}),
                    E::Writing => json!({"phase": "writing"}),
                    E::Done(x) => json!({"phase": "done", "tables": x.tables, "modules": x.modules, "left_out": x.left_out}),
                    E::Failed(e) => json!({"phase": "failed", "error": e}),
                },
                crate::state::Dialog::Publish(d) => json!({
                    "phase": if d.error.is_some() { "failed" } else if d.plan.is_some() { "done" } else { "reading" },
                    "error": d.error, "summary": d.summary(), "unread": d.unread(), "shown": d.shown().len(),
                    "steps": d.plan.iter().flat_map(|p| p.all()).map(|s| format!("{} {} {}: {}", s.action.label(), s.kind, s.object, s.risk.label())).collect::<Vec<_>>(),
                    "kept": d.plan.as_ref().map(|p| &p.kept), "notes": d.plan.as_ref().map(|p| &p.notes), "blocked": d.plan.as_ref().and_then(|p| p.blocked.as_ref()),
                }),
                _ => json!({"phase": "closed"}),
            })
        }
        "azure_stand_in" => {
            wb.state.azure.stand_in = arg_str(args, "base").map(|b| (b, arg_str(args, "token").unwrap_or_default()));
            ActionResult::ok()
        }
        "fabric_sample" => {
            let Some(list) = args.and_then(|a| a.get("workspaces")).and_then(|w| w.as_array()) else { return ActionResult::BadArgs("workspaces: a list".into()) };
            fabric_sample(&mut wb.state.fabric, arg_str(args, "account").unwrap_or_else(|| "alex@contoso.com".into()), list);
            ActionResult::ok()
        }
        "lineage_sample" => {
            // {rows: [[From, From type, To, To type, To workspace, Found in, Note], …]}
            let Some(rows) = args.and_then(|a| a.get("rows")).and_then(|r| serde_json::from_value::<Vec<Vec<String>>>(r.clone()).ok()) else { return ActionResult::BadArgs("rows: a list of lists of text".into()) };
            let result = Ok(vec![crate::studio::table(&crate::studio::LINEAGE_COLUMNS, rows)]);
            with_ctx(wb, front, |s, cx| crate::fabric::on_event(s, cx, crate::fabric::FabricEvent::Report { title: "Lineage · sample".into(), note: "-- sample".into(), result }));
            ActionResult::ok()
        }
        "guard_profile" => {
            let Some(mut p) = arg_str(args, "profile").and_then(|k| find_profile(wb, &k)) else { return ActionResult::BadArgs("profile not found".into()) };
            p.read_only_guard = arg_bool(args, "on").unwrap_or(true);
            if let Err(e) = wb.store.upsert_profile(&p) {
                return ActionResult::Rejected(format!("save failed: {e}"));
            }
            with_ctx(wb, front, ops::load_library);
            ActionResult::ok()
        }
        "agents" => {
            if let Some(key) = arg_str(args, "allow") {
                let Some(mut p) = find_profile(wb, &key) else { return ActionResult::BadArgs("profile not found".into()) };
                p.options.agents = arg_bool(args, "on").unwrap_or(true);
                if let Err(e) = wb.store.upsert_profile(&p) {
                    return ActionResult::Rejected(format!("save failed: {e}"));
                }
                with_ctx(wb, front, ops::load_library);
            }
            let activity: Vec<Value> = wb.agents.activity().iter().map(|a| json!({"agent": a.agent, "tool": a.tool, "connection": a.connection, "what": a.what, "outcome": format!("{:?}", a.outcome)})).collect();
            ActionResult::with(&json!({"enabled": wb.settings.agents.enabled, "present": wb.agents.present(), "problem": wb.agents.problem(), "activity": activity}))
        }
        "add_profile" => {
            // engine: "sqlite" | "duckdb" | "bacpac" with a `path` makes a file connection (read_only?, create?)
            let engine = arg_str(args, "engine");
            if matches!(engine.as_deref(), Some("sqlite" | "duckdb" | "bacpac")) {
                let Some(path) = arg_str(args, "path").or_else(|| arg_str(args, "server")) else { return ActionResult::BadArgs("path is required".into()) };
                let mut p = match engine.as_deref() {
                    Some("duckdb") => ConnectionProfile::duckdb(path),
                    Some("bacpac") => ConnectionProfile::bacpac(path),
                    _ => ConnectionProfile::sqlite(path),
                };
                p.name = arg_str(args, "name");
                p.options.read_only = args.and_then(|a| a.get("read_only")).and_then(|v| v.as_bool()).unwrap_or(false);
                p.options.create_if_missing = args.and_then(|a| a.get("create")).and_then(|v| v.as_bool()).unwrap_or(false);
                if let Err(e) = wb.store.upsert_profile(&p) {
                    return ActionResult::BadArgs(format!("could not save the profile: {e}"));
                }
                with_ctx(wb, front, ops::load_library);
                return ActionResult::with(&json!({"id": p.id.to_string()}));
            }
            let Some(server) = arg_str(args, "server") else { return ActionResult::BadArgs("server is required".into()) };
            if engine.as_deref() == Some("kusto") {
                // {engine: kusto, server: a cluster on this computer, database?, name?}
                let mut p = ConnectionProfile::kusto(server, arg_str(args, "database"), AuthMethod::None);
                p.name = arg_str(args, "name");
                if let Err(e) = wb.store.upsert_profile(&p) {
                    return ActionResult::Rejected(format!("save failed: {e}"));
                }
                with_ctx(wb, front, ops::load_library);
                return ActionResult::with(&json!({"profile_id": p.id.to_string()}));
            }
            let user = arg_str(args, "user").unwrap_or_default();
            let password = arg_str(args, "password").unwrap_or_default();
            if engine.as_deref() == Some("postgres") {
                // {engine: postgres, server, port?, database?, user, password?, name?, trust_server_certificate?}
                let mut p = ConnectionProfile::postgres(server, arg_str(args, "database"), if user.is_empty() { "postgres".to_string() } else { user.clone() });
                p.port = args.and_then(|a| a.get("port")).and_then(|v| v.as_u64()).map(|v| v as u16);
                p.name = arg_str(args, "name");
                p.options.trust_server_certificate = args.and_then(|a| a.get("trust_server_certificate")).and_then(|v| v.as_bool()).unwrap_or(true);
                if !password.is_empty() {
                    let r = SecretRef::for_profile(&p.id, "password");
                    if wb.secrets.set(&r, &Secret::new(password)).is_ok() {
                        if let AuthMethod::SqlLogin { password: pw, .. } = &mut p.auth {
                            *pw = Some(r);
                        }
                    }
                }
                if let Err(e) = wb.store.upsert_profile(&p) {
                    return ActionResult::Rejected(format!("save failed: {e}"));
                }
                let id = p.id.to_string();
                with_ctx(wb, front, ops::load_library);
                return ActionResult::with(&json!({"profile_id": id}));
            }
            let auth = match arg_str(args, "auth").as_deref() {
                Some("entra") | Some("entra_interactive") => AuthMethod::EntraInteractive { tenant: arg_str(args, "tenant"), account_hint: arg_str(args, "account_hint") },
                Some("device_code") => AuthMethod::EntraDeviceCode { tenant: arg_str(args, "tenant") },
                Some("azure_cli") => AuthMethod::AzureCli { tenant: arg_str(args, "tenant") },
                Some("windows") => AuthMethod::WindowsIntegrated,
                _ => AuthMethod::SqlLogin { user: user.clone(), password: None },
            };
            let mut p = ConnectionProfile::new(server, auth);
            p.name = arg_str(args, "name");
            p.database = arg_str(args, "database");
            p.options.trust_server_certificate = args.and_then(|a| a.get("trust_server_certificate")).and_then(|v| v.as_bool()).unwrap_or(true);
            if !password.is_empty() && matches!(p.auth, AuthMethod::SqlLogin { .. }) {
                let r = SecretRef::for_profile(&p.id, "password");
                if wb.secrets.set(&r, &Secret::new(password)).is_ok() {
                    p.auth = AuthMethod::SqlLogin { user, password: Some(r) };
                }
            }
            if let Err(e) = wb.store.upsert_profile(&p) {
                return ActionResult::Rejected(format!("save failed: {e}"));
            }
            let id = p.id.to_string();
            with_ctx(wb, front, ops::load_library);
            ActionResult::with(&json!({"profile_id": id}))
        }
        "connect" => {
            let Some(key) = arg_str(args, "profile") else { return ActionResult::BadArgs("profile is required".into()) };
            let Some(p) = find_profile(wb, &key) else { return ActionResult::BadArgs("profile not found".into()) };
            let db = arg_str(args, "database");
            let idx = with_ctx(wb, front, |s, cx| ops::new_query_tab(s, cx, Some(p.id), db, None, false));
            ActionResult::with(&json!({"tab": idx}))
        }
        "spark_query" => {
            let text = arg_str(args, "text");
            let binding = match arg_str(args, "workspace") {
                None => None,
                Some(ws_arg) => {
                    let ws_id = wb.state.fabric.workspaces.get().and_then(|v| v.iter().find(|w| w.id == ws_arg || w.display_name.eq_ignore_ascii_case(&ws_arg)).map(|w| w.id.clone()));
                    let Some(ws_id) = ws_id else { return ActionResult::BadArgs("unknown workspace (load the Fabric panel first)".into()) };
                    let lh_id = match arg_str(args, "lakehouse") {
                        Some(l) => match wb.state.fabric.lakehouses(&ws_id).and_then(|v| v.into_iter().find(|(n, id)| *id == l || n.eq_ignore_ascii_case(&l)).map(|(_, id)| id)) {
                            Some(id) => Some(id),
                            None => return ActionResult::BadArgs("unknown lakehouse (workspace items not loaded?)".into()),
                        },
                        None => None,
                    };
                    Some(crate::state::NotebookFabric { workspace_id: ws_id, lakehouse_id: lh_id, write_mode: arg_str(args, "write_mode").unwrap_or_else(|| "sandbox".into()), preload: false })
                }
            };
            let idx = with_ctx(wb, front, |s, cx| crate::sparkq::new_tab(s, cx, binding, None, text));
            ActionResult::with(&json!({"tab": idx, "title": wb.state.tabs[idx].title}))
        }
        "explore" => {
            use cobalt_core::explore::{FieldRef, FilterOp, FilterSpec, SortBy, SortSpec};
            let action = arg_str(args, "action").unwrap_or_else(|| "state".into());
            let parse_field = |s: &str| -> Option<FieldRef> {
                let s = s.trim();
                if let Some(m) = s.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
                    return Some(FieldRef::Measure { name: m.to_string() });
                }
                let (t, c) = s.split_once('[')?;
                Some(FieldRef::Column { table: t.trim_matches('\'').to_string(), column: c.trim_end_matches(']').to_string() })
            };
            if action == "new" {
                // {action: new, profile: <SQL profile>, table: "schema.name", database?} → the builder over a table on that connection
                if let (Some(p), Some(table)) = (arg_str(args, "profile").and_then(|p| find_profile(wb, &p)), arg_str(args, "table")) {
                    let (schema, name) = match table.split_once('.') {
                        Some((s, n)) => (s.to_string(), n.to_string()),
                        // a file database's tables have no schema (SQLite) or sit in main (DuckDB)
                        None => (p.engine.default_schema().to_string(), table.clone()),
                    };
                    let database = arg_str(args, "database").or_else(|| p.database.clone()).unwrap_or_else(|| "master".into());
                    let pid = p.id;
                    let i = with_ctx(wb, front, |s, cx| crate::exploreq::new_sql_tab(s, cx, pid, database, schema, name));
                    return ActionResult::with(&json!({"tab": i}));
                }
                if let Some(table) = arg_str(args, "table") {
                    let r = with_ctx(wb, front, |s, cx| crate::exploreq::new_local_tab(s, cx, &table, None));
                    return match r {
                        Ok(i) => ActionResult::with(&json!({"tab": i, "title": wb.state.tabs[i].title})),
                        Err(e) => ActionResult::BadArgs(e),
                    };
                }
                if let Some(pid) = arg_str(args, "profile").and_then(|p| find_tabular_profile(wb, &p)) {
                    let Some(model) = arg_str(args, "model") else { return ActionResult::BadArgs("model is required".into()) };
                    let idx = with_ctx(wb, front, |s, cx| crate::tabular_root::explore_tab(s, cx, pid, &model));
                    return match idx {
                        Some(i) => ActionResult::with(&json!({"tab": i, "title": wb.state.tabs[i].title})),
                        None => ActionResult::BadArgs("unknown profile".into()),
                    };
                }
                let Some(ws_arg) = arg_str(args, "workspace") else { return ActionResult::BadArgs("workspace is required".into()) };
                let Some(ws_id) = wb.state.fabric.workspaces.get().and_then(|v| v.iter().find(|w| w.id == ws_arg || w.display_name.eq_ignore_ascii_case(&ws_arg)).map(|w| w.id.clone())) else {
                    return ActionResult::BadArgs("unknown workspace (load the Fabric panel first)".into());
                };
                let Some(m_arg) = arg_str(args, "model") else { return ActionResult::BadArgs("model is required".into()) };
                let item = wb.state.fabric.semantic_models.get(&ws_id).and_then(|l| l.get()).and_then(|v| v.iter().find(|i| i.id == m_arg || i.display_name.eq_ignore_ascii_case(&m_arg)).cloned());
                let Some(item) = item else { return ActionResult::BadArgs("unknown semantic model (expand the workspace first)".into()) };
                let target = wb.state.fabric.model_target(&item);
                let idx = with_ctx(wb, front, |s, cx| crate::exploreq::new_tab(s, cx, target, None, None));
                return ActionResult::with(&json!({"tab": idx, "title": wb.state.tabs[idx].title}));
            }
            if action == "open" {
                let Some(path) = arg_str(args, "path") else { return ActionResult::BadArgs("path is required".into()) };
                let idx = with_ctx(wb, front, |s, cx| crate::exploreq::open_path(s, cx, std::path::Path::new(&path)));
                return match idx {
                    Some(i) => ActionResult::with(&json!({"tab": i, "title": wb.state.tabs[i].title})),
                    None => ActionResult::BadArgs("could not open the file".into()),
                };
            }
            let Some(idx) = wb.state.active_tab.filter(|&i| wb.state.tabs.get(i).map(|t| t.is_explore()).unwrap_or(false)) else {
                return ActionResult::BadArgs("the active tab is not an Explore tab".into());
            };
            match action.as_str() {
                "state" => {}
                "add" => {
                    let Some(field) = arg_str(args, "field").and_then(|s| parse_field(&s)) else { return ActionResult::BadArgs("field is required: Table[Column] or [Measure]".into()) };
                    let well = match arg_str(args, "well").as_deref().unwrap_or("rows") {
                        "columns" => crate::exploreq::Well::Columns,
                        "values" => crate::exploreq::Well::Values,
                        "filters" => crate::exploreq::Well::Filters,
                        _ => crate::exploreq::Well::Rows,
                    };
                    with_ctx(wb, front, |s, cx| crate::exploreq::add_field(s, cx, idx, field, well));
                }
                // drop: what a drag-and-drop does — `field` lands in `well` before `before` (a field of that well), out of `from`
                "drop" => {
                    let Some(field) = arg_str(args, "field").and_then(|s| parse_field(&s)) else { return ActionResult::BadArgs("field is required: Table[Column] or [Measure]".into()) };
                    let well_of = |s: Option<String>| -> Option<crate::exploreq::Well> {
                        match s.as_deref()? {
                            "rows" => Some(crate::exploreq::Well::Rows),
                            "columns" => Some(crate::exploreq::Well::Columns),
                            "values" => Some(crate::exploreq::Well::Values),
                            "filters" => Some(crate::exploreq::Well::Filters),
                            _ => None,
                        }
                    };
                    let to = well_of(arg_str(args, "well")).unwrap_or(crate::exploreq::Well::Rows);
                    let from = well_of(arg_str(args, "from"));
                    let before = arg_str(args, "before").and_then(|s| parse_field(&s));
                    with_ctx(wb, front, |s, cx| crate::exploreq::drop_field(s, cx, idx, field, from, to, before));
                }
                "remove" => {
                    let Some(field) = arg_str(args, "field").and_then(|s| parse_field(&s)) else { return ActionResult::BadArgs("field is required".into()) };
                    with_ctx(wb, front, |s, cx| crate::exploreq::remove_field(s, cx, idx, &field));
                }
                "agg" => {
                    let i = arg_usize(args, "index").unwrap_or(0);
                    let Some(agg) = arg_str(args, "agg").and_then(|a| cobalt_core::chart::Agg::parse(&a)) else { return ActionResult::BadArgs("agg is required (sum|count|avg|min|max|count_distinct)".into()) };
                    with_ctx(wb, front, |s, cx| crate::exploreq::set_agg(s, cx, idx, i, agg));
                }
                // {action: format, index, format: auto|number[n]|currency[n]|percent[n]|compact}
                "format" => {
                    let i = arg_usize(args, "index").unwrap_or(0);
                    let f = arg_str(args, "format").unwrap_or_else(|| "auto".into());
                    let format = if f == "auto" { None } else { Some(cobalt_core::NumberFormat::parse(&f).ok_or(()).map_err(|_| ()).unwrap_or(cobalt_core::NumberFormat::Number { decimals: 2 })) };
                    crate::exploreq::set_format(&mut wb.state, idx, i, format);
                    wb.host.request_repaint();
                }
                "sort" => {
                    let desc = arg_bool(args, "desc").unwrap_or(true);
                    let by = match (arg_str(args, "field"), arg_usize(args, "index")) {
                        (Some(f), _) => parse_field(&f).map(|field| SortBy::Field { field }),
                        (None, Some(i)) => Some(SortBy::Value { index: i }),
                        _ => None,
                    };
                    with_ctx(wb, front, |s, cx| crate::exploreq::set_sort(s, cx, idx, by.map(|by| SortSpec { by, desc })));
                }
                "top_n" => {
                    let n = args.and_then(|a| a.get("n")).and_then(|v| v.as_u64());
                    with_ctx(wb, front, |s, cx| crate::exploreq::set_top_n(s, cx, idx, n));
                }
                "subtotals" => {
                    let on = arg_bool(args, "on").unwrap_or(true);
                    with_ctx(wb, front, |s, cx| crate::exploreq::set_subtotals(s, cx, idx, on));
                }
                // distinct: {field} → load the column's distinct values (the filter picker's list), read back in state.explore.distinct
                "distinct" => {
                    let Some(FieldRef::Column { table, column }) = arg_str(args, "field").and_then(|s| parse_field(&s)) else { return ActionResult::BadArgs("field is required: Table[Column]".into()) };
                    with_ctx(wb, front, |s, cx| crate::exploreq::load_distinct(s, cx, idx, &table, &column));
                    return ActionResult::ok();
                }
                "filter" => {
                    let Some(FieldRef::Column { table, column }) = arg_str(args, "field").and_then(|s| parse_field(&s)) else { return ActionResult::BadArgs("field is required: Table[Column]".into()) };
                    let values: Vec<String> = args.and_then(|a| a.get("values")).and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string).or_else(|| x.as_f64().map(|n| n.to_string()))).collect()).unwrap_or_default();
                    let op = match arg_str(args, "op").as_deref().unwrap_or("in") {
                        "not_in" => FilterOp::NotIn { values },
                        "between" => FilterOp::Between { lo: arg_str(args, "lo"), hi: arg_str(args, "hi") },
                        "contains" => FilterOp::Contains { text: arg_str(args, "text").unwrap_or_default() },
                        "starts_with" => FilterOp::StartsWith { text: arg_str(args, "text").unwrap_or_default() },
                        "is_blank" => FilterOp::IsBlank,
                        "not_blank" => FilterOp::NotBlank,
                        "last_days" => FilterOp::RelativeDate { unit: cobalt_core::explore::DateUnit::Days, last: args.and_then(|a| a.get("n")).and_then(|v| v.as_u64()).unwrap_or(30) as u32 },
                        _ => FilterOp::In { values },
                    };
                    if let Some(ex) = wb.state.tabs[idx].explore.as_deref_mut() {
                        ex.spec.filters.retain(|f| !(f.table == table && f.column == column));
                        ex.spec.filters.push(FilterSpec { table, column, op });
                    }
                    with_ctx(wb, front, |s, cx| crate::exploreq::changed(s, cx, idx));
                }
                "remove_filter" => {
                    let i = arg_usize(args, "index").unwrap_or(0);
                    with_ctx(wb, front, |s, cx| crate::exploreq::remove_filter(s, cx, idx, i));
                }
                "run" => with_ctx(wb, front, |s, cx| crate::exploreq::run(s, cx, idx)),
                "dax" => {
                    with_ctx(wb, front, |s, _| crate::exploreq::regenerate(s, idx));
                }
                "matrix" => {
                    if let Some(ex) = wb.state.tabs[idx].explore.as_deref_mut() {
                        ex.matrix = arg_bool(args, "on").unwrap_or(true);
                    }
                }
                "save" => {
                    if let Some(path) = arg_str(args, "path") {
                        wb.state.tabs[idx].file_path = Some(std::path::PathBuf::from(path));
                    }
                    let ok = with_ctx(wb, front, |s, cx| crate::exploreq::save(s, cx, idx, false));
                    if !ok {
                        return ActionResult::BadArgs("save failed".into());
                    }
                }
                other => return ActionResult::BadArgs(format!("unknown explore action {other}")),
            }
            let t = &wb.state.tabs[idx];
            let e = t.explore.as_deref();
            ActionResult::with(&json!({"tab": idx, "title": t.title, "summary": e.map(|e| crate::exploreq::describe(&e.spec)), "dax": e.and_then(|e| e.dax.as_ref().map(|q| q.text.clone())), "dax_error": e.and_then(|e| e.dax_error.clone()), "run": t.run.as_ref().map(|r| format!("{:?}", r.state).to_lowercase()), "file_path": t.file_path.as_ref().map(|p| p.to_string_lossy().to_string())}))
        }
        "dax_query" | "model" => {
            if let Some(pid) = arg_str(args, "profile").and_then(|p| find_tabular_profile(wb, &p)) {
                let Some(model) = arg_str(args, "model") else { return ActionResult::BadArgs("model is required".into()) };
                if verb == "dax_query" {
                    let text = arg_str(args, "text");
                    let run = arg_bool(args, "run").unwrap_or(false);
                    let idx = with_ctx(wb, front, |s, cx| {
                        let i = crate::tabular_root::query_tab(s, cx, pid, &model);
                        if let (Some(i), Some(t)) = (i, text) {
                            s.tabs[i].text = t;
                            s.tabs[i].mark_saved();
                        }
                        if let (Some(i), true) = (i, run) {
                            ops::run(s, cx, i, crate::state::RunMode::All);
                        }
                        i
                    });
                    return match idx {
                        Some(i) => ActionResult::with(&json!({"tab": i, "title": wb.state.tabs[i].title})),
                        None => ActionResult::BadArgs("unknown profile".into()),
                    };
                }
                let Some(target) = wb.state.tabular.profile(pid).map(|p| p.target_for(&model)) else { return ActionResult::BadArgs("unknown profile".into()) };
                match arg_str(args, "action").as_deref().unwrap_or("tree") {
                    "refresh" => {
                        with_ctx(wb, front, |s, cx| crate::tabularq::load_catalog(s, cx, &target, true));
                        return ActionResult::ok();
                    }
                    _ => {
                        with_ctx(wb, front, |s, cx| crate::tabularq::ensure_catalog(s, cx, &target));
                        return match wb.state.model_catalogs.get(&target.key()) {
                            Some(crate::state::Loadable::Loaded(c)) => ActionResult::with(&json!({"status": "loaded", "key": target.key(), "catalog": c.as_ref()})),
                            Some(crate::state::Loadable::Failed(e)) => ActionResult::with(&json!({"status": "failed", "error": e})),
                            _ => ActionResult::with(&json!({"status": "loading"})),
                        };
                    }
                }
            }
            let Some(ws_arg) = arg_str(args, "workspace") else { return ActionResult::BadArgs("workspace is required".into()) };
            let Some(ws_id) = wb.state.fabric.workspaces.get().and_then(|v| v.iter().find(|w| w.id == ws_arg || w.display_name.eq_ignore_ascii_case(&ws_arg)).map(|w| w.id.clone())) else {
                return ActionResult::BadArgs("unknown workspace (load the Fabric panel first)".into());
            };
            let Some(m_arg) = arg_str(args, "model") else { return ActionResult::BadArgs("model is required".into()) };
            let item = wb.state.fabric.semantic_models.get(&ws_id).and_then(|l| l.get()).and_then(|v| v.iter().find(|i| i.id == m_arg || i.display_name.eq_ignore_ascii_case(&m_arg)).cloned());
            let Some(item) = item else { return ActionResult::BadArgs("unknown semantic model (expand the workspace first)".into()) };
            let target = wb.state.fabric.model_target(&item);
            if verb == "dax_query" {
                let text = arg_str(args, "text");
                let run = arg_bool(args, "run").unwrap_or(false);
                let idx = with_ctx(wb, front, |s, cx| {
                    let i = crate::tabularq::new_tab(s, cx, target, text);
                    if run {
                        ops::run(s, cx, i, crate::state::RunMode::All);
                    }
                    i
                });
                return ActionResult::with(&json!({"tab": idx, "title": wb.state.tabs[idx].title}));
            }
            match arg_str(args, "action").as_deref().unwrap_or("tree") {
                "refresh" => {
                    with_ctx(wb, front, |s, cx| crate::tabularq::load_catalog(s, cx, &target, true));
                    ActionResult::ok()
                }
                "functions" => {
                    let f = wb.state.dax_functions.get(&target.key()).map(|f| f.iter().map(|x| json!({"name": x.name, "parameters": x.parameters})).collect::<Vec<_>>()).unwrap_or_default();
                    ActionResult::with(&json!({"count": f.len(), "functions": f}))
                }
                _ => {
                    with_ctx(wb, front, |s, cx| crate::tabularq::ensure_catalog(s, cx, &target));
                    match wb.state.model_catalogs.get(&target.key()) {
                        Some(crate::state::Loadable::Loaded(c)) => ActionResult::with(&json!({"status": "loaded", "key": target.key(), "catalog": c.as_ref()})),
                        Some(crate::state::Loadable::Failed(e)) => ActionResult::with(&json!({"status": "failed", "error": e})),
                        _ => ActionResult::with(&json!({"status": "loading"})),
                    }
                }
            }
        }
        "tabular_profile" => {
            use cobalt_core::tabular::{TabularAuthKind, TabularProfile, TabularTarget};
            let action = arg_str(args, "action").unwrap_or_else(|| "list".into());
            match action.as_str() {
                "list" => {
                    with_ctx(wb, front, crate::tabular_root::ensure_loaded);
                    let list: Vec<Value> = wb.state.tabular.profiles.iter().map(|p| json!({"id": p.id.to_string(), "name": p.name, "kind": p.kind_label(), "target": p.target, "auth": p.auth, "catalogs": wb.state.tabular.catalogs.get(&p.id).map(|l| match l { crate::state::Loadable::Loaded(c) => json!(c), crate::state::Loadable::Loading => json!("loading"), crate::state::Loadable::Failed(e) => json!({"error": e}), _ => Value::Null })})).collect();
                    ActionResult::with(&json!({"profiles": list}))
                }
                "add" => {
                    let name = arg_str(args, "name").unwrap_or_else(|| "Analysis Services".into());
                    let model = arg_str(args, "model").unwrap_or_default();
                    let target = match arg_str(args, "kind").as_deref().unwrap_or("asazure") {
                        "http" => TabularTarget::Http { url: arg_str(args, "url").unwrap_or_default(), model },
                        "powerbi" => TabularTarget::PowerBi { workspace_id: arg_str(args, "workspace_id").unwrap_or_default(), workspace_name: arg_str(args, "workspace").unwrap_or_default(), dataset_id: String::new(), model_name: model },
                        _ => TabularTarget::AzureAs { region: arg_str(args, "region").unwrap_or_else(|| "westus".into()), server: arg_str(args, "server").unwrap_or_default(), model },
                    };
                    let auth = match arg_str(args, "auth").as_deref().unwrap_or("entra") {
                        "basic" => TabularAuthKind::Basic { user: arg_str(args, "user").unwrap_or_default() },
                        "anonymous" => TabularAuthKind::Anonymous,
                        _ => TabularAuthKind::Entra,
                    };
                    let profile = TabularProfile::new(name, target, auth);
                    let id = profile.id;
                    let pw = arg_str(args, "password");
                    with_ctx(wb, front, |s, cx| crate::tabular_root::save_profile(s, cx, profile, pw));
                    ActionResult::with(&json!({"id": id.to_string()}))
                }
                "remove" => {
                    let Some(pid) = arg_str(args, "id").or_else(|| arg_str(args, "name")).and_then(|p| find_tabular_profile(wb, &p)) else { return ActionResult::BadArgs("unknown profile".into()) };
                    with_ctx(wb, front, |s, cx| crate::tabular_root::remove_profile(s, cx, pid));
                    ActionResult::ok()
                }
                "catalogs" => {
                    let Some(pid) = arg_str(args, "id").or_else(|| arg_str(args, "name")).and_then(|p| find_tabular_profile(wb, &p)) else { return ActionResult::BadArgs("unknown profile".into()) };
                    wb.state.tabular.expanded = true;
                    wb.state.tabular.expanded_profiles.insert(pid);
                    let force = arg_bool(args, "refresh").unwrap_or(false);
                    with_ctx(wb, front, |s, cx| crate::tabular_root::load_catalogs(s, cx, pid, force));
                    match wb.state.tabular.catalogs.get(&pid) {
                        Some(crate::state::Loadable::Loaded(c)) => ActionResult::with(&json!({"status": "loaded", "catalogs": c})),
                        Some(crate::state::Loadable::Failed(e)) => ActionResult::with(&json!({"status": "failed", "error": e})),
                        _ => ActionResult::with(&json!({"status": "loading"})),
                    }
                }
                "test" => {
                    let Some(pid) = arg_str(args, "id").or_else(|| arg_str(args, "name")).and_then(|p| find_tabular_profile(wb, &p)) else { return ActionResult::BadArgs("unknown profile".into()) };
                    let Some(profile) = wb.state.tabular.profile(pid).cloned() else { return ActionResult::BadArgs("unknown profile".into()) };
                    wb.state.dialog = crate::state::Dialog::TabularProfile { draft: Box::new(profile.clone()), password: String::new(), editing: true, test: None };
                    with_ctx(wb, front, |s, cx| crate::tabular_root::test_profile(s, cx, profile, None));
                    ActionResult::with(&json!({"status": "testing", "note": "read the dialog's outcome with `state` (dialog) or `tabular_profile list`"}))
                }
                other => ActionResult::BadArgs(format!("unknown tabular_profile action {other}")),
            }
        }
        "open_query" => {
            let text = arg_str(args, "text").unwrap_or_default();
            let profile = arg_str(args, "connect").and_then(|k| find_profile(wb, &k));
            let db = arg_str(args, "database");
            let idx = with_ctx(wb, front, |s, cx| {
                let i = ops::new_query_tab(s, cx, profile.as_ref().map(|p| p.id), db, Some(("Agent query".into(), text)), false);
                s.tabs[i].custom_title = false;
                s.tabs[i].title = format!("SQLQuery_{}", s.tabs[i].untitled_index);
                i
            });
            ActionResult::with(&json!({"tab": idx}))
        }
        "set_query" => {
            let text = arg_str(args, "text").unwrap_or_default();
            match wb.state.active_mut() {
                Some(t) => {
                    t.editor.pending_edit = Some(crate::state::PendingEdit::SetText { text, cursor: 0 });
                    ActionResult::ok()
                }
                None => ActionResult::BadArgs("no active tab".into()),
            }
        }
        // tab {action: move|split|activate, tab?: index (default the active tab), group?, index?, side?: left|right|up|down}
        "tab" => {
            let Some(action) = arg_str(args, "action") else { return ActionResult::BadArgs("action is required".into()) };
            let i = arg_usize(args, "tab").or(wb.state.active_tab);
            let Some(i) = i.filter(|i| *i < wb.state.tabs.len()) else { return ActionResult::BadArgs("no such tab".into()) };
            let id = wb.state.tabs[i].id;
            match action.as_str() {
                "activate" => {
                    wb.state.active_tab = Some(i);
                    crate::layout::sync_layout(&mut wb.state, false);
                }
                "move" => {
                    let Some(g) = arg_usize(args, "group") else { return ActionResult::BadArgs("group is required".into()) };
                    let group = crate::layout::GroupId(g as u32);
                    if wb.state.layout.group(group).is_none() {
                        return ActionResult::BadArgs("no such group".into());
                    }
                    let index = arg_usize(args, "index").unwrap_or(usize::MAX);
                    ops::move_tab(&mut wb.state, id, crate::layout::Target::Strip { group, index });
                }
                "results_side" => {
                    let on = args.and_then(|a| a.get("on")).and_then(|v| v.as_bool()).unwrap_or(true);
                    wb.state.tabs[i].results_side = Some(on);
                }
                "split" => {
                    let Some(side) = arg_str(args, "side").and_then(|s| crate::layout::Side::parse(&s)) else { return ActionResult::BadArgs("side is required: left|right|up|down".into()) };
                    let Some(gid) = wb.state.layout.group_of(id) else { return ActionResult::BadArgs("the tab is in no group".into()) };
                    ops::move_tab(&mut wb.state, id, crate::layout::Target::Split { group: gid, side });
                }
                _ => return ActionResult::BadArgs("unknown action".into()),
            }
            wb.host.request_repaint();
            ActionResult::with(&layout_json(&wb.state))
        }
        // group {action: focus|close|maximize|equalize|list, group?: id (default the active group)}
        "group" => {
            let Some(action) = arg_str(args, "action") else { return ActionResult::BadArgs("action is required".into()) };
            let gid = arg_usize(args, "group").map(|g| crate::layout::GroupId(g as u32)).unwrap_or(wb.state.layout.active_group());
            if wb.state.layout.group(gid).is_none() {
                return ActionResult::BadArgs("no such group".into());
            }
            match action.as_str() {
                "list" => {}
                "focus" => {
                    wb.state.layout.set_active_group(gid);
                    wb.state.active_tab = wb.state.layout.active_tab().and_then(|id| wb.state.tab_index(id));
                }
                "close" => with_ctx(wb, front, |s, cx| ops::close_group(s, cx, gid)),
                "maximize" => wb.state.layout.toggle_maximize(gid),
                "equalize" => wb.state.layout.equalize(),
                _ => return ActionResult::BadArgs("unknown action".into()),
            }
            wb.host.request_repaint();
            ActionResult::with(&layout_json(&wb.state))
        }
        "activate_tab" => {
            let i = arg_usize(args, "tab").unwrap_or(0);
            if i < wb.state.tabs.len() {
                wb.state.active_tab = Some(i);
                ActionResult::ok()
            } else {
                ActionResult::BadArgs("no such tab".into())
            }
        }
        "run" => {
            let mode = match arg_str(args, "mode").as_deref() {
                Some("current") => RunMode::Current,
                Some("selection") => RunMode::Selection,
                Some("estimated_plan") | Some("plan") => RunMode::EstimatedPlan,
                _ => RunMode::All,
            };
            let Some(i) = wb.state.active_tab else { return ActionResult::BadArgs("no active tab".into()) };
            if let Some(on) = args.and_then(|a| a.get("actual_plan")).and_then(|v| v.as_bool()) {
                wb.state.tabs[i].actual_plan = on;
            }
            if let Some(on) = arg_bool(args, "statistics") {
                wb.state.tabs[i].exec.statistics_io = on;
                wb.state.tabs[i].exec.statistics_time = on;
            }
            with_ctx(wb, front, |s, cx| ops::run(s, cx, i, mode));
            ActionResult::ok()
        }
        "cancel" => {
            if let Some(i) = wb.state.active_tab {
                with_ctx(wb, front, |s, cx| ops::cancel(s, cx, i));
            }
            ActionResult::ok()
        }
        "break_connection" => {
            // the active tab's session treats its connection as dead at the next command
            if let Some(i) = wb.state.active_tab {
                let tab = wb.state.tabs[i].id;
                with_ctx(wb, front, |_, cx| cx.session.send(crate::session::Command::SimulateLost { tab }));
            }
            ActionResult::ok()
        }
        "fetch_more" => {
            if let Some(i) = wb.state.active_tab {
                let rows = args.and_then(|a| a.get("rows")).and_then(|v| v.as_u64());
                with_ctx(wb, front, |s, cx| ops::fetch_more(s, cx, i, rows));
            }
            ActionResult::ok()
        }
        "results" => {
            let Some(t) = wb.state.active() else { return ActionResult::BadArgs("no active tab".into()) };
            let Some(r) = &t.run else { return ActionResult::BadArgs("no run".into()) };
            let set = arg_usize(args, "set").unwrap_or(0);
            let data_sets: Vec<&crate::state::ResultSetView> = r.result_sets.iter().filter(|s| !s.is_plan).collect();
            let Some(v) = data_sets.get(set) else { return ActionResult::BadArgs("no such result set".into()) };
            let offset = arg_usize(args, "offset").unwrap_or(0);
            let limit = arg_usize(args, "limit").unwrap_or(50).min(5000);
            let rs = &v.rs;
            let rows: Vec<Value> = (offset..(offset + limit).min(rs.visible_count())).map(|row| Value::Array((0..rs.column_count()).map(|c| rs.cell_value(row, c).to_json()).collect())).collect();
            ActionResult::with(&json!({
                "columns": rs.columns.iter().map(|c| json!({"name": c.name, "type": c.sql_type.to_string()})).collect::<Vec<_>>(),
                "rows": rows,
                "total_rows": rs.row_count(),
                "visible_rows": rs.visible_count(),
                "state": rs.state(),
            }))
        }
        "statistics" => {
            // the SET STATISTICS IO/TIME table of the active tab's run; {show: bool} switches the Messages tab to it
            let Some(t) = wb.state.active_mut() else { return ActionResult::BadArgs("no active tab".into()) };
            let Some(r) = t.run.as_mut() else { return ActionResult::BadArgs("no run".into()) };
            if let Some(b) = arg_bool(args, "show") {
                r.show_stats = b;
                t.results_tab = crate::state::ResultsTab::Messages;
            }
            let r = t.run.as_ref().expect("run");
            let st = cobalt_plan::parse_statistics(r.messages.iter().filter(|m| !m.is_error).map(|m| m.text.as_str()));
            wb.host.request_repaint();
            ActionResult::with(&json!({"statistics": st, "by_table": st.by_table(), "show": r.show_stats}))
        }
        "messages" => {
            let Some(t) = wb.state.active() else { return ActionResult::BadArgs("no active tab".into()) };
            let msgs: Vec<Value> = t.run.as_ref().map(|r| r.messages.iter().map(|m| json!({"text": m.text, "error": m.is_error, "line": m.line})).collect()).unwrap_or_default();
            ActionResult::with(&json!(msgs))
        }
        "plan" => {
            let Some(t) = wb.state.active() else { return ActionResult::BadArgs("no active tab".into()) };
            let Some(r) = &t.run else { return ActionResult::BadArgs("no run".into()) };
            let plans: Vec<Value> = r
                .plans
                .iter()
                .map(|p| match p.parsed.as_ref().map(|p| Ok((**p).clone())).unwrap_or_else(|| cobalt_plan::parse(&p.xml)) {
                    Ok(plan) => cobalt_plan::plan_to_json(&plan),
                    Err(e) => json!({"error": e.to_string()}),
                })
                .collect();
            ActionResult::with(&json!(plans))
        }
        "export" | "run_to_export" | "import_to" => {
            let run_to_file = verb == "run_to_export";
            // import_to: the open Import dialog's file goes to the target instead of a table
            let importing = verb == "import_to";
            let Some(i) = wb.state.active_tab else { return ActionResult::BadArgs("no active tab".into()) };
            if importing && !matches!(wb.state.dialog, crate::state::Dialog::Import(_)) {
                return ActionResult::BadArgs("open the Import dialog first (import {path, destination: \"file\"})".into());
            }
            let format = arg_str(args, "format").unwrap_or_else(|| "csv".into());
            // OneLake: {lakehouse: <name or id>, name: <table or file name>} instead of path
            let lakehouse = arg_str(args, "lakehouse");
            let onelake_name = arg_str(args, "name").unwrap_or_default();
            let path = match (arg_str(args, "path"), &lakehouse) {
                (Some(p), _) => p,
                (None, Some(_)) => String::new(),
                (None, None) => return ActionResult::BadArgs("path (or lakehouse + name) is required".into()),
            };
            let lakehouse_id = lakehouse.as_ref().map(|n| {
                wb.state.fabric.items.values().filter_map(|l| l.get()).flatten().find(|i| matches!(i.kind, cobalt_fabric::SqlItemKind::Lakehouse) && (i.display_name.eq_ignore_ascii_case(n) || i.id == *n)).map(|i| i.id.clone())
            });
            if let Some(None) = lakehouse_id {
                return ActionResult::BadArgs("no such lakehouse (expand its workspace in the Fabric panel first)".into());
            }
            let set = arg_usize(args, "set").unwrap_or(0);
            let fi = ops::FORMAT_LABELS.iter().position(|(_, e)| *e == format).unwrap_or(0);
            with_ctx(wb, front, |s, cx| {
                if importing {
                    ops::open_import_export(s, cx);
                } else {
                    ops::open_export_dialog(s, cx, i, set, false);
                }
                if let crate::state::Dialog::Export(d) = &mut s.dialog {
                    d.format_index = fi;
                    if !path.is_empty() {
                        d.path = path;
                    }
                    if let Some(Some(id)) = lakehouse_id {
                        d.destination = 1;
                        d.onelake_item = Some(id);
                        d.onelake_name = onelake_name;
                        d.onelake_schema = arg_str(args, "schema").unwrap_or_default();
                    }
                    if let Some(m) = arg_str(args, "delta_mode") {
                        d.delta_mode = match m.as_str() {
                            "overwrite" => 1,
                            "append" => 2,
                            _ => 0,
                        };
                    }
                    if let Some(t) = arg_str(args, "table") {
                        d.sqlite_table = t;
                    }
                    if let Some(m) = arg_str(args, "mode") {
                        d.sqlite_mode = match m.as_str() {
                            "replace" => 1,
                            "append" => 2,
                            _ => 0,
                        };
                    }
                    if run_to_file {
                        d.run_mode = Some(RunMode::All);
                    }
                }
                if importing {
                    ops::start_import_export(s, cx);
                } else if run_to_file {
                    ops::start_run_export(s, cx);
                } else {
                    ops::start_export(s, cx);
                }
            });
            ActionResult::ok()
        }
        "copy" => {
            let Some(i) = wb.state.active_tab else { return ActionResult::BadArgs("no active tab".into()) };
            let kind = match arg_str(args, "kind").as_deref() {
                Some("headers") => crate::copy::CopyKind::TsvWithHeaders,
                Some("markdown") => crate::copy::CopyKind::Markdown,
                Some("json") => crate::copy::CopyKind::Json,
                Some("csv") => crate::copy::CopyKind::Csv,
                Some("insert") => crate::copy::CopyKind::Insert,
                Some("in_list") => crate::copy::CopyKind::InList,
                _ => crate::copy::CopyKind::Tsv,
            };
            with_ctx(wb, front, |s, cx| ops::copy_cells(s, cx, i, 0, kind));
            ActionResult::ok()
        }
        "close_tab" => {
            if let Some(i) = wb.state.active_tab {
                with_ctx(wb, front, |s, cx| ops::close_tab(s, cx, i, true));
            }
            ActionResult::ok()
        }
        "command" => {
            let Some(id) = arg_str(args, "id") else { return ActionResult::BadArgs("id is required".into()) };
            let Some(c) = COMMANDS.iter().find(|c| c.id == id).map(|c| c.cmd) else { return ActionResult::BadArgs("unknown command id".into()) };
            front.run_command(wb, c);
            ActionResult::ok()
        }
        "select_cell" => {
            let row = arg_usize(args, "row").unwrap_or(0);
            let col = arg_usize(args, "col").unwrap_or(0);
            let set = arg_usize(args, "set").unwrap_or(0);
            wb.state.focus = crate::state::Focus::Results;
            let Some(t) = wb.state.active_mut() else { return ActionResult::BadArgs("no active tab".into()) };
            let Some(r) = t.run.as_mut() else { return ActionResult::BadArgs("no run".into()) };
            if r.result_sets.iter().filter(|s| !s.is_plan).count() <= set {
                return ActionResult::BadArgs("no such result set".into());
            }
            for s in r.result_sets.iter_mut() {
                s.grid.focused = false;
            }
            let run_id = r.id;
            let tab_id = t.id;
            let v = r.result_sets.iter_mut().filter(|s| !s.is_plan).nth(set).unwrap();
            v.grid.focused = true;
            // like a click: the grid takes the keyboard focus away from the editor
            let set_index = r.result_sets.iter().position(|s| s.grid.focused).unwrap_or(set);
            front.focus_grid(tab_id, run_id, set_index);
            let v = r.result_sets.iter_mut().filter(|s| !s.is_plan).nth(set).unwrap();
            v.grid.anchor = Some((row, col));
            // optional row2/col2 select a rectangle
            let row2 = arg_usize(args, "row2").unwrap_or(row);
            let col2 = arg_usize(args, "col2").unwrap_or(col);
            v.grid.selection = crate::state::Selection::Cells { r0: row.min(row2), c0: col.min(col2), r1: row.max(row2), c1: col.max(col2) };
            v.grid.scroll_to = Some((row, col));
            ActionResult::ok()
        }
        // open_database {path, create?} → a file connection (saved) and a query tab on it
        "open_database" => {
            let Some(path) = arg_str(args, "path") else { return ActionResult::BadArgs("path is required".into()) };
            let create = args.and_then(|a| a.get("create")).and_then(|v| v.as_bool()).unwrap_or(false);
            // engine: "sqlite" (default) | "duckdb" for a new file; an existing file is told by its header
            let engine = match arg_str(args, "engine").as_deref() {
                Some("duckdb") => Some(cobalt_core::EngineFamily::DuckDb),
                _ => Some(cobalt_core::EngineFamily::Sqlite),
            };
            let idx = with_ctx(wb, front, |s, cx| ops::open_file_database(s, cx, std::path::Path::new(&path), create, engine));
            match idx {
                Some(i) => ActionResult::with(&json!({"tab": i})),
                None => ActionResult::BadArgs("could not open the database".into()),
            }
        }
        "open_path" => {
            let Some(path) = arg_str(args, "path") else { return ActionResult::BadArgs("path is required".into()) };
            let preview = args.and_then(|a| a.get("preview")).and_then(|v| v.as_bool()).unwrap_or(false);
            with_ctx(wb, front, |s, cx| ops::open_file_as(s, cx, std::path::PathBuf::from(path), preview));
            ActionResult::with(&json!({"tab": wb.state.active_tab}))
        }
        // diff: a Diff tab over two local tables — {a, b, keys?: [..], compare?: [..]} (keys guessed when absent)
        "diff" => {
            let (Some(a), Some(b)) = (arg_str(args, "a"), arg_str(args, "b")) else { return ActionResult::BadArgs("a and b are required".into()) };
            let list = |k: &str| -> Vec<String> { args.and_then(|x| x.get(k)).and_then(|v| v.as_array()).map(|v| v.iter().filter_map(|s| s.as_str().map(str::to_string)).collect()).unwrap_or_default() };
            let mut keys = list("keys");
            let compare = list("compare");
            if keys.is_empty() {
                let tables = wb.local.tables();
                if let (Some(x), Some(y)) = (tables.iter().find(|t| t.name == a), tables.iter().find(|t| t.name == b)) {
                    keys = cobalt_local::diff::guess_keys(&x.columns, &y.columns);
                }
            }
            let r = with_ctx(wb, front, |s, cx| crate::localq::new_diff_tab(s, cx, cobalt_local::diff::DiffSpec { a, b, keys, compare }));
            match r {
                Ok(i) => ActionResult::with(&json!({"tab": i, "title": wb.state.tabs[i].title})),
                Err(e) => ActionResult::BadArgs(e),
            }
        }
        // local_query: a Local query tab — {text?, run?: bool}; local_tables: {action: list | rename | query, name, to}
        "local_query" => {
            let text = arg_str(args, "text");
            let run = args.and_then(|a| a.get("run")).and_then(Value::as_bool).unwrap_or(false);
            let idx = with_ctx(wb, front, |s, cx| {
                let i = crate::localq::new_tab(s, cx, text);
                s.active_tab = Some(i);
                if run {
                    crate::localq::run(s, cx, i, crate::state::RunMode::All);
                }
                i
            });
            ActionResult::with(&json!({"tab": idx, "title": wb.state.tabs[idx].title}))
        }
        "local_tables" => {
            let action = arg_str(args, "action").unwrap_or_else(|| "list".into());
            match action.as_str() {
                "rename" => {
                    let (Some(name), Some(to)) = (arg_str(args, "name"), arg_str(args, "to")) else { return ActionResult::BadArgs("name and to are required".into()) };
                    if let Err(e) = wb.local.rename(&name, &to) {
                        return ActionResult::BadArgs(e);
                    }
                }
                "query" => {
                    let Some(name) = arg_str(args, "name") else { return ActionResult::BadArgs("name is required".into()) };
                    with_ctx(wb, front, |s, cx| ops::tree_action(s, cx, crate::actions::TreeAction::LocalQuery(Some(name))));
                }
                // save_scratch: {name, set?} the active tab's result set as scratch.<name>, or {name, from: <table>} any local table; remove_scratch: {name}; forget: {name}
                "save_scratch" => {
                    let Some(name) = arg_str(args, "name") else { return ActionResult::BadArgs("name is required".into()) };
                    let from = match arg_str(args, "from") {
                        Some(t) => crate::state::ScratchFrom::Table(t),
                        None => {
                            let set = arg_usize(args, "set").unwrap_or(0);
                            let Some(i) = wb.state.active_tab else { return ActionResult::BadArgs("no active tab".into()) };
                            crate::state::ScratchFrom::Result { tab_index: i, set }
                        }
                    };
                    with_ctx(wb, front, |s, cx| crate::localq::save_scratch(s, cx, from, name));
                }
                "forget" => {
                    let Some(name) = arg_str(args, "name") else { return ActionResult::BadArgs("name is required".into()) };
                    with_ctx(wb, front, |s, cx| ops::forget_local_table(s, cx, &name));
                }
                "remove_scratch" => {
                    let Some(name) = arg_str(args, "name") else { return ActionResult::BadArgs("name is required".into()) };
                    if let Err(e) = wb.local.remove_scratch(&name) {
                        return ActionResult::BadArgs(e);
                    }
                }
                // register_onelake: {workspace_id, lakehouse_id, table: "schema/name" | "name"} as a local table (needs the Fabric sign-in)
                "register_onelake" => {
                    let (Some(ws), Some(lh), Some(table)) = (arg_str(args, "workspace_id"), arg_str(args, "lakehouse_id"), arg_str(args, "table")) else { return ActionResult::BadArgs("workspace_id, lakehouse_id and table are required".into()) };
                    let label = table.rsplit('/').next().unwrap_or(&table).to_string();
                    with_ctx(wb, front, |s, cx| crate::localq::register_onelake(s, cx, &ws, &lh, &table, &label));
                }
                // register_file: a file or Delta folder as a local table with a Local tab over it
                "register_file" => {
                    let Some(path) = arg_str(args, "path") else { return ActionResult::BadArgs("path is required".into()) };
                    let r = with_ctx(wb, front, |s, cx| crate::localq::open_file_table(s, cx, std::path::Path::new(&path)));
                    if let Err(e) = r {
                        return ActionResult::BadArgs(e);
                    }
                }
                _ => {}
            }
            wb.host.request_repaint();
            ActionResult::with(&json!({"tables": wb.local.tables(), "latest": wb.local.latest(), "functions": wb.local.functions().len()}))
        }
        // drop: what dropping files on the window does — {paths: [..], classify?: true (report the plan only)}
        "drop" => {
            let paths: Vec<std::path::PathBuf> = args.and_then(|a| a.get("paths")).and_then(|v| v.as_array()).map(|v| v.iter().filter_map(|p| p.as_str()).map(std::path::PathBuf::from).collect()).unwrap_or_default();
            if paths.is_empty() {
                return ActionResult::BadArgs("paths is required".into());
            }
            let plan: Vec<Value> = paths.iter().map(|p| json!({"path": p, "action": format!("{:?}", crate::drop::classify(p))})).collect();
            let only_plan = args.and_then(|a| a.get("classify")).and_then(Value::as_bool).unwrap_or(false);
            // hover: true shows the overlay for these paths (until a drop or {hover: false})
            if let Some(h) = args.and_then(|a| a.get("hover")).and_then(Value::as_bool) {
                wb.state.simulated_hover = if h { paths.clone() } else { Vec::new() };
                wb.host.request_repaint();
                return ActionResult::with(&json!({"plan": plan, "hovering": h}));
            }
            wb.state.simulated_hover.clear();
            let opened = if only_plan { 0 } else { with_ctx(wb, front, |s, cx| crate::drop::drop_files(s, cx, &paths)) };
            ActionResult::with(&json!({"plan": plan, "opened": opened, "tab": wb.state.active_tab, "dialog": dialog_name(&wb.state.dialog)}))
        }
        "views" => {
            use cobalt_sql::directives::Layout;
            let Some(t) = wb.state.active_mut() else { return ActionResult::BadArgs("no active tab".into()) };
            let text = t.text.clone();
            let Some(r) = t.run.as_mut() else { return ActionResult::BadArgs("no run".into()) };
            if let Some(l) = arg_str(args, "layout") {
                let columns = args.and_then(|a| a.get("columns")).and_then(Value::as_u64).unwrap_or(2) as usize;
                r.layout = match l.as_str() { "tabs" => Layout::Tabs, "canvas" => Layout::Canvas { columns }, _ => Layout::Stacked };
            }
            // {set: k, format: {"col": "currency0" | null}}: a number format, as the column menu sets it
            if let Some(m) = args.and_then(|a| a.get("format")).and_then(Value::as_object) {
                let k = args.and_then(|a| a.get("set")).and_then(Value::as_u64).unwrap_or(0) as usize;
                if let Some(v) = r.result_sets.iter_mut().filter(|s| !s.is_plan).nth(k) {
                    for (col, f) in m {
                        match f.as_str().and_then(cobalt_core::NumberFormat::parse) {
                            Some(nf) => v.grid.formats.insert(col.clone(), nf),
                            None => v.grid.formats.remove(col),
                        };
                    }
                }
            }
            if let Some(a) = args.and_then(|a| a.get("active")).and_then(Value::as_u64) {
                r.active_set = r.result_sets.iter().enumerate().filter(|(_, s)| !s.is_plan).nth(a as usize).map(|(i, _)| i);
            }
            let layout = match r.layout { Layout::Canvas { columns } => format!("canvas:{columns}"), l => l.key().to_string() };
            let sets: Vec<Value> = r.result_sets.iter().filter(|s| !s.is_plan).map(|s| json!({
                "batch": s.batch,
                "bound": s.bound.map(|(st, set)| json!({"statement": st, "set": set})),
                "chart": s.chart.as_ref().map(|c| serde_json::to_value(&c.spec).unwrap_or(Value::Null)),
                "pivot": s.pivot.as_ref().map(|p| json!({"rows": p.rows, "cols": p.cols, "values": p.values, "agg": p.agg.key(), "row_keys": p.table.as_ref().map(|t| t.row_keys.len()), "col_keys": p.table.as_ref().map(|t| t.col_keys.len()), "first": p.table.as_ref().and_then(|t| t.cell(0, 0, 0)).map(|c| c.text.to_string())})),
                "graph": s.graph.as_ref().map(|g| json!({"focus": g.focus.as_ref().map(|f| &f.0), "from": s.rs.columns[g.spec.from].name, "to": s.rs.columns[g.spec.to].name, "nodes": g.data.as_ref().map(|d| d.nodes.len()), "edges": g.data.as_ref().map(|d| d.edges.len()), "left_out": g.data.as_ref().map(|d| d.left_out)})),
                "map": s.map.as_ref().map(|m| json!({"spec": match m.spec { cobalt_results::geo::MapSpec::LatLon { lat, lon } => json!([s.rs.columns[lat].name, s.rs.columns[lon].name]), cobalt_results::geo::MapSpec::Shape { col } => json!([s.rs.columns[col].name]) }, "places": m.data.as_ref().map(|d| d.shapes.len()), "earth": m.data.as_ref().map(|d| d.earth), "unreadable": m.data.as_ref().map(|d| d.unreadable), "empty": m.data.as_ref().map(|d| d.empty), "left_out": m.data.as_ref().map(|d| d.left_out)})),
                "formats": s.grid.formats.iter().map(|(k, v)| (k.clone(), json!(v.key()))).collect::<serde_json::Map<_, _>>(),
                "cond_formats": s.grid.cond_formats.iter().map(|(k, v)| (k.clone(), json!(v.len()))).collect::<serde_json::Map<_, _>>(),
            })).collect();
            let statements = r.views.as_ref().map(|v| v.statements.iter().map(|s| json!({"batch": s.batch, "returns": format!("{:?}", s.returns), "directives": s.directives.iter().map(|d| d.verb.to_line(d.set)).collect::<Vec<_>>()})).collect::<Vec<_>>());
            wb.host.request_repaint();
            ActionResult::with(&json!({"layout": layout, "active_set": r.active_set, "sets": sets, "statements": statements, "views_base": r.views_base, "text": text}))
        }
        "params" => {
            // the parameter strip: {set: {"@name": "value"}} fills inputs; returns the names
            // the active tab's text uses and the values typed in
            let Some(t) = wb.state.active_mut() else { return ActionResult::BadArgs("no active tab".into()) };
            if let Some(m) = args.and_then(|a| a.get("set")).and_then(Value::as_object) {
                for (k, v) in m {
                    t.editor.param_values.insert(k.to_lowercase(), v.as_str().unwrap_or_default().to_string());
                }
            }
            let dialect = t.syntax().dialect();
            let names = t.editor.refresh_params(&t.text, dialect).to_vec();
            let values: serde_json::Map<String, Value> = t.editor.param_values.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
            let bound = cobalt_sql::params::bind(&t.text, dialect, &t.editor.param_values.iter().map(|(k, v)| (k.clone(), Some(v.clone()))).collect::<Vec<_>>());
            wb.host.request_repaint();
            ActionResult::with(&json!({"params": names, "values": values, "bound": bound}))
        }
        "import" => {
            // {path, table, schema?, existing?: bool, delimiter?, header?: bool, types?: {col: "sql type"}, exclude?: [col]}
            let Some(i) = wb.state.active_tab else { return ActionResult::BadArgs("no active tab".into()) };
            let Some(path) = arg_str(args, "path") else { return ActionResult::BadArgs("path is required".into()) };
            let table = arg_str(args, "table");
            let schema = arg_str(args, "schema");
            let existing = args.and_then(|a| a.get("existing")).and_then(|v| v.as_bool()).unwrap_or(false);
            let delimiter = arg_str(args, "delimiter");
            let header = args.and_then(|a| a.get("header")).and_then(|v| v.as_bool());
            let types: Vec<(String, String)> = args.and_then(|a| a.get("types")).and_then(|v| v.as_object()).map(|m| m.iter().filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string()))).collect()).unwrap_or_default();
            let exclude: Vec<String> = args.and_then(|a| a.get("exclude")).and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
            let to_file = arg_str(args, "destination").map(|d| d == "file").unwrap_or(false);
            let start_now = !existing && !to_file; // existing mode needs the table's columns first; file mode waits for import_to
            with_ctx(wb, front, |s, cx| {
                ops::open_import_dialog(s, cx, i, Some(std::path::PathBuf::from(&path)));
                if let crate::state::Dialog::Import(d) = &mut s.dialog {
                    if let Some(t) = table { d.table_name = t; }
                    if let Some(sc) = schema { d.schema_name = sc; }
                    let mut re = false;
                    if let Some(dl) = delimiter { d.delimiter = dl; re = true; }
                    if let Some(h) = header { d.has_header = h; re = true; }
                    if re { ops::inspect_import(d); }
                    for (k, v) in &types {
                        if let Some(c) = d.columns.iter_mut().find(|c| c.name.eq_ignore_ascii_case(k)) { c.sql_type = v.clone(); }
                    }
                    for k in &exclude {
                        if let Some(c) = d.columns.iter_mut().find(|c| c.name.eq_ignore_ascii_case(k)) { c.include = false; }
                    }
                    d.existing = existing;
                    if to_file {
                        d.destination = 1;
                    }
                }
                if existing {
                    ops::import_request_existing_columns(s, cx);
                } else if start_now {
                    ops::start_import(s, cx);
                }
            });
            ActionResult::ok()
        }
        "dashboard" => {
            // {action: new|open|save|state|add_tile|update_tile|remove_tile|refresh|pin|home, path?, tile?, title?, sql?, profile?, database?, kind?, interval_secs?, size?, set?, target?, chart?}
            let Some(action) = arg_str(args, "action") else { return ActionResult::BadArgs("action is required".into()) };
            let dash_idx = || wb.state.active_tab.filter(|i| wb.state.tabs.get(*i).map(|t| t.is_dashboard()).unwrap_or(false));
            match action.as_str() {
                "new" => {
                    let mut file = cobalt_core::DashboardFile::default();
                    if let Some(t) = arg_str(args, "title") {
                        file.title = t;
                    }
                    let i = with_ctx(wb, front, |s, cx| crate::dashboard::new_tab(s, cx, file, None, None));
                    ActionResult::with(&json!({"tab": i}))
                }
                "open" => {
                    let Some(path) = arg_str(args, "path") else { return ActionResult::BadArgs("path is required".into()) };
                    let ok = with_ctx(wb, front, |s, cx| crate::dashboard::open_path(s, cx, std::path::PathBuf::from(path)));
                    ActionResult::with(&json!({"opened": ok, "tab": wb.state.active_tab}))
                }
                "home" => {
                    let Some(key) = arg_str(args, "profile") else { return ActionResult::BadArgs("profile is required".into()) };
                    let Some(p) = find_profile(wb, &key) else { return ActionResult::BadArgs("profile not found".into()) };
                    let id = p.id;
                    with_ctx(wb, front, |s, cx| crate::dashboard::open_home(s, cx, id));
                    ActionResult::with(&json!({"tab": wb.state.active_tab}))
                }
                "pin" => {
                    // the active query tab's result set `set` onto the dashboard `target` (tab index; omit = new)
                    let Some(i) = wb.state.active_tab else { return ActionResult::BadArgs("no active tab".into()) };
                    let set = arg_usize(args, "set").unwrap_or(0);
                    let title = arg_str(args, "title").unwrap_or_else(|| wb.state.tabs[i].title.clone());
                    let target = arg_usize(args, "target");
                    let interval = args.and_then(|a| a.get("interval_secs")).and_then(|v| v.as_u64()).unwrap_or(300);
                    let kind = arg_str(args, "kind").and_then(|k| cobalt_core::TileKind::parse(&k)).unwrap_or_else(|| crate::dashboard::suggested_kind(&wb.state, i, set));
                    with_ctx(wb, front, |s, cx| crate::dashboard::pin(s, cx, i, set, title, target, interval, kind));
                    ActionResult::with(&json!({"tab": wb.state.active_tab}))
                }
                _ => {
                    let Some(i) = dash_idx() else { return ActionResult::BadArgs("the active tab is not a dashboard".into()) };
                    match action.as_str() {
                        "save" => {
                            if let Some(p) = arg_str(args, "path") {
                                wb.state.tabs[i].file_path = Some(std::path::PathBuf::from(p));
                            }
                            with_ctx(wb, front, |s, cx| crate::dashboard::save(s, cx, i, false));
                            ActionResult::with(&json!({"file_path": wb.state.tabs[i].file_path, "dirty": wb.state.tabs[i].is_dirty()}))
                        }
                        "add_tile" | "update_tile" => {
                            let d = wb.state.tabs[i].dashboard.as_deref().unwrap();
                            let existing = arg_usize(args, "tile").and_then(|k| d.tiles.get(k).map(|t| t.spec.clone()));
                            let mut spec = existing.clone().unwrap_or_default();
                            if let Some(t) = arg_str(args, "title") { spec.title = t; }
                            if let Some(s) = arg_str(args, "sql") { spec.sql = s; }
                            if let Some(db) = arg_str(args, "database") { spec.database = Some(db); }
                            if let Some(k) = arg_str(args, "kind") { spec.kind = cobalt_core::TileKind::parse(&k).unwrap_or(spec.kind); }
                            if let Some(sz) = arg_str(args, "size") { spec.size = cobalt_core::TileSize::parse(&sz).unwrap_or(spec.size); }
                            if let Some(v) = args.and_then(|a| a.get("interval_secs")).and_then(|v| v.as_u64()) { spec.interval_secs = v; }
                            if let Some(c) = args.and_then(|a| a.get("chart")) { spec.chart = serde_json::from_value(c.clone()).ok(); }
                            if let Some(key) = arg_str(args, "profile") {
                                let Some(p) = find_profile(wb, &key) else { return ActionResult::BadArgs("profile not found".into()) };
                                spec.profile = crate::dashboard::profile_ref(&p);
                                if spec.database.is_none() { spec.database = p.database.clone(); }
                            }
                            if spec.sql.trim().is_empty() { return ActionResult::BadArgs("sql is required".into()); }
                            match (action.as_str(), arg_usize(args, "tile")) {
                                ("update_tile", Some(k)) => { with_ctx(wb, front, |s, cx| crate::dashboard::update_tile(s, cx, i, k, spec)); ActionResult::with(&json!({"tile": k})) }
                                _ => { let k = with_ctx(wb, front, |s, cx| crate::dashboard::add_tile(s, cx, i, spec)); ActionResult::with(&json!({"tile": k})) }
                            }
                        }
                        "remove_tile" => {
                            let Some(k) = arg_usize(args, "tile") else { return ActionResult::BadArgs("tile is required".into()) };
                            with_ctx(wb, front, |s, cx| crate::dashboard::remove_tile(s, cx, i, k));
                            ActionResult::ok()
                        }
                        "refresh" => {
                            match arg_usize(args, "tile") {
                                Some(k) => with_ctx(wb, front, |s, cx| crate::dashboard::refresh_tile(s, cx, i, k)),
                                None => with_ctx(wb, front, |s, cx| crate::dashboard::refresh_all(s, cx, i)),
                            }
                            ActionResult::ok()
                        }
                        "state" => {
                            let t = &wb.state.tabs[i];
                            let d = t.dashboard.as_deref().unwrap();
                            let tiles: Vec<Value> = d.tiles.iter().map(|tile| {
                                let run = tile.tab.run.as_ref();
                                let first = run.and_then(|r| r.result_sets.first());
                                json!({
                                    "title": tile.spec.title, "kind": tile.spec.kind.key(), "size": tile.spec.size.key(), "interval_secs": tile.spec.interval_secs,
                                    "profile": tile.spec.profile, "database": tile.spec.database, "sql": tile.spec.sql,
                                    "connection": match &tile.tab.conn { crate::state::ConnState::Connected { database, .. } => json!({"connected": database}), crate::state::ConnState::Connecting => json!("connecting"), crate::state::ConnState::Failed { error, .. } => json!({"failed": error}), crate::state::ConnState::Disconnected => json!("disconnected") },
                                    "run": run.map(|r| format!("{:?}", r.state).to_lowercase()), "rows": first.map(|v| v.rs.row_count()), "columns": first.map(|v| v.rs.columns.iter().map(|c| c.name.clone()).collect::<Vec<_>>()),
                                    "value": first.filter(|v| v.rs.visible_count() > 0).map(|v| v.rs.cell_text(0, 0, &wb.state.formatter).to_string()),
                                    "chart": first.and_then(|v| v.chart.as_ref()).map(|c| serde_json::to_value(&c.spec).unwrap_or(Value::Null)),
                                    "age_secs": tile.age_secs(), "pending": tile.pending, "error": tile.error,
                                    "messages": run.map(|r| r.messages.iter().filter(|m| m.is_error).map(|m| m.text.clone()).collect::<Vec<_>>()).unwrap_or_default(),
                                })
                            }).collect();
                            ActionResult::with(&json!({"title": d.file.title, "columns": d.file.columns, "file_path": t.file_path, "dirty": d.dirty, "home_for": d.home_for.map(|p| p.to_string()), "tiles": tiles}))
                        }
                        other => ActionResult::BadArgs(format!("unknown dashboard action {other:?}")),
                    }
                }
            }
        }
        "grid" => {
            // {action: totals|profile|find, kind?: Sum|Avg|Min|Max|Count|Distinct|None, set?, text?, regex?, case?, word?}
            let Some(i) = wb.state.active_tab else { return ActionResult::BadArgs("no active tab".into()) };
            let set = arg_usize(args, "set").unwrap_or(0);
            let act = arg_str(args, "action").unwrap_or_default();
            let flag = |k: &str| args.and_then(|a| a.get(k)).and_then(|v| v.as_bool());
            match act.as_str() {
                // {action: top_values, col} → open the window, return the values
                "top_values" => {
                    let col = arg_usize(args, "col").unwrap_or(0);
                    let Some(v) = wb.state.tabs.get_mut(i).and_then(|t| t.run.as_mut()).and_then(|r| r.result_sets.get_mut(set)) else { return ActionResult::BadArgs("no result set".into()) };
                    crate::results::filters::open_top_values(v, col);
                    let tv = v.grid.top_values.as_ref().map(|t| json!({"values": t.values.values.iter().take(20).map(|(v, n)| json!([v, n])).collect::<Vec<_>>(), "distinct": t.values.distinct, "nulls": t.values.nulls, "scanned": t.values.scanned}));
                    wb.host.request_repaint();
                    ActionResult::with(&json!({"top_values": tv}))
                }
                // {action: filter, all: [{col, op, value?, value2?}], any: [[…]], apply: view|query}
                "filter" => {
                    use crate::results::filters::CondOp;
                    let conds = |v: Option<&Value>| -> Vec<crate::state::FilterCond> {
                        v.and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|c| Some(crate::state::FilterCond { column: c.get("col")?.as_u64()? as usize, op: CondOp::parse(c.get("op")?.as_str()?)?, value: c.get("value").and_then(|v| v.as_str()).unwrap_or("").to_string(), value2: c.get("value2").and_then(|v| v.as_str()).unwrap_or("").to_string() })).collect()).unwrap_or_default()
                    };
                    let all = conds(args.and_then(|a| a.get("all")));
                    let any: Vec<Vec<crate::state::FilterCond>> = args.and_then(|a| a.get("any")).and_then(|v| v.as_array()).map(|g| g.iter().map(|x| conds(Some(x))).collect()).unwrap_or_default();
                    let to_query = arg_str(args, "apply").as_deref() == Some("query");
                    let Some(v) = wb.state.tabs.get_mut(i).and_then(|t| t.run.as_mut()).and_then(|r| r.result_sets.get_mut(set)) else { return ActionResult::BadArgs("no result set".into()) };
                    v.grid.builder = Some(crate::state::FilterBuilder { all, any, open: true, error: None });
                    with_ctx(wb, front, |s, cx| ops::apply_builder(s, cx, i, set, to_query));
                    let t = &wb.state.tabs[i];
                    let err = t.run.as_ref().and_then(|r| r.result_sets.get(set)).and_then(|v| v.grid.builder.as_ref()).and_then(|b| b.error.clone());
                    ActionResult::with(&json!({"error": err, "text": t.text, "visible": t.run.as_ref().and_then(|r| r.result_sets.get(set)).map(|v| v.rs.visible_count())}))
                }
                // {action: cond_format, column, rule?: {kind: scale|bars|highlight, op?, value?, value2?, color?, low?, high?, text?: bool}, clear?: bool}
                "cond_format" => {
                    use cobalt_core::condfmt::{CmpOp, CondRule, Rgb};
                    let Some(column) = arg_str(args, "column") else { return ActionResult::BadArgs("column is required".into()) };
                    let Some(v) = wb.state.tabs.get_mut(i).and_then(|t| t.run.as_mut()).and_then(|r| r.result_sets.get_mut(set)) else { return ActionResult::BadArgs("no result set".into()) };
                    let list = v.grid.cond_formats.entry(column).or_default();
                    if args.and_then(|a| a.get("clear")).and_then(|v| v.as_bool()).unwrap_or(false) {
                        list.clear();
                    }
                    if let Some(r) = args.and_then(|a| a.get("rule")) {
                        let s = |k: &str| r.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
                        let color = |k: &str, d: Rgb| Rgb::parse(&s(k)).unwrap_or(d);
                        let rule = match s("kind").as_str() {
                            "scale" => CondRule::Scale { low: color("low", Rgb::WHITE), high: color("high", Rgb::RED) },
                            "bars" => CondRule::Bars { color: color("color", Rgb::BLUE) },
                            _ => {
                                let c = color("color", Rgb::RED);
                                let text = r.get("text").and_then(|v| v.as_bool()).unwrap_or(false);
                                CondRule::Highlight { op: CmpOp::parse(&s("op")).unwrap_or(CmpOp::Gt), value: s("value"), value2: s("value2"), fill: (!text).then_some(c), text: text.then_some(c) }
                            }
                        };
                        list.push(rule);
                    }
                    wb.host.request_repaint();
                    ActionResult::ok()
                }
                // {action: transform, transform: upper|lower|title|trim|accents|null|uuid|now} → over the selection (Edit Data)
                "transform" => {
                    let Some(tr) = arg_str(args, "transform").and_then(|s| crate::editq::Transform::parse(&s)) else { return ActionResult::BadArgs("transform is required".into()) };
                    let n = crate::editq::transform_cells(&mut wb.state, i, set, tr);
                    wb.host.request_repaint();
                    ActionResult::with(&json!({"changed": n}))
                }
                // {action: cell_style, row, col} → the conditional style the grid draws
                "cell_style" => {
                    let (row, col) = (arg_usize(args, "row").unwrap_or(0), arg_usize(args, "col").unwrap_or(0));
                    let Some(v) = wb.state.tabs.get(i).and_then(|t| t.run.as_ref()).and_then(|r| r.result_sets.get(set)) else { return ActionResult::BadArgs("no result set".into()) };
                    let Some(c) = v.rs.columns.get(col) else { return ActionResult::BadArgs("col out of range".into()) };
                    let rules = v.grid.cond_formats.get(&c.name).cloned().unwrap_or_default();
                    let text = v.rs.cell_text(row, col, &wb.state.formatter);
                    let st = cobalt_core::condfmt::cell_style(&rules, v.rs.cell_value(row, col).as_f64(), &text, v.rs.is_null(row, col), v.grid.cond_ranges.2.get(&col).copied());
                    let hex = |c: cobalt_core::condfmt::Rgb| format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2);
                    ActionResult::with(&json!({"fill": st.fill.map(hex), "text": st.text.map(hex), "bar": st.bar.map(|(s, c)| json!([s, hex(c)]))}))
                }
                // {action: row_form, row} → open the Edit Row form (loads the table's keys)
                "row_form" => {
                    let row = arg_usize(args, "row").unwrap_or(0);
                    if let Some(v) = wb.state.tabs.get_mut(i).and_then(|t| t.run.as_mut()).and_then(|r| r.result_sets.get_mut(set)) {
                        v.grid.row_form = Some(row);
                    }
                    with_ctx(wb, front, |s, cx| ops::load_links(s, cx, i, set));
                    ActionResult::ok()
                }
                // {action: links} → the result's table and its keys both ways
                "links" => {
                    let v = wb.state.tabs.get(i).and_then(|t| t.run.as_ref()).and_then(|r| r.result_sets.get(set)).map(|v| match &v.links {
                        Some(crate::state::Loadable::Loaded(l)) => json!({"state": "loaded", "table": format!("{}.{}", l.table.schema, l.table.name), "outgoing": l.outgoing.iter().map(|k| json!({"name": k.name, "columns": k.columns, "to": k.references.as_ref().map(|(t, c)| json!({"table": t.name, "columns": c}))})).collect::<Vec<_>>(), "incoming": l.incoming.iter().map(|k| json!({"name": k.name, "columns": k.columns, "from": k.references.as_ref().map(|(t, c)| json!({"table": t.name, "columns": c}))})).collect::<Vec<_>>()}),
                        Some(crate::state::Loadable::Failed(e)) => json!({"state": "failed", "error": e}),
                        Some(_) => json!({"state": "loading"}),
                        None => json!({"state": "none"}),
                    });
                    ActionResult::with(&json!({"links": v}))
                }
                // {action: open_link, row, referenced?: index, related?: index}
                "open_link" => {
                    let row = arg_usize(args, "row").unwrap_or(0);
                    let link = match (arg_usize(args, "referenced"), arg_usize(args, "related")) {
                        (Some(k), _) => crate::results::rowform::LinkKind::Referenced(k),
                        (None, Some(k)) => crate::results::rowform::LinkKind::Related(k),
                        _ => return ActionResult::BadArgs("referenced or related is required".into()),
                    };
                    with_ctx(wb, front, |s, cx| ops::open_link(s, cx, i, set, row, link));
                    ActionResult::with(&json!({"tab": wb.state.active_tab}))
                }
                // {action: top_value, col, value, exclude?}
                "top_value" => {
                    let col = arg_usize(args, "col").unwrap_or(0);
                    let Some(value) = arg_str(args, "value") else { return ActionResult::BadArgs("value is required".into()) };
                    let exclude = args.and_then(|a| a.get("exclude")).and_then(|v| v.as_bool()).unwrap_or(false);
                    with_ctx(wb, front, |s, cx| ops::top_value_filter(s, cx, i, set, col, value, exclude));
                    let visible = wb.state.tabs[i].run.as_ref().and_then(|r| r.result_sets.get(set)).map(|v| v.rs.visible_count());
                    ActionResult::with(&json!({"visible": visible}))
                }
                // {action: format, column, format: auto|number[n]|currency[n]|percent[n]|compact}
                "format" => {
                    let Some(column) = arg_str(args, "column") else { return ActionResult::BadArgs("column is required".into()) };
                    let f = arg_str(args, "format").unwrap_or_else(|| "auto".into());
                    let format = if f == "auto" { None } else { cobalt_core::NumberFormat::parse(&f) };
                    if f != "auto" && format.is_none() {
                        return ActionResult::BadArgs(format!("unknown format {f}"));
                    }
                    with_ctx(wb, front, |s, cx| ops::results_action(s, cx, i, crate::actions::ResultsAction::SetFormat { set, columns: vec![column], format }));
                    ActionResult::ok()
                }
                // {action: cell, row, col} → the text the grid shows (with the view's number formats)
                "cell" => {
                    let (row, col) = (arg_usize(args, "row").unwrap_or(0), arg_usize(args, "col").unwrap_or(0));
                    let Some(t) = wb.state.tabs.get(i) else { return ActionResult::BadArgs("no tab".into()) };
                    let Some(v) = t.run.as_ref().and_then(|r| r.result_sets.get(set)) else { return ActionResult::BadArgs("no result set".into()) };
                    let fmt = crate::exploreq::view_formatter(&wb.state.formatter, t.explore.as_deref(), t.model_catalog.as_deref(), &v.grid);
                    let fmt = fmt.as_ref().unwrap_or(&wb.state.formatter);
                    if row >= v.rs.visible_count() || col >= v.rs.columns.len() {
                        return ActionResult::BadArgs("row or col out of range".into());
                    }
                    ActionResult::with(&json!({"text": v.rs.cell_text(row, col, fmt).to_string(), "column": v.rs.columns[col].name, "format": v.grid.formats.get(&v.rs.columns[col].name).map(|f| f.key())}))
                }
                // the grid menu's Open cell as query
                "open_query" => {
                    let (row, col) = (arg_usize(args, "row").unwrap_or(0), arg_usize(args, "col").unwrap_or(0));
                    with_ctx(wb, front, |s, cx| ops::results_action(s, cx, i, crate::actions::ResultsAction::OpenCellAsQuery { set, row, col }));
                    ActionResult::ok()
                }
                "totals" => {
                    let kind = arg_str(args, "kind").and_then(|k| crate::state::TotalKind::ALL.iter().copied().find(|t| t.label().eq_ignore_ascii_case(&k)));
                    with_ctx(wb, front, |s, cx| ops::results_action(s, cx, i, crate::actions::ResultsAction::SetTotals { set, kind }));
                    let v = wb.state.tabs.get(i).and_then(|t| t.run.as_ref()).and_then(|r| r.result_sets.get(set)).and_then(|v| v.grid.totals.as_ref()).map(|t| json!({"kind": t.kind.label(), "values": t.values}));
                    ActionResult::with(&json!({"totals": v}))
                }
                "profile" => {
                    with_ctx(wb, front, |s, cx| ops::results_action(s, cx, i, crate::actions::ResultsAction::Profile { set }));
                    let v = wb.state.tabs.get(i).and_then(|t| t.run.as_ref()).and_then(|r| r.result_sets.get(set)).and_then(|v| v.profile.as_ref()).map(|p| json!({
                        "rows_scanned": p.rows_scanned,
                        "columns": p.columns.iter().map(|c| json!({"name": c.name, "type": c.type_label, "count": c.summary.count, "nulls": c.summary.nulls, "distinct": c.summary.distinct, "min": c.summary.min, "max": c.summary.max, "avg": c.summary.avg, "top": c.top.iter().map(|(v, n)| json!([v.to_string(), n])).collect::<Vec<_>>(), "histogram": c.histogram})).collect::<Vec<_>>(),
                    }));
                    ActionResult::with(&json!({"profile": v}))
                }
                "find" => {
                    // open (or update) the find bar with the given text and toggles, report matches
                    let Some(v) = wb.state.tabs.get_mut(i).and_then(|t| t.run.as_mut()).and_then(|r| r.result_sets.get_mut(set)) else { return ActionResult::BadArgs("no such result set".into()) };
                    let f = v.grid.find.get_or_insert_with(Default::default);
                    if let Some(t) = arg_str(args, "text") { f.text = t; }
                    if let Some(b) = flag("regex") { f.use_regex = b; }
                    if let Some(b) = flag("case") { f.case_sensitive = b; }
                    if let Some(b) = flag("word") { f.whole_word = b; }
                    f.generation = u64::MAX; // force a recompute on the next frame
                    wb.host.request_repaint();
                    ActionResult::ok()
                }
                "chart" => {
                    // {set?, kind?, x?, y?: [..], agg?, top_n?, bins?, stacked?, horizontal?, off?}: chart the set (the grid's chart toggle), then its state
                    let fmt = wb.state.formatter.clone();
                    let Some(v) = wb.state.tabs.get_mut(i).and_then(|t| t.run.as_mut()).and_then(|r| r.result_sets.get_mut(set)) else { return ActionResult::BadArgs("no such result set".into()) };
                    match apply_chart_args(v, args, &fmt) {
                        Ok(state) => {
                            wb.host.request_repaint();
                            ActionResult::with(&state)
                        }
                        Err(e) => ActionResult::BadArgs(e),
                    }
                }
                "chart_state" => {
                    let v = wb.state.tabs.get(i).and_then(|t| t.run.as_ref()).and_then(|r| r.result_sets.get(set)).map(chart_state_json);
                    ActionResult::with(&json!({"chart": v}))
                }
                "find_state" => {
                    // matches: the first 1,000 (row, col); count: all of them so far; complete: every cell was looked at
                    let v = wb.state.tabs.get(i).and_then(|t| t.run.as_ref()).and_then(|r| r.result_sets.get(set)).and_then(|v| v.grid.find.as_ref()).map(|f| json!({"text": f.text, "matches": f.matches.iter().take(1000).collect::<Vec<_>>(), "count": f.matches.len(), "current": f.current, "error": f.error, "complete": f.complete(), "scanned_rows": f.scanned_rows, "total_rows": f.total_rows}));
                    ActionResult::with(&json!({"find": v}))
                }
                _ => ActionResult::BadArgs("action must be totals, profile, find or find_state".into()),
            }
        }
        "files_root" => {
            // {path}: point the Files sidebar at a folder (what Open folder… does, without the OS dialog)
            let Some(path) = arg_str(args, "path") else { return ActionResult::BadArgs("path is required".into()) };
            wb.state.files.root = Some(std::path::PathBuf::from(path));
            wb.state.files.cache.clear();
            wb.state.files.expanded.clear();
            wb.state.sidebar_visible = true;
            wb.state.sidebar_view = crate::state::SidebarView::Files;
            wb.host.request_repaint();
            ActionResult::ok()
        }
        "plan_view" => {
            // {text?: bool, metric?: 0..4} on the active tab's shown plan
            // {compare: "past:N" (an earlier run of this tab) | "file:PATH" | "off"}
            let cmp_arg = arg_str(args, "compare");
            let Some(t) = wb.state.active_mut() else { return ActionResult::BadArgs("no active tab".into()) };
            let cmp_plan: Option<(std::sync::Arc<cobalt_plan::Plan>, String)> = match cmp_arg.as_deref() {
                Some(c) if c.starts_with("past:") => {
                    let n: usize = c[5..].parse().unwrap_or(0);
                    let Some(p) = t.past_runs.get(n).and_then(|p| p.run.plans.first()).and_then(|v| v.plan()) else { return ActionResult::BadArgs("that earlier run has no plan".into()) };
                    Some((p, format!("earlier run {n}")))
                }
                Some(c) if c.starts_with("file:") => match std::fs::read_to_string(&c[5..]).map_err(|e| e.to_string()).and_then(|x| cobalt_plan::parse(&x).map_err(|e| e.to_string())) {
                    Ok(p) => Some((std::sync::Arc::new(p), c[5..].to_string())),
                    Err(e) => return ActionResult::BadArgs(e),
                },
                _ => None,
            };
            let Some(pv) = t.run.as_mut().and_then(|r| r.plan_in_view_mut()) else { return ActionResult::BadArgs("no plan".into()) };
            crate::plan::ensure_parsed(pv);
            if let Some((p, label)) = cmp_plan {
                crate::plan::set_compare(pv, p, label);
            } else if cmp_arg.as_deref() == Some("off") {
                pv.compare = None;
            }
            if let Some(b) = args.and_then(|a| a.get("text")).and_then(|v| v.as_bool()) { pv.text_view = b; }
            if let Some(m) = arg_usize(args, "metric") { pv.metric = m; }
            if let Some(b) = arg_bool(args, "heaviest_path") { pv.heaviest_path = b; }
            if let Some(b) = arg_bool(args, "minimap") { pv.minimap = b; }
            if let Some(b) = arg_bool(args, "top_ops") { pv.show_top_ops = b; }
            if let Some(b) = arg_bool(args, "flame") { pv.show_flame = b; }
            if let Some(b) = arg_bool(args, "insights") { pv.show_insights = b; }
            if let Some(z) = args.and_then(|a| a.get("zoom")).and_then(|v| v.as_f64()) { pv.zoom = z as f32; }
            // {finding: n}: what clicking the nth finding does
            if let Some(f) = arg_usize(args, "finding") {
                let node = pv.insights.as_ref().and_then(|(_, i)| i.findings.get(f)).and_then(|f| f.node);
                if let Some(n) = node {
                    pv.selected_node = Some(n);
                    pv.focus_node = Some(n);
                }
            }
            wb.host.request_repaint();
            ActionResult::with(&json!({
                "selected_node": pv.selected_node,
                "metric": pv.metric,
                "heaviest_path": pv.heaviest_path,
                "zoom": pv.zoom,
                "text": pv.text_view,
                "top_ops_sort": [json!(pv.top_ops_sort.0), json!(pv.top_ops_sort.1)],
                "find": pv.find,
                "operators": pv.parsed.as_ref().and_then(|p| p.all_statements().get(pv.shown_statement).map(|s| s.preorder().len())),
                "pan": [pv.pan.x, pv.pan.y],
                "insights": pv.insights.as_ref().map(|(_, i)| serde_json::to_value(&**i).unwrap_or_default()),
                "heaviest": pv.parsed.as_ref().and_then(|p| p.all_statements().get(pv.shown_statement).map(|s| s.heaviest_path())),
                "compare": pv.compare.as_ref().and_then(|o| {
                    let a = pv.parsed.as_ref()?.all_statements().get(pv.shown_statement).map(|s| (*s).clone())?;
                    let b = o.parsed.as_ref()?.all_statements().get(o.shown_statement).map(|s| (*s).clone())?;
                    Some(json!({
                        "label": pv.compare_label,
                        "figures": cobalt_plan::compare_figures(&a, &b),
                        "operators": cobalt_plan::compare_operators(&a, &b).iter().map(|r| json!({"op": r.op, "object": r.object, "a": r.a, "b": r.b, "status": r.status()})).collect::<Vec<_>>(),
                    }))
                }),
            }))
        }
        "results_to_table" => {
            // {table, schema?, existing?: bool, set?, target?: tab index | "scratch", selection_only?: bool, start?: bool (default true)}: Save results as table
            let Some(i) = wb.state.active_tab else { return ActionResult::BadArgs("no active tab".into()) };
            let set = arg_usize(args, "set").unwrap_or(0);
            let table = arg_str(args, "table");
            let schema = arg_str(args, "schema");
            let existing = args.and_then(|a| a.get("existing")).and_then(|v| v.as_bool()).unwrap_or(false);
            let scratch = arg_str(args, "target").map(|t| t == "scratch").unwrap_or(false);
            let target = arg_usize(args, "target");
            let selection_only = args.and_then(|a| a.get("selection_only")).and_then(|v| v.as_bool()).unwrap_or(false);
            let start_now = args.and_then(|a| a.get("start")).and_then(|v| v.as_bool()).unwrap_or(true);
            let mut target_tab = None;
            with_ctx(wb, front, |s, cx| {
                ops::open_results_to_table(s, cx, i, set, selection_only);
                let scratch_tab = if scratch { ops::open_scratch_tab(s, cx) } else { None };
                if let crate::state::Dialog::Import(d) = &mut s.dialog {
                    if let Some(t) = table { d.table_name = t; }
                    if let Some(sc) = schema { d.schema_name = sc; }
                    if let Some(t) = target { d.tab_index = t; }
                    if let Some(t) = scratch_tab { d.tab_index = t; }
                    d.existing = existing;
                    target_tab = Some(d.tab_index);
                }
                if !start_now {
                    return;
                }
                if existing {
                    ops::import_request_existing_columns(s, cx);
                } else {
                    ops::start_import(s, cx);
                }
            });
            ActionResult::with(&json!({"target": target_tab}))
        }
        "local_duckdb" => {
            // {path, table, schema?} → a table of a DuckDB file as a local table with a Local tab → {tab, name}
            let (Some(path), Some(table)) = (arg_str(args, "path"), arg_str(args, "table")) else { return ActionResult::BadArgs("path and table are required".into()) };
            let obj = cobalt_core::ObjectRef { database: String::new(), schema: arg_str(args, "schema").unwrap_or_default(), name: table, kind: cobalt_core::ObjectKind::Table, object_id: None };
            let r = with_ctx(wb, front, |s, cx| crate::localq::open_duckdb_table(s, cx, std::path::Path::new(&path), &obj));
            match r {
                Ok(i) => {
                    let name = wb.local.tables().into_iter().find(|t| matches!(&t.source, cobalt_local::TableSource::DuckDb { table, .. } if *table == obj.name || table.ends_with(&format!(".{}", obj.name)))).map(|t| t.name);
                    ActionResult::with(&json!({"tab": i, "title": wb.state.tabs[i].title, "name": name}))
                }
                Err(e) => ActionResult::BadArgs(e),
            }
        }
        "duckdb" => {
            // the DuckDB engine library: {action: status|install|remove} → {version, installed, path}
            let root = with_ctx(wb, front, |_, cx| ops::duckdb_root(cx));
            let action = arg_str(args, "action").unwrap_or_else(|| "status".into());
            let mut error = None;
            match action.as_str() {
                "install" => {
                    if !cobalt_duckdb::is_installed(&root) {
                        error = cobalt_duckdb::install(&root, &mut |_, _| {}).err();
                    }
                }
                "remove" => error = cobalt_duckdb::remove(&root).err(),
                _ => {}
            }
            ActionResult::with(&json!({"version": cobalt_duckdb::VERSION, "installed": cobalt_duckdb::is_installed(&root), "path": cobalt_duckdb::lib_path(&root), "url": cobalt_duckdb::download_url(), "error": error}))
        }
        "local_sqlite" => {
            // {path, table} → a table of a SQLite file as a local table with a Local tab → {tab, name}
            let (Some(path), Some(table)) = (arg_str(args, "path"), arg_str(args, "table")) else { return ActionResult::BadArgs("path and table are required".into()) };
            let r = with_ctx(wb, front, |s, cx| crate::localq::open_sqlite_table(s, cx, std::path::Path::new(&path), &table));
            match r {
                Ok(i) => ActionResult::with(&json!({"tab": i, "title": wb.state.tabs[i].title, "local_tables": wb.local.tables().iter().map(|t| t.name.clone()).collect::<Vec<_>>()})),
                Err(e) => ActionResult::BadArgs(e),
            }
        }
        "edit" => {
            // Edit Data on the active tab's result set: {action: begin|off|set|insert|delete|undelete|save|discard|pending, set?, row?, col? (index or name), value? (null = NULL)} → the pending summary
            let Some(idx) = wb.state.active_tab else { return ActionResult::BadArgs("no active tab".into()) };
            let action = arg_str(args, "action").unwrap_or_else(|| "pending".into());
            let set = arg_usize(args, "set").unwrap_or(0);
            let fmt = wb.state.formatter.clone();
            match action.as_str() {
                "begin" => {
                    if let Err(e) = with_ctx(wb, front, |s, cx| crate::editq::begin(s, cx, idx, set)) {
                        return ActionResult::Rejected(e);
                    }
                }
                "off" => with_ctx(wb, front, |s, _| crate::editq::discard(s, idx, set, true)),
                "discard" => with_ctx(wb, front, |s, _| crate::editq::discard(s, idx, set, false)),
                "save" => with_ctx(wb, front, |s, cx| crate::editq::save(s, cx, idx, set)),
                "set" | "insert" | "delete" | "undelete" => {
                    let Some(v) = wb.state.tabs.get_mut(idx).and_then(|t| t.run.as_mut()).and_then(|r| r.result_sets.get_mut(set)) else { return ActionResult::BadArgs("no result set".into()) };
                    if v.edits.is_none() {
                        return ActionResult::Rejected("Edit Data is off: edit {action: begin} first".into());
                    }
                    let col = args.and_then(|a| a.get("col")).and_then(|c| c.as_u64().map(|n| n as usize).or_else(|| c.as_str().and_then(|n| v.rs.columns.iter().position(|x| x.name.eq_ignore_ascii_case(n)))));
                    match action.as_str() {
                        "insert" => {
                            let n = v.rs.column_count();
                            if let Some(e) = v.edits.as_mut() {
                                e.inserted.push(vec![None; n]);
                            }
                        }
                        "delete" | "undelete" => {
                            let Some(row) = arg_usize(args, "row") else { return ActionResult::BadArgs("row is required".into()) };
                            if let Some(e) = v.edits.as_mut() {
                                if action == "delete" {
                                    e.deleted.insert(row);
                                } else {
                                    e.deleted.remove(&row);
                                }
                            }
                        }
                        _ => {
                            let (Some(row), Some(col)) = (arg_usize(args, "row"), col) else { return ActionResult::BadArgs("row and col are required".into()) };
                            let value = match args.and_then(|a| a.get("value")) {
                                None | Some(Value::Null) => None,
                                Some(Value::String(s)) => Some(s.clone()),
                                Some(o) => Some(o.to_string()),
                            };
                            let plain = cobalt_export::export_formatter(&fmt);
                            let rs = v.rs.clone();
                            if let Some(e) = v.edits.as_mut() {
                                e.set_cell(&rs, &plain, row, col, value);
                            }
                        }
                    }
                }
                "pending" => {}
                other => return ActionResult::BadArgs(format!("unknown edit action {other}")),
            }
            let v = wb.state.tabs.get(idx).and_then(|t| t.run.as_ref()).and_then(|r| r.result_sets.get(set));
            let summary = match v {
                Some(v) => match v.edits.as_ref() {
                    Some(e) => json!({"on": true, "table": e.table, "key": e.key.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>(), "pending": e.pending_count(), "statements": crate::editq::statements(v, &fmt), "error": e.error, "saving": e.saving, "data_rows": v.rs.visible_count(), "inserted": e.inserted.len(), "deleted": e.deleted.iter().collect::<Vec<_>>(), "editable": e.editable}),
                    None => json!({"on": false, "data_rows": v.rs.visible_count()}),
                },
                None => json!({"on": false}),
            };
            ActionResult::with(&summary)
        }
        "edit_table" => {
            // the tree's Edit Data: {profile, table} → a tab selecting the table with its key, Edit Data on once it has run
            let (Some(profile), Some(table)) = (arg_str(args, "profile"), arg_str(args, "table")) else { return ActionResult::BadArgs("profile and table are required".into()) };
            let Some(p) = find_profile(wb, &profile) else { return ActionResult::BadArgs(format!("no profile {profile}")) };
            // {profile, table: "name" | "schema.name", database?}
            let (schema, name) = match table.split_once('.') {
                Some((s, n)) if !p.is_file() => (s.to_string(), n.to_string()),
                _ => (if p.is_file() { String::new() } else { p.engine.default_schema().to_string() }, table.clone()),
            };
            let database = arg_str(args, "database").or_else(|| p.database.clone()).unwrap_or_else(|| "main".into());
            let obj = cobalt_core::ObjectRef { database, schema, name, kind: cobalt_core::ObjectKind::Table, object_id: None };
            with_ctx(wb, front, |s, cx| crate::editq::open_table(s, cx, p.id, &obj));
            ActionResult::with(&json!({"tab": wb.state.active_tab}))
        }
        "open_scratch" => {
            // a query tab on the built-in scratch database → {tab}
            let mut idx = None;
            with_ctx(wb, front, |s, cx| idx = ops::open_scratch_tab(s, cx));
            ActionResult::with(&json!({"tab": idx, "path": wb.state.library.profile(ops::scratch_profile_id()).map(|p| p.server.clone())}))
        }
        "table_to_sqlite" => {
            // {profile, database, table, schema?, path, mode?: create|replace|append}: Copy to SQLite file… from the tree, started
            let (Some(profile), Some(database), Some(table), Some(path)) = (arg_str(args, "profile"), arg_str(args, "database"), arg_str(args, "table"), arg_str(args, "path")) else { return ActionResult::BadArgs("profile, database, table and path are required".into()) };
            let Some(p) = find_profile(wb, &profile) else { return ActionResult::BadArgs(format!("no profile {profile}")) };
            let schema = arg_str(args, "schema").unwrap_or_else(|| "dbo".into());
            let mode = match arg_str(args, "mode").as_deref() {
                Some("replace") => 1,
                Some("append") => 2,
                _ => 0,
            };
            let obj = cobalt_core::ObjectRef { database, schema, name: table, kind: cobalt_core::ObjectKind::Table, object_id: None };
            let ext = if arg_str(args, "format").as_deref() == Some("duckdb") { "duckdb" } else { "sqlite" };
            with_ctx(wb, front, |s, cx| {
                ops::table_to_file(s, cx, p.id, &obj, ext);
                if let crate::state::Dialog::Export(d) = &mut s.dialog {
                    d.path = path;
                    d.sqlite_mode = mode;
                }
                ops::start_run_export(s, cx);
            });
            ActionResult::with(&json!({"tab": wb.state.active_tab}))
        }
        "import_start" => {
            with_ctx(wb, front, ops::start_import);
            ActionResult::ok()
        }
        "import_state" => {
            let v = match &wb.state.dialog {
                crate::state::Dialog::Export(d) => json!({
                    "open": true, "export": true, "import": d.import.is_some(), "running": d.running, "path": d.path,
                    "rows_done": wb.state.export_progress.as_ref().map(|p| p.lock().0).unwrap_or(0),
                    "result": d.result.as_ref().map(|r| match r { Ok(m) => json!({"ok": m}), Err(e) => json!({"error": e}) }),
                }),
                crate::state::Dialog::Import(d) => json!({
                    "open": true, "running": d.running, "rows_done": d.rows_done, "path": d.path, "table": format!("{}.{}", d.schema_name, d.table_name), "existing": d.existing, "destination": if d.destination == 0 { "table" } else { "file" },
                    "columns": d.columns.iter().map(|c| json!({"name": c.name, "sql_type": c.sql_type, "nullable": c.nullable, "include": c.include, "source": c.source})).collect::<Vec<_>>(),
                    "row_estimate": d.inspection.as_ref().and_then(|i| i.row_estimate), "format": d.inspection.as_ref().map(|i| i.format.label()),
                    "existing_columns": match &d.existing_columns { crate::state::Loadable::Loaded(c) => c.len() as i64, crate::state::Loadable::Loading => -1, _ => 0 },
                    "result": d.result.as_ref().map(|r| match r { Ok(m) => json!({"ok": m}), Err(e) => json!({"error": e}) }), "inspect_error": d.inspect_error,
                }),
                _ => json!({"open": false}),
            };
            ActionResult::with(&v)
        }
        "library" => {
            // {action: export|import, path}
            let act = arg_str(args, "action").unwrap_or_default();
            let Some(path) = arg_str(args, "path") else { return ActionResult::BadArgs("path is required".into()) };
            let p = std::path::PathBuf::from(path);
            match act.as_str() {
                "export" => with_ctx(wb, front, |s, cx| ops::export_connections(s, cx, &p)),
                "import" => with_ctx(wb, front, |s, cx| ops::import_connections(s, cx, &p)),
                _ => return ActionResult::BadArgs("action must be export or import".into()),
            }
            ActionResult::ok()
        }
        "fabric_state" => {
            let f = &wb.state.fabric;
            let ws: Vec<Value> = f.workspaces.get().map(|w| w.iter().map(|w| json!({"id": w.id, "name": w.display_name, "kind": format!("{:?}", w.kind), "expanded": f.expanded.contains(&w.id),
                "semantic_models": f.semantic_models.get(&w.id).and_then(|l| l.get()).map(|v| v.iter().map(|i| json!({"id": i.id, "name": i.display_name})).collect::<Vec<_>>()),
                "items": f.items.get(&w.id).and_then(|l| l.get()).map(|v| v.iter().map(|i| json!({"id": i.id, "name": i.display_name, "kind": format!("{:?}", i.kind), "pinned": f.is_pinned(&i.id),
                    "target": f.details.get(&i.id).and_then(|d| d.get()).map(|t| json!({"server": t.server, "database": t.database, "provisioning": t.provisioning}))})).collect::<Vec<_>>())})).collect()).unwrap_or_default();
            ActionResult::with(&json!({
                "status": format!("{:?}", f.status()),
                "account": f.account.as_ref().map(|a| a.username.clone()),
                "slot": f.slot.map(|s| s.to_string()),
                "workspaces": ws,
                "pins": f.pins.iter().map(|p| json!({"item_id": p.item_id, "name": p.display_name, "workspace": p.workspace_name})).collect::<Vec<_>>(),
                "recent": f.recent.iter().map(|p| json!({"item_id": p.item_id, "name": p.display_name, "workspace": p.workspace_name})).collect::<Vec<_>>(),
                "capacities": f.capacities.values().map(|c| json!({"id": c.id, "name": c.display_name, "sku": c.sku, "region": c.region})).collect::<Vec<_>>(),
                "expanded_items": f.expanded_items.iter().cloned().collect::<Vec<_>>(),
                "studio": f.studio.as_ref().map(|(t, d, n)| json!({"title": t, "done": d, "total": n})),
            }))
        }
        "fabric" => {
            // {action: sign_in|sign_out|grant|refresh|expand|open|pin|save|copy|portal|explore|export_here|inventory|lineage, workspace?: name, item?: name}
            use crate::fabric::FabricAction as FA;
            let act = arg_str(args, "action").unwrap_or_default();
            // prefer the parent item over its SQL-endpoint child when names collide
            let find_item = |name: &str| {
                let all: Vec<_> = wb.state.fabric.items.values().filter_map(|l| l.get()).flatten().filter(|i| i.display_name.eq_ignore_ascii_case(name) || i.id == name).collect();
                all.iter().find(|i| !i.kind.is_child_endpoint()).or(all.first()).map(|i| i.id.clone())
            };
            let find_ws = |name: &str| wb.state.fabric.workspaces.get().and_then(|w| w.iter().find(|w| w.display_name.eq_ignore_ascii_case(name) || w.id == name)).map(|w| w.id.clone());
            let action = match act.as_str() {
                "sign_in" => FA::SignIn,
                "sign_out" => FA::SignOut,
                "refresh" => FA::Refresh,
                "grant" => FA::GrantPermissions,
                "expand" => match arg_str(args, "workspace").and_then(|n| find_ws(&n)) { Some(id) => FA::ToggleWorkspace(id), None => return ActionResult::BadArgs("no such workspace".into()) },
                "open" | "pin" | "save" | "copy" | "portal" | "explore" | "export_here" | "spark_query" => {
                    let Some(id) = arg_str(args, "item").and_then(|n| find_item(&n)) else { return ActionResult::BadArgs("no such item (expand its workspace first)".into()) };
                    match act.as_str() {
                        "open" => FA::Open { item_id: id },
                        "pin" => FA::TogglePin { item_id: id },
                        "save" => FA::SaveToServers { item_id: id },
                        "copy" => FA::CopyConnectionString { item_id: id },
                        "explore" => FA::ToggleItem { item_id: id },
                        "export_here" => FA::ExportHere { item_id: id },
                        "spark_query" => FA::SparkQuery { item_id: id },
                        _ => FA::OpenInPortal { item_id: id },
                    }
                }
                // Fabric Studio: {action: inventory, workspace?} / {action: lineage, workspace}
                "inventory" => FA::Inventory { workspace: match arg_str(args, "workspace") { Some(n) => match find_ws(&n) { Some(id) => Some(id), None => return ActionResult::BadArgs("no such workspace".into()) }, None => None } },
                "insights" => {
                    let Some(id) = arg_str(args, "item").and_then(|n| find_item(&n)) else { return ActionResult::BadArgs("no such item (expand its workspace first)".into()) };
                    let Some(kind) = crate::studio::Insights::parse(&arg_str(args, "kind").unwrap_or_else(|| "recent".into())) else { return ActionResult::BadArgs("kind: recent|long_running|frequent".into()) };
                    FA::Insights { item_id: id, kind }
                }
                "drift" => match arg_str(args, "item").and_then(|n| find_item(&n)) { Some(id) => FA::Drift { item_id: id }, None => return ActionResult::BadArgs("no such item (expand its workspace first)".into()) },
                "capacity_usage" => match arg_str(args, "workspace").and_then(|n| find_ws(&n)) { Some(id) => FA::CapacityUsage { workspace: id }, None => return ActionResult::BadArgs("no such workspace".into()) },
                "lineage" => match arg_str(args, "workspace").and_then(|n| find_ws(&n)) { Some(id) => FA::Lineage { workspace: id }, None => return ActionResult::BadArgs("no such workspace".into()) },
                _ => return ActionResult::BadArgs("unknown fabric action".into()),
            };
            with_ctx(wb, front, |s, cx| crate::fabric::action(s, cx, action));
            ActionResult::with(&json!({"status": format!("{:?}", wb.state.fabric.status()), "consent_needed": wb.state.fabric.consent_needed(), "missing": wb.state.fabric.missing_scopes, "dialog": dialog_name(&wb.state.dialog)}))
        }
        "focus_editor" => {
            if let Some(t) = wb.state.active_mut() {
                t.editor.request_focus = true;
                for s in t.run.iter_mut().flat_map(|r| r.result_sets.iter_mut()) {
                    s.grid.focused = false;
                }
            }
            ActionResult::ok()
        }
        "dismiss_dialog" => {
            wb.state.dialog = crate::state::Dialog::None;
            ActionResult::ok()
        }
        "notebook" => {
            use cobalt_notebook::{CellKind, CellLanguage};
            let Some(action) = arg_str(args, "action") else { return ActionResult::BadArgs("action is required".into()) };
            let idx = wb.state.active_tab;
            let is_nb = idx.map(|i| wb.state.tabs[i].is_notebook()).unwrap_or(false);
            match action.as_str() {
                "new" => {
                    let lang = match arg_str(args, "language").as_deref() {
                        Some("pyspark") | Some("python") => CellLanguage::Python,
                        _ => CellLanguage::Sql,
                    };
                    let i = with_ctx(wb, front, |s, cx| crate::notebook::new_tab(s, cx, lang));
                    ActionResult::with(&json!({"tab": i}))
                }
                "open" => {
                    let Some(path) = arg_str(args, "path") else { return ActionResult::BadArgs("path is required".into()) };
                    let ok = with_ctx(wb, front, |s, cx| crate::notebook::open_path(s, cx, std::path::PathBuf::from(path)));
                    ActionResult::with(&json!({"opened": ok, "tab": wb.state.active_tab}))
                }
                "open_fabric" => {
                    // {item: id or display name, copy?}
                    let Some(item) = arg_str(args, "item") else { return ActionResult::BadArgs("item is required".into()) };
                    let copy = args.and_then(|a| a.get("copy")).and_then(|v| v.as_bool()).unwrap_or(false);
                    let id = wb.state.fabric.notebooks.values().filter_map(|l| l.get()).flatten().find(|n| n.id == item || n.display_name.eq_ignore_ascii_case(&item)).map(|n| n.id.clone());
                    let Some(id) = id else { return ActionResult::BadArgs("unknown notebook (expand the workspace in the Fabric panel first)".into()) };
                    with_ctx(wb, front, |s, cx| crate::fabric::open_notebook(s, cx, &id, copy));
                    ActionResult::ok()
                }
                _ if !is_nb => ActionResult::Rejected("the active tab is not a notebook".into()),
                "save" => {
                    let i = idx.unwrap();
                    if let Some(p) = arg_str(args, "path") {
                        wb.state.tabs[i].file_path = Some(std::path::PathBuf::from(p));
                    }
                    with_ctx(wb, front, |s, cx| crate::notebook::save(s, cx, i, false));
                    ActionResult::with(&json!({"dirty": wb.state.tabs[i].is_dirty(), "file_path": wb.state.tabs[i].file_path}))
                }
                "cells" => ActionResult::with(&state_json(wb, front)["tabs"][idx.unwrap()]["cells"]),
                "set_lakehouse" => {
                    // {workspace?, lakehouse?, write_mode?}: workspace/lakehouse by id or name; omit workspace to unbind
                    let i = idx.unwrap();
                    let ws_arg = arg_str(args, "workspace");
                    let Some(ws_arg) = ws_arg else {
                        crate::notebook::set_fabric(&mut wb.state, i, None);
                        return ActionResult::ok();
                    };
                    let ws_id = wb.state.fabric.workspaces.get().and_then(|v| v.iter().find(|w| w.id == ws_arg || w.display_name.eq_ignore_ascii_case(&ws_arg)).map(|w| w.id.clone()));
                    let Some(ws_id) = ws_id else { return ActionResult::BadArgs("unknown workspace (load the Fabric panel first)".into()) };
                    let lh_id = match arg_str(args, "lakehouse") {
                        Some(l) => match wb.state.fabric.lakehouses(&ws_id).and_then(|v| v.into_iter().find(|(n, id)| *id == l || n.eq_ignore_ascii_case(&l)).map(|(_, id)| id)) {
                            Some(id) => Some(id),
                            None => return ActionResult::BadArgs("unknown lakehouse (workspace items not loaded?)".into()),
                        },
                        None => None,
                    };
                    let current_mode = wb.state.tabs[i].notebook.as_deref().and_then(|nb| nb.fabric.as_ref().map(|f| f.write_mode.clone())).unwrap_or_else(|| "sandbox".into());
                    let write_mode = arg_str(args, "write_mode").unwrap_or(current_mode);
                    let preload = args.and_then(|a| a.get("preload")).and_then(|v| v.as_bool()).unwrap_or(false);
                    // the lakehouse's remembered policy: preload (none|last|all) and keep_clones
                    if let Some(id) = lh_id.clone() {
                        let policy_arg = args.and_then(|a| a.get("preload_policy")).and_then(|v| v.as_str()).map(str::to_string);
                        let preload_given = args.and_then(|a| a.get("preload")).is_some();
                        let keep = args.and_then(|a| a.get("keep_clones")).and_then(|v| v.as_bool());
                        with_ctx(wb, front, |_, cx| {
                            let mut p = crate::notebook::lakehouse_policy(cx, &id);
                            let mut touched = false;
                            if let Some(v) = policy_arg {
                                p.preload = v;
                                touched = true;
                            } else if preload {
                                p.preload = "all".into();
                                touched = true;
                            } else if preload_given {
                                p.preload = String::new();
                                touched = true;
                            }
                            if let Some(k) = keep {
                                p.keep_clones = k;
                                touched = true;
                            }
                            if touched {
                                crate::notebook::set_lakehouse_policy(cx, &id, &p);
                            }
                        });
                    }
                    crate::notebook::set_fabric(&mut wb.state, i, Some(crate::state::NotebookFabric { workspace_id: ws_id, lakehouse_id: lh_id, write_mode, preload }));
                    ActionResult::ok()
                }
                "save_fabric" => {
                    let i = idx.unwrap();
                    if wb.state.tabs[i].fabric_item.is_none() {
                        return ActionResult::Rejected("this notebook is not bound to a Fabric item".into());
                    }
                    with_ctx(wb, front, |s, cx| crate::fabric::save_notebook(s, cx, i));
                    ActionResult::ok()
                }
                "set_kernel" => {
                    let k = match arg_str(args, "kernel").as_deref() {
                        Some("spark") => crate::state::NotebookKernel::Spark,
                        _ => crate::state::NotebookKernel::Connection,
                    };
                    crate::notebook::set_kernel(&mut wb.state, idx.unwrap(), k);
                    ActionResult::ok()
                }
                "set_cell" => {
                    let (Some(ci), Some(text)) = (arg_usize(args, "index"), arg_str(args, "text")) else { return ActionResult::BadArgs("index and text are required".into()) };
                    let nb = wb.state.tabs[idx.unwrap()].notebook.as_deref_mut().unwrap();
                    let Some(cell) = nb.nb.cells.get_mut(ci) else { return ActionResult::BadArgs("no such cell".into()) };
                    cell.source = text;
                    nb.cells[ci].editor.cursors.clamp(cell.source.chars().count());
                    nb.dirty = true;
                    wb.host.request_repaint();
                    ActionResult::ok()
                }
                "add_cell" => {
                    let i = idx.unwrap();
                    let kind = match arg_str(args, "kind").as_deref() {
                        Some("markdown") => CellKind::Markdown,
                        _ => CellKind::Code,
                    };
                    let n = wb.state.tabs[i].notebook.as_deref().map(|nb| nb.cells.len()).unwrap_or(0);
                    let at = arg_usize(args, "at").unwrap_or(n);
                    let r = crate::notebook::insert_cell(&mut wb.state, i, at, kind, false);
                    if let Some(text) = arg_str(args, "text") {
                        if let (Some(at), Some(nb)) = (r, wb.state.tabs[i].notebook.as_deref_mut()) {
                            nb.nb.cells[at].source = text;
                        }
                    }
                    wb.host.request_repaint();
                    ActionResult::with(&json!({"index": r}))
                }
                "delete_cell" => {
                    let Some(ci) = arg_usize(args, "index") else { return ActionResult::BadArgs("index is required".into()) };
                    crate::notebook::delete_cell(&mut wb.state, idx.unwrap(), ci);
                    ActionResult::ok()
                }
                "move_cell" => {
                    let Some(ci) = arg_usize(args, "index") else { return ActionResult::BadArgs("index is required".into()) };
                    let delta = args.and_then(|a| a.get("delta")).and_then(|v| v.as_i64()).unwrap_or(1) as isize;
                    crate::notebook::move_cell(&mut wb.state, idx.unwrap(), ci, delta);
                    ActionResult::ok()
                }
                "set_kind" => {
                    let Some(ci) = arg_usize(args, "index") else { return ActionResult::BadArgs("index is required".into()) };
                    let kind = match arg_str(args, "kind").as_deref() {
                        Some("markdown") => CellKind::Markdown,
                        _ => CellKind::Code,
                    };
                    crate::notebook::set_kind(&mut wb.state, idx.unwrap(), ci, kind);
                    ActionResult::ok()
                }
                "set_parameters" => {
                    // {index, on?: true}: the parameters cell (Fabric's `parameters` tag)
                    let Some(ci) = arg_usize(args, "index") else { return ActionResult::BadArgs("index is required".into()) };
                    let on = args.and_then(|a| a.get("on")).and_then(|v| v.as_bool()).unwrap_or(true);
                    crate::notebook::set_parameters(&mut wb.state, idx.unwrap(), ci, on);
                    ActionResult::with(&json!({"parameters": crate::notebook::parameters_of(&wb.state, idx.unwrap()).map(|(i, a)| json!({"index": i, "assignments": a}))}))
                }
                "parameters" => ActionResult::with(&json!({"parameters": crate::notebook::parameters_of(&wb.state, idx.unwrap()).map(|(i, a)| json!({"index": i, "assignments": a}))})),
                "run_with_parameters" => {
                    // {params: {name: "value expression", ...}}: every code cell, the overrides appended to the parameters cell for this run
                    let params: Vec<(String, String)> = args.and_then(|a| a.get("params")).and_then(|v| v.as_object()).map(|m| m.iter().map(|(k, v)| (k.clone(), match v { Value::String(s) => s.clone(), other => other.to_string() })).collect()).unwrap_or_default();
                    let i = idx.unwrap();
                    with_ctx(wb, front, |s, cx| crate::notebook::run_with_parameters(s, cx, i, params));
                    ActionResult::ok()
                }
                "chart" => {
                    // {index (cell), set?, kind?, x?, y?, agg?, top_n?, bins?, stacked?, horizontal?, off?, keep?}: a cell result's chart; `keep` captures the picture into the outputs
                    let Some(ci) = arg_usize(args, "index") else { return ActionResult::BadArgs("index is required".into()) };
                    let set = arg_usize(args, "set").unwrap_or(0);
                    let fmt = wb.state.formatter.clone();
                    let i = idx.unwrap();
                    let Some(v) = wb.state.tabs[i].notebook.as_deref_mut().and_then(|nb| nb.cells.get_mut(ci)).and_then(|c| c.run.as_mut()).and_then(|r| r.result_sets.get_mut(set)) else { return ActionResult::BadArgs("no such cell result set".into()) };
                    let state = match apply_chart_args(v, args, &fmt) {
                        Ok(s) => s,
                        Err(e) => return ActionResult::BadArgs(e),
                    };
                    if args.and_then(|a| a.get("keep")).and_then(|b| b.as_bool()) == Some(true) {
                        let cell_id = wb.state.tabs[i].notebook.as_deref().map(|nb| nb.cells[ci].id.clone()).unwrap_or_default();
                        with_ctx(wb, front, |s, cx| crate::notebook::results_action(s, cx, i, ci, crate::actions::ResultsAction::CaptureChart { set, purpose: crate::state::CapturePurpose::Cell { cell_id } }));
                    }
                    wb.host.request_repaint();
                    ActionResult::with(&state)
                }
                "add_pip_packages" => {
                    let Some(ci) = arg_usize(args, "index") else { return ActionResult::BadArgs("index is required".into()) };
                    let i = idx.unwrap();
                    with_ctx(wb, front, |s, cx| crate::notebook::add_pip_packages(s, cx, i, ci));
                    ActionResult::ok()
                }
                "select" => {
                    let Some(ci) = arg_usize(args, "index") else { return ActionResult::BadArgs("index is required".into()) };
                    let nb = wb.state.tabs[idx.unwrap()].notebook.as_deref_mut().unwrap();
                    if ci >= nb.cells.len() {
                        return ActionResult::BadArgs("no such cell".into());
                    }
                    nb.selected = ci;
                    if args.and_then(|a| a.get("focus")).and_then(|v| v.as_bool()).unwrap_or(false) {
                        nb.cells[ci].editor.request_focus = true;
                        if nb.nb.cells[ci].kind == CellKind::Markdown {
                            nb.cells[ci].md_editing = true;
                        }
                    }
                    wb.host.request_repaint();
                    ActionResult::ok()
                }
                "md_edit" => {
                    let Some(ci) = arg_usize(args, "index") else { return ActionResult::BadArgs("index is required".into()) };
                    let editing = args.and_then(|a| a.get("editing")).and_then(|v| v.as_bool()).unwrap_or(true);
                    let nb = wb.state.tabs[idx.unwrap()].notebook.as_deref_mut().unwrap();
                    if let Some(c) = nb.cells.get_mut(ci) {
                        c.md_editing = editing;
                    }
                    wb.host.request_repaint();
                    ActionResult::ok()
                }
                "run" => {
                    let i = idx.unwrap();
                    let n = wb.state.tabs[i].notebook.as_deref().map(|nb| nb.cells.len()).unwrap_or(0);
                    let cells: Vec<usize> = match args.and_then(|a| a.get("cells")) {
                        Some(Value::Array(a)) => a.iter().filter_map(|v| v.as_u64()).map(|v| v as usize).collect(),
                        Some(Value::String(s)) if s == "all" => (0..n).collect(),
                        _ => match arg_usize(args, "index") {
                            Some(ci) => vec![ci],
                            None => (0..n).collect(),
                        },
                    };
                    with_ctx(wb, front, |s, cx| crate::notebook::run_cells(s, cx, i, cells));
                    ActionResult::ok()
                }
                "cancel" => {
                    let i = idx.unwrap();
                    with_ctx(wb, front, |s, cx| crate::notebook::cancel(s, cx, i));
                    ActionResult::ok()
                }
                "dequeue" => {
                    let Some(ci) = arg_usize(args, "index") else { return ActionResult::BadArgs("index is required".into()) };
                    crate::notebook::dequeue(&mut wb.state, idx.unwrap(), ci);
                    ActionResult::ok()
                }
                "run_selection" => {
                    // {index?, selection?: [start_char, end_char]} — runs the cell's selected span (or sets one first)
                    let i = idx.unwrap();
                    let ci = arg_usize(args, "index").or_else(|| wb.state.tabs[i].notebook.as_deref().map(|nb| nb.selected)).unwrap_or(0);
                    if let Some(sel) = args.and_then(|a| a.get("selection")).and_then(|v| v.as_array()) {
                        if let (Some(a), Some(b)) = (sel.first().and_then(|v| v.as_u64()), sel.get(1).and_then(|v| v.as_u64())) {
                            if let Some(cs) = wb.state.tabs[i].notebook.as_deref_mut().and_then(|nb| nb.cells.get_mut(ci)) {
                                cs.editor.cursors.set_single(crate::editor_core::Sel::range(a as usize, b as usize));
                            }
                        }
                    }
                    with_ctx(wb, front, |s, cx| crate::notebook::run_selection(s, cx, i, ci));
                    ActionResult::ok()
                }
                "clear_outputs" => {
                    crate::notebook::clear_outputs(&mut wb.state, idx.unwrap(), arg_usize(args, "index"));
                    ActionResult::ok()
                }
                "export" => {
                    let (Some(kind), Some(path)) = (arg_str(args, "kind"), arg_str(args, "path")) else { return ActionResult::BadArgs("kind and path are required".into()) };
                    let kind = if kind == "html" { crate::notebook::ExportKind::Html } else { crate::notebook::ExportKind::Markdown };
                    let i = idx.unwrap();
                    with_ctx(wb, front, |s, cx| crate::notebook::export(s, cx, i, kind, Some(std::path::PathBuf::from(path))));
                    ActionResult::ok()
                }
                other => ActionResult::BadArgs(format!("unknown notebook action {other}")),
            }
        }
        "fabric_notebooks" => {
            // {workspace?: id or name} → notebooks listed so far (loads the workspace when needed)
            let ws = arg_str(args, "workspace");
            let ws_id = ws.as_ref().and_then(|w| wb.state.fabric.workspaces.get().and_then(|v| v.iter().find(|x| x.id == *w || x.display_name.eq_ignore_ascii_case(w)).map(|x| x.id.clone())));
            if let Some(id) = &ws_id {
                if !wb.state.fabric.items.contains_key(id) {
                    let id2 = id.clone();
                    with_ctx(wb, front, |s, cx| crate::fabric::load_items(s, cx, &id2));
                }
            }
            let list: Vec<Value> = wb.state.fabric.notebooks.iter().filter(|(k, _)| ws_id.as_ref().map(|w| *k == w).unwrap_or(true)).flat_map(|(ws, l)| l.get().into_iter().flatten().map(move |n| json!({"id": n.id, "name": n.display_name, "workspace_id": ws}))).collect();
            let loading: Vec<&String> = wb.state.fabric.notebooks.iter().filter(|(_, l)| l.is_loading()).map(|(k, _)| k).collect();
            ActionResult::with(&json!({"notebooks": list, "loading": loading, "fabric_status": format!("{:?}", wb.state.fabric.status()), "workspaces": wb.state.fabric.workspaces.get().map(|v| v.iter().map(|w| json!({"id": w.id, "name": w.display_name})).collect::<Vec<_>>())}))
        }
        "fabric_scopes" => {
            // the scopes granted on the cached Fabric API token (diagnostics)
            let Some(slot) = wb.state.fabric.slot else { return ActionResult::Rejected("not signed in to Fabric".into()) };
            let tenant = wb.settings.connections.entra_default_tenant.clone().filter(|s| !s.trim().is_empty());
            let resolver = wb.resolver.clone();
            let r = wb.session.handle().block_on(async move { resolver.resource_token_silent(slot, cobalt_auth::provider::FABRIC_API_RESOURCE, tenant.as_deref()).await });
            match r {
                Ok(Some(ts)) => ActionResult::with(&json!({"scopes": ts.access.scope, "missing": cobalt_auth::provider::missing_fabric_scopes(&ts.access.scope), "expires_at": ts.access.expires_at.to_rfc3339(), "account": ts.account.username, "consent_needed": wb.state.fabric.consent_needed(), "admin_consent_url": wb.state.fabric.admin_consent_url})),
                Ok(None) => ActionResult::with(&json!({"scopes": null})),
                Err(e) => ActionResult::Rejected(e.to_string()),
            }
        }
        "shadows" => {
            // {action: status|discard|discard_written|restore, table?}
            let action = arg_str(args, "action").unwrap_or_else(|| "status".into());
            match action.as_str() {
                "status" => crate::notebook::refresh_shadows(&mut wb.state),
                "peek" => {}
                "preload_status" => crate::notebook::shadows_action(&mut wb.state, "preload_status", json!({})),
                "discard_table" => {
                    let Some(t) = arg_str(args, "table") else { return ActionResult::BadArgs("table is required".into()) };
                    crate::notebook::shadows_action(&mut wb.state, "discard_shadow", json!({"table": t}));
                }
                "discard" => crate::notebook::shadows_action(&mut wb.state, "discard_shadow", json!({})),
                "discard_written" => crate::notebook::shadows_action(&mut wb.state, "discard_shadow", json!({"only": "written"})),
                "restore" => {
                    let Some(t) = arg_str(args, "table") else { return ActionResult::BadArgs("table is required".into()) };
                    crate::notebook::shadows_action(&mut wb.state, "restore_shadow", json!({"table": t, "version": args.and_then(|a| a.get("version")).and_then(|v| v.as_u64()).unwrap_or(0)}));
                }
                other => return ActionResult::BadArgs(format!("unknown shadows action {other}")),
            }
            wb.state.shadows.open = true;
            wb.host.request_repaint();
            let sh = &wb.state.shadows;
            ActionResult::with(&json!({"loading": sh.loading, "status": sh.status, "error": sh.error, "note": sh.note}))
        }
        "lakehouse_pane" => {
            // {action: show|state|select|expand|pull|remove_local|mount|discard|refresh|insert, path?, lakehouse?, table?, code?}
            use crate::actions::LakehouseAction as A;
            let action = arg_str(args, "action").unwrap_or_else(|| "state".into());
            let path = arg_str(args, "path").unwrap_or_default();
            let act: Option<A> = match action.as_str() {
                "show" => {
                    wb.state.sidebar_visible = true;
                    wb.state.sidebar_view = crate::state::SidebarView::Lakehouse;
                    None
                }
                "state" => None,
                "select" => wb.state.fabric.lakehouses(&wb.state.lakehouse_pane.selected.as_ref().map(|(w, _, _)| w.clone()).unwrap_or_default()).and_then(|v| v.into_iter().find(|(n, id)| *id == path || n.eq_ignore_ascii_case(&path)).map(|(_, id)| A::Select(id))),
                "expand" => Some(A::ExpandFiles(path)),
                "pull" => Some(A::Pull(path)),
                "remove_local" => Some(A::RemoveLocal(path)),
                "mount" => Some(A::Mount(arg_str(args, "lakehouse").unwrap_or_default(), arg_str(args, "table").unwrap_or_default())),
                "discard" => Some(A::Discard(arg_str(args, "table").unwrap_or_default())),
                "refresh" => Some(A::Refresh),
                "insert" => Some(A::InsertCell(arg_str(args, "code").unwrap_or_default())),
                other => return ActionResult::BadArgs(format!("unknown lakehouse_pane action {other}")),
            };
            with_ctx(wb, front, |state, cx| {
                crate::notebook::lakehouse_pane_shown(state, cx);
                if let Some(a) = act {
                    crate::notebook::lakehouse_action(state, cx, a);
                }
            });
            wb.host.request_repaint();
            let p = &wb.state.lakehouse_pane;
            ActionResult::with(&json!({
                "selected": p.selected.as_ref().map(|(w, n, i)| json!({"workspace_id": w, "lakehouse": n, "lakehouse_id": i})),
                "tables": p.tables.as_ref().map(|r| match r { Ok(v) => json!(v.iter().map(|t| t.rel_path()).collect::<Vec<_>>()), Err(e) => json!({"error": e}) }),
                "tables_loading": p.tables_loading,
                "files": p.files.iter().map(|(k, v)| (k.clone(), match v { Ok(es) => json!(es.iter().map(|e| json!({"name": e.name, "dir": e.is_dir, "size": e.size})).collect::<Vec<_>>()), Err(e) => json!({"error": e}) })).collect::<serde_json::Map<_, _>>(),
                "files_loading": p.files_loading.iter().cloned().collect::<Vec<_>>(),
                "expanded": p.expanded.iter().cloned().collect::<Vec<_>>(),
                "mirror": p.mirror,
                "note": p.note,
            }))
        }
        "settings" => {
            // {set: {"spark.idle_minutes": 1, "spark.lifecycle": "idle", ...}} — dotted paths into the settings document
            let Some(set) = args.and_then(|a| a.get("set")).and_then(|v| v.as_object()).cloned() else { return ActionResult::BadArgs("set is required".into()) };
            let mut doc = serde_json::to_value(&wb.settings).unwrap_or(Value::Null);
            for (path, value) in set {
                let (parent, leaf) = match path.rsplit_once('.') {
                    Some((p, l)) => (format!("/{}", p.replace('.', "/")), l.to_string()),
                    None => (String::new(), path.clone()),
                };
                let target = if parent.is_empty() { Some(&mut doc) } else { doc.pointer_mut(&parent) };
                match target.and_then(|t| t.as_object_mut()) {
                    Some(o) => {
                        o.insert(leaf, value.clone());
                    }
                    None => return ActionResult::BadArgs(format!("settings: no section {parent}")),
                }
            }
            match serde_json::from_value::<cobalt_core::Settings>(doc) {
                Ok(new) => front.apply_settings(wb, new),
                Err(e) => return ActionResult::BadArgs(format!("settings: {e}")),
            }
            ActionResult::with(&json!({"spark": {"engine": wb.settings.spark.engine, "lifecycle": wb.settings.spark.lifecycle, "idle_minutes": wb.settings.spark.idle_minutes, "early_start": wb.settings.spark.early_start}}))
        }
        "kernel" => {
            let action = arg_str(args, "action").unwrap_or_else(|| "status".into());
            match action.as_str() {
                "status" => {}
                "start" => {
                    if crate::kernel::start(&mut wb.state.kernel, &wb.settings, &wb.paths, &wb.host, None).is_err() {
                        return ActionResult::Rejected("runtime not provisioned".into());
                    }
                }
                "stop" => crate::kernel::stop(&mut wb.state.kernel),
                "restart" => front.run_command(wb, Command::KernelRestart),
                "interrupt" => {
                    let a = crate::kernel::interrupt(&mut wb.state.kernel);
                    wb.state.recent_toasts.push_back(format!("interrupt: {a:?}"));
                }
                "log" => wb.state.kernel.log_open = !wb.state.kernel.log_open,
                // any worker method on the data socket; the reply lands in kernel.last_call
                "call" => {
                    let Some(method) = arg_str(args, "method") else { return ActionResult::BadArgs("method is required".into()) };
                    let params = args.and_then(|a| a.get("params")).cloned().unwrap_or(json!({}));
                    wb.state.kernel.last_call = None;
                    if !crate::kernel::call(&mut wb.state.kernel, "agent-call", &method, params) {
                        return ActionResult::Rejected("the Spark session is not ready".into());
                    }
                }
                "full_log" => return ActionResult::with(&json!({"log": wb.state.kernel.log.iter().cloned().collect::<Vec<_>>()})),
                other => return ActionResult::BadArgs(format!("unknown kernel action {other}")),
            }
            wb.host.request_repaint();
            {
                let mut v = kernel_json(&wb.state.kernel);
                v["preload"] = wb.state.shadows.preload.clone().unwrap_or(Value::Null);
                ActionResult::with(&v)
            }
        }
        "runtime" => {
            use crate::runtime::RuntimeAction;
            let action = arg_str(args, "action").unwrap_or_else(|| "status".into());
            let a = match action.as_str() {
                "status" => None,
                "install" => Some(RuntimeAction::Install),
                "smoke" => Some(RuntimeAction::SmokeTest),
                "cancel" => Some(RuntimeAction::Cancel),
                "remove" => Some(RuntimeAction::Remove),
                "refresh" => Some(RuntimeAction::Refresh),
                "libraries" => Some(RuntimeAction::InstallLibraries),
                other => return ActionResult::BadArgs(format!("unknown runtime action {other}")),
            };
            if let Some(a) = a {
                if let Some(err) = crate::runtime::action(&mut wb.state.runtime, &wb.settings, &wb.paths, &wb.host, a) {
                    return ActionResult::Rejected(err);
                }
            } else if wb.state.runtime.status.is_none() {
                crate::runtime::refresh_status(&mut wb.state.runtime, &wb.settings, &wb.paths, &wb.host);
            }
            let r = &wb.state.runtime;
            let comp = |c: &cobalt_runtime::ComponentState| match c {
                cobalt_runtime::ComponentState::Managed { detail } => json!({"state": "managed", "detail": detail}),
                cobalt_runtime::ComponentState::Adopted { detail } => json!({"state": "adopted", "detail": detail}),
                cobalt_runtime::ComponentState::Missing { reason } => json!({"state": "missing", "detail": reason}),
            };
            ActionResult::with(&json!({
                "dir": crate::runtime::dirs(&wb.settings, &wb.paths).root.to_string_lossy(),
                "profile": wb.settings.spark.profile,
                "engine": wb.settings.spark.engine,
                "pending": r.status_pending,
                "status": r.status.as_ref().map(|s| json!({
                    "engine": s.engine.key(), "package_version": s.package_version,
                    "roster": s.roster.as_ref().map(|r| json!({"profile": r.profile, "installed": r.installed, "total": r.total, "missing": r.missing, "mismatched": r.mismatched, "variants": r.variants, "failed": r.failed, "complete": r.complete()})),
                    "ready": s.is_ready(), "warm": s.warm, "spark_version": s.spark_version,
                    "uv": comp(&s.uv), "python": comp(&s.python), "env": comp(&s.env), "jdk": comp(&s.jdk),
                    "jdk_candidates": s.jdk_candidates.iter().map(|c| c.label()).collect::<Vec<_>>(),
                    "disk_bytes": s.disk_bytes, "mirror_bytes": s.mirror_bytes, "last_error": s.last_error,
                    "health": s.health.as_ref().map(|h| json!({"ok": h.ok, "problems": h.problems, "warnings": h.warnings, "profile": h.profile, "protocol_version": h.protocol_version})),
                })),
                "job": r.job.as_ref().map(|j| json!({"kind": format!("{:?}", j.kind), "step": j.step.as_ref().map(|(s, l)| format!("{s:?}: {l}")), "bytes": j.bytes, "elapsed_s": j.started.elapsed().as_secs(), "log_tail": j.log.iter().rev().take(15).cloned().collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>()})),
                "last_result": r.last_result.as_ref().map(|x| match x { Ok(m) => json!({"ok": m}), Err(e) => json!({"error": e}) }),
                "last_smoke": r.last_smoke,
            }))
        }
        "run_state" => {
            let Some(t) = wb.state.active() else { return ActionResult::BadArgs("no active tab".into()) };
            let st = t.run.as_ref().map(|r| match r.state {
                RunViewState::Running => "running",
                RunViewState::Paused => "paused",
                RunViewState::Cancelling => "cancelling",
                RunViewState::Done => "done",
                RunViewState::Failed => "failed",
                RunViewState::Cancelled => "cancelled",
            });
            ActionResult::with(&json!({"state": st, "connection": matches!(t.conn, ConnState::Connected{..})}))
        }
        _ => ActionResult::Unhandled,
    }
}

/// The editor groups for `state.layout`: the split tree and each group's tabs as indices.
pub fn layout_json(state: &crate::state::AppState) -> Value {
    use crate::layout::{Axis, Node};
    fn node(n: &Node) -> Value {
        match n {
            Node::Group(g) => json!({"group": g.0}),
            Node::Split { axis, children, ratios } => json!({"split": match axis { Axis::Row => "row", Axis::Col => "col" }, "children": children.iter().map(node).collect::<Vec<_>>(), "ratios": ratios}),
        }
    }
    let groups: Vec<Value> = state
        .layout
        .groups_in_order()
        .into_iter()
        .map(|g| {
            let grp = state.layout.group(g).cloned().unwrap_or_default();
            let rect = state.group_rects.get(&g).map(|r| vec![r.left(), r.top(), r.right(), r.bottom()]);
            json!({"id": g.0, "tabs": grp.tabs.iter().filter_map(|t| state.tab_index(*t)).collect::<Vec<_>>(), "active": grp.active.and_then(|t| state.tab_index(t)), "maximized": state.layout.maximized() == Some(g), "rect": rect})
        })
        .collect();
    json!({"root": node(state.layout.root()), "groups": groups, "active_group": state.layout.active_group().0})
}
