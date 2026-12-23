//! The Lakehouse pane: the active Spark notebook's (or Spark SQL tab's) lakehouse. Tables
//! grouped by schema with the session's clone state, and Files listed live from OneLake with
//! the local mirror's state. Actions go through `notebook::lakehouse_action`, as in egui.

use super::{copy_eff, eff, header, icon_button, input_el, list, pane, para, run_op, Eff, Line, Menu, Row};
use crate::app::CobaltView;
use crate::kit::{self, ph};
use cobalt_workbench::actions::LakehouseAction;
use cobalt_workbench::notebook;
use cobalt_workbench::state::LakehousePane;
use gpui_kit::component::{
    button::Button,
    h_flex,
    menu::{DropdownMenu as _, PopupMenuItem},
    theme::Theme,
    tooltip::Tooltip,
    ActiveTheme as _, Sizable as _,
};
use gpui_kit::*;
use std::collections::HashMap;

fn act(make: impl Fn() -> LakehouseAction + 'static) -> Eff {
    eff(move |v, window, cx| {
        let a = make();
        run_op(v, window, cx, |s, c| notebook::lakehouse_action(s, c, a));
    })
}

pub fn render(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) -> AnyElement {
    // as the egui shell: follow the active notebook's binding, list what is not listed yet
    let ((), toasts) = v.wb.with_cx(notebook::lakehouse_pane_shown);
    v.add_toasts(toasts);
    let theme = cx.theme().clone();
    let buttons = vec![icon_button("lakehouse-refresh", ph::ARROWS_CLOCKWISE, "Refresh tables, files and the mirror status", "Refresh tables, files and the mirror status", true, act(|| LakehouseAction::Refresh), cx).into_any_element()];
    let mut out = vec![header("Lakehouse", buttons, cx)];
    let Some((ws_id, lh_name, lh_id)) = v.wb.state.lakehouse_pane.selected.clone() else {
        out.push(para("Shows the tables and Files of the active Spark notebook's or Spark SQL tab's lakehouse. Open a notebook on the Local Spark kernel, or a Spark SQL query from the Servers tree's Local Spark root, and bind a lakehouse with the lakehouse button on its toolbar.", cx));
        return pane(out);
    };
    // a Spark SQL query tab gets SQL from the pane; a notebook gets Python cells
    let state = &v.wb.state;
    let sql_tab = state.active().map(|t| t.spark.is_some()).unwrap_or(false);
    let lakehouses = state.fabric.lakehouses(&ws_id).unwrap_or_default();
    let default_id = state.active().and_then(|t| t.notebook.as_deref()).and_then(|nb| nb.fabric.as_ref()).and_then(|b| b.lakehouse_id.clone());
    let is_default = default_id.as_deref() == Some(lh_id.as_str());
    // which lakehouse of the workspace, and whether it is the notebook's default
    let picks: Vec<(String, String, bool)> = lakehouses.iter().map(|(n, id)| (if default_id.as_deref() == Some(id.as_str()) { format!("{n} (default)") } else { n.clone() }, id.clone(), *id == lh_id)).collect();
    let weak = cx.entity().downgrade();
    let picker = Button::new("lakehouse-pick")
        .small()
        .outline()
        .accessibility_label(format!("lakehouse {lh_name}"))
        .child(h_flex().gap_1().child(kit::icon(ph::DROP)).child(lh_name.clone()).child(kit::icon(ph::CARET_DOWN)))
        .on_click(crate::kit::invoke_opens).dropdown_menu(move |mut menu, _, _| {
            for (label, id, current) in &picks {
                let (w, id) = (weak.clone(), id.clone());
                menu = menu.item(PopupMenuItem::new(label.clone()).checked(*current).on_click(move |_, window, cx| {
                    let id = id.clone();
                    let _ = w.update(cx, |v, cx| run_op(v, window, cx, |s, c| notebook::lakehouse_action(s, c, LakehouseAction::Select(id))));
                }));
            }
            menu
        });
    let default_el = if is_default {
        div()
            .id("lakehouse-default")
            .text_xs()
            .text_color(theme.muted_foreground)
            .child("default")
            .tooltip(|w, cx| Tooltip::new("Unqualified table names and Files/ in the active notebook mean this lakehouse.").build(w, cx))
            .into_any_element()
    } else {
        let id = lh_id.clone();
        let e = act(move || LakehouseAction::MakeDefault(id.clone()));
        Button::new("lakehouse-make-default")
            .xsmall()
            .outline()
            .label("Make default")
            .tooltip("Unqualified table names and Files/ in the active notebook will mean this lakehouse (applies from the notebook's next context).")
            .on_click(cx.listener(move |v, _, window, cx| e(v, window, cx)))
            .into_any_element()
    };
    out.push(h_flex().px_2().pb_1().gap_2().child(picker).child(default_el).into_any_element());

    let current = v.wb.state.lakehouse_pane.filter.clone();
    let (input, typed) = super::bound_input(v, "lakehouse", "Filter tables and files", &current, window, cx);
    if let Some(t) = typed {
        v.wb.state.lakehouse_pane.filter = t;
    }
    out.push(input_el(&input, "lakehouse filter"));

    let state = &v.wb.state;
    let filter = state.lakehouse_pane.filter.trim().to_lowercase();
    let pane_state = &state.lakehouse_pane;
    // clones and rewinds are the JVM worker's (LakeSail has no sandbox); the Files mirror
    // exists on both engines once the worker says so
    let session_ready = state.kernel.state.is_ready() && !state.kernel.is_sail();
    let files_ready = state.kernel.state.is_ready() && (!state.kernel.is_sail() || state.kernel.has("files"));
    // shadow state per `db.table` from the session's shadow_status
    let shadows: HashMap<String, (String, Option<String>)> = state
        .shadows
        .status
        .as_ref()
        .and_then(|s| s.get("tables"))
        .and_then(|t| t.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|t| Some((format!("{}.{}", t.get("lakehouse")?.as_str()?, t.get("table")?.as_str()?), (t.get("state").and_then(|s| s.as_str()).unwrap_or("").to_string(), t.get("cloned_at").and_then(|s| s.as_str()).map(|s| s.to_string())))))
                .collect()
        })
        .unwrap_or_default();
    let mirror = pane_state.mirror.clone();
    let pulled: Vec<String> = mirror.as_ref().and_then(|m| m.get("pulled")).and_then(|p| p.as_array()).map(|a| a.iter().filter_map(|x| x.as_str()).map(|s| s.trim_matches('/').to_string()).collect()).unwrap_or_default();
    let fetched: Vec<String> = mirror.as_ref().and_then(|m| m.get("fetched")).and_then(|p| p.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().or_else(|| x.get("path").and_then(|p| p.as_str()))).map(|s| s.trim_matches('/').to_string()).collect()).unwrap_or_default();

    let mut lines = vec![Line::section("TABLES")];
    match &pane_state.tables {
        None if pane_state.tables_loading => lines.push(Line::loading(0, "Listing Tables/ on OneLake…")),
        None => lines.push(Line::faint(0, "Not listed yet.")),
        Some(Err(e)) => lines.push(Line::error(0, e.clone())),
        Some(Ok(tables)) => {
            if tables.is_empty() {
                lines.push(Line::faint(0, "No tables."));
            }
            // top-level tables first, then schema groups
            let mut schemas: Vec<String> = tables.iter().filter_map(|t| t.schema.clone()).collect();
            schemas.sort();
            schemas.dedup();
            let ctx = TableCtx { theme: &theme, sql_tab, lh: &lh_name, filter: &filter, shadows: &shadows, session_ready };
            for t in tables.iter().filter(|t| t.schema.is_none()) {
                table_row(&ctx, None, &t.name, 0, &mut lines);
            }
            for schema in schemas {
                let key = format!("schema:{schema}");
                let expanded = !filter.is_empty() || !pane_state.collapsed.contains(&key);
                let n = tables.iter().filter(|t| t.schema.as_deref() == Some(schema.as_str())).count();
                let toggle = filter.is_empty().then(|| {
                    let key = key.clone();
                    act(move || LakehouseAction::ExpandFiles(key.clone())) // reuses the collapse set
                });
                lines.push(Line::Row(Row { chevron: Some(expanded), icon: Some(ph::FOLDER_SIMPLE), icon_color: Some(theme.muted_foreground), detail: Some(format!("{n} table{}", if n == 1 { "" } else { "s" })), click: toggle, ..Row::tree(0, "schema", schema.clone()) }));
                if expanded {
                    for t in tables.iter().filter(|t| t.schema.as_deref() == Some(schema.as_str())) {
                        table_row(&ctx, Some(&schema), &t.name, 1, &mut lines);
                    }
                }
            }
        }
    }
    let files_note = if let Some(m) = &mirror {
        let local = m.get("local_bytes").and_then(|v| v.as_u64()).unwrap_or(0) + m.get("fetched_bytes").and_then(|v| v.as_u64()).unwrap_or(0);
        Some(if local == 0 { "nothing local".to_string() } else { format!("{} local", super::fmt_bytes(local)) })
    } else if !files_ready {
        Some("session stopped — listing from OneLake only".to_string())
    } else {
        None
    };
    lines.push(Line::Section {
        text: "FILES".into(),
        count: files_note,
        tip: mirror.is_some().then(|| "Files fetched on first open or pulled into the local mirror for this lakehouse. Spark reads Files/ from OneLake directly; only Python's /lakehouse/default/Files and explicit pulls use the mirror.".to_string()),
    });
    let fctx = FilesCtx { theme: &theme, sql_tab, pane: pane_state, filter: &filter, pulled: &pulled, fetched: &fetched, session_ready: files_ready };
    files_children(&fctx, "", 0, &mut lines);
    if let Some(n) = &pane_state.note {
        lines.push(Line::note(0, n.clone()));
    }
    out.push(list("lakehouse-pane", lines, cx));
    pane(out)
}

struct TableCtx<'a> {
    theme: &'a Theme,
    sql_tab: bool,
    lh: &'a str,
    filter: &'a str,
    shadows: &'a HashMap<String, (String, Option<String>)>,
    session_ready: bool,
}

fn table_row(c: &TableCtx<'_>, schema: Option<&str>, name: &str, depth: usize, lines: &mut Vec<Line>) {
    if !c.filter.is_empty() && !name.to_lowercase().contains(c.filter) {
        return;
    }
    let lh = c.lh;
    let db = match schema {
        Some(s) => format!("{lh}__{s}"),
        None => lh.to_string(),
    };
    let entry = match schema {
        Some(s) => format!("{s}/{name}"),
        None => name.to_string(),
    };
    let spelling = match schema {
        Some(s) => format!("{lh}.{s}.{name}"),
        None => format!("{lh}.{name}"),
    };
    let shadow_key = format!("{db}.{name}");
    let (state_label, dot, detail) = match c.shadows.get(&shadow_key) {
        Some((st, at)) if st == "written" => ("written", Some(c.theme.warning), at.clone().map(|a| format!("written · cloned {}", &a[..a.len().min(16)]))),
        Some((_, at)) => ("cloned", Some(c.theme.success), at.clone().map(|a| format!("cloned {}", &a[..a.len().min(16)]))),
        None => ("", None, None),
    };
    let read_code = if c.sql_tab { format!("SELECT * FROM {spelling} LIMIT 100") } else { format!("display(spark.table(\"{spelling}\"))") };
    let insert = {
        let code = read_code.clone();
        act(move || LakehouseAction::InsertCell(code.clone()))
    };
    let (l, e, k) = (lh.to_string(), entry.clone(), shadow_key.clone());
    let menu = vec![
        Menu::item(if c.sql_tab { "Insert a SELECT that reads it" } else { "Insert a cell that reads it" }, insert.clone()),
        Menu::item("Copy name", copy_eff(spelling.clone())),
        Menu::Sep,
        Menu::item("Query locally (no Spark)", act({ let (l, e) = (l.clone(), e.clone()); move || LakehouseAction::QueryLocally(l.clone(), e.clone()) })).tip("Read the Delta table straight from OneLake with your sign-in, in the local engine: a Local tab with the first 1,000 rows. Read-only."),
        Menu::item_if("Clone now", c.session_ready && state_label.is_empty(), act({ let (l, e) = (l.clone(), e.clone()); move || LakehouseAction::Mount(l.clone(), e.clone()) })).tip("Make the table in the session now (a shallow clone in sandbox mode), so the first query doesn't wait"),
        Menu::item_if("Discard clone", c.session_ready && !state_label.is_empty(), act({ let k = k.clone(); move || LakehouseAction::Discard(k.clone()) })).tip("Drop the local clone. The next query clones it from OneLake again; local writes are lost."),
        Menu::item_if("Rewind to the clone", c.session_ready && state_label == "written", act(move || LakehouseAction::Restore(k.clone()))).tip("Keep the clone, but drop the local writes made since it was cloned"),
    ];
    lines.push(Line::Row(Row {
        icon: Some(ph::TABLE),
        dot,
        detail,
        tip: Some(format!("{spelling}{}\nDrag into a cell; double-click for a cell that reads it.", if state_label.is_empty() { " — not touched in this session" } else { "" })),
        drag: Some(spelling.clone()),
        dbl: Some(insert),
        menu,
        ..Row::tree(depth, "lakehouse table", name.to_string())
    }));
}

struct FilesCtx<'a> {
    theme: &'a Theme,
    sql_tab: bool,
    pane: &'a LakehousePane,
    filter: &'a str,
    pulled: &'a [String],
    fetched: &'a [String],
    session_ready: bool,
}

fn path_menu(rel: &str) -> [Menu; 2] {
    [Menu::item("Copy Files/ path", copy_eff(format!("Files/{rel}"))), Menu::item("Copy /lakehouse/default path", copy_eff(format!("/lakehouse/default/Files/{rel}")))]
}

fn files_children(c: &FilesCtx<'_>, dir: &str, depth: usize, lines: &mut Vec<Line>) {
    let pane = c.pane;
    match pane.files.get(dir) {
        None => {
            if pane.files_loading.contains(dir) {
                lines.push(Line::loading(depth, "Listing…"));
            } else if dir.is_empty() {
                lines.push(Line::faint(depth, "Not listed yet."));
            }
        }
        Some(Err(e)) => lines.push(Line::error(depth, e.clone())),
        Some(Ok(entries)) => {
            if entries.is_empty() && dir.is_empty() {
                lines.push(Line::faint(depth, "Files/ is empty."));
            }
            for e in entries {
                let rel = if dir.is_empty() { e.name.clone() } else { format!("{dir}/{}", e.name) };
                let is_pulled = c.pulled.iter().any(|p| rel == *p || rel.starts_with(&format!("{p}/")));
                let pull = { let r = rel.clone(); act(move || LakehouseAction::Pull(r.clone())) };
                let remove = { let r = rel.clone(); act(move || LakehouseAction::RemoveLocal(r.clone())) };
                if e.is_dir {
                    let expanded = pane.expanded.contains(&rel);
                    let mut menu = vec![
                        Menu::item_if("Pull to local", c.session_ready && !is_pulled, pull.clone()).tip("Copies this folder into the local mirror so native readers (DuckDB, Arrow files, ML loaders) can open it. Python's open() doesn't need this."),
                        Menu::item_if("Refresh local copy", c.session_ready && is_pulled, pull).tip("Copies this folder from OneLake again"),
                        Menu::item_if("Remove local copy", c.session_ready && is_pulled, remove).tip("Deletes the mirrored folder. Local writes you haven't pushed go with it."),
                        Menu::Sep,
                    ];
                    menu.extend(path_menu(&rel));
                    lines.push(Line::Row(Row {
                        chevron: Some(expanded),
                        icon: Some(ph::FOLDER_SIMPLE),
                        icon_color: Some(if is_pulled { c.theme.primary } else { c.theme.warning }),
                        detail: is_pulled.then(|| "local copy".to_string()),
                        spinner: pane.files_loading.contains(&rel),
                        click: Some({ let r = rel.clone(); act(move || LakehouseAction::ExpandFiles(r.clone())) }),
                        menu,
                        ..Row::tree(depth, "folder", e.name.clone())
                    }));
                    if expanded {
                        files_children(c, &rel, depth + 1, lines);
                    }
                } else {
                    if !c.filter.is_empty() && !e.name.to_lowercase().contains(c.filter) {
                        continue;
                    }
                    let is_local = is_pulled || c.fetched.contains(&rel);
                    let size = super::fmt_bytes(e.size);
                    let detail = if is_local { format!("{size} · local") } else { size };
                    let ext = e.name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
                    let icon = match ext.as_str() {
                        "csv" | "tsv" => ph::FILE_CSV,
                        "parquet" | "arrow" | "orc" | "avro" => ph::FILE_ARCHIVE,
                        "json" | "jsonl" => ph::FILE_CODE,
                        "txt" | "md" => ph::FILE_TEXT,
                        "png" | "jpg" | "jpeg" | "gif" => ph::FILE_IMAGE,
                        _ => ph::FILE,
                    };
                    let code = if c.sql_tab { format!("Files/{rel}") } else { cobalt_workbench::notebook::read_cell_code(&rel, &ext) };
                    let insert = act(move || LakehouseAction::InsertCell(code.clone()));
                    let mut menu = vec![
                        Menu::item("Insert a cell that reads it", insert.clone()),
                        Menu::item_if("Pull to local", c.session_ready && !is_local, pull).tip("Copies this file into the local mirror for native readers. Python's open() fetches it by itself."),
                        Menu::item_if("Remove local copy", c.session_ready && is_local, remove).tip("Deletes the mirrored file. Local writes you haven't pushed go with it."),
                        Menu::Sep,
                    ];
                    menu.extend(path_menu(&rel));
                    lines.push(Line::Row(Row {
                        icon: Some(icon),
                        icon_color: Some(if is_local { c.theme.primary } else { c.theme.muted_foreground }),
                        detail: Some(detail),
                        tip: Some(format!("Files/{rel}\nDrag into a cell; double-click for a cell that reads it.")),
                        drag: Some(format!("Files/{rel}")),
                        dbl: Some(insert),
                        menu,
                        ..Row::tree(depth, "file", e.name.clone())
                    }));
                }
            }
        }
    }
}
