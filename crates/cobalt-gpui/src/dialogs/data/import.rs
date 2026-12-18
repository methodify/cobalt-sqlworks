//! Import data from a file (CSV / TSV / Parquet / Arrow) into a table through a connected tab, or
//! on to any export target; and "Save results as table" (the same dialog over a result set).
//! File, format and delimiter, target connection (or the Scratch database), destination, target
//! table (new or existing), the editable column list, a preview, progress and cancel.

use super::*;
use cobalt_workbench::state::{fmt_count, ImportDialog, ImportSource, Loadable};
use std::sync::atomic::Ordering;

fn edit(v: &mut CobaltView, f: impl FnOnce(&mut ImportDialog)) {
    if let Dialog::Import(d) = &mut v.wb.state.dialog {
        f(d);
    }
}

/// What the file was last read with (path and delimiter).
fn inspect_key(d: &ImportDialog) -> String {
    format!("{}\u{1}{}\u{1}{}", d.path, d.delimiter, d.has_header)
}

/// Re-read the file and remember what it was read with.
fn reinspect(v: &mut CobaltView) {
    if let Dialog::Import(d) = &mut v.wb.state.dialog {
        ops::inspect_import(d);
        v.dialogs_ui.data.memo.insert("inspected", inspect_key(d));
    }
}

/// A table name from a file name.
// TODO(shared): a copy of `cobalt_import::table_name_from` (cobalt-import is not a cobalt-gpui
// dependency); the workbench could re-export it.
fn table_name_from(path: &std::path::Path) -> String {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("imported");
    let mut out: String = stem.chars().map(|c| if c.is_alphanumeric() || c == '_' { c } else { '_' }).collect();
    if out.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(true) {
        out.insert(0, '_');
    }
    out
}

/// Bytes as "12.3 MB" (decimal units, as humansize::DECIMAL).
fn fmt_bytes(n: u64) -> String {
    const UNITS: [&str; 6] = ["B", "kB", "MB", "GB", "TB", "PB"];
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1000. && u < UNITS.len() - 1 {
        v /= 1000.;
        u += 1;
    }
    if u == 0 { format!("{n} B") } else { format!("{v:.2} {}", UNITS[u]) }
}

pub(super) fn render(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) -> AnyElement {
    let theme = cx.theme().clone();
    // the existing table's columns, asked for by a change last frame
    if matches!(&v.wb.state.dialog, Dialog::Import(d) if d.want_existing_columns && d.existing) {
        quiet_op(v, |s, c| ops::import_request_existing_columns(s, c));
    }
    let Dialog::Import(d0) = &v.wb.state.dialog else { return div().into_any_element() };
    let tabs = &v.wb.state.tabs;
    let (connected, db_name) = tabs.get(d0.tab_index).map(|t| (t.conn.is_connected(), t.conn.database().unwrap_or("").to_string())).unwrap_or((false, String::new()));
    let file_target = tabs.get(d0.tab_index).and_then(|t| t.profile.as_ref()).map(|p| p.is_file()).unwrap_or(false);
    let connected_tabs: Vec<(usize, String)> = tabs.iter().enumerate().filter(|(_, t)| t.conn.is_connected()).map(|(i, t)| (i, t.title.to_string())).collect();
    let target_title = tabs.get(d0.tab_index).map(|t| t.title.to_string()).unwrap_or_else(|| "choose…".into());

    let ui = &mut v.dialogs_ui.data;
    let fmt = &v.wb.state.formatter;
    let Dialog::Import(d) = &mut v.wb.state.dialog else { return div().into_any_element() };
    ui.open(format!("import:{:p}", std::sync::Arc::as_ptr(&d.cancel)));

    if !connected && d.destination == 0 && matches!(d.source, ImportSource::File) {
        d.destination = 1;
    }
    let is_results = matches!(d.source, ImportSource::Results { .. });
    if is_results {
        d.destination = 0;
    }
    let to_table = d.destination == 0;
    let running = d.running;
    // TODO(shared): "is this CSV" by the format's label, since cobalt_import::FileFormat is not
    // reachable from cobalt-gpui; an `Inspection::is_delimited()` would be cleaner.
    let is_csv = d.inspection.as_ref().map(|i| !matches!(i.format.label().as_str(), "Parquet" | "Arrow IPC")).unwrap_or(true);

    // ---- text boxes ----
    let path_in = (!is_results).then(|| ui.text("path", &mut d.path, "", false, window, cx));
    let delim_in = (!is_results && is_csv).then(|| ui.text("delimiter", &mut d.delimiter, ",", false, window, cx));
    let schema_in = (to_table && !file_target).then(|| ui.text("schema", &mut d.schema_name, "dbo", false, window, cx));
    let table_in = to_table.then(|| ui.text("table", &mut d.table_name, "table", false, window, cx));
    let col_ins: Vec<_> = d
        .columns
        .iter_mut()
        .enumerate()
        .map(|(i, c)| (ui.text(&format!("col-name-{i}"), &mut c.name, "", false, window, cx), ui.text(&format!("col-type-{i}"), &mut c.sql_type, "", false, window, cx)))
        .collect();

    // re-read the file when its path or delimiter was edited and the box was left (egui: lost focus)
    if !is_results {
        let key = inspect_key(d);
        match ui.memo.get("inspected") {
            None => {
                ui.memo.insert("inspected", key);
            }
            Some(k) if *k != key && !running && !ui.focused("path", window, cx) && !ui.focused("delimiter", window, cx) => {
                ops::inspect_import(d);
                ui.memo.insert("inspected", inspect_key(d));
            }
            _ => {}
        }
    }
    // look the table up again when its name was edited (existing-table mode)
    if to_table {
        let key = format!("{}.{}", d.schema_name, d.table_name);
        match ui.memo.get("table") {
            Some(k) if *k == key => {}
            _ if ui.focused("schema", window, cx) || ui.focused("table", window, cx) => {}
            prev => {
                if prev.is_some() && d.existing {
                    d.want_existing_columns = true;
                }
                ui.memo.insert("table", key);
            }
        }
    }

    // ---- the form ----
    let intro = if is_results {
        "The rows stream through the target tab's connection as a bulk insert, in one transaction — any connected tab, so results can land on another server."
    } else if to_table {
        "The file streams through the target tab's connection as a bulk insert, in one transaction."
    } else {
        "The file streams to any export target: a local file in any format, or a OneLake lakehouse (Delta table or Files)."
    };
    let mut form = v_flex().gap_1().child(muted(intro, cx));
    if let ImportSource::Results { label, .. } = &d.source {
        form = form.child(row("Source", div().text_sm().font_weight(FontWeight::SEMIBOLD).child(label.clone())));
    }
    if let Some(p) = &path_in {
        form = form.child(row(
            "File",
            h_flex().gap_2().child(input_if(p, "import path", 460., !running)).child(button("import-browse", "Browse…", !running, |_, _, cx| {
                pick_path(cx, false, |v, p| {
                    edit(v, |d| {
                        d.path = p.to_string_lossy().to_string();
                        d.delimiter.clear();
                        d.table_name = table_name_from(&p);
                    });
                    reinspect(v);
                });
            }, cx)),
        ));
        let format_label = d.inspection.as_ref().map(|i| i.format.label()).unwrap_or_else(|| "?".into());
        let mut fmt_row = h_flex().gap_3().child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(format_label));
        if let Some(di) = &delim_in {
            fmt_row = fmt_row.child(div().text_sm().child("Delimiter")).child(input_if(di, "Delimiter", 40., !running)).child(
                Checkbox::new("import-header").label("First row is the header").checked(d.has_header).disabled(running).on_click(cx.listener(|v, c: &bool, _, cx| {
                    edit(v, |d| d.has_header = *c);
                    reinspect(v);
                    cx.notify();
                })),
            );
        }
        if let Some(ins) = &d.inspection {
            let size = fmt_bytes(ins.file_bytes);
            let rows = ins.row_estimate.map(|n| format!("{}{} rows", if ins.estimate_is_exact { "" } else { "≈ " }, fmt_count(n))).unwrap_or_default();
            fmt_row = fmt_row.child(muted(format!("{size}{}{rows}", if rows.is_empty() { "" } else { " · " }), cx));
        }
        form = form.child(row("Format", fmt_row));
    }
    if to_table {
        let mut items: Vec<(String, bool)> = connected_tabs.iter().map(|(i, l)| (l.clone(), *i == d.tab_index)).collect();
        items.push(("Scratch database (opens a tab)".to_string(), false));
        let targets: Vec<usize> = connected_tabs.iter().map(|(i, _)| *i).collect();
        let pick = combo("import-target", "Target connection", target_title, items, 360., move |v, i, window, cx| {
            match targets.get(i) {
                Some(&tab) => edit(v, |d| {
                    if d.tab_index != tab && d.existing {
                        d.want_existing_columns = true;
                    }
                    d.tab_index = tab;
                }),
                None => {
                    // the built-in SQLite file: open its tab with the dialog set aside, then aim at it
                    let dialog = std::mem::take(&mut v.wb.state.dialog);
                    let opened = v.op(|s, c| ops::open_scratch_tab(s, c), cx);
                    v.wb.state.dialog = dialog;
                    if let Some(i) = opened {
                        edit(v, |d| {
                            d.tab_index = i;
                            d.want_existing_columns = d.existing;
                        });
                    }
                    v.sync_tabs(window, cx);
                }
            }
        }, cx);
        form = form.child(row("Target connection", h_flex().gap_2().child(pick).when(!connected, |r| r.child(muted("connecting…", cx)))));
    }
    if !is_results {
        let table_label = if db_name.is_empty() { "Table in this database".to_string() } else { format!("Table in {db_name}") };
        form = form.child(row(
            "Destination",
            h_flex()
                .gap_2()
                .child(choice("import-dest-table", table_label, Some("import destination table"), to_table, !running && connected, |dl| {
                    if let Dialog::Import(d) = dl {
                        d.destination = 0;
                    }
                }, cx))
                .child(choice("import-dest-file", "File or lakehouse…", Some("import destination file"), !to_table, !running, |dl| {
                    if let Dialog::Import(d) = dl {
                        d.destination = 1;
                    }
                }, cx))
                .when(!connected, |r| r.child(muted("connect the tab to load into a table", cx))),
        ));
    }
    if let Some(t) = &table_in {
        let mut target = h_flex().gap_1();
        if let Some(s) = &schema_in {
            target = target.child(input_if(s, "import schema", 90., !running)).child(div().child("."));
        }
        let existing = d.existing;
        target = target
            .child(input_if(t, "import table", 220., !running))
            .child(div().w(px(10.)))
            .child(gpui_kit::component::radio::Radio::new("import-new").label("Create new table").checked(!existing).disabled(running).on_click(cx.listener(|v, _: &bool, _, cx| {
                let was = matches!(&v.wb.state.dialog, Dialog::Import(d) if d.existing);
                edit(v, |d| d.existing = false);
                if was {
                    // back to a new table: restore the file's suggested types
                    if matches!(&v.wb.state.dialog, Dialog::Import(d) if matches!(d.source, ImportSource::File)) {
                        reinspect(v);
                    }
                }
                cx.notify();
            })))
            .child(gpui_kit::component::radio::Radio::new("import-existing").label("Append to existing table").accessibility_label("import existing table").checked(existing).disabled(running).on_click(cx.listener(|v, _: &bool, _, cx| {
                edit(v, |d| {
                    if !d.existing {
                        d.want_existing_columns = true;
                    }
                    d.existing = true;
                });
                cx.notify();
            })));
        form = form.child(row("Target table", target));
    }
    if d.existing && to_table {
        match &d.existing_columns {
            Loadable::Loading => form = form.child(h_flex().gap_2().child(gpui_kit::component::spinner::Spinner::new().small()).child(muted("Reading the table's columns…", cx))),
            Loadable::Failed(e) => form = form.child(colored(format!("Could not read the table: {e}"), theme.danger)),
            Loadable::Loaded(cols) => {
                let missing: Vec<&str> = cols.iter().filter(|t| !t.is_computed && !t.is_identity && !t.nullable && !d.columns.iter().any(|c| c.include && c.name.eq_ignore_ascii_case(&t.name))).map(|t| t.name.as_str()).collect();
                if !missing.is_empty() {
                    form = form.child(colored(format!("Table columns not in the file and NOT NULL: {} — the load will fail unless they have defaults.", missing.join(", ")), theme.warning));
                }
            }
            Loadable::NotLoaded => {}
        }
    }
    if let Some(e) = &d.inspect_error {
        form = form.child(colored(format!("Could not read the file: {e}"), theme.danger));
    }

    // ---- columns ----
    let lock_types = d.existing && to_table;
    let head = |t: &'static str, w: f32| div().w(px(w)).flex_none().text_xs().text_color(theme.muted_foreground).child(t);
    let mut cols = v_flex().gap_1().child(h_flex().gap_2().child(head("", 24.)).child(head("Column", 200.)).child(head("SQL type", 170.)).child(head("Nullable", 60.)).child(head("In the file", 160.)));
    for (i, (c, (name_in, type_in))) in d.columns.iter().zip(col_ins.iter()).enumerate() {
        cols = cols.child(
            h_flex()
                .gap_2()
                .child(div().w(px(24.)).flex_none().child(Checkbox::new(("import-include", i)).accessibility_label(format!("include column {i}")).checked(c.include).disabled(running).on_click(cx.listener(move |v, on: &bool, _, cx| {
                    edit(v, |d| {
                        if let Some(c) = d.columns.get_mut(i) {
                            c.include = *on;
                        }
                    });
                    cx.notify();
                }))))
                .child(input_if(name_in, format!("import column {i}"), 200., !running && !lock_types))
                .child(input_if(type_in, format!("import type {i}"), 170., !running && !lock_types).font_family("Cascadia Mono"))
                .child(div().w(px(60.)).flex_none().child(Checkbox::new(("import-nullable", i)).accessibility_label(format!("nullable column {i}")).checked(c.nullable).disabled(running || lock_types).on_click(cx.listener(move |v, on: &bool, _, cx| {
                    edit(v, |d| {
                        if let Some(c) = d.columns.get_mut(i) {
                            c.nullable = *on;
                        }
                    });
                    cx.notify();
                }))))
                .child(div().w(px(160.)).flex_none().overflow_hidden().child(muted(c.source.clone(), cx))),
        );
    }
    form = form
        .child(div().pt_2().text_sm().font_weight(FontWeight::SEMIBOLD).child(if to_table { "Columns" } else { "Columns (names and types as they will be written)" }))
        .child(div().id("import-cols").max_h(px(200.)).overflow_y_scroll().child(cols));

    // ---- preview ----
    let names: Vec<String> = d.columns.iter().map(|c| c.name.clone()).collect();
    let mut preview_rows: Vec<Vec<String>> = Vec::new();
    if let Some(ins) = &d.inspection {
        preview_rows = ins.preview.iter().map(|r| r.iter().map(|s| clip(s)).collect()).collect();
    }
    if let ImportSource::Results { rs, .. } = &d.source {
        let n = rs.visible_count().min(12);
        preview_rows = (0..n).map(|r| (0..names.len()).map(|c| clip(&rs.cell_text(r, c, fmt))).collect()).collect();
    }
    if !preview_rows.is_empty() {
        let cell = |t: String, bold: bool| div().w(px(130.)).flex_none().overflow_hidden().text_xs().when(bold, |d| d.font_weight(FontWeight::SEMIBOLD)).when(!bold, |d| d.font_family("Cascadia Mono")).child(t);
        let mut grid = v_flex().child(h_flex().gap_2().children(names.iter().map(|n| cell(n.clone(), true))));
        for (i, r) in preview_rows.into_iter().enumerate() {
            grid = grid.child(h_flex().gap_2().when(i % 2 == 1, |d| d.bg(theme.table_even)).children(r.into_iter().map(|t| cell(t, false))));
        }
        let n = if let Some(ins) = &d.inspection { ins.preview.len() } else { grid_rows_hint(&d.source) };
        form = form
            .child(div().pt_2().text_sm().font_weight(FontWeight::SEMIBOLD).child(format!("Preview (first {n} rows)")))
            .child(div().id("import-preview").max_h(px(150.)).overflow_scroll().child(grid));
    }

    // ---- progress, result, buttons ----
    let mut footer = v_flex().gap_2();
    if running || d.result.is_some() {
        let total = if let ImportSource::Results { rs, .. } = &d.source { Some(rs.visible_count() as u64) } else { d.inspection.as_ref().and_then(|i| i.row_estimate) }.unwrap_or(0);
        let frac = if total > 0 { (d.rows_done as f32 / total as f32).min(1.0) } else { 0.0 };
        let elapsed = d.started.map(|s| s.elapsed().as_secs_f32()).unwrap_or(0.0);
        let text = if running { format!("{} rows · {elapsed:.0}s", fmt_count(d.rows_done)) } else { format!("{} rows", fmt_count(d.rows_done)) };
        footer = footer.child(progress("import-progress", if running { frac } else { 1.0 }, text));
    }
    match &d.result {
        Some(Ok(m)) => footer = footer.child(colored(m.clone(), theme.success)),
        Some(Err(e)) => footer = footer.child(colored(e.clone(), theme.danger)),
        None => {}
    }
    let done_ok = matches!(d.result, Some(Ok(_)));
    let can = !running && (d.inspection.is_some() || is_results) && !done_ok && (connected || !to_table);
    let primary = if is_results { "Save rows" } else if to_table { "Import" } else { "Choose target…" };
    let mut row_b = buttons().child(button("import-start", primary, can, |v, _, cx| v.op(|s, c| ops::start_import(s, c), cx), cx).primary());
    if running {
        row_b = row_b.child(button("import-cancel", "Cancel import", true, |v, _, cx| {
            edit(v, |d| d.cancel.store(true, Ordering::Relaxed));
            cx.notify();
        }, cx));
    } else {
        row_b = row_b.child(button("cancel-dialog", if done_ok { "Close" } else { "Cancel" }, true, |v, _, cx| v.cancel_dialog(cx), cx));
    }
    footer = footer.child(row_b);

    let title = if is_results { "Save results as table" } else { "Import data from file" };
    if running {
        v.schedule_wake(std::time::Duration::from_millis(150), cx);
    }
    card("import-dialog", title, 760., form, footer, cx)
}

/// Rows in a result-set preview.
fn grid_rows_hint(source: &ImportSource) -> usize {
    match source {
        ImportSource::Results { rs, .. } => rs.visible_count().min(12),
        ImportSource::File => 0,
    }
}
