//! Fabric Studio (docs/design/fabric_studio.md): reports about a workspace as a whole —
//! inventory, lineage, SQL endpoint drift — each delivered as result sets in a tab of their own,
//! so the grid, exports, Copy as Markdown, charts and pivot work on them. Everything here reads.

use crate::state::{AppState, ResultSetView, RunView, RunViewState};
use arrow::array::{ArrayRef, RecordBatch, StringArray};
use cobalt_core::{ColumnInfo, RunId, SqlType};
use cobalt_fabric::{FabricItem, Folder, ItemDefinition};
use cobalt_results::ResultSet;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// A result set of text columns.
pub fn table(columns: &[&str], rows: Vec<Vec<String>>) -> Arc<ResultSet> {
    let cols: Vec<ColumnInfo> = columns.iter().enumerate().map(|(i, c)| ColumnInfo::new(*c, SqlType::NVarChar { len: None }, true, i)).collect();
    let rs = ResultSet::from_batches(0, cols.clone(), Vec::new());
    if !rows.is_empty() {
        let arrays: Vec<ArrayRef> = (0..columns.len())
            .map(|c| {
                let a = Arc::new(StringArray::from(rows.iter().map(|r| r.get(c).cloned().unwrap_or_default()).collect::<Vec<String>>())) as ArrayRef;
                arrow::compute::cast(&a, rs.schema.field(c).data_type()).unwrap_or(a)
            })
            .collect();
        match RecordBatch::try_new(rs.schema.clone(), arrays) {
            Ok(b) => return ResultSet::from_batches(0, cols, vec![b]),
            Err(e) => tracing::warn!(error = %e, "studio table"),
        }
    }
    rs
}

/// A result set of typed columns, so that charts and number formats work on it. A value that
/// doesn't read as its column's type is null.
pub fn typed_table(columns: &[(&str, SqlType)], rows: Vec<Vec<Option<String>>>) -> Arc<ResultSet> {
    let cols: Vec<ColumnInfo> = columns.iter().enumerate().map(|(i, (n, t))| ColumnInfo::new(*n, t.clone(), true, i)).collect();
    let rs = ResultSet::from_batches(0, cols.clone(), Vec::new());
    if rows.is_empty() {
        return rs;
    }
    let arrays: Result<Vec<ArrayRef>, _> = (0..columns.len())
        .map(|c| {
            let a = StringArray::from(rows.iter().map(|r| r.get(c).cloned().flatten()).collect::<Vec<Option<String>>>());
            arrow::compute::cast(&a, rs.schema.field(c).data_type())
        })
        .collect();
    match arrays.and_then(|a| RecordBatch::try_new(rs.schema.clone(), a)) {
        Ok(b) => ResultSet::from_batches(0, cols, vec![b]),
        Err(e) => {
            tracing::warn!(error = %e, "studio table");
            rs
        }
    }
}

/// A tab holding finished result sets (no query behind them), with `note` as its text. Without
/// result sets, the note has the whole tab.
pub fn report_tab(state: &mut AppState, title: &str, note: &str, sets: Vec<Arc<ResultSet>>) -> usize {
    let idx = state.new_tab();
    let t = &mut state.tabs[idx];
    t.title = title.to_string();
    t.custom_title = true;
    t.text = note.to_string();
    if sets.is_empty() {
        t.mark_saved();
        return idx;
    }
    let mut run = RunView::new(RunId(0));
    run.state = RunViewState::Done;
    for rs in sets {
        run.result_sets.push(ResultSetView::new(rs, false));
    }
    t.run = Some(run);
    t.results_fraction = 0.9;
    t.mark_saved();
    idx
}

/// What Cobalt does with an item type.
pub fn in_cobalt(item_type: &str) -> &'static str {
    match item_type {
        "Lakehouse" => "Query, Spark SQL",
        "Notebook" => "Notebook",
        "SemanticModel" => "DAX, Explore",
        t if cobalt_fabric::SqlItemKind::parse(t).is_some() => "Query",
        _ => "",
    }
}

/// `/Finance/Daily` for a folder id.
pub fn folder_path(folders: &[Folder], id: Option<&str>) -> String {
    let mut parts: Vec<&str> = Vec::new();
    let mut cur = id;
    let mut guard = 0;
    while let Some(fid) = cur {
        let Some(f) = folders.iter().find(|f| f.id == fid) else { break };
        parts.push(&f.display_name);
        cur = f.parent_folder_id.as_deref();
        guard += 1;
        if guard > 64 {
            break;
        }
    }
    parts.reverse();
    if parts.is_empty() {
        "/".into()
    } else {
        format!("/{}", parts.join("/"))
    }
}

/// The inventory's columns.
pub const INVENTORY_COLUMNS: [&str; 7] = ["Workspace", "Folder", "Item", "Type", "In Cobalt", "Description", "Id"];

/// One workspace's rows (or one row carrying the error).
pub fn inventory_rows(workspace: &str, result: Result<(Vec<FabricItem>, Vec<Folder>), String>) -> Vec<Vec<String>> {
    match result {
        Ok((items, folders)) => {
            let mut rows: Vec<Vec<String>> = items
                .iter()
                .map(|i| vec![workspace.to_string(), folder_path(&folders, i.folder_id.as_deref()), i.display_name.clone(), i.item_type.clone(), in_cobalt(&i.item_type).to_string(), i.description.clone(), i.id.clone()])
                .collect();
            rows.sort_by(|a, b| (a[1].to_lowercase(), a[3].clone(), a[2].to_lowercase()).cmp(&(b[1].to_lowercase(), b[3].clone(), b[2].to_lowercase())));
            rows
        }
        Err(e) => vec![vec![workspace.to_string(), String::new(), String::new(), String::new(), String::new(), format!("Couldn't list the items: {e}"), String::new()]],
    }
}

// ------------------------------------------------------------------------------- lineage

/// Item types whose definition can name the items they use.
pub const DEFINITION_TYPES: [&str; 16] = [
    "Notebook", "DataPipeline", "Report", "SemanticModel", "SparkJobDefinition", "Dataflow", "CopyJob", "Eventstream", "KQLQueryset", "KQLDashboard", "GraphQLApi", "ApacheAirflowJob", "UserDataFunction", "VariableLibrary", "Reflex", "MountedDataFactory",
];

/// A known item for lineage: (name, type, workspace name).
#[derive(Clone, Debug)]
pub struct Known {
    pub name: String,
    pub item_type: String,
    pub workspace: String,
}

/// The items references resolve against, by lowercase id. A SQL analytics endpoint resolves to
/// its lakehouse (same name, same workspace).
pub fn known_items(items: &[(String, FabricItem)]) -> HashMap<String, Known> {
    let mut out: HashMap<String, Known> = HashMap::new();
    for (ws_name, i) in items {
        out.insert(i.id.to_lowercase(), Known { name: i.display_name.clone(), item_type: i.item_type.clone(), workspace: ws_name.clone() });
    }
    for (ws_name, i) in items.iter().filter(|(_, i)| i.item_type == "SQLEndpoint") {
        if let Some((_, lh)) = items.iter().find(|(_, l)| l.item_type == "Lakehouse" && l.workspace_id == i.workspace_id && l.display_name == i.display_name) {
            out.insert(i.id.to_lowercase(), Known { name: lh.display_name.clone(), item_type: lh.item_type.clone(), workspace: ws_name.clone() });
        }
    }
    out
}

/// Every GUID (8-4-4-4-12 hex) in `text`, lowercase, in order of first appearance.
pub fn guids(text: &str) -> Vec<String> {
    let b = text.as_bytes();
    let shape = [8usize, 4, 4, 4, 12];
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i + 36 <= b.len() {
        let mut j = i;
        let mut ok = i == 0 || !b[i - 1].is_ascii_hexdigit();
        for (g, n) in shape.iter().enumerate() {
            if !ok {
                break;
            }
            ok = b[j..j + n].iter().all(u8::is_ascii_hexdigit);
            j += n;
            if g < 4 {
                ok = ok && b.get(j) == Some(&b'-');
                j += 1;
            }
        }
        ok = ok && (j >= b.len() || !b[j].is_ascii_hexdigit());
        if ok {
            let g = text[i..i + 36].to_lowercase();
            if !out.contains(&g) {
                out.push(g);
            }
            i += 36;
        } else {
            i += 1;
        }
    }
    out
}

/// `"../Sales.SemanticModel"`-style references by name: (name, type).
pub fn path_refs(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for ty in ["SemanticModel", "Lakehouse", "Warehouse", "Report", "Notebook"] {
        let suffix = format!(".{ty}");
        let mut at = 0;
        while let Some(p) = text[at..].find(&suffix) {
            let end = at + p;
            // back to the start of the name: after `/`, `"` or `\`
            let start = text[..end].rfind(['/', '"', '\\']).map(|s| s + 1).unwrap_or(0);
            let name = &text[start..end];
            let after = text[end + suffix.len()..].chars().next();
            if !name.is_empty() && !name.contains('\n') && name.len() < 256 && matches!(after, Some('"') | Some('/') | Some('\\') | None) {
                out.push((name.to_string(), ty.to_string()));
            }
            at = end + suffix.len();
        }
    }
    out
}

/// The lineage columns.
pub const LINEAGE_COLUMNS: [&str; 7] = ["From", "From type", "To", "To type", "To workspace", "Found in", "Note"];

/// The graph's columns when a result is a lineage report, where an edge means "uses".
pub fn lineage_spec(rs: &ResultSet) -> Option<cobalt_results::graph::GraphSpec> {
    rs.columns.iter().map(|c| c.name.as_str()).eq(LINEAGE_COLUMNS).then_some(cobalt_results::graph::GraphSpec { from: 0, to: 2 })
}

/// The graph a report opens with: a lineage report that has references.
pub fn report_graph(rs: &ResultSet) -> Option<crate::state::GraphView> {
    let spec = lineage_spec(rs)?;
    let g = cobalt_results::graph::of_result(rs, spec, &cobalt_results::CellFormatter::default());
    (!g.edges.is_empty()).then(|| crate::state::GraphView::new(spec))
}

/// The edges an item's definition shows: rows for [`LINEAGE_COLUMNS`].
pub fn lineage_rows(item: &FabricItem, def: &ItemDefinition, known: &HashMap<String, Known>, same_workspace: &[FabricItem]) -> Vec<Vec<String>> {
    use base64::Engine;
    let mut seen: HashSet<String> = HashSet::new();
    let mut rows = Vec::new();
    let self_ws = item.workspace_id.to_lowercase();
    for part in &def.parts {
        let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(part.payload.as_bytes()) else { continue };
        let text = String::from_utf8_lossy(&bytes);
        for g in guids(&text) {
            if g == item.id.to_lowercase() || g == self_ws {
                continue;
            }
            let Some(k) = known.get(&g) else { continue };
            let key = format!("{}|{}|{}", k.name, k.item_type, k.workspace);
            if seen.insert(key) {
                rows.push(vec![item.display_name.clone(), item.item_type.clone(), k.name.clone(), k.item_type.clone(), k.workspace.clone(), part.path.clone(), "by id".into()]);
            }
        }
        for (name, ty) in path_refs(&text) {
            if name == item.display_name && ty == item.item_type {
                continue;
            }
            if let Some(t) = same_workspace.iter().find(|i| i.display_name == name && i.item_type == ty) {
                let key = format!("{}|{}|", t.display_name, t.item_type);
                if seen.insert(key) {
                    rows.push(vec![item.display_name.clone(), item.item_type.clone(), t.display_name.clone(), t.item_type.clone(), String::new(), part.path.clone(), "by path".into()]);
                }
            }
        }
    }
    rows
}

// ------------------------------------------------------------------------------- Query Insights

/// The Query Insights views a warehouse or SQL analytics endpoint keeps (30 days).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Insights {
    /// The last 24 hours, slowest first.
    Recent,
    LongRunning,
    Frequent,
}

impl Insights {
    pub const ALL: [Insights; 3] = [Insights::Recent, Insights::LongRunning, Insights::Frequent];

    pub fn title(self) -> &'static str {
        match self {
            Insights::Recent => "Recent queries",
            Insights::LongRunning => "Long-running queries",
            Insights::Frequent => "Frequent queries",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Insights::Recent => "recent",
            Insights::LongRunning => "long_running",
            Insights::Frequent => "frequent",
        }
    }

    #[cfg_attr(not(feature = "agent"), allow(dead_code))]
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.key() == s)
    }

    pub fn hover(self) -> &'static str {
        match self {
            Insights::Recent => "The last 24 hours of queries on this item, slowest first (queryinsights.exec_requests_history)",
            Insights::LongRunning => "Queries by median duration over the last 30 days (queryinsights.long_running_queries)",
            Insights::Frequent => "Queries by number of runs over the last 30 days (queryinsights.frequently_run_queries)",
        }
    }

    /// The query the tab runs; ordinary SQL you can change.
    pub fn sql(self) -> &'static str {
        match self {
            Insights::Recent => "-- Query Insights: the last 24 hours, slowest first. Right-click a command cell > Open cell as query.\nSELECT TOP (200)\n    start_time,\n    total_elapsed_time_ms,\n    status,\n    row_count,\n    login_name,\n    label,\n    command\nFROM queryinsights.exec_requests_history\nWHERE start_time >= DATEADD(hour, -24, SYSUTCDATETIME())\nORDER BY total_elapsed_time_ms DESC;\n",
            Insights::LongRunning => "-- Query Insights: queries by median duration over the last 30 days.\nSELECT TOP (100) *\nFROM queryinsights.long_running_queries\nORDER BY median_total_elapsed_time_ms DESC;\n",
            Insights::Frequent => "-- Query Insights: queries by number of runs over the last 30 days.\nSELECT TOP (100) *\nFROM queryinsights.frequently_run_queries\nORDER BY number_of_runs DESC;\n",
        }
    }
}

// ------------------------------------------------------------------------------- drift

/// The drift columns.
pub const DRIFT_COLUMNS: [&str; 6] = ["Schema", "Table", "Column", "Delta type", "SQL type", "Finding"];

/// A type's comparable form: the SQL endpoint shows Delta `string` as `varchar(8000)`,
/// `timestamp` as `datetime2(6)`, so text and date-time compare by family; numbers exactly.
fn family(t: &SqlType) -> String {
    match t {
        SqlType::Char { .. } | SqlType::VarChar { .. } | SqlType::NChar { .. } | SqlType::NVarChar { .. } | SqlType::Text | SqlType::NText => "text".into(),
        SqlType::DateTime | SqlType::DateTime2 { .. } | SqlType::SmallDateTime => "datetime".into(),
        SqlType::Binary { .. } | SqlType::VarBinary { .. } | SqlType::Image => "binary".into(),
        SqlType::Numeric { precision, scale } => format!("decimal({precision},{scale})"),
        other => other.to_string(),
    }
}

/// A Delta type the SQL endpoint doesn't show as a column (nested types).
fn not_shown(t: &SqlType) -> bool {
    matches!(t, SqlType::Other { name } if matches!(name.as_str(), "struct" | "array" | "map"))
}

/// Tables of a catalog by (schema, name) lowercase → (schema, name, columns).
fn tables_of(c: &cobalt_core::DatabaseCatalog, default_schema: &str) -> Vec<((String, String), (String, String, Vec<ColumnInfo>))> {
    c.objects
        .iter()
        .filter(|o| matches!(o.kind, cobalt_core::ObjectKind::Table | cobalt_core::ObjectKind::View))
        .map(|o| {
            let schema = if o.schema.is_empty() { default_schema.to_string() } else { o.schema.clone() };
            let cols = o.object_id.and_then(|id| c.columns.get(&id)).cloned().unwrap_or_default();
            ((schema.to_lowercase(), o.name.to_lowercase()), (schema, o.name.clone(), cols))
        })
        .collect()
}

/// The differences between a lakehouse's Delta tables and its SQL endpoint's tables (rows for
/// [`DRIFT_COLUMNS`]); one "no drift" row when there are none. A plain lakehouse's Delta tables
/// (no schema) compare with the endpoint's `dbo`.
pub fn drift_rows(delta: &cobalt_core::DatabaseCatalog, sql: &cobalt_core::DatabaseCatalog) -> Vec<Vec<String>> {
    let d = tables_of(delta, "dbo");
    // the endpoint's own views (and the system schemas) aren't lakehouse tables
    let sq: Vec<_> = tables_of(sql, "dbo").into_iter().filter(|(k, _)| !matches!(k.0.as_str(), "sys" | "information_schema" | "queryinsights")).collect();
    let sql_tables: Vec<_> = sql.objects.iter().filter(|o| o.kind == cobalt_core::ObjectKind::Table).map(|o| (o.schema.to_lowercase(), o.name.to_lowercase())).collect();
    let mut rows: Vec<Vec<String>> = Vec::new();
    for (key, (schema, name, cols)) in &d {
        match sq.iter().find(|(k, _)| k == key) {
            None => rows.push(vec![schema.clone(), name.clone(), String::new(), String::new(), String::new(), "table missing in SQL endpoint".into()]),
            Some((_, (_, _, scols))) => {
                for c in cols {
                    match scols.iter().find(|s| s.name.eq_ignore_ascii_case(&c.name)) {
                        None if not_shown(&c.sql_type) => {}
                        None => rows.push(vec![schema.clone(), name.clone(), c.name.clone(), c.sql_type.to_string(), String::new(), "column missing in SQL endpoint".into()]),
                        Some(s) if family(&s.sql_type) != family(&c.sql_type) => rows.push(vec![schema.clone(), name.clone(), c.name.clone(), c.sql_type.to_string(), s.sql_type.to_string(), "type differs".into()]),
                        Some(_) => {}
                    }
                }
                for s in scols {
                    if !cols.iter().any(|c| c.name.eq_ignore_ascii_case(&s.name)) {
                        rows.push(vec![schema.clone(), name.clone(), s.name.clone(), String::new(), s.sql_type.to_string(), "column only in SQL endpoint".into()]);
                    }
                }
            }
        }
    }
    for (key, (schema, name, _)) in &sq {
        if sql_tables.contains(key) && !d.iter().any(|(k, _)| k == key) {
            rows.push(vec![schema.clone(), name.clone(), String::new(), String::new(), String::new(), "table only in SQL endpoint".into()]);
        }
    }
    if rows.is_empty() {
        rows.push(vec![String::new(), String::new(), String::new(), String::new(), String::new(), format!("No drift in {} tables", d.len())]);
    }
    rows
}

/// Query Insights stores `command` with every `'` doubled. Undo that when every quote in the text
/// is part of a pair; otherwise the text wasn't escaped and stays as it is.
pub fn undouble_quotes(text: &str) -> String {
    let b = text.as_bytes();
    let (mut i, mut any) = (0, false);
    while i < b.len() {
        if b[i] == b'\'' {
            if b.get(i + 1) != Some(&b'\'') {
                return text.to_string();
            }
            any = true;
            i += 2;
        } else {
            i += 1;
        }
    }
    if any { text.replace("''", "'") } else { text.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;

    #[test]
    fn insights_quotes() {
        assert_eq!(undouble_quotes("where po=''PO-1'' and x=''''"), "where po='PO-1' and x=''");
        assert_eq!(undouble_quotes("where po='PO-1'"), "where po='PO-1'");
        assert_eq!(undouble_quotes("select 1"), "select 1");
    }

    fn item(id: &str, name: &str, ty: &str, ws: &str) -> FabricItem {
        FabricItem { id: id.into(), workspace_id: ws.into(), display_name: name.into(), description: String::new(), item_type: ty.into(), folder_id: None }
    }

    #[test]
    fn guids_found_once_and_bounded() {
        let t = r#"{"default_lakehouse": "A1B2C3D4-0000-1111-2222-333344445555", "x": "a1b2c3d4-0000-1111-2222-333344445555", "y": "0a1b2c3d4-0000-1111-2222-333344445555"}"#;
        assert_eq!(guids(t), vec!["a1b2c3d4-0000-1111-2222-333344445555"]);
        assert!(guids("not-a-guid 1234").is_empty());
    }

    #[test]
    fn folders_and_inventory() {
        let folders = vec![
            Folder { id: "f1".into(), display_name: "Finance".into(), workspace_id: "w".into(), parent_folder_id: None },
            Folder { id: "f2".into(), display_name: "Daily".into(), workspace_id: "w".into(), parent_folder_id: Some("f1".into()) },
        ];
        assert_eq!(folder_path(&folders, Some("f2")), "/Finance/Daily");
        assert_eq!(folder_path(&folders, None), "/");
        let mut nb = item("1", "Load", "Notebook", "w");
        nb.folder_id = Some("f2".into());
        let rows = inventory_rows("Sales", Ok((vec![item("2", "lh", "Lakehouse", "w"), nb], folders)));
        assert_eq!(rows[0][2], "lh");
        assert_eq!(rows[0][4], "Query, Spark SQL");
        assert_eq!(rows[1][1], "/Finance/Daily");
        let rows = inventory_rows("Gone", Err("403".into()));
        assert!(rows[0][5].contains("403"));
        let rs = table(&INVENTORY_COLUMNS, vec![vec!["a".into(); 7], vec!["b".into(); 7]]);
        assert_eq!(rs.row_count(), 2);
    }

    fn cat(tables: &[(&str, &str, cobalt_core::ObjectKind, Vec<(&str, SqlType)>)]) -> cobalt_core::DatabaseCatalog {
        let mut c = cobalt_core::DatabaseCatalog { database: "lh".into(), schemas: vec![], objects: vec![], columns: Default::default(), refreshed_at: None, foreign_keys: vec![], format: 0 };
        for (i, (s, n, k, cols)) in tables.iter().enumerate() {
            let id = i as i32 + 1;
            c.objects.push(cobalt_core::ObjectRef { database: "lh".into(), schema: s.to_string(), name: n.to_string(), kind: *k, object_id: Some(id) });
            c.columns.insert(id, cols.iter().enumerate().map(|(j, (cn, t))| ColumnInfo::new(*cn, t.clone(), true, j)).collect());
        }
        c
    }

    #[test]
    fn drift_findings() {
        use cobalt_core::ObjectKind::{Table, View};
        let delta = cat(&[
            ("", "orders", Table, vec![("id", SqlType::BigInt), ("note", SqlType::NVarChar { len: None }), ("at", SqlType::DateTime2 { scale: 6 }), ("tags", SqlType::Other { name: "array".into() }), ("amt", SqlType::Decimal { precision: 18, scale: 2 })]),
            ("", "new_table", Table, vec![("a", SqlType::Int)]),
        ]);
        let sql = cat(&[
            ("dbo", "orders", Table, vec![("id", SqlType::BigInt), ("note", SqlType::VarChar { len: Some(8000) }), ("at", SqlType::DateTime2 { scale: 6 }), ("amt", SqlType::Decimal { precision: 38, scale: 2 }), ("old", SqlType::Int)]),
            ("dbo", "dropped", Table, vec![]),
            ("dbo", "my_view", View, vec![]),
        ]);
        let rows = drift_rows(&delta, &sql);
        let f: Vec<(String, String, String)> = rows.iter().map(|r| (r[1].clone(), r[2].clone(), r[5].clone())).collect();
        assert!(f.contains(&("orders".into(), "amt".into(), "type differs".into())), "{f:?}");
        assert!(f.contains(&("orders".into(), "old".into(), "column only in SQL endpoint".into())));
        assert!(f.contains(&("new_table".into(), "".into(), "table missing in SQL endpoint".into())));
        assert!(f.contains(&("dropped".into(), "".into(), "table only in SQL endpoint".into())));
        // text and date-time by family, nested types not expected, views ignored
        assert_eq!(f.len(), 4, "{f:?}");
        let clean = drift_rows(&cat(&[("", "t", Table, vec![("a", SqlType::Int)])]), &cat(&[("dbo", "t", Table, vec![("a", SqlType::Int)])]));
        assert_eq!(clean[0][5], "No drift in 1 tables");
    }

    #[test]
    fn lineage_by_id_and_by_path() {
        let lh = item("11111111-1111-1111-1111-111111111111", "bronze", "Lakehouse", "w");
        let ep = item("22222222-2222-2222-2222-222222222222", "bronze", "SQLEndpoint", "w");
        let sm = item("33333333-3333-3333-3333-333333333333", "Sales", "SemanticModel", "w");
        let nb = item("44444444-4444-4444-4444-444444444444", "Load", "Notebook", "w");
        let rp = item("55555555-5555-5555-5555-555555555555", "Sales report", "Report", "w");
        let all: Vec<(String, FabricItem)> = [&lh, &ep, &sm, &nb, &rp].iter().map(|i| ("Sales".to_string(), (*i).clone())).collect();
        let known = known_items(&all);
        let b64 = |s: &str| base64::engine::general_purpose::STANDARD.encode(s);
        let nb_def = ItemDefinition { format: None, parts: vec![cobalt_fabric::DefinitionPart { path: "notebook-content.py".into(), payload: b64(r#"# META "default_lakehouse": "11111111-1111-1111-1111-111111111111", "workspace": "w""#), payload_type: "InlineBase64".into() }] };
        let rows = lineage_rows(&nb, &nb_def, &known, &[]);
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0][2].as_str(), rows[0][3].as_str(), rows[0][6].as_str()), ("bronze", "Lakehouse", "by id"));
        // a Direct Lake model naming the SQL endpoint resolves to the lakehouse
        let sm_def = ItemDefinition { format: None, parts: vec![cobalt_fabric::DefinitionPart { path: "definition/expressions.tmdl".into(), payload: b64(r#"Sql.Database("x.datawarehouse.fabric.microsoft.com", "22222222-2222-2222-2222-222222222222")"#), payload_type: "InlineBase64".into() }] };
        assert_eq!(lineage_rows(&sm, &sm_def, &known, &[])[0][2], "bronze");
        let rp_def = ItemDefinition { format: None, parts: vec![cobalt_fabric::DefinitionPart { path: "definition.pbir".into(), payload: b64(r#"{"datasetReference": {"byPath": {"path": "../Sales.SemanticModel"}}}"#), payload_type: "InlineBase64".into() }] };
        let rows = lineage_rows(&rp, &rp_def, &known, &[sm.clone(), rp.clone()]);
        assert_eq!((rows[0][2].as_str(), rows[0][6].as_str()), ("Sales", "by path"));
        // the report opens as a graph when it has references
        assert_eq!(report_graph(&table(&LINEAGE_COLUMNS, rows)).map(|g| (g.spec.from, g.spec.to)), Some((0, 2)));
        let none = vec![["Load", "Notebook", "", "", "", "", "uses no item Cobalt knows"].map(String::from).to_vec()];
        assert!(report_graph(&table(&LINEAGE_COLUMNS, none)).is_none());
        assert!(report_graph(&table(&INVENTORY_COLUMNS, Vec::new())).is_none());
    }
}
