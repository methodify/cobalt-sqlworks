//! The Local sidebar: the in-process engine's tables — every open tab's result sets, files and
//! Delta folders, scratch tables (kept across sessions), lakehouse tables read from OneLake and
//! tables made by statements — with what each costs, and the things to do with one: query it,
//! explore it, diff it, keep it as a scratch table, forget it.

pub use cobalt_workbench::actions::LocalAction;
use crate::state::AppState;
use crate::ui::theme::Theme;
use crate::ui::widgets::{icon_button, section_title, tree_row, TreeRow};
use cobalt_local::{TableInfo, TableSource};
use cobalt_workbench::localq;
use egui::{RichText, Ui};
use egui_phosphor::regular as icons;

fn icon_of(t: &TableInfo) -> &'static str {
    match t.source {
        TableSource::Result { .. } => icons::TABLE,
        TableSource::File { ref path } => {
            if path.is_dir() {
                icons::FOLDER_OPEN
            } else {
                icons::FILE
            }
        }
        TableSource::Scratch { .. } => icons::ARCHIVE,
        TableSource::OneLake { .. } => icons::CLOUD,
        TableSource::Sqlite { .. } | TableSource::DuckDb { .. } => icons::FILE_SQL,
        TableSource::Statement => icons::CODE,
    }
}

pub fn show(ui: &mut Ui, state: &mut AppState, tables: &[TableInfo], theme: &Theme) -> Vec<LocalAction> {
    let mut actions = Vec::new();
    egui::Frame::new().inner_margin(egui::Margin::symmetric(6, 4)).show(ui, |ui| {
        ui.horizontal(|ui| {
            section_title(ui, theme, "Local tables");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let r = icon_button(ui, icons::ARROWS_CLOCKWISE, "Refresh the list and every Local tab's completion", true);
                if r.clicked() {
                    actions.push(LocalAction::Refresh);
                }
                let r = icon_button(ui, icons::FILE_ARROW_UP, "Register a file or a Delta folder as a local table…", true);
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "local register"));
                egui::Popup::menu(&r).show(|ui| {
                    if ui.button(format!("{} A file (Parquet, CSV, JSON lines, Arrow)…", icons::FILE)).clicked() {
                        actions.push(LocalAction::RegisterFile);
                        ui.close();
                    }
                    if ui.button(format!("{} A Delta folder…", icons::FOLDER_OPEN)).clicked() {
                        actions.push(LocalAction::RegisterDelta);
                        ui.close();
                    }
                });
                let r = icon_button(ui, icons::LIGHTNING, "New local query (SQL over these tables)", true);
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "local new query"));
                if r.clicked() {
                    actions.push(LocalAction::Query(None));
                }
            });
        });
        let memory: u64 = tables.iter().filter_map(|t| t.memory_bytes).map(|b| b as u64).sum();
        let scratch = tables.iter().filter(|t| matches!(t.source, TableSource::Scratch { .. })).count();
        let mut summary = format!("{} tables · {} in memory", tables.len(), crate::state::fmt_bytes(memory));
        if scratch > 0 {
            summary.push_str(&format!(" · {scratch} scratch"));
        }
        ui.label(RichText::new(summary).size(12.0).color(theme.text_muted)).on_hover_text("Result tables share their tab's memory (nothing is copied); files and scratch tables are read from disk when queried. DataFusion 53 in-process.");
        if tables.is_empty() {
            ui.add_space(8.0);
            ui.label(RichText::new("Nothing here yet. Every result set of every tab becomes a local table named after its tab the moment it starts arriving. Drop a Parquet, CSV, JSON lines or Arrow file, or a Delta folder, on the window to query it in place; Save as local table on a result keeps it across sessions.").size(12.0).color(theme.text_muted));
            ui.add_space(4.0);
            if ui.button(format!("{} New local query", icons::LIGHTNING)).clicked() {
                actions.push(LocalAction::Query(None));
            }
            return;
        }
        let r = ui.add(egui::TextEdit::singleline(&mut state.local_filter).hint_text(format!("{} Filter tables and columns", icons::MAGNIFYING_GLASS)).desired_width(f32::INFINITY));
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "local filter"));
        let filter = state.local_filter.trim().to_lowercase();
        let active_local = state.active().map(|t| t.local.is_some()).unwrap_or(false);
        egui::ScrollArea::vertical().id_salt("local-tables").auto_shrink([false, false]).show(ui, |ui| {
            for (g, (title, hint)) in localq::LOCAL_GROUPS.iter().enumerate() {
                let mut rows: Vec<&TableInfo> = tables.iter().filter(|t| localq::local_group(t) == g).collect();
                if !filter.is_empty() {
                    rows.retain(|t| t.name.to_lowercase().contains(&filter) || t.columns.iter().any(|c| c.name.to_lowercase().contains(&filter)));
                }
                if rows.is_empty() {
                    continue;
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(title.to_uppercase()).size(11.0).strong().color(theme.text_muted)).on_hover_text(*hint);
                    ui.label(RichText::new(rows.len().to_string()).size(11.0).color(theme.text_muted));
                });
                for t in rows {
                    table_row(ui, state, theme, t, active_local, &filter, &mut actions);
                }
            }
            ui.add_space(12.0);
        });
    });
    actions
}

fn table_row(ui: &mut Ui, state: &mut AppState, theme: &Theme, t: &TableInfo, active_local: bool, filter: &str, actions: &mut Vec<LocalAction>) {
    let expanded = state.local_expanded.contains(&t.name);
    let detail = localq::local_detail(t);
    let color = if t.live { Some(theme.accent) } else { None };
    let r = tree_row(ui, theme, TreeRow { depth: 0, expandable: true, expanded, loading: t.live, icon: icon_of(t), icon_color: color, label: &t.name, detail: Some(&detail), selected: false, color_dot: None, kind: "local table" });
    if r.toggle || r.response.clicked() {
        actions.push(LocalAction::Toggle(t.name.clone()));
    }
    if r.response.double_clicked() {
        actions.push(LocalAction::Query(Some(t.name.clone())));
    }
    let is_result = matches!(t.source, TableSource::Result { .. });
    let is_scratch = matches!(t.source, TableSource::Scratch { .. });
    let source = localq::local_source_text(t);
    r.response.clone().on_hover_text(format!("{source}\nDouble-click: a Local query tab over it. Drag a column name into the editor from the Servers tree's Local root."));
    r.response.context_menu(|ui| {
        if ui.button(format!("{} Query (new Local tab)", icons::LIGHTNING)).clicked() {
            actions.push(LocalAction::Query(Some(t.name.clone())));
            ui.close();
        }
        if active_local && ui.button(format!("{} Insert name into editor", icons::PENCIL_SIMPLE)).clicked() {
            actions.push(LocalAction::InsertName(t.name.clone()));
            ui.close();
        }
        if ui.button(format!("{} Explore (pivot builder, no SQL)", icons::ROWS)).clicked() {
            actions.push(LocalAction::Explore(t.name.clone()));
            ui.close();
        }
        if ui.button(format!("{} Diff with…", icons::ARROWS_LEFT_RIGHT)).clicked() {
            actions.push(LocalAction::Diff(t.name.clone()));
            ui.close();
        }
        ui.separator();
        if !is_scratch && ui.button(format!("{} Save as scratch table… (kept across sessions)", icons::ARCHIVE)).clicked() {
            actions.push(LocalAction::SaveScratch(t.name.clone()));
            ui.close();
        }
        if !is_scratch && ui.button(format!("{} Rename…", icons::PENCIL_SIMPLE)).clicked() {
            actions.push(LocalAction::Rename(t.name.clone()));
            ui.close();
        }
        if is_result && ui.button(format!("{} Reveal the tab", icons::EYE)).clicked() {
            actions.push(LocalAction::Reveal(t.name.clone()));
            ui.close();
        }
        if ui.button("Copy name").clicked() {
            actions.push(LocalAction::CopyName(t.name.clone()));
            ui.close();
        }
        ui.separator();
        let label = format!("{} {}", icons::TRASH, localq::local_forget_label(t));
        if ui.button(label).clicked() {
            actions.push(LocalAction::Forget(t.name.clone()));
            ui.close();
        }
    });
    if expanded {
        for c in &t.columns {
            if !filter.is_empty() && !t.name.to_lowercase().contains(filter) && !c.name.to_lowercase().contains(filter) {
                continue;
            }
            let ty = c.sql_type.to_string();
            let cr = tree_row(ui, theme, TreeRow { depth: 1, expandable: false, expanded: false, loading: false, icon: icons::COLUMNS, icon_color: None, label: &c.name, detail: Some(&ty), selected: false, color_dot: None, kind: "column" });
            cr.response.context_menu(|ui| {
                if ui.button("Copy name").clicked() {
                    actions.push(LocalAction::CopyName(c.name.clone()));
                    ui.close();
                }
                if active_local && ui.button("Insert name into editor").clicked() {
                    actions.push(LocalAction::InsertName(c.name.clone()));
                    ui.close();
                }
            });
        }
    }
}
