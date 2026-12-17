//! Execution plan viewer: statement selector, zoomable node graph, properties pane, top operations.

use crate::state::{EditorTab, PlanView};
use crate::ui::theme::Theme;
use crate::ui::widgets::icon_button;
use cobalt_core::Settings;
use cobalt_plan::{IconCategory, LayoutOptions, OpIcon, Severity, Statement};
use egui::{Align2, Color32, FontId, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2};
use egui_phosphor::regular as icons;
use std::sync::Arc;

const NODE_W: f32 = 168.0;
const NODE_H: f32 = 66.0;

/// The Features switch `plan_findings` (set each frame by the app).
pub static PLAN_FINDINGS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub fn ensure_parsed(pv: &mut PlanView) {
    if pv.parsed.is_none() && pv.error.is_none() {
        match cobalt_plan::parse(&pv.xml) {
            Ok(p) => pv.parsed = Some(Arc::new(p)),
            Err(e) => pv.error = Some(e.to_string()),
        }
        pv.layout = None;
    }
    if pv.layout.is_none() {
        if let Some(p) = &pv.parsed {
            let stmts = p.all_statements();
            if let Some(s) = stmts.get(pv.shown_statement.min(stmts.len().saturating_sub(1))) {
                let l = cobalt_plan::layout(s, &LayoutOptions { node_w: NODE_W, node_h: NODE_H, h_gap: 70.0, v_gap: 18.0 });
                pv.layout = Some(Arc::new(l));
            }
        }
    }
    let shown = pv.shown_statement;
    if !PLAN_FINDINGS.load(std::sync::atomic::Ordering::Relaxed) {
        pv.insights = None;
    } else if pv.insights.as_ref().is_none_or(|(i, _)| *i != shown) {
        if let Some(p) = &pv.parsed {
            let stmts = p.all_statements();
            if let Some(s) = stmts.get(shown.min(stmts.len().saturating_sub(1))) {
                pv.insights = Some((shown, Arc::new(cobalt_plan::analyze(s))));
            }
        }
    }
}

fn severity_color(theme: &Theme, s: Severity) -> Color32 {
    match s {
        Severity::High => theme.error,
        Severity::Medium => theme.warning,
        Severity::Low => theme.text_muted,
    }
}

/// The verdict and the ranked findings above the graph. Clicking a finding selects and centres
/// its operator.
fn insights_strip(ui: &mut Ui, pv: &mut PlanView, editor: &mut crate::state::EditorState, theme: &Theme) {
    let Some((_, ins)) = pv.insights.clone() else { return };
    let top = ins.findings.first().map(|f| f.severity);
    let (glyph, color) = match top {
        Some(s) => (if s == Severity::Low { icons::INFO } else { icons::WARNING_CIRCLE }, severity_color(theme, s)),
        None => (icons::CHECK_CIRCLE, theme.success),
    };
    egui::Frame::new().inner_margin(egui::Margin::symmetric(8, 4)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(glyph).color(color).size(15.0));
            let r = ui.add(egui::Label::new(RichText::new(&ins.verdict).color(theme.text).size(12.5)).wrap().sense(Sense::click()));
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, "plan verdict"));
            if !ins.findings.is_empty() && r.clicked() {
                pv.show_insights = !pv.show_insights;
            }
        });
        if !pv.show_insights || ins.findings.is_empty() {
            return;
        }
        let max_h = (ins.findings.len() as f32 * 24.0).min(150.0);
        egui::ScrollArea::vertical().id_salt("plan-findings").max_height(max_h).auto_shrink([false, true]).show(ui, |ui| {
            for (fi, f) in ins.findings.iter().enumerate() {
                ui.horizontal(|ui| {
                    let sev = severity_color(theme, f.severity);
                    let (chip, _) = ui.allocate_exact_size(Vec2::new(52.0, 16.0), Sense::hover());
                    ui.painter().rect_filled(chip, 3.0, sev);
                    ui.painter().text(chip.center(), Align2::CENTER_CENTER, f.severity.label(), FontId::proportional(10.5), Color32::WHITE);
                    let share = f.share.filter(|s| *s >= 0.005).map(|s| format!("  {:.0}%", s * 100.0)).unwrap_or_default();
                    let text = RichText::new(format!("{}{share}", f.title)).size(12.0).color(theme.text);
                    let r = ui.add(egui::Label::new(text).sense(Sense::click()).truncate());
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("finding {}", fi + 1)));
                    if r.clicked() {
                        if let Some(n) = f.node {
                            pv.selected_node = Some(n);
                            pv.focus_node = Some(n);
                            pv.show_properties = true;
                        }
                    }
                    r.on_hover_ui(|ui| {
                        ui.set_max_width(460.0);
                        ui.label(RichText::new(format!("{} · {} · {}", f.kind.label(), f.confidence.label(), f.share.map(|s| format!("{:.0}% {}", s * 100.0, f.basis.label())).unwrap_or_default())).size(11.0).color(theme.text_muted));
                        ui.label(&f.detail);
                        ui.add_space(4.0);
                        ui.label(RichText::new(format!("Fix: {}", f.fix)).color(theme.accent));
                        if let Some(sql) = &f.sql {
                            ui.label(RichText::new(sql).family(egui::FontFamily::Monospace).size(11.0));
                        }
                    });
                    ui.label(RichText::new(f.confidence.label()).size(10.5).color(theme.text_faint)).on_hover_text(match f.confidence {
                        cobalt_plan::Confidence::Observed => "From run-time counters or a warning the server raised",
                        cobalt_plan::Confidence::Estimated => "From the optimizer's estimates only; run with the actual plan to confirm",
                    });
                    if let Some(sql) = &f.sql {
                        if ui.small_button(icons::COPY).on_hover_text(format!("Copy: {sql}")).clicked() {
                            ui.ctx().copy_text(sql.clone());
                        }
                        if ui.small_button(icons::ARROW_LINE_DOWN).on_hover_text("Insert the statement into the editor at the cursor").clicked() {
                            let c = editor.cursor;
                            editor.pending_edit = Some(crate::state::PendingEdit::Replace { start: c, end: c, text: format!("\n{sql}\n"), cursor_after: None });
                        }
                    }
                });
            }
        });
    });
}

fn icon_glyph(icon: OpIcon) -> &'static str {
    use OpIcon::*;
    match icon {
        TableScan => icons::TABLE,
        ClusteredIndexScan | IndexScan | ColumnstoreIndexScan => icons::LIST_MAGNIFYING_GLASS,
        ClusteredIndexSeek | IndexSeek => icons::CROSSHAIR,
        KeyLookup | RidLookup => icons::KEY,
        NestedLoops => icons::ARROWS_CLOCKWISE,
        HashMatch => icons::HASH,
        MergeJoin => icons::GIT_MERGE,
        AdaptiveJoin => icons::SHUFFLE,
        Sort => icons::SORT_ASCENDING,
        Filter => icons::FUNNEL,
        ComputeScalar => icons::FUNCTION,
        StreamAggregate | HashAggregate | WindowAggregate => icons::SIGMA,
        Top => icons::ARROW_LINE_UP,
        Concatenation => icons::ROWS,
        Parallelism => icons::ARROWS_SPLIT,
        TableSpool | IndexSpool | RowCountSpool => icons::SPIRAL,
        Insert | Update | Delete | Merge => icons::PENCIL_SIMPLE,
        Assert => icons::WARNING_CIRCLE,
        SequenceProject | Segment => icons::LIST_NUMBERS,
        ConstantScan => icons::DOT,
        TableValuedFunction => icons::FUNCTION,
        RemoteQuery => icons::CLOUD,
        Collapse | Split | Switch | UdxOp => icons::GIT_BRANCH,
        Result => icons::FLAG_CHECKERED,
        Cursor => icons::CURSOR,
        Other => icons::CIRCLE,
    }
}

fn category_color(theme: &Theme, c: IconCategory) -> Color32 {
    match c {
        IconCategory::Scan => theme.plan.cat_scan,
        IconCategory::Seek => theme.plan.cat_seek,
        IconCategory::Join => theme.plan.cat_join,
        IconCategory::Aggregate => theme.plan.cat_aggregate,
        IconCategory::Sort => theme.plan.cat_sort,
        IconCategory::Dml => theme.plan.cat_dml,
        IconCategory::Parallel => theme.plan.cat_parallel,
        IconCategory::Spool => theme.plan.cat_spool,
        IconCategory::Scalar => theme.plan.cat_scalar,
        IconCategory::Other => theme.plan.cat_other,
    }
}

/// Put `plan` beside this one.
pub fn set_compare(pv: &mut PlanView, plan: Arc<cobalt_plan::Plan>, label: String) {
    let mut other = PlanView::from_plan(plan);
    other.statement_index = 10_000 + pv.statement_index; // its own canvas ids
    other.show_properties = false;
    other.show_top_ops = false;
    // the same statement position when the other plan has one
    other.shown_statement = pv.shown_statement.min(other.parsed.as_ref().map(|p| p.all_statements().len().saturating_sub(1)).unwrap_or(0));
    ensure_parsed(&mut other);
    pv.compare = Some(Box::new(other));
    pv.compare_label = label;
    pv.zoom = 0.0;
}

pub fn show(ui: &mut Ui, tab: &mut EditorTab, theme: &Theme, settings: &Settings, others: &[(String, Arc<cobalt_plan::Plan>)]) {
    let Some(run) = tab.run.as_mut() else { return };
    if run.plans.is_empty() {
        ui.centered_and_justified(|ui| ui.label(RichText::new("No plan").color(theme.text_faint)));
        return;
    }
    // which PlanView? one per statement result set; a selector when several
    let plan_count = run.plans.len();
    let sel_id = egui::Id::unique(("plan-sel", tab.id));
    let mut selected: usize = ui.ctx().memory(|m| m.data.get_temp(sel_id)).unwrap_or(0);
    selected = selected.min(plan_count - 1);
    for pv in run.plans.iter_mut() {
        ensure_parsed(pv);
    }
    let siblings: Vec<Option<Arc<cobalt_plan::Plan>>> = run.plans.iter().map(|p| p.parsed.clone()).collect();
    let past: Vec<(String, Vec<Arc<cobalt_plan::Plan>>)> = tab
        .past_runs
        .iter()
        .filter(|p| !p.run.plans.is_empty())
        .map(|p| (p.run.started_at.format("%H:%M:%S").to_string(), p.run.plans.iter().filter_map(|v| v.plan()).collect()))
        .collect();
    let pv = &mut run.plans[selected];
    let mut save_xml: Option<String> = None;
    let mut open_xml: Option<String> = None;

    egui::Frame::new().fill(theme.bg_panel).show(ui, |ui| {
        ui.set_min_size(ui.available_size());
        // toolbar
        egui::Frame::new().fill(theme.bg_sidebar).inner_margin(egui::Margin::symmetric(6, 3)).show(ui, |ui| {
            ui.horizontal(|ui| {
                if plan_count > 1 {
                    ui.label(RichText::new("Plan").color(theme.text_muted));
                    egui::ComboBox::from_id_salt(sel_id.with("combo")).selected_text(format!("Result {}", selected + 1)).show_ui(ui, |ui| {
                        for i in 0..plan_count {
                            ui.selectable_value(&mut selected, i, format!("Result {}", i + 1));
                        }
                    });
                }
                if let Some(p) = &pv.parsed {
                    let stmts = p.all_statements();
                    if stmts.len() > 1 {
                        ui.label(RichText::new("Statement").color(theme.text_muted));
                        let cur = pv.shown_statement.min(stmts.len() - 1);
                        let mut new_stmt = cur;
                        egui::ComboBox::from_id_salt(sel_id.with("stmt")).width(320.0).selected_text(format!("{}: {}", cur + 1, stmts[cur].text.chars().take(50).collect::<String>().replace('\n', " "))).show_ui(ui, |ui| {
                            for (i, s) in stmts.iter().enumerate() {
                                ui.selectable_value(&mut new_stmt, i, format!("{}: {}  ({:.4})", i + 1, s.text.chars().take(80).collect::<String>().replace('\n', " "), s.subtree_cost));
                            }
                        });
                        if new_stmt != cur {
                            pv.shown_statement = new_stmt;
                            pv.layout = None;
                            pv.selected_node = None;
                            ensure_parsed(pv);
                        }
                    }
                }
                ui.separator();
                if icon_button(ui, icons::MAGNIFYING_GLASS_PLUS, "Zoom in", true).clicked() {
                    pv.zoom = (pv.zoom * 1.2).min(4.0);
                }
                if icon_button(ui, icons::MAGNIFYING_GLASS_MINUS, "Zoom out", true).clicked() {
                    pv.zoom = (pv.zoom / 1.2).max(0.15);
                }
                if icon_button(ui, icons::ARROWS_IN, "Zoom to fit", true).clicked() {
                    pv.zoom = 0.0;
                }
                ui.separator();
                ui.add(egui::TextEdit::singleline(&mut pv.find).hint_text(format!("{} Find node", icons::MAGNIFYING_GLASS)).desired_width(160.0));
                ui.separator();
                egui::ComboBox::from_id_salt("plan-metric").width(130.0).selected_text(METRICS[pv.metric.min(METRICS.len() - 1)]).show_ui(ui, |ui| {
                    for (i, m) in METRICS.iter().enumerate() {
                        ui.selectable_value(&mut pv.metric, i, *m);
                    }
                });
                ui.toggle_value(&mut pv.text_view, format!("{} Tree", icons::TEXT_INDENT)).on_hover_text("The operator tree as indented text");
                ui.toggle_value(&mut pv.heaviest_path, format!("{} Heaviest path", icons::PATH)).on_hover_text("Highlight the path from the result to the leaf with the most work below each step");
                ui.separator();
                // Compare: an earlier run of this tab, another plan of this run, another tab's, a file
                let mut pick: Option<(Arc<cobalt_plan::Plan>, String)> = None;
                let mut pick_file = false;
                let comparing = pv.compare.is_some();
                let cmp = ui.menu_button(format!("{} Compare", icons::COLUMNS), |ui| {
                    if comparing && ui.button("Stop comparing").clicked() {
                        pv.compare = None;
                        pv.zoom = 0.0;
                        ui.close();
                        return;
                    }
                    let earlier: Vec<(String, Arc<cobalt_plan::Plan>)> = past
                        .iter()
                        .flat_map(|(label, plans)| plans.iter().enumerate().map(move |(k, p)| (if plans.len() > 1 { format!("{label} · plan {}", k + 1) } else { label.clone() }, p.clone())))
                        .collect();
                    if !earlier.is_empty() {
                        ui.label(RichText::new("Earlier runs of this tab").color(theme.text_muted).size(11.0));
                        for (label, p) in earlier {
                            if ui.button(&label).clicked() {
                                pick = Some((p, format!("earlier run {label}")));
                                ui.close();
                            }
                        }
                    }
                    if siblings.len() > 1 {
                        ui.label(RichText::new("This run").color(theme.text_muted).size(11.0));
                        for (k, p) in siblings.iter().enumerate() {
                            if k != selected {
                                if let Some(p) = p {
                                    if ui.button(format!("Plan {}", k + 1)).clicked() {
                                        pick = Some((p.clone(), format!("plan {} of this run", k + 1)));
                                        ui.close();
                                    }
                                }
                            }
                        }
                    }
                    if !others.is_empty() {
                        ui.label(RichText::new("Other tabs").color(theme.text_muted).size(11.0));
                        for (label, p) in others {
                            if ui.button(label).clicked() {
                                pick = Some((p.clone(), label.clone()));
                                ui.close();
                            }
                        }
                    }
                    ui.separator();
                    if ui.button("Open a .sqlplan file…").clicked() {
                        pick_file = true;
                        ui.close();
                    }
                });
                cmp.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "compare plans"));
                if pick_file {
                    if let Some(path) = rfd::FileDialog::new().add_filter("Execution plan", &["sqlplan", "xml"]).pick_file() {
                        match std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|x| cobalt_plan::parse(&x).map_err(|e| e.to_string())) {
                            Ok(p) => pick = Some((Arc::new(p), path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default())),
                            Err(e) => pv.error = Some(format!("{}: {e}", path.display())),
                        }
                    }
                }
                if let Some((p, label)) = pick {
                    set_compare(pv, p, label);
                }
                let showplan = pv.source == cobalt_plan::PlanSource::SqlServer;
                if showplan && icon_button(ui, icons::FLOPPY_DISK, "Save plan as .sqlplan", true).clicked() {
                    save_xml = Some(pv.xml.clone());
                }
                if icon_button(ui, icons::CODE, if showplan { "Copy plan XML" } else { "Copy the EXPLAIN JSON" }, true).clicked() {
                    open_xml = Some(pv.xml.clone());
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.toggle_value(&mut pv.show_properties, "Properties");
                    ui.toggle_value(&mut pv.show_top_ops, "Top operations");
                });
            });
        });
        if let Some(e) = &pv.error {
            ui.colored_label(theme.error, format!("Could not parse the plan: {e}"));
            return;
        }
        let Some(plan) = pv.parsed.clone() else { return };
        let stmts = plan.all_statements();
        let Some(stmt) = stmts.get(pv.shown_statement.min(stmts.len().saturating_sub(1))).copied() else { return };
        let Some(layout) = pv.layout.clone() else { return };

        // header: statement summary
        egui::Frame::new().inner_margin(egui::Margin::symmetric(8, 4)).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let mut summary = format!("Cost {:.4}", stmt.subtree_cost);
                if let Some(d) = stmt.degree_of_parallelism {
                    summary.push_str(&format!(" · DOP {d}"));
                }
                if let Some((cpu, el)) = stmt.query_time_ms {
                    summary.push_str(&format!(" · CPU {cpu} ms · elapsed {el} ms"));
                }
                if let Some(m) = stmt.memory_grant_kb {
                    summary.push_str(&format!(" · memory grant {} KB", m));
                }
                if let Some(ct) = stmt.compile_time_ms {
                    summary.push_str(&format!(" · compile {ct} ms"));
                }
                if stmt.is_actual {
                    summary.push_str(" · actual");
                } else {
                    summary.push_str(" · estimated");
                }
                ui.label(RichText::new(summary).size(12.0).color(theme.text_muted));
                let text: String = stmt.text.chars().take(160).collect();
                ui.label(RichText::new(text.replace('\n', " ")).family(egui::FontFamily::Monospace).size(11.5).color(theme.text)).on_hover_text(&stmt.text);
            });
            // warnings the findings do not cover
            for w in stmt.warnings.iter().filter(|w| matches!(w.kind, cobalt_plan::WarningKind::Other(_) | cobalt_plan::WarningKind::UnmatchedIndexes)) {
                ui.label(RichText::new(format!("{} {}", icons::WARNING, w.detail)).color(theme.warning).size(12.0));
            }
        });
        insights_strip(ui, pv, &mut tab.editor, theme);

        let avail = ui.available_rect_before_wrap();
        if pv.compare.is_some() {
            compare_body(ui, avail, pv, stmt, &layout, theme, settings);
            return;
        }
        let props_w = if pv.show_properties { 320.0f32.min(avail.width() * 0.4) } else { 0.0 };
        let top_h = if pv.show_top_ops { 180.0f32.min(avail.height() * 0.4) } else { 0.0 };
        let canvas_rect = Rect::from_min_size(avail.min, Vec2::new(avail.width() - props_w, avail.height() - top_h));
        if pv.text_view {
            tree_text(ui, canvas_rect, pv, stmt, theme);
        } else {
            canvas(ui, canvas_rect, pv, stmt, &layout, theme, settings);
        }
        if pv.show_properties {
            let r = Rect::from_min_max(Pos2::new(canvas_rect.right(), avail.top()), Pos2::new(avail.right(), canvas_rect.bottom()));
            let mut pui = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::top_down(egui::Align::Min)));
            pui.set_clip_rect(r);
            properties(&mut pui, pv, stmt, theme);
        }
        if pv.show_top_ops {
            let r = Rect::from_min_max(Pos2::new(avail.left(), canvas_rect.bottom()), avail.max);
            let mut tui = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::top_down(egui::Align::Min)));
            tui.set_clip_rect(r);
            top_operations(&mut tui, pv, stmt, theme);
        }
    });
    ui.ctx().memory_mut(|m| m.data.insert_temp(sel_id, selected));
    if let Some(xml) = save_xml {
        if let Some(p) = rfd::FileDialog::new().add_filter("Execution plan", &["sqlplan"]).set_file_name("plan.sqlplan").save_file() {
            let _ = std::fs::write(p, xml);
        }
    }
    if let Some(xml) = open_xml {
        ui.ctx().copy_text(xml);
        ui.ctx().memory_mut(|m| m.data.insert_temp(egui::Id::unique("plan-xml-copied"), true));
    }
}

fn canvas(ui: &mut Ui, rect: Rect, pv: &mut PlanView, stmt: &Statement, layout: &cobalt_plan::Layout, theme: &Theme, _settings: &Settings) {
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, 0.0, theme.bg_editor);
    let resp = ui.interact(rect, egui::Id::unique(("plan-canvas", stmt.id, pv.statement_index)), Sense::click_and_drag());
    // zoom to fit
    if pv.zoom <= 0.0 {
        let (w, h) = layout.size;
        let z = ((rect.width() - 40.0) / w.max(1.0)).min((rect.height() - 40.0) / h.max(1.0)).clamp(0.15, 1.25);
        pv.zoom = z;
        pv.pan = Vec2::new(20.0, ((rect.height() - h * z) / 2.0).max(20.0));
    }
    if resp.dragged() {
        pv.pan += resp.drag_delta();
    }
    if resp.hovered() {
        let (scroll, zoom_delta) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta()));
        let ctrl = ui.input(|i| i.modifiers.command);
        if zoom_delta != 1.0 || (ctrl && scroll.y != 0.0) {
            let factor = if zoom_delta != 1.0 { zoom_delta } else if scroll.y > 0.0 { 1.1 } else { 1.0 / 1.1 };
            let mouse = ui.input(|i| i.pointer.hover_pos()).unwrap_or(rect.center());
            let before = (mouse - rect.min - pv.pan) / pv.zoom;
            pv.zoom = (pv.zoom * factor).clamp(0.15, 4.0);
            pv.pan = mouse - rect.min - before * pv.zoom;
        } else if scroll != Vec2::ZERO {
            pv.pan += scroll;
        }
    }
    let z = pv.zoom;
    let find = pv.find.trim().to_lowercase();
    let matches: Vec<usize> = if find.is_empty() { vec![] } else { stmt.find_nodes(&find) };
    let metric = pv.metric;
    let max_metric = if metric == 5 { 3.0 } else { (0..stmt.nodes.len()).map(|i| node_metric(stmt, i, metric)).fold(0.0f64, f64::max).max(1e-9) };
    let heavy: Vec<usize> = if pv.heaviest_path { stmt.heaviest_path() } else { Vec::new() };
    // centre on a node a finding pointed at
    if let Some(f) = pv.focus_node.take() {
        if let Some(r) = layout.rect_of(f) {
            pv.pan = rect.size() / 2.0 - Vec2::new((r.x + r.w / 2.0) * pv.zoom, (r.y + r.h / 2.0) * pv.zoom);
        }
    }
    let origin = rect.min + pv.pan;
    let to_screen = |x: f32, y: f32| Pos2::new(origin.x + x * z, origin.y + y * z);

    // edges
    for e in &layout.edges {
        let (Some(fr), Some(tr)) = (layout.rect_of(e.from), layout.rect_of(e.to)) else { continue };
        // parent (from) is left; child (to) is right
        let a = to_screen(fr.x + fr.w, fr.y + fr.h / 2.0);
        let b = to_screen(tr.x, tr.y + tr.h / 2.0);
        let rows = e.actual_rows.unwrap_or(e.est_rows).max(0.0);
        let thickness = ((1.0 + (rows + 1.0).log10() * 1.6).clamp(1.0, 10.0) as f32) * z.clamp(0.5, 1.5);
        let mid = (a.x + b.x) / 2.0;
        let pts = [a, Pos2::new(mid, a.y), Pos2::new(mid, b.y), b];
        let on_path = heavy.contains(&e.from) && heavy.contains(&e.to);
        let edge_color = if on_path { theme.accent } else { theme.plan.edge };
        painter.add(egui::Shape::line(pts.to_vec(), Stroke::new(if on_path { thickness + 2.0 } else { thickness }, edge_color)));
        // arrow head pointing left into the parent
        let ah = 6.0 * z.clamp(0.5, 1.5);
        painter.add(egui::Shape::convex_polygon(vec![a, Pos2::new(a.x + ah * 1.6, a.y - ah), Pos2::new(a.x + ah * 1.6, a.y + ah)], theme.plan.edge, Stroke::NONE));
        if z > 0.5 {
            let label = cobalt_plan::fmt_thousands(rows);
            painter.text(Pos2::new(mid, (a.y + b.y) / 2.0 - 8.0 * z), Align2::CENTER_BOTTOM, label, FontId::proportional(10.0 * z.clamp(0.7, 1.4)), theme.text_faint);
        }
    }

    // nodes
    let mut hovered: Option<usize> = None;
    let mut clicked: Option<usize> = None;
    for (ni, r) in &layout.rects {
        let node = &stmt.nodes[*ni];
        let top_left = to_screen(r.x, r.y);
        let nrect = Rect::from_min_size(top_left, Vec2::new(r.w * z, r.h * z));
        if !rect.intersects(nrect) {
            continue;
        }
        let cost_t = if metric == 0 { (node.cost_pct / 100.0) as f32 } else { (node_metric(stmt, *ni, metric) / max_metric) as f32 };
        let bg = theme.cost_color(cost_t.powf(0.6));
        let selected = pv.selected_node == Some(*ni);
        let is_match = matches.contains(ni);
        painter.rect_filled(nrect, 6.0 * z, bg);
        let border = if selected {
            Stroke::new(2.0, theme.plan.node_selected)
        } else if is_match {
            Stroke::new(2.0, theme.warning)
        } else if heavy.contains(ni) {
            Stroke::new(2.0, theme.accent)
        } else {
            Stroke::new(1.0, theme.plan.node_border)
        };
        painter.rect_stroke(nrect, 6.0 * z, border, egui::StrokeKind::Outside);
        let icon = cobalt_plan::icon_for(&node.physical_op, &node.logical_op, node.object.as_ref());
        let cat = category_color(theme, icon.category());
        if z >= 0.35 {
            painter.text(nrect.left_top() + Vec2::new(14.0 * z, 16.0 * z), Align2::CENTER_CENTER, icon_glyph(icon), FontId::proportional(18.0 * z), cat);
            let fs = (12.0 * z).max(6.0);
            let name = if node.physical_op == node.logical_op || node.logical_op.is_empty() { node.physical_op.clone() } else { format!("{} ({})", node.physical_op, node.logical_op) };
            let name_galley = painter.layout(name, FontId::proportional(fs), theme.text, (r.w - 30.0) * z);
            painter.galley(nrect.left_top() + Vec2::new(28.0 * z, 6.0 * z), name_galley, theme.text);
            let line2 = node.object.as_ref().map(|o| o.display()).unwrap_or_default();
            // one line, cut with an ellipsis at the node's edge
            let mut job = egui::text::LayoutJob::simple_singleline(line2, FontId::proportional(fs - 1.0), theme.text_muted);
            job.wrap = egui::text::TextWrapping::truncate_at_width((r.w - 36.0) * z);
            let g = painter.layout_job(job);
            painter.galley(nrect.left_top() + Vec2::new(28.0 * z, 30.0 * z), g, theme.text_muted);
            let cost = format!("Cost: {:.0}%", node.cost_pct);
            painter.text(nrect.left_bottom() + Vec2::new(8.0 * z, -6.0 * z), Align2::LEFT_BOTTOM, cost, FontId::proportional(fs - 1.0), theme.text);
            let rows_txt = match &node.actual {
                Some(a) => format!("{} of {}", cobalt_plan::fmt_thousands(a.rows as f64), cobalt_plan::fmt_thousands(node.est_rows)),
                None => cobalt_plan::fmt_thousands(node.est_rows),
            };
            let rows_color = match &node.actual {
                Some(a) if (a.rows as f64 > node.est_rows * 10.0 && a.rows > 100) || ((a.rows as f64) * 10.0 < node.est_rows && node.est_rows > 100.0) => theme.error,
                _ => theme.text_muted,
            };
            painter.text(nrect.right_bottom() + Vec2::new(-8.0 * z, -6.0 * z), Align2::RIGHT_BOTTOM, rows_txt, FontId::proportional(fs - 1.0), rows_color);
            if !node.warnings.is_empty() {
                painter.text(nrect.right_top() + Vec2::new(-10.0 * z, 12.0 * z), Align2::CENTER_CENTER, icons::WARNING, FontId::proportional(14.0 * z), theme.warning);
            }
            if node.parallel {
                painter.text(nrect.right_top() + Vec2::new(-24.0 * z, 12.0 * z), Align2::CENTER_CENTER, icons::ARROWS_SPLIT, FontId::proportional(12.0 * z), theme.plan.cat_parallel);
            }
        }
        if let Some(pos) = ui.input(|i| i.pointer.hover_pos()) {
            if nrect.contains(pos) && rect.contains(pos) {
                hovered = Some(*ni);
                if resp.clicked() {
                    clicked = Some(*ni);
                }
            }
        }
    }
    if let Some(c) = clicked {
        pv.selected_node = Some(c);
    } else if resp.clicked() {
        pv.selected_node = None;
    }
    if let Some(h) = hovered {
        let node = &stmt.nodes[h];
        egui::Tooltip::always_open(ui.ctx().clone(), ui.layer_id(), egui::Id::unique(("plan-tip", h)), egui::PopupAnchor::Pointer).show(|ui| {
            ui.set_max_width(420.0);
            ui.label(RichText::new(format!("{} — {}", node.physical_op, node.logical_op)).strong());
            if let Some(o) = &node.object {
                ui.label(o.display());
            }
            egui::Grid::new(("tip-grid", h)).num_columns(2).spacing([12.0, 2.0]).show(ui, |ui| {
                let row = |ui: &mut Ui, k: &str, v: String| {
                    ui.label(RichText::new(k).color(theme.text_muted));
                    ui.label(v);
                    ui.end_row();
                };
                row(ui, "Estimated rows", cobalt_plan::fmt_thousands(node.est_rows));
                if let Some(a) = &node.actual {
                    row(ui, "Actual rows", cobalt_plan::fmt_thousands(a.rows as f64));
                    row(ui, "Executions", a.executions.to_string());
                    row(ui, "Elapsed", format!("{} ms", a.elapsed_ms));
                    row(ui, "CPU", format!("{} ms", a.cpu_ms));
                    if let Some(lr) = a.logical_reads {
                        row(ui, "Logical reads", lr.to_string());
                    }
                }
                row(ui, "Est. cost", format!("{:.0}% ({:.4})", node.cost_pct, stmt.own_cost(h)));
                row(ui, "Subtree cost", format!("{:.4}", node.est_subtree_cost));
                row(ui, "Est. CPU / IO", format!("{:.5} / {:.5}", node.est_cpu, node.est_io));
                if let Some(m) = &node.execution_mode {
                    row(ui, "Mode", m.clone());
                }
            });
            if let Some(p) = &node.predicate {
                ui.label(RichText::new(format!("Predicate: {}", p.chars().take(300).collect::<String>())).size(11.0).color(theme.text_muted));
            }
            if let Some(p) = &node.seek_predicates {
                ui.label(RichText::new(format!("Seek: {}", p.chars().take(300).collect::<String>())).size(11.0).color(theme.text_muted));
            }
            for w in &node.warnings {
                ui.label(RichText::new(format!("{} {}", icons::WARNING, w.detail)).size(11.0).color(theme.warning));
            }
        });
    }
    if pv.minimap && MINIMAP.load(std::sync::atomic::Ordering::Relaxed) {
        minimap(ui, rect, pv, stmt, layout, theme);
    }
    // zoom badge
    painter.text(rect.right_top() + Vec2::new(-8.0, 8.0), Align2::RIGHT_TOP, format!("{:.0}%", z * 100.0), FontId::proportional(11.0), theme.text_faint);
    if ui.ctx().memory(|m| m.data.get_temp::<bool>(egui::Id::unique("plan-xml-copied")).unwrap_or(false)) {
        painter.text(rect.left_top() + Vec2::new(8.0, 8.0), Align2::LEFT_TOP, "Copied to the clipboard", FontId::proportional(11.0), theme.accent);
        ui.ctx().request_repaint_after(std::time::Duration::from_secs(3));
        if ui.input(|i| i.time) as i64 % 7 == 0 {
            ui.ctx().memory_mut(|m| m.data.remove::<bool>(egui::Id::unique("plan-xml-copied")));
        }
    }
}

/// Two plans side by side: both graphs above, the figures and the matched operators below.
fn compare_body(ui: &mut Ui, avail: Rect, pv: &mut PlanView, stmt: &Statement, layout: &cobalt_plan::Layout, theme: &Theme, settings: &Settings) {
    let Some(mut other) = pv.compare.take() else { return };
    ensure_parsed(&mut other);
    let head_h = 20.0;
    let top_h = (avail.height() * 0.5).max(140.0).min(avail.height() - 60.0);
    let half = avail.width() / 2.0;
    let ra = Rect::from_min_size(avail.min, Vec2::new(half - 3.0, top_h));
    let rb = Rect::from_min_size(Pos2::new(avail.min.x + half + 3.0, avail.min.y), Vec2::new(half - 3.0, top_h));
    let painter = ui.painter().clone();
    for (r, label) in [(ra, "A · this plan".to_string()), (rb, format!("B · {}", pv.compare_label))] {
        painter.rect_filled(Rect::from_min_size(r.min, Vec2::new(r.width(), head_h)), 0.0, theme.bg_sidebar);
        painter.text(r.min + Vec2::new(8.0, head_h / 2.0), Align2::LEFT_CENTER, label, FontId::proportional(11.5), theme.text_muted);
    }
    canvas(ui, Rect::from_min_max(Pos2::new(ra.left(), ra.top() + head_h), ra.max), pv, stmt, layout, theme, settings);
    let other_stmt = other.parsed.clone().and_then(|p| {
        let stmts = p.all_statements();
        stmts.get(other.shown_statement.min(stmts.len().saturating_sub(1))).map(|s| (*s).clone())
    });
    if let (Some(sb), Some(lb)) = (other_stmt, other.layout.clone()) {
        canvas(ui, Rect::from_min_max(Pos2::new(rb.left(), rb.top() + head_h), rb.max), &mut other, &sb, &lb, theme, settings);
        let rt = Rect::from_min_max(Pos2::new(avail.left(), avail.top() + top_h + 4.0), avail.max);
        let mut tui = ui.new_child(egui::UiBuilder::new().max_rect(rt).layout(egui::Layout::top_down(egui::Align::Min)));
        tui.set_clip_rect(rt);
        let ins_a = pv.insights.as_ref().map(|(_, i)| i.clone());
        let ins_b = other.insights.as_ref().map(|(_, i)| i.clone());
        let mut select: Option<(bool, usize)> = None;
        egui::Frame::new().fill(theme.bg_panel).inner_margin(6.0).show(&mut tui, |ui| {
            ui.set_min_size(ui.available_size());
            egui::ScrollArea::both().id_salt(("plan-compare", stmt.id)).auto_shrink([false, false]).show(ui, |ui| {
                compare_table(ui, stmt, &sb, ins_a.as_deref(), ins_b.as_deref(), theme, &mut select);
            });
        });
        match select {
            Some((false, n)) => {
                pv.selected_node = Some(n);
                pv.focus_node = Some(n);
            }
            Some((true, n)) => {
                other.selected_node = Some(n);
                other.focus_node = Some(n);
            }
            None => {}
        }
    } else if let Some(e) = &other.error {
        ui.colored_label(theme.error, format!("Could not read the other plan: {e}"));
    }
    pv.compare = Some(other);
}

fn fmt_figure(label: &str, v: Option<f64>) -> String {
    match v {
        None => "–".into(),
        Some(v) if label == "Estimated cost" => cobalt_plan::fmt_cost(v),
        Some(v) => cobalt_plan::fmt_thousands(v),
    }
}

fn compare_table(ui: &mut Ui, a: &Statement, b: &Statement, ins_a: Option<&cobalt_plan::Insights>, ins_b: Option<&cobalt_plan::Insights>, theme: &Theme, select: &mut Option<(bool, usize)>) {
    let head = |ui: &mut Ui, cols: &[&str]| {
        for c in cols {
            ui.label(RichText::new(*c).strong().size(11.5).color(theme.text_muted));
        }
        ui.end_row();
    };
    let right = |ui: &mut Ui, t: String, c: Color32| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label(RichText::new(t).size(11.5).color(c)));
    };
    egui::Grid::new("plan-compare-figures").striped(true).spacing([18.0, 3.0]).show(ui, |ui| {
        head(ui, &["", "A", "B", "B against A"]);
        for f in cobalt_plan::compare_figures(a, b) {
            if f.a.is_none() && f.b.is_none() {
                continue;
            }
            ui.label(RichText::new(f.label).size(11.5));
            right(ui, fmt_figure(f.label, f.a), theme.text);
            right(ui, fmt_figure(f.label, f.b), theme.text);
            let (txt, col) = match f.ratio() {
                Some(r) if (r - 1.0).abs() < 0.005 => ("same".to_string(), theme.text_faint),
                Some(r) => {
                    let better = if f.lower_is_better { r < 1.0 } else { false };
                    let worse = f.lower_is_better && r > 1.0;
                    let t = if r < 1.0 { format!("−{:.0}%", (1.0 - r) * 100.0) } else if r < 2.0 { format!("+{:.0}%", (r - 1.0) * 100.0) } else { format!("{r:.1}×") };
                    (t, if better { theme.success } else if worse { theme.error } else { theme.text_muted })
                }
                None => (String::new(), theme.text_faint),
            };
            right(ui, txt, col);
            ui.end_row();
        }
    });
    ui.add_space(6.0);
    for (tag, ins) in [("A", ins_a), ("B", ins_b)] {
        if let Some(i) = ins {
            ui.label(RichText::new(format!("{tag}: {}", i.verdict)).size(11.5).color(theme.text));
        }
    }
    ui.add_space(6.0);
    egui::Grid::new("plan-compare-ops").striped(true).spacing([16.0, 3.0]).show(ui, |ui| {
        head(ui, &["Operation", "Object", "A rows", "B rows", "A cost %", "B cost %", "Change"]);
        for r in cobalt_plan::compare_operators(a, b) {
            let rows = |x: &Option<cobalt_plan::OpAgg>| x.as_ref().map(|g| cobalt_plan::fmt_thousands(g.actual_rows.map(|r| r as f64).unwrap_or(g.est_rows))).unwrap_or_default();
            let cost = |x: &Option<cobalt_plan::OpAgg>| x.as_ref().map(|g| format!("{:.1}", g.cost_pct)).unwrap_or_default();
            let status = r.status();
            let color = if r.a.is_none() || r.b.is_none() { theme.warning } else if status.is_empty() { theme.text } else { theme.accent };
            let op = ui.add(egui::Label::new(RichText::new(&r.op).size(11.5).color(color)).sense(Sense::click()));
            if op.clicked() {
                *select = match (&r.a, &r.b) {
                    (Some(g), _) => Some((false, g.first_node)),
                    (None, Some(g)) => Some((true, g.first_node)),
                    _ => None,
                };
            }
            ui.label(RichText::new(&r.object).size(11.5).color(theme.text_muted));
            right(ui, rows(&r.a), theme.text);
            right(ui, rows(&r.b), theme.text);
            right(ui, cost(&r.a), theme.text);
            right(ui, cost(&r.b), theme.text);
            ui.label(RichText::new(status).size(11.5).color(color));
            ui.end_row();
        }
    });
}

/// A small overview in the canvas corner when the plan does not fit: the operators, the visible
/// area, and click or drag to move there.
/// The Features switch `plan_minimap` (set each frame by the app).
pub static MINIMAP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

fn minimap(ui: &mut Ui, rect: Rect, pv: &mut PlanView, stmt: &Statement, layout: &cobalt_plan::Layout, theme: &Theme) {
    let (w, h) = layout.size;
    let z = pv.zoom;
    let view = Rect::from_min_size(Pos2::new(-pv.pan.x / z, -pv.pan.y / z), rect.size() / z);
    let content = Rect::from_min_size(Pos2::ZERO, Vec2::new(w, h));
    if view.contains_rect(content) || w <= 0.0 || h <= 0.0 {
        return;
    }
    // at most a third of the canvas, and none on a canvas too short to hold one
    let (max_w, max_h) = (180.0f32.min(rect.width() * 0.3), 110.0f32.min(rect.height() * 0.4));
    if max_h < 36.0 || max_w < 60.0 {
        return;
    }
    let scale = (max_w / w).min(max_h / h);
    let size = Vec2::new(w * scale, h * scale) + Vec2::splat(8.0);
    let mm = Rect::from_min_size(rect.right_bottom() - size - Vec2::splat(10.0), size);
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(mm, 4.0, theme.bg_panel.gamma_multiply(0.92));
    painter.rect_stroke(mm, 4.0, Stroke::new(1.0, theme.plan.node_border), egui::StrokeKind::Inside);
    let inner = mm.min + Vec2::splat(4.0);
    let map = |x: f32, y: f32| Pos2::new(inner.x + x * scale, inner.y + y * scale);
    for (ni, r) in &layout.rects {
        let n = &stmt.nodes[*ni];
        let nr = Rect::from_min_max(map(r.x, r.y), map(r.x + r.w, r.y + r.h));
        painter.rect_filled(nr, 1.0, theme.cost_color(((n.cost_pct / 100.0) as f32).powf(0.6)));
    }
    let vr = Rect::from_min_max(map(view.min.x.max(0.0), view.min.y.max(0.0)), map(view.max.x.min(w), view.max.y.min(h)));
    painter.rect_stroke(vr, 2.0, Stroke::new(1.5, theme.accent), egui::StrokeKind::Outside);
    let resp = ui.interact(mm, egui::Id::unique(("plan-minimap", stmt.id, pv.statement_index)), Sense::click_and_drag());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "plan minimap"));
    if resp.clicked() || resp.dragged() {
        if let Some(p) = resp.interact_pointer_pos() {
            let cx = (p.x - inner.x) / scale;
            let cy = (p.y - inner.y) / scale;
            pv.pan = rect.size() / 2.0 - Vec2::new(cx * z, cy * z);
        }
    }
}

fn properties(ui: &mut Ui, pv: &mut PlanView, stmt: &Statement, theme: &Theme) {
    egui::Frame::new().fill(theme.bg_panel).inner_margin(6.0).show(ui, |ui| {
        ui.set_min_size(ui.available_size());
        let Some(ni) = pv.selected_node else {
            ui.label(RichText::new("Select an operator to see its properties.").color(theme.text_faint));
            return;
        };
        let Some(node) = stmt.nodes.get(ni) else { return };
        ui.label(RichText::new(node.physical_op.to_string()).strong());
        if let Some(o) = &node.object {
            ui.label(RichText::new(o.display()).size(12.0).color(theme.text_muted));
        }
        ui.separator();
        let filter_id = egui::Id::unique(("prop-filter", stmt.id));
        let mut filter: String = ui.ctx().memory(|m| m.data.get_temp(filter_id)).unwrap_or_default();
        ui.add(egui::TextEdit::singleline(&mut filter).hint_text("Filter properties").desired_width(f32::INFINITY));
        ui.ctx().memory_mut(|m| m.data.insert_temp(filter_id, filter.clone()));
        let f = filter.to_lowercase();
        let mut props: Vec<(String, String)> = Vec::new();
        props.push(("Physical Operation".into(), node.physical_op.clone()));
        props.push(("Logical Operation".into(), node.logical_op.clone()));
        props.push(("Estimated Number of Rows".into(), cobalt_plan::fmt_thousands(node.est_rows)));
        if let Some(a) = &node.actual {
            props.push(("Actual Number of Rows".into(), cobalt_plan::fmt_thousands(a.rows as f64)));
            props.push(("Actual Executions".into(), a.executions.to_string()));
            props.push(("Actual Elapsed (ms)".into(), a.elapsed_ms.to_string()));
            props.push(("Actual CPU (ms)".into(), a.cpu_ms.to_string()));
            if let Some(x) = a.logical_reads {
                props.push(("Logical Reads".into(), x.to_string()));
            }
            if let Some(x) = a.physical_reads {
                props.push(("Physical Reads".into(), x.to_string()));
            }
            if let Some(x) = a.rows_read {
                props.push(("Rows Read".into(), x.to_string()));
            }
            props.push(("Threads".into(), a.threads.to_string()));
        }
        props.push(("Estimated Operator Cost".into(), format!("{:.6} ({:.0}%)", stmt.own_cost(ni), node.cost_pct)));
        props.push(("Estimated Subtree Cost".into(), format!("{:.6}", node.est_subtree_cost)));
        props.push(("Estimated CPU Cost".into(), format!("{:.6}", node.est_cpu)));
        props.push(("Estimated I/O Cost".into(), format!("{:.6}", node.est_io)));
        if let Some(x) = node.est_executions {
            props.push(("Estimated Executions".into(), format!("{x}")));
        }
        if let Some(x) = node.avg_row_size {
            props.push(("Average Row Size (bytes)".into(), x.to_string()));
        }
        props.push(("Parallel".into(), node.parallel.to_string()));
        if let Some(m) = &node.execution_mode {
            props.push(("Execution Mode".into(), m.clone()));
        }
        if let Some(p) = &node.predicate {
            props.push(("Predicate".into(), p.clone()));
        }
        if let Some(p) = &node.seek_predicates {
            props.push(("Seek Predicates".into(), p.clone()));
        }
        if !node.output_list.is_empty() {
            props.push(("Output List".into(), node.output_list.join(", ")));
        }
        for w in &node.warnings {
            props.push(("Warning".into(), w.detail.clone()));
        }
        for (k, v) in &node.properties {
            if !props.iter().any(|(pk, _)| pk.eq_ignore_ascii_case(k)) {
                props.push((k.clone(), v.clone()));
            }
        }
        egui::ScrollArea::vertical().id_salt(("props-scroll", stmt.id)).auto_shrink([false, false]).show(ui, |ui| {
            egui::Grid::new(("props-grid", stmt.id, ni)).num_columns(2).striped(true).spacing([10.0, 3.0]).min_col_width(90.0).show(ui, |ui| {
                for (k, v) in props.iter().filter(|(k, v)| f.is_empty() || k.to_lowercase().contains(&f) || v.to_lowercase().contains(&f)) {
                    ui.label(RichText::new(k).size(11.5).color(theme.text_muted));
                    let shown = if v.chars().count() > 200 { format!("{}…", v.chars().take(200).collect::<String>()) } else { v.clone() };
                    let r = ui.add(egui::Label::new(RichText::new(shown).size(11.5)).sense(Sense::click()).wrap());
                    if r.clicked() {
                        ui.ctx().copy_text(v.clone());
                    }
                    r.on_hover_text(format!("{v}\n\n(click to copy)"));
                    ui.end_row();
                }
            });
        });
    });
}

const TOP_COLS: &[&str] = &["Operation", "Object", "Est. rows", "Actual rows", "Est. error", "Cost %", "Subtree cost", "Elapsed ms", "Reads"];

fn top_operations(ui: &mut Ui, pv: &mut PlanView, stmt: &Statement, theme: &Theme) {
    egui::Frame::new().fill(theme.bg_panel).inner_margin(4.0).show(ui, |ui| {
        ui.set_min_size(ui.available_size());
        let (sort_col, desc) = pv.top_ops_sort;
        let mut nodes: Vec<usize> = (0..stmt.nodes.len()).collect();
        let key = |i: usize| -> f64 {
            let n = &stmt.nodes[i];
            match sort_col {
                2 => n.est_rows,
                3 => n.actual.as_ref().map(|a| a.rows as f64).unwrap_or(-1.0),
                4 => stmt.estimate_error(i).unwrap_or(-1.0),
                5 => n.cost_pct,
                6 => n.est_subtree_cost,
                7 => n.actual.as_ref().map(|a| a.elapsed_ms as f64).unwrap_or(-1.0),
                8 => n.actual.as_ref().and_then(|a| a.logical_reads).map(|r| r as f64).unwrap_or(-1.0),
                _ => 0.0,
            }
        };
        if sort_col >= 2 {
            nodes.sort_by(|a, b| key(*b).partial_cmp(&key(*a)).unwrap_or(std::cmp::Ordering::Equal));
            if !desc {
                nodes.reverse();
            }
        } else {
            nodes.sort_by(|a, b| {
                let (na, nb) = (&stmt.nodes[*a], &stmt.nodes[*b]);
                // column 0 = operation, 1 = object
                let text = |n: &cobalt_plan::Node| if sort_col == 0 { n.physical_op.clone() } else { n.object.as_ref().map(|o| o.display()).unwrap_or_default() };
                let o = text(na).cmp(&text(nb));
                if desc { o.reverse() } else { o }
            });
        }
        let mut new_sort = pv.top_ops_sort;
        let mut select: Option<usize> = None;
        egui::ScrollArea::both().id_salt(("topops", stmt.id)).auto_shrink([false, false]).show(ui, |ui| {
            egui::Grid::new(("topops-grid", stmt.id)).num_columns(TOP_COLS.len()).striped(true).spacing([14.0, 2.0]).show(ui, |ui| {
                for (i, c) in TOP_COLS.iter().enumerate() {
                    let arrow = if sort_col == i { if desc { " ▼" } else { " ▲" } } else { "" };
                    if ui.add(egui::Button::new(RichText::new(format!("{c}{arrow}")).size(11.5).strong()).frame(false)).clicked() {
                        new_sort = if sort_col == i { (i, !desc) } else { (i, true) };
                    }
                }
                ui.end_row();
                for ni in nodes {
                    let n = &stmt.nodes[ni];
                    let selected = pv.selected_node == Some(ni);
                    let color = if selected { theme.accent } else { theme.text };
                    let cells = [
                        n.physical_op.clone(),
                        n.object.as_ref().map(|o| o.display()).unwrap_or_default(),
                        cobalt_plan::fmt_thousands(n.est_rows),
                        n.actual.as_ref().map(|a| cobalt_plan::fmt_thousands(a.rows as f64)).unwrap_or_default(),
                        stmt.estimate_error(ni).filter(|r| *r >= 1.5).map(|r| format!("{r:.0}×")).unwrap_or_default(),
                        format!("{:.1}", n.cost_pct),
                        format!("{:.4}", n.est_subtree_cost),
                        n.actual.as_ref().map(|a| a.elapsed_ms.to_string()).unwrap_or_default(),
                        n.actual.as_ref().and_then(|a| a.logical_reads).map(|r| r.to_string()).unwrap_or_default(),
                    ];
                    for c in cells {
                        let r = ui.add(egui::Label::new(RichText::new(c).size(11.5).color(color)).sense(Sense::click()));
                        if r.clicked() {
                            select = Some(ni);
                        }
                    }
                    ui.end_row();
                }
            });
        });
        pv.top_ops_sort = new_sort;
        if let Some(s) = select {
            pv.selected_node = Some(s);
            pv.show_properties = true;
        }
    });
}

/// Node colouring choices ("Highlight by").
const METRICS: &[&str] = &["Cost %", "Est. rows", "Actual rows", "Elapsed ms", "Logical reads", "Estimate error"];

fn node_metric(stmt: &Statement, i: usize, metric: usize) -> f64 {
    let n = &stmt.nodes[i];
    match metric {
        0 => n.cost_pct,
        1 => n.est_rows,
        2 => n.actual.as_ref().map(|a| a.rows as f64).unwrap_or(0.0),
        3 => n.actual.as_ref().map(|a| a.elapsed_ms as f64).unwrap_or(0.0),
        // orders of magnitude off (10× = 1, 100× = 2), capped so 1,000× is full colour
        5 => stmt.estimate_error(i).map(|r| r.log10().min(3.0)).unwrap_or(0.0),
        _ => n.actual.as_ref().and_then(|a| a.logical_reads).unwrap_or(0) as f64,
    }
}

/// The operator tree as indented text (SET SHOWPLAN_TEXT style), one selectable line per node
/// with the key numbers; find matches are highlighted and clicking selects the node.
fn tree_text(ui: &mut Ui, rect: Rect, pv: &mut PlanView, stmt: &Statement, theme: &Theme) {
    let find = pv.find.trim().to_lowercase();
    let matches: Vec<usize> = if find.is_empty() { vec![] } else { stmt.find_nodes(&find) };
    let metric = pv.metric;
    let max_metric = (0..stmt.nodes.len()).map(|i| node_metric(stmt, i, metric)).fold(0.0f64, f64::max).max(1e-9);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::top_down(egui::Align::Min)));
    child.set_clip_rect(rect);
    child.painter().rect_filled(rect, 0.0, theme.bg_editor);
    egui::ScrollArea::both().id_salt(("plan-text", stmt.id)).auto_shrink([false, false]).show(&mut child, |ui| {
        ui.add_space(4.0);
        // depth-first from the roots, children in plan order
        let roots: Vec<usize> = stmt.nodes.iter().filter(|n| n.parent.is_none()).map(|n| n.index).collect();
        let mut stack: Vec<(usize, usize)> = roots.into_iter().rev().map(|i| (i, 0)).collect();
        while let Some((i, depth)) = stack.pop() {
            let n = &stmt.nodes[i];
            for &c in n.children.iter().rev() {
                stack.push((c, depth + 1));
            }
            let object = n.object.as_ref().map(|o| format!(" [{}{}]", o.table_name(), o.index.as_ref().map(|i| format!(".{i}")).unwrap_or_default())).unwrap_or_default();
            let logical = if n.logical_op.is_empty() || n.logical_op == n.physical_op { String::new() } else { format!(" ({})", n.logical_op) };
            let actual = n.actual.as_ref().map(|a| format!("  act {}  {} ms", cobalt_plan::fmt_thousands(a.rows as f64), a.elapsed_ms)).unwrap_or_default();
            let reads = n.actual.as_ref().and_then(|a| a.logical_reads).map(|r| format!("  reads {}", cobalt_plan::fmt_thousands(r as f64))).unwrap_or_default();
            let line = format!("{}{}{logical}{object}    cost {:.0}%  est {}{actual}{reads}", "    ".repeat(depth), n.physical_op, n.cost_pct, cobalt_plan::fmt_thousands(n.est_rows));
            let selected = pv.selected_node == Some(i);
            let t = (node_metric(stmt, i, metric) / max_metric).clamp(0.0, 1.0) as f32;
            let color = if matches.contains(&i) { theme.warning } else if t > 0.5 { theme.error } else if t > 0.2 { theme.warning } else { theme.text };
            let r = ui.add(egui::Button::selectable(selected, RichText::new(line).family(egui::FontFamily::Monospace).size(12.0).color(color)).frame(false));
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("plan node {}", n.physical_op)));
            if r.clicked() {
                pv.selected_node = Some(i);
            }
            if let Some(w) = n.warnings.first() {
                r.on_hover_text(format!("{:?}", w));
            }
        }
    });
}
