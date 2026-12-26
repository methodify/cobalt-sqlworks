//! The Servers tree's context menus, as data (built from the state when a row is drawn) and then
//! as gpui-kit `PopupMenu`s. Entries and their wording follow the egui tree.

use super::model;
use super::tree::{Row, RowKind};
use crate::app::CobaltView;
use cobalt_core::{EngineFamily, ObjectKind};
use cobalt_driver::ScriptKind;
use cobalt_workbench::actions::TreeAction;
use cobalt_workbench::ops;
use cobalt_workbench::querystore::View;
use cobalt_workbench::state::{AppState, Folder};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::*;
use std::rc::Rc;

/// What a menu entry does.
#[derive(Clone, Debug)]
pub enum Act {
    Tree(TreeAction),
    /// Show (and open the folder) or hide and clear a folder's own filter box.
    FolderFilter { profile: cobalt_core::ProfileId, database: String, folder: Folder },
    /// Straight to the clipboard, no toast (egui's `ctx.copy_text`).
    Clipboard(String),
}

#[derive(Clone, Debug)]
pub enum Item {
    Act { label: String, act: Act, danger: bool, checked: Option<bool> },
    Sep,
    Sub(String, Vec<Item>),
}

impl Item {
    pub fn checked(mut self, on: bool) -> Item {
        if let Item::Act { checked, .. } = &mut self {
            *checked = Some(on);
        }
        self
    }
    pub fn danger(mut self) -> Item {
        if let Item::Act { danger, .. } = &mut self {
            *danger = true;
        }
        self
    }
}

pub fn it(label: impl Into<String>, a: TreeAction) -> Item {
    Item::Act { label: label.into(), act: Act::Tree(a), danger: false, checked: None }
}

/// The row's context menu (empty: the row has none).
pub fn items(state: &AppState, row: &Row, spark_ready: bool, spark_starting: bool, features: &cobalt_core::FeatureSettings) -> Vec<Item> {
    match &row.kind {
        RowKind::SparkRoot => {
            let session = if !spark_ready && !spark_starting { it("Start session", TreeAction::SparkSession(true)) } else { it("Stop session", TreeAction::SparkSession(false)) };
            vec![it("New Spark SQL query", TreeAction::SparkQuery(None)), Item::Sep, session]
        }
        RowKind::SparkEntry(e) => vec![it("New Spark SQL query", TreeAction::SparkQuery(Some(e.clone())))],
        RowKind::LocalRoot => vec![it("New local query", TreeAction::LocalQuery(None))],
        RowKind::LocalTable { name, is_result, is_scratch } => {
            let mut v = vec![
                it("Query (SELECT * … LIMIT 100)", TreeAction::LocalQuery(Some(name.clone()))),
                it("Explore (pivot builder)", TreeAction::LocalExplore(name.clone())),
                it("Diff with…", TreeAction::LocalDiff(name.clone())),
            ];
            if *is_result {
                v.push(it("Reveal the tab", TreeAction::LocalReveal(name.clone())));
            }
            v.push(if *is_scratch { it("Delete the scratch table", TreeAction::LocalDeleteScratch(name.clone())) } else { it("Rename…", TreeAction::LocalRename(name.clone())) });
            v
        }
        RowKind::TabularRoot => vec![it("Add an endpoint…", TreeAction::TabularAdd)],
        RowKind::TabularServer(i) => {
            let Some(p) = state.tabular.profiles.get(*i) else { return vec![] };
            vec![
                it("Refresh", TreeAction::TabularRefresh(p.id)),
                it("Edit…", TreeAction::TabularEdit(p.id)),
                Item::Act { label: "Copy connection string".into(), act: Act::Clipboard(p.target.connection_string()), danger: false, checked: None },
                Item::Sep,
                it("Remove", TreeAction::TabularRemove(p.id)),
            ]
        }
        RowKind::TabularModel(i, m) => {
            let Some(p) = state.tabular.profiles.get(*i) else { return vec![] };
            vec![it("New DAX query", TreeAction::TabularQuery(p.id, m.clone())), it("Explore", TreeAction::TabularExplore(p.id, m.clone()))]
        }
        RowKind::Model(m) => model::menu(m, state.model_show_hidden),
        RowKind::Group(id) => vec![
            it("New connection in this group", TreeAction::NewConnection { group: Some(*id) }),
            it("Edit group…", TreeAction::EditGroup(*id)),
            it("Delete group", TreeAction::DeleteGroup(*id)),
        ],
        RowKind::Server(id) => server(state, *id, features.bacpac_transfer),
        RowKind::Database { profile, database } => {
            let mut v = vec![
                it("New Query", TreeAction::NewQuery { profile: *profile, database: Some(database.clone()) }),
                it("Refresh", TreeAction::RefreshDatabase { profile: *profile, database: database.clone() }),
            ];
            if !is_bacpac(state, *profile) {
                v.push(it("Import data from file…", TreeAction::ImportFile { profile: *profile, database: database.clone() }));
            }
            if features.dacpac && state.library.servers.get(profile).and_then(|n| n.engine.as_ref()).is_some_and(cobalt_workbench::dacpac::supports) {
                v.push(it("Extract dacpac…", TreeAction::ExtractDacpac { profile: *profile, database: database.clone() }));
                v.push(it("Publish dacpac…", TreeAction::PublishDacpac { profile: *profile, database: database.clone() }));
            }
            if features.bacpac_transfer && state.library.servers.get(profile).and_then(|n| n.engine.as_ref()).is_some_and(cobalt_workbench::dacpac::supports) {
                v.push(it("Export bacpac…", TreeAction::ExportBacpac { profile: *profile, database: database.clone() }));
            }
            if features.query_store && state.library.servers.get(profile).and_then(|n| n.engine.as_ref()).is_some_and(cobalt_workbench::querystore::supports) {
                v.push(Item::Sub("Query Store".into(), View::ALL.iter().map(|view| it(view.label(), TreeAction::QueryStore { profile: *profile, database: database.clone(), view: *view })).collect()));
            }
            v.push(it("Copy name", TreeAction::CopyText(database.clone())));
            v
        }
        RowKind::Folder { profile, database, folder, .. } => {
            if matches!(folder, Folder::Programmability | Folder::Schemas) {
                return vec![];
            }
            let open = state.library.servers.get(profile).and_then(|n| n.db_nodes.get(database)).map(|d| d.filter_open.contains(folder)).unwrap_or(false);
            vec![Item::Act { label: if open { "Hide filter" } else { "Filter…" }.into(), act: Act::FolderFilter { profile: *profile, database: database.clone(), folder: *folder }, danger: false, checked: None }]
        }
        RowKind::Schema { schema, group: false, .. } => vec![it("Copy name", TreeAction::CopyText(schema.clone()))],
        RowKind::Object { profile, obj, .. } => object(state, *profile, obj),
        RowKind::Column { name, kql } => vec![it("Copy name", TreeAction::CopyText(name.clone())), it("Insert into editor", TreeAction::InsertIntoEditor(if *kql { cobalt_sql::kql::quote_name(name) } else { cobalt_core::quote_ident(name) }))],
        RowKind::Key { name } | RowKind::Index { name } => vec![it("Copy name", TreeAction::CopyText(name.clone()))],
        _ => vec![],
    }
}

fn server(state: &AppState, id: cobalt_core::ProfileId, transfer: bool) -> Vec<Item> {
    let lib = &state.library;
    let Some(p) = lib.profile(id) else { return vec![] };
    let node = lib.servers.get(&id);
    let connected = node.map(|n| n.creds.is_some()).unwrap_or(false);
    let bacpac = p.engine == EngineFamily::Bacpac;
    let kusto = p.engine == EngineFamily::Kusto;
    let mut v = vec![it("New Query", TreeAction::NewQuery { profile: id, database: None }), it("Dashboard", TreeAction::Dashboard(id))];
    if connected {
        let show_sys = node.map(|n| n.show_system_dbs).unwrap_or(false);
        v.push(it("Disconnect", TreeAction::DisconnectServer(id)));
        v.push(it("Refresh", TreeAction::RefreshServer(id)));
        if !kusto {
            v.push(it(if show_sys { "Hide system databases" } else { "Show system databases" }, TreeAction::ToggleSystemDbs(id)));
        }
        if (!p.is_file() || bacpac) && !kusto {
            v.push(it("Group objects by schema", TreeAction::ToggleGroupBySchema(id)).checked(node.map(|n| n.group_by_schema).unwrap_or(false)));
        }
    } else {
        v.push(it("Connect", TreeAction::ConnectServer(id)));
    }
    if connected && transfer && node.and_then(|n| n.engine.as_ref()).is_some_and(cobalt_workbench::dacpac::supports) {
        v.push(it("Import bacpac…", TreeAction::ImportBacpac { profile: id, database: None }));
    }
    if bacpac {
        v.push(it("Check file", TreeAction::CheckBacpac(id)));
    }
    v.push(Item::Sep);
    v.push(it("Edit connection…", TreeAction::EditProfile(id)));
    v.push(it("Copy server name", TreeAction::CopyText(p.server.clone())));
    let mut groups = vec![it("(no group)", TreeAction::MoveProfile { profile: id, group: None })];
    groups.extend(lib.groups.iter().map(|g| it(g.name.clone(), TreeAction::MoveProfile { profile: id, group: Some(g.id) })));
    v.push(Item::Sub("Move to group".into(), groups));
    v.push(Item::Sep);
    if id == ops::scratch_profile_id() {
        v.push(it("Empty scratch database…", TreeAction::EmptyScratch).danger());
    } else {
        v.push(it("Delete connection", TreeAction::DeleteProfile(id)).danger());
    }
    v
}

fn is_bacpac(state: &AppState, profile: cobalt_core::ProfileId) -> bool {
    state.library.profile(profile).is_some_and(|p| p.engine == EngineFamily::Bacpac)
}

pub(super) fn is_kusto(state: &AppState, profile: cobalt_core::ProfileId) -> bool {
    state.library.profile(profile).is_some_and(|p| p.engine == EngineFamily::Kusto)
}

/// The scripts for a Kusto object.
pub(crate) fn kusto_scripts(kind: ObjectKind) -> &'static [(ScriptKind, &'static str)] {
    match kind {
        // its create command alters one that exists
        ObjectKind::TableFunction => &[(ScriptKind::Create, "CREATE OR ALTER"), (ScriptKind::Drop, "DROP"), (ScriptKind::Execute, "query")],
        ObjectKind::Synonym => &[(ScriptKind::Drop, "DROP"), (ScriptKind::Select, "query")],
        ObjectKind::View => &[(ScriptKind::Create, "CREATE"), (ScriptKind::Alter, "ALTER"), (ScriptKind::Drop, "DROP"), (ScriptKind::Select, "query")],
        _ => &[(ScriptKind::Create, "CREATE"), (ScriptKind::Drop, "DROP"), (ScriptKind::Select, "query")],
    }
}

fn object(state: &AppState, profile: cobalt_core::ProfileId, obj: &cobalt_core::ObjectRef) -> Vec<Item> {
    let p = state.library.profile(profile);
    let is_file = p.map(|p| p.is_file()).unwrap_or(false);
    let k = obj.kind;
    let bacpac = is_bacpac(state, profile);
    let kusto = is_kusto(state, profile);
    // the rows of a bacpac are those of its tables
    let table_like = k == ObjectKind::Table || k == ObjectKind::View && !bacpac;
    let mut v = Vec::new();
    if table_like || matches!(k, ObjectKind::Synonym | ObjectKind::TableFunction) && !bacpac && !(kusto && k == ObjectKind::TableFunction) {
        v.push(it("Select Top 1000 Rows", TreeAction::SelectTop { profile, obj: obj.clone() }));
    }
    if table_like && !kusto {
        v.push(it("Explore (pivot builder, no SQL)", TreeAction::Explore { profile, obj: obj.clone() }));
    }
    v.push(it("New Query", TreeAction::NewQuery { profile, database: Some(obj.database.clone()) }));
    if (!is_file || bacpac) && table_like {
        v.push(it("Copy to SQLite file…", TreeAction::CopyToSqlite { profile, obj: obj.clone() }));
        v.push(it("Copy to DuckDB file…", TreeAction::CopyToDuckDb { profile, obj: obj.clone() }));
    }
    if k == ObjectKind::Table && !bacpac && !kusto && p.is_none_or(|p| p.engine != EngineFamily::Quack) {
        v.push(it("Edit Data", TreeAction::EditData { profile, obj: obj.clone() }));
    }
    if is_file && table_like {
        v.push(it("Query locally", TreeAction::LocalQuerySqlite { profile, obj: obj.clone() }));
    }
    v.push(Item::Sep);
    let kinds: &[(ScriptKind, &str)] = match k {
        ObjectKind::Table if bacpac => &[(ScriptKind::Create, "CREATE"), (ScriptKind::Select, "SELECT")],
        _ if bacpac => &[(ScriptKind::Create, "CREATE")],
        k if kusto => kusto_scripts(k),
        ObjectKind::Table => &[(ScriptKind::Create, "CREATE"), (ScriptKind::Drop, "DROP"), (ScriptKind::Select, "SELECT")],
        ObjectKind::View => &[(ScriptKind::Create, "CREATE"), (ScriptKind::Alter, "ALTER"), (ScriptKind::Drop, "DROP"), (ScriptKind::Select, "SELECT")],
        ObjectKind::Procedure | ObjectKind::ScalarFunction | ObjectKind::TableFunction | ObjectKind::AggregateFunction => &[(ScriptKind::Create, "CREATE"), (ScriptKind::Alter, "ALTER"), (ScriptKind::Drop, "DROP"), (ScriptKind::Execute, "EXECUTE")],
        _ => &[(ScriptKind::Create, "CREATE"), (ScriptKind::Drop, "DROP")],
    };
    v.push(Item::Sub("Script as".into(), kinds.iter().map(|(kind, label)| it(format!("{label} to new tab"), super::tree::script(profile, obj.clone(), *kind))).collect()));
    v.push(Item::Sep);
    let quoted = ops::quoted_object(p, obj);
    v.push(it("Copy name", TreeAction::CopyText(quoted.clone())));
    v.push(it("Insert name into editor", TreeAction::InsertIntoEditor(quoted)));
    v
}

/// Run a menu entry's action on the view.
pub fn run(v: &mut CobaltView, act: Act, window: &mut Window, cx: &mut Context<CobaltView>) {
    match act {
        Act::Tree(a) => {
            let editor_bound = matches!(a, TreeAction::NewQuery { .. } | TreeAction::SelectTop { .. } | TreeAction::Script { .. } | TreeAction::InsertIntoEditor(_));
            v.tree_actions(vec![a], window, cx);
            if editor_bound {
                v.focus_editor(window, cx);
            }
        }
        Act::FolderFilter { profile, database, folder } => {
            let dbn = v.wb.state.library.servers.entry(profile).or_default().db_nodes.entry(database).or_default();
            if dbn.filter_open.remove(&folder) {
                dbn.folder_filters.remove(&folder);
            } else {
                dbn.filter_open.insert(folder);
                dbn.expanded_folders.insert(folder);
            }
            cx.notify();
        }
        Act::Clipboard(s) => cx.write_to_clipboard(ClipboardItem::new_string(s)),
    }
}

/// What an entry does or costs, where its label doesn't say it all.
fn tip(label: &str) -> Option<&'static str> {
    Some(match label {
        "Dashboard" => "This server's home page of tiles (a .cobalt-dash.json file Cobalt remembers for the server)",
        "Empty scratch database…" => "Deletes every table in the built-in scratch database",
        "Explore (pivot builder, no SQL)" => "Group, aggregate, filter, and pivot this table in the Explore builder; the SQL it writes runs on this connection",
        "Copy to SQLite file…" => "Take this table with you: every row into a table of a SQLite database file",
        "Copy to DuckDB file…" => "Take this table with you: every row into a table of a DuckDB database file (columnar, for analytics)",
        "Check file" => "Read every row of every table: how long each takes, and what can't be read. The report has no names or data, so you can share it.",
        "Edit Data" => "The table in an editable grid: change cells, and add and delete rows. Nothing is written until you save.",
        "Query locally" => "Register the table with the local engine (read from the file on every scan) and open a Local tab: join it with results, files, scratch, and lakehouse tables, or Diff it against another",
        "Explore" => "A pivot-table builder on this model",
        "Model metadata (INFO.VIEW)" => "Tables, columns, measures, and relationships as result sets",
        "Define all measures" => "A DEFINE block with every measure's expression, to edit and evaluate",
        "Define measure" => "DEFINE MEASURE with the expression, to edit it in the query",
        _ => return None,
    })
}

/// The entries as a gpui-kit menu; a click runs the entry on the view.
pub fn build(mut menu: PopupMenu, items: &Rc<Vec<Item>>, view: &WeakEntity<CobaltView>, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    for item in items.iter() {
        match item {
            Item::Sep => menu = menu.separator(),
            Item::Sub(label, sub) => {
                let sub = Rc::new(sub.clone());
                let view = view.clone();
                menu = menu.submenu(label.clone(), window, cx, move |m, window, cx| build(m, &sub, &view, window, cx));
            }
            Item::Act { label, act, danger, checked } => {
                let (view, act) = (view.clone(), act.clone());
                let mut entry = match tip(label) {
                    Some(t) => crate::kit::tip_item(label.clone(), t, *danger),
                    None => PopupMenuItem::new(label.clone()),
                };
                entry = entry.on_click(move |_, window, cx| {
                    let act = act.clone();
                    let _ = view.update(cx, |v, cx| run(v, act, window, cx));
                });
                if let Some(g) = crate::kit::menu_glyph(label) {
                    entry = entry.icon(crate::kit::menu_icon(g));
                }
                if let Some(c) = checked {
                    entry = entry.checked(*c);
                }
                if *danger {
                    entry = entry.danger();
                }
                menu = menu.item(entry);
            }
        }
    }
    menu
}
