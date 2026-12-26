//! A database's objects under a Fabric item's row (the inline object explorer): folders, tables
//! and views with their columns, procedures and functions, each with the Servers tree's verbs.
//! Rows raise `TreeAction`s through `FabricAction::Tree`, as the egui panel does.
// The egui panel draws this with `ui/servers.rs::database_children`; the GPUI Servers tree
// flattens databases with its own row model (`servers/tree.rs`), so this is a second, smaller
// flattening over the same state and actions.

use super::{state_eff, Eff, Line, Menu, Row};
use crate::kit::ph;
use cobalt_core::catalog::{ObjectKind, ObjectRef};
use crate::servers::{menu::kusto_scripts, tree::{kusto_folder, kusto_label}};
use cobalt_core::{ConnectionProfile, EngineFamily, EngineKind};
use cobalt_driver::ScriptKind;
use cobalt_workbench::actions::TreeAction;
use cobalt_workbench::ops;
use cobalt_workbench::state::{AppState, Folder, Loadable, SubFolder};
use gpui_kit::component::theme::Theme;

pub(crate) type Wrap = std::rc::Rc<dyn Fn(TreeAction) -> Eff>;

const FOLDERS: [Folder; 8] = [Folder::Tables, Folder::Views, Folder::Procedures, Folder::TableFunctions, Folder::ScalarFunctions, Folder::Synonyms, Folder::Sequences, Folder::TableTypes];

fn icon_for(kind: ObjectKind) -> &'static str {
    match kind {
        ObjectKind::Table => ph::TABLE,
        ObjectKind::View => ph::EYE,
        ObjectKind::Procedure => ph::GEAR_SIX,
        ObjectKind::ScalarFunction | ObjectKind::TableFunction | ObjectKind::AggregateFunction => ph::FUNCTION,
        ObjectKind::Synonym => ph::LINK,
        ObjectKind::Sequence => ph::LIST_NUMBERS,
        ObjectKind::TableType => ph::TABLE,
        _ => ph::CUBE,
    }
}

/// The rows under database `db` of `profile` at `depth`.
pub(crate) fn lines(state: &AppState, theme: &Theme, profile: &ConnectionProfile, db: &str, depth: usize, wrap: &Wrap, out: &mut Vec<Line>) {
    let pid = profile.id;
    let Some(dbn) = state.library.servers.get(&pid).and_then(|n| n.db_nodes.get(db)) else {
        out.push(Line::loading(depth, "Loading…"));
        return;
    };
    let objects: &[ObjectRef] = match &dbn.objects {
        Loadable::Loaded(o) => o,
        Loadable::Failed(e) => {
            out.push(Line::error(depth, e.lines().next().unwrap_or("").to_string()));
            return;
        }
        _ => &[],
    };
    let loading = dbn.objects.is_loading();
    let kusto = profile.engine == EngineFamily::Kusto;
    for folder in FOLDERS {
        let mut items: Vec<&ObjectRef> = objects.iter().filter(|o| folder.kinds().contains(&o.kind)).collect();
        if items.is_empty() && !matches!(folder, Folder::Tables | Folder::Views) {
            continue;
        }
        items.sort_by(|a, b| a.schema.cmp(&b.schema).then(a.name.cmp(&b.name)));
        let expanded = dbn.expanded_folders.contains(&folder);
        let db2 = db.to_string();
        out.push(Line::Row(Row {
            chevron: Some(expanded),
            icon: Some(ph::FOLDER_SIMPLE),
            icon_color: Some(theme.warning),
            detail: if loading { None } else { Some(items.len().to_string()) },
            spinner: loading,
            click: Some(state_eff(move |s| {
                let f = &mut s.library.server(pid).db_nodes.entry(db2.clone()).or_default().expanded_folders;
                if !f.remove(&folder) {
                    f.insert(folder);
                }
            })),
            ..Row::tree(depth, "folder", if kusto { kusto_folder(folder) } else { folder.label() })
        }));
        if !expanded {
            continue;
        }
        for obj in items {
            object(state, theme, profile, db, obj, depth + 1, wrap, out);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn object(state: &AppState, theme: &Theme, p: &ConnectionProfile, db: &str, obj: &ObjectRef, depth: usize, wrap: &Wrap, out: &mut Vec<Line>) {
    let pid = p.id;
    let dbn = state.library.servers.get(&pid).and_then(|n| n.db_nodes.get(db));
    let kusto = p.engine == EngineFamily::Kusto;
    let oid = obj.object_id.unwrap_or(0);
    let has_columns = matches!(obj.kind, ObjectKind::Table | ObjectKind::View | ObjectKind::TableType) || kusto && obj.kind == ObjectKind::Synonym;
    let expanded = has_columns && dbn.map(|d| d.expanded_objects.contains(&oid)).unwrap_or(false);
    let columns = dbn.and_then(|d| d.columns.get(&oid));
    let click = has_columns.then(|| {
        let (db2, o2, w) = (db.to_string(), obj.clone(), wrap.clone());
        let need = columns.map(|c| c.needs_load()).unwrap_or(true);
        let load = w(TreeAction::LoadObjectChildren { profile: pid, obj: o2, sub: SubFolder::Columns });
        super::eff(move |v, window, cx| {
            let dbn = v.wb.state.library.server(pid).db_nodes.entry(db2.clone()).or_default();
            let open = !dbn.expanded_objects.remove(&oid);
            if open {
                dbn.expanded_objects.insert(oid);
                if need {
                    load(v, window, cx);
                    return;
                }
            }
            cx.notify();
        })
    });
    let table_like = matches!(obj.kind, ObjectKind::Table | ObjectKind::View | ObjectKind::Synonym);
    let dbl = table_like.then(|| wrap(TreeAction::SelectTop { profile: pid, obj: obj.clone() }));
    let mut menu = Vec::new();
    if table_like || obj.kind == ObjectKind::TableFunction && !kusto {
        menu.push(Menu::item("Select Top 1000 Rows", wrap(TreeAction::SelectTop { profile: pid, obj: obj.clone() })));
    }
    // both write SQL
    if matches!(obj.kind, ObjectKind::Table | ObjectKind::View) && !kusto {
        menu.push(Menu::item("Explore (pivot builder, no SQL)", wrap(TreeAction::Explore { profile: pid, obj: obj.clone() })).tip("Group, aggregate, filter, and pivot this table in the Explore builder; the SQL it writes runs on this connection"));
    }
    menu.push(Menu::item("New Query", wrap(TreeAction::NewQuery { profile: pid, database: Some(obj.database.clone()) })));
    // a warehouse doesn't enforce its keys, and Edit Data needs them
    let warehouse = state.library.servers.get(&pid).and_then(|n| n.engine.as_ref()).is_some_and(|e| matches!(e.kind, EngineKind::FabricWarehouse | EngineKind::SynapseDedicated));
    if obj.kind == ObjectKind::Table && !kusto && !warehouse {
        menu.push(Menu::item("Edit Data", wrap(TreeAction::EditData { profile: pid, obj: obj.clone() })).tip("The table in an editable grid: change cells, and add and delete rows. Nothing is written until you save."));
    }
    menu.push(Menu::Sep);
    let kinds: &[(ScriptKind, &str)] = match obj.kind {
        k if kusto => kusto_scripts(k),
        ObjectKind::Table => &[(ScriptKind::Create, "CREATE"), (ScriptKind::Drop, "DROP"), (ScriptKind::Select, "SELECT")],
        ObjectKind::View => &[(ScriptKind::Create, "CREATE"), (ScriptKind::Alter, "ALTER"), (ScriptKind::Drop, "DROP"), (ScriptKind::Select, "SELECT")],
        ObjectKind::Procedure | ObjectKind::ScalarFunction | ObjectKind::TableFunction | ObjectKind::AggregateFunction => &[(ScriptKind::Create, "CREATE"), (ScriptKind::Alter, "ALTER"), (ScriptKind::Drop, "DROP"), (ScriptKind::Execute, "EXECUTE")],
        _ => &[(ScriptKind::Create, "CREATE"), (ScriptKind::Drop, "DROP")],
    };
    let script: Vec<Menu> = kinds.iter().map(|(kind, label)| Menu::item(format!("{label} to new tab"), wrap(TreeAction::Script { profile: pid, obj: obj.clone(), kind: *kind }))).collect();
    menu.push(Menu::Sub("Script as".into(), std::rc::Rc::new(script)));
    menu.push(Menu::Sep);
    let quoted = ops::quoted_object(Some(p), obj);
    menu.push(Menu::item("Copy name", wrap(TreeAction::CopyText(quoted.clone()))));
    menu.push(Menu::item("Insert name into editor", wrap(TreeAction::InsertIntoEditor(quoted))));
    out.push(Line::Row(Row {
        chevron: has_columns.then_some(expanded),
        icon: Some(icon_for(obj.kind)),
        icon_color: Some(theme.muted_foreground),
        click,
        dbl,
        tip: table_like.then(|| "Double-click: the first 1,000 rows".to_string()),
        menu,
        ..Row::tree(depth, if kusto { kusto_label(obj.kind) } else { obj.kind.label() }, obj.qualified())
    }));
    if !expanded {
        return;
    }
    match columns {
        Some(Loadable::Loaded(cols)) => {
            for c in cols {
                let detail = if kusto { cobalt_sql::kql::type_name(&c.sql_type) } else { format!("{}{}", c.sql_type, if c.nullable { ", null" } else { ", not null" }) };
                let insert = if kusto { cobalt_sql::kql::quote_name(&c.name) } else { c.name.clone() };
                out.push(Line::Row(Row {
                    icon: Some(if c.in_primary_key { ph::KEY } else { ph::COLUMNS }),
                    icon_color: Some(if c.in_primary_key { theme.warning } else { theme.muted_foreground }),
                    detail: Some(detail),
                    menu: vec![Menu::item("Copy name", wrap(TreeAction::CopyText(c.name.clone()))), Menu::item("Insert name into editor", wrap(TreeAction::InsertIntoEditor(insert)))],
                    ..Row::tree(depth + 1, "column", c.name.clone())
                }));
            }
        }
        Some(Loadable::Failed(e)) => out.push(Line::error(depth + 1, e.clone())),
        _ => out.push(Line::loading(depth + 1, "Loading columns…")),
    }
}
