//! Save results as / Run to file / Write file to (the Import dialog's file target): format,
//! destination (local file or OneLake lakehouse), lakehouse and schema, path, selection only, the
//! per-format options (delimiter and header, JSON Lines, SQLite/DuckDB table and mode, Delta mode
//! and partitions), progress, cancel, Open folder.

use super::*;
use cobalt_workbench::fabric::{self, FabricStatus};
use cobalt_workbench::state::{fmt_count, ExportDialog, Loadable, SidebarView};
use std::sync::atomic::Ordering;

fn edit(v: &mut CobaltView, f: impl FnOnce(&mut ExportDialog)) {
    if let Dialog::Export(d) = &mut v.wb.state.dialog {
        f(d);
    }
}

/// A new format: the path takes its extension (a Delta table is a folder: none).
fn set_format(d: &mut ExportDialog, fi: usize) {
    if fi == d.format_index {
        return;
    }
    d.format_index = fi;
    let ext = ops::FORMAT_LABELS[fi].1;
    let p = std::path::Path::new(&d.path);
    d.path = if ext == "delta" { p.with_extension("").to_string_lossy().to_string() } else { p.with_extension(ext).to_string_lossy().to_string() };
}

pub(super) fn render(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) -> AnyElement {
    let theme = cx.theme().clone();
    let mut load_detail: Option<String> = None;

    // OneLake: the lakehouses of every workspace loaded so far, and their schema support
    let onelake = matches!(&v.wb.state.dialog, Dialog::Export(d) if d.destination == 1);
    let fab = &v.wb.state.fabric;
    let lakehouses: Vec<(String, String)> = fab
        .items
        .iter()
        .flat_map(|(ws, l)| {
            let wsn = fab.workspace(ws).map(|w| w.display_name.clone()).unwrap_or_default();
            l.get().into_iter().flatten().filter(|i| matches!(i.kind, cobalt_fabric::SqlItemKind::Lakehouse)).map(move |i| (i.id.clone(), format!("{}  ({wsn})", i.display_name)))
        })
        .collect();
    let fabric_ready = matches!(fab.status(), FabricStatus::Ready);
    if onelake && lakehouses.is_empty() {
        quiet_op(v, fabric::ensure_lakehouses_loaded);
    }
    let progress_now = v.wb.state.export_progress.as_ref().map(|p| *p.lock());

    let ui = &mut v.dialogs_ui.data;
    let details = &v.wb.state.fabric.details;
    let Dialog::Export(d) = &mut v.wb.state.dialog else { return div().into_any_element() };
    ui.open(format!("export:{:p}", std::sync::Arc::as_ptr(&d.cancel)));

    let running = d.running;
    let run_to_file = d.run_mode.is_some();
    let importing = d.import.is_some();
    let import_file = d.import.as_ref().and_then(|s| s.path.file_name().map(|n| n.to_string_lossy().to_string())).unwrap_or_default();
    let fi = d.format_index.min(ops::FORMAT_LABELS.len() - 1);
    let ext = ops::FORMAT_LABELS[fi].1;
    let is_delta = ext == "delta";

    // schema-enabled lakehouse? (the item detail says so through defaultSchema)
    let mut schema_state: Option<bool> = None; // Some(true) = has a schema box, Some(false) = checking
    if d.destination == 1 && is_delta {
        if let Some(id) = d.onelake_item.clone() {
            match details.get(&id) {
                Some(Loadable::Loaded(t)) => {
                    if let Some(default_schema) = &t.default_schema {
                        if d.onelake_schema.is_empty() {
                            d.onelake_schema = default_schema.clone();
                        }
                        schema_state = Some(true);
                    }
                }
                Some(Loadable::Loading) => schema_state = Some(false),
                _ => load_detail = Some(id),
            }
        }
    }

    // ---- text boxes ----
    let path_in = ui.text("path", &mut d.path, "", false, window, cx);
    let name_in = (d.destination == 1).then(|| ui.text("onelake-name", &mut d.onelake_name, if is_delta { "e.g. sales_export" } else { "e.g. sales_export.parquet" }, false, window, cx));
    let schema_in = (schema_state == Some(true)).then(|| ui.text("onelake-schema", &mut d.onelake_schema, "", false, window, cx));
    let delim_in = matches!(ext, "csv" | "tsv").then(|| ui.text("delimiter", &mut d.csv_delimiter, "", false, window, cx));
    let table_in = matches!(ext, "sqlite" | "duckdb").then(|| ui.text("sqlite-table", &mut d.sqlite_table, "named after the file", false, window, cx));
    let part_in = is_delta.then(|| ui.text("partition", &mut d.delta_partition, "optional: col1, col2", false, window, cx));

    // ---- the form ----
    let mut form = v_flex().gap_1();
    if importing {
        form = form.child(muted(format!("Rows stream from {import_file} to the target as they are read, with the column names and types you set."), cx));
    } else if run_to_file {
        form = form.child(muted(format!("The query streams straight to the target as it runs; the grid keeps a {}-row preview of each result set.", fmt_count(ops::RUN_EXPORT_PREVIEW_ROWS)), cx));
    }
    form = form.child(row(
        "Format",
        combo("export-format", "Format", ops::FORMAT_LABELS[fi].0, ops::FORMAT_LABELS.iter().enumerate().map(|(i, (l, _))| (l.to_string(), i == fi)).collect(), 260., |v, i, _, _| edit(v, |d| set_format(d, i)), cx),
    ));
    form = form.child(row(
        "Destination",
        h_flex()
            .gap_2()
            .child(choice("export-dest-local", "Local file", None, d.destination == 0, true, |dl| {
                if let Dialog::Export(d) = dl {
                    d.destination = 0;
                }
            }, cx))
            .child(choice("export-dest-onelake", "OneLake lakehouse", None, d.destination == 1, true, |dl| {
                if let Dialog::Export(d) = dl {
                    d.destination = 1;
                }
            }, cx)),
    ));
    if d.destination == 1 {
        if lakehouses.is_empty() {
            form = form.child(row(
                "Lakehouse",
                h_flex()
                    .gap_2()
                    .child(muted(if fabric_ready { "Loading lakehouses…" } else { "Sign in to Fabric to list lakehouses." }, cx))
                    .child(button("export-open-fabric", "Open Fabric panel", true, |v, _, cx| {
                        v.wb.state.sidebar_visible = true;
                        v.wb.state.sidebar_view = SidebarView::Fabric;
                        cx.notify();
                    }, cx)),
            ));
        } else {
            let selected = d.onelake_item.as_ref().and_then(|id| lakehouses.iter().find(|(i, _)| i == id)).map(|(_, n)| n.clone()).unwrap_or_else(|| "choose…".into());
            let ids: Vec<String> = lakehouses.iter().map(|(i, _)| i.clone()).collect();
            let items = lakehouses.iter().map(|(i, n)| (n.clone(), d.onelake_item.as_deref() == Some(i.as_str()))).collect();
            form = form.child(row(
                "Lakehouse",
                combo("export-lakehouse", "Lakehouse", selected, items, 300., move |v, i, _, cx| {
                    let Some(id) = ids.get(i).cloned() else { return };
                    edit(v, |d| {
                        d.onelake_item = Some(id.clone());
                        d.onelake_schema.clear();
                    });
                    v.op(|s, c| fabric::load_detail(s, c, &id), cx);
                }, cx),
            ));
        }
        match (&schema_in, schema_state) {
            (Some(s), _) => form = form.child(row("Schema", h_flex().gap_2().child(input(s, "Schema", 140.)).child(muted("schema-enabled lakehouse", cx)))),
            (None, Some(false)) => form = form.child(note("Checking lakehouse schema support…", cx)),
            _ => {}
        }
        if let Some(n) = &name_in {
            let label = if is_delta { "Table name" } else { "File name" };
            form = form.child(row(label, input(n, label, 300.)));
        }
    }
    let local = d.destination == 0;
    let path_label = if is_delta { "Table folder" } else { "File" };
    let current_path = d.path.clone();
    form = form.child(row(
        path_label,
        h_flex().gap_2().child(input_if(&path_in, path_label, 300., local)).child(button("export-browse", "Browse…", local, move |v, _, cx| {
            let _ = v;
            if is_delta {
                pick_path(cx, true, |v, p| edit(v, |d| d.path = p.join("new_table").to_string_lossy().to_string()));
            } else {
                pick_save_path(cx, &current_path, |v, p| edit(v, |d| d.path = p.to_string_lossy().to_string()));
            }
        }, cx)),
    ));
    if !run_to_file && !importing {
        form = form.child(row(
            "",
            check("export-selection", "Selected cells only", d.selection_only, true, |dl, c| {
                if let Dialog::Export(d) = dl {
                    d.selection_only = c;
                }
            }, cx),
        ));
    }
    if let Some(di) = &delim_in {
        form = form.child(row(
            "Delimiter",
            h_flex().gap_3().child(input(di, "Delimiter", 40.)).child(check("export-headers", "Header row", d.csv_headers, true, |dl, c| {
                if let Dialog::Export(d) = dl {
                    d.csv_headers = c;
                }
            }, cx)),
        ));
    }
    if ext == "json" {
        form = form.child(row(
            "",
            check("export-jsonl", "One object per line (JSON Lines)", d.json_lines, true, |dl, c| {
                if let Dialog::Export(d) = dl {
                    d.json_lines = c;
                }
            }, cx),
        ));
    }
    if let Some(t) = &table_in {
        form = form.child(row("Table", h_flex().gap_2().child(input(t, "sqlite table", 220.)).child(muted("a second result set gets _2, a third _3…", cx))));
        let mut modes = h_flex().gap_1();
        for (i, l) in ["Fail", "Replace table", "Append rows"].into_iter().enumerate() {
            modes = modes.child(choice(("export-sqlite-mode", i), l, None, d.sqlite_mode == i, true, move |dl| {
                if let Dialog::Export(d) = dl {
                    d.sqlite_mode = i;
                }
            }, cx));
        }
        form = form.child(row("If it exists", modes));
    }
    if let Some(p) = &part_in {
        let mut modes = h_flex().gap_1();
        for (i, l) in ["Create new", "Overwrite", "Append"].into_iter().enumerate() {
            modes = modes.child(choice(("export-delta-mode", i), l, None, d.delta_mode == i, true, move |dl| {
                if let Dialog::Export(d) = dl {
                    d.delta_mode = i;
                }
            }, cx));
        }
        form = form.child(row("Mode", modes)).child(row("Partition by", input(p, "Partition by", 300.)));
    }

    // ---- progress, result, buttons ----
    let mut footer = v_flex().gap_2();
    if let Some((done_rows, total)) = progress_now {
        let frac = if total == 0 { 0.0 } else { done_rows as f32 / total as f32 };
        let text = if total == 0 { format!("{} rows", fmt_count(done_rows as u64)) } else { format!("{} / {}", fmt_count(done_rows as u64), fmt_count(total as u64)) };
        footer = footer.child(progress("export-progress", frac, text));
    }
    match &d.result {
        Some(Ok(m)) => footer = footer.child(colored(m.clone(), theme.success)),
        Some(Err(e)) => footer = footer.child(colored(e.clone(), theme.danger)),
        None => {}
    }
    let done_ok = matches!(d.result, Some(Ok(_)));
    let primary = if importing { "Write" } else if run_to_file { "Run and export" } else { "Export" };
    let mut row_b = buttons().child(
        button("export-start", primary, !running, move |v, window, cx| {
            if importing {
                v.op(ops::start_import_export, cx);
            } else if run_to_file {
                v.op(ops::start_run_export, cx);
                v.sync_tabs(window, cx);
            } else {
                v.op(ops::start_export, cx);
            }
        }, cx)
        .primary(),
    );
    if running {
        row_b = row_b.child(button("export-cancel", "Cancel export", true, |v, _, cx| {
            edit(v, |d| d.cancel.store(true, Ordering::Relaxed));
            cx.notify();
        }, cx));
    } else {
        row_b = row_b.child(button("cancel-dialog", if done_ok { "Close" } else { "Cancel" }, true, |v, _, cx| v.cancel_dialog(cx), cx));
    }
    if done_ok && d.destination == 0 {
        let parent = std::path::Path::new(&d.path).parent().map(|p| p.to_path_buf());
        row_b = row_b.child(button("export-open-folder", "Open folder", parent.is_some(), move |_, _, cx| {
            if let Some(p) = &parent {
                cx.open_with_system(p);
            }
        }, cx));
    }
    footer = footer.child(row_b);

    let title = if importing { "Write file to" } else if run_to_file { "Run to file" } else { "Save results as" };
    if let Some(id) = load_detail {
        quiet_op(v, |s, c| fabric::load_detail(s, c, &id));
    }
    if progress_now.is_some() {
        v.schedule_wake(std::time::Duration::from_millis(100), cx);
    }
    // Escape: Cancel export while it runs, else Cancel / Close; Enter: the primary button (Close
    // once the export is done)
    let keys = Keys::new(|v, _, cx| {
        if let Dialog::Export(d) = &v.wb.state.dialog {
            if d.running {
                d.cancel.store(true, Ordering::Relaxed);
                cx.notify();
                return;
            }
        }
        v.cancel_dialog(cx);
    });
    let keys = if running {
        keys
    } else if done_ok {
        keys.enter(|v, _, cx| v.cancel_dialog(cx))
    } else {
        keys.enter(move |v, window, cx| {
            if importing {
                v.op(ops::start_import_export, cx);
            } else if run_to_file {
                v.op(ops::start_run_export, cx);
                v.sync_tabs(window, cx);
            } else {
                v.op(ops::start_export, cx);
            }
        })
    };
    card(v, "export-dialog", title, 560., form, footer, keys, window, cx)
}
