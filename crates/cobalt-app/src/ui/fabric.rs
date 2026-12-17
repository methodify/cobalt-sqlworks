//! The Fabric explorer panel: sign-in state, recent and pinned items, workspaces → SQL-capable
//! items, each expandable into an inline object explorer (the Servers tree's database subtree).

use crate::fabric::{FabricAction, FabricStatus};
use crate::state::{AppState, Loadable};
use crate::ui::servers::{self, TreeAction};
use cobalt_core::catalog::DatabaseInfo;
use crate::ui::theme::Theme;
use cobalt_fabric::{SqlItem, SqlItemKind, WorkspaceKind};
use cobalt_store::FabricPin;
use egui::{RichText, Sense, Ui, Vec2};
use egui_phosphor::regular as icons;

const ROW_H: f32 = 24.0;

fn kind_icon(kind: SqlItemKind) -> &'static str {
    match kind {
        SqlItemKind::Warehouse | SqlItemKind::WarehouseSnapshot | SqlItemKind::MirroredWarehouse => icons::WAREHOUSE,
        SqlItemKind::Lakehouse => icons::DROP,
        SqlItemKind::SqlDatabase => icons::DATABASE,
        SqlItemKind::MirroredDatabase | SqlItemKind::MirroredCatalog => icons::COPY,
        SqlItemKind::SqlEndpoint => icons::PLUG,
    }
}

fn pin_kind(p: &FabricPin) -> Option<SqlItemKind> {
    SqlItemKind::parse(&p.item_kind).or(match p.item_kind.as_str() {
        "SqlDatabase" => Some(SqlItemKind::SqlDatabase),
        "SqlEndpoint" => Some(SqlItemKind::SqlEndpoint),
        _ => None,
    })
}

/// Fabric Studio's menu entries (Settings › Advanced › Features).
pub static STUDIO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

fn studio_on() -> bool {
    STUDIO.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn show(ui: &mut Ui, state: &mut AppState, theme: &Theme) -> Vec<FabricAction> {
    let mut actions = Vec::new();
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        ui.label(RichText::new("FABRIC").size(11.0).strong().color(theme.text_muted));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_space(6.0);
            let ready = state.fabric.status() == FabricStatus::Ready;
            let r = ui.add_enabled(ready, egui::Button::new(icons::ARROWS_CLOCKWISE).frame(false));
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "fabric refresh"));
            if r.on_hover_text("Refresh workspaces").clicked() {
                actions.push(FabricAction::Refresh);
            }
            if studio_on() {
                let r = ui.add_enabled(ready, egui::Button::new(icons::LIST_BULLETS).frame(false));
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "fabric inventory all"));
                if r.on_hover_text("Inventory of every workspace: each item with its type, folder and what Cobalt can do with it").clicked() {
                    actions.push(FabricAction::Inventory { workspace: None });
                }
            }
        });
    });

    match state.fabric.status() {
        FabricStatus::SignedOut => {
            ui.add_space(12.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(icons::CUBE).size(36.0).color(theme.text_faint));
                ui.add_space(6.0);
                ui.label(RichText::new("Browse your Fabric workspaces").strong());
                ui.label(RichText::new("Warehouses, SQL analytics endpoints, SQL databases and mirrored databases you can reach, one click from a query.").size(12.0).color(theme.text_muted));
                ui.add_space(10.0);
                let label = match &state.fabric.account {
                    Some(a) => format!("Continue as {}", a.username),
                    None => "Sign in with Microsoft".to_string(),
                };
                let b = ui.add(egui::Button::new(RichText::new(format!("{} {label}", icons::SIGN_IN)).color(egui::Color32::WHITE)).fill(theme.accent));
                b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "fabric sign in"));
                if b.clicked() {
                    actions.push(FabricAction::SignIn);
                }
            });
            return actions;
        }
        FabricStatus::SigningIn => {
            ui.add_space(12.0);
            ui.vertical_centered(|ui| {
                ui.spinner();
                ui.label(RichText::new("Signing in…").color(theme.text_muted));
            });
            return actions;
        }
        FabricStatus::Error(e) => {
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.add_space(8.0);
                ui.colored_label(theme.error, format!("{} {e}", icons::WARNING));
            });
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                if ui.small_button("Sign in again").clicked() {
                    actions.push(FabricAction::SignIn);
                }
                if ui.small_button("Retry").clicked() {
                    actions.push(FabricAction::Refresh);
                }
            });
            if !matches!(state.fabric.workspaces, Loadable::Loaded(_)) {
                return actions;
            }
        }
        FabricStatus::Ready => {}
    }
    // permissions banner: an older consent, or a 403 InsufficientScopes from any call
    if state.fabric.consent_needed() {
        ui.add_space(6.0);
        egui::Frame::new().fill(theme.tint(theme.warning, 0.12)).inner_margin(egui::Margin::symmetric(8, 6)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let what = if state.fabric.missing_scopes.is_empty() { "a permission this sign-in does not carry".to_string() } else { state.fabric.missing_scopes_text() };
            ui.label(RichText::new(format!("{} Cobalt needs new permissions: {what}.", icons::SHIELD_WARNING)).size(12.0));
            ui.label(RichText::new("Your sign-in predates them. Approving takes one browser round; nothing else changes.").size(11.0).color(theme.text_muted));
            ui.horizontal(|ui| {
                let b = ui.add(egui::Button::new(RichText::new(format!("{} Grant permissions…", icons::SIGN_IN)).color(egui::Color32::WHITE)).fill(theme.accent));
                b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "fabric grant permissions"));
                if b.clicked() {
                    actions.push(FabricAction::GrantPermissions);
                }
                if let Some(u) = &state.fabric.admin_consent_url {
                    if ui.small_button("Copy admin consent link").on_hover_text(format!("Your organisation requires an administrator to approve the permissions. Send them this link:\n{u}")).clicked() {
                        ui.ctx().copy_text(u.clone());
                    }
                }
            });
        });
    }

    if let Some(a) = &state.fabric.account {
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            ui.label(RichText::new(format!("{} {}", icons::USER_CIRCLE, a.username)).size(12.0).color(theme.text_muted));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(6.0);
                if ui.add(egui::Button::new(RichText::new("Sign out").size(11.0)).frame(false)).clicked() {
                    actions.push(FabricAction::SignOut);
                }
            });
        });
    }

    ui.horizontal(|ui| {
        ui.add_space(6.0);
        let mut s = state.fabric.search.clone();
        let r = ui.add(egui::TextEdit::singleline(&mut s).hint_text(format!("{} Filter workspaces and items", icons::MAGNIFYING_GLASS)).desired_width(f32::INFINITY));
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "fabric filter"));
        if r.changed() {
            actions.push(FabricAction::Search(s));
        }
    });
    let filter = state.fabric.search.trim().to_lowercase();

    egui::ScrollArea::vertical().id_salt("fabric-tree").auto_shrink([false, false]).show(ui, |ui| {
        // recent
        let recent: Vec<FabricPin> = state.fabric.recent.iter().filter(|p| !state.fabric.is_pinned(&p.item_id)).cloned().collect();
        if !recent.is_empty() && filter.is_empty() {
            section(ui, theme, &format!("{} Recent", icons::CLOCK_COUNTER_CLOCKWISE));
            for p in recent {
                let known = state.fabric.item(&p.item_id).is_some();
                item_row(ui, state, theme, &p.item_id, &p.display_name, pin_kind(&p), Some(&p.workspace_name), false, known, &mut actions, 1, false);
            }
        }
        // pinned
        if !state.fabric.pins.is_empty() {
            section(ui, theme, &format!("{} Pinned", icons::PUSH_PIN));
            for p in state.fabric.pins.clone() {
                if !filter.is_empty() && !p.display_name.to_lowercase().contains(&filter) && !p.workspace_name.to_lowercase().contains(&filter) {
                    continue;
                }
                let known = state.fabric.item(&p.item_id).is_some();
                item_row(ui, state, theme, &p.item_id, &p.display_name, pin_kind(&p), Some(&p.workspace_name), true, known, &mut actions, 1, false);
            }
        }

        section(ui, theme, "Workspaces");
        match &state.fabric.workspaces {
            Loadable::NotLoaded | Loadable::Loading => {
                ui.horizontal(|ui| {
                    ui.add_space(12.0);
                    ui.spinner();
                    ui.label(RichText::new("Loading workspaces…").color(theme.text_muted));
                });
            }
            Loadable::Failed(e) => {
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(12.0);
                    ui.colored_label(theme.error, e);
                });
            }
            Loadable::Loaded(ws) => {
                if ws.is_empty() {
                    ui.horizontal(|ui| {
                        ui.add_space(12.0);
                        ui.label(RichText::new("No Fabric workspaces for this account.").color(theme.text_muted));
                    });
                }
                for w in ws.clone() {
                    let items = state.fabric.items.get(&w.id);
                    let matches_ws = filter.is_empty() || w.display_name.to_lowercase().contains(&filter);
                    let matching_items: Vec<SqlItem> = items
                        .and_then(|l| l.get())
                        .map(|v| v.iter().filter(|i| !i.kind.is_child_endpoint() && (matches_ws || i.display_name.to_lowercase().contains(&filter))).cloned().collect())
                        .unwrap_or_default();
                    if !filter.is_empty() && !matches_ws && matching_items.is_empty() {
                        continue;
                    }
                    let expanded = state.fabric.expanded.contains(&w.id) || (!filter.is_empty() && !matching_items.is_empty());
                    let capacity = w.capacity_id.as_ref().and_then(|c| state.fabric.capacities.get(c));
                    let subtitle = match (&w.kind, capacity, &w.capacity_region) {
                        (WorkspaceKind::Personal, _, _) => "personal".to_string(),
                        (_, Some(c), Some(r)) => format!("{} · {r}", if c.sku.is_empty() { c.display_name.clone() } else { c.sku.clone() }),
                        (_, Some(c), None) => if c.sku.is_empty() { c.display_name.clone() } else { c.sku.clone() },
                        (_, None, Some(r)) => r.clone(),
                        _ => String::new(),
                    };
                    let loaded_empty = items.and_then(|l| l.get()).map(|v| v.iter().all(|i| i.kind.is_child_endpoint())).unwrap_or(false);
                    let r = tree_row(ui, theme, 0, expanded, icons::FOLDER, &w.display_name, if loaded_empty { "no SQL items" } else { &subtitle }, &format!("fabric workspace {}", w.display_name));
                    if r.clicked() {
                        actions.push(FabricAction::ToggleWorkspace(w.id.clone()));
                    }
                    if studio_on() {
                        let wid = w.id.clone();
                        r.context_menu(|ui| {
                            let b = ui.button(format!("{} Inventory", icons::LIST_BULLETS));
                            b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "fabric studio inventory"));
                            if b.on_hover_text("Every item in this workspace, with its type, folder and what Cobalt can do with it, as a result set").clicked() {
                                actions.push(FabricAction::Inventory { workspace: Some(wid.clone()) });
                                ui.close();
                            }
                            let b = ui.button(format!("{} Lineage", icons::FLOW_ARROW));
                            b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "fabric studio lineage"));
                            if b.on_hover_text("What each notebook, pipeline, report and semantic model uses, read from the item definitions").clicked() {
                                actions.push(FabricAction::Lineage { workspace: wid.clone() });
                                ui.close();
                            }
                        });
                    }
                    if expanded {
                        match items {
                            Some(Loadable::Loaded(_)) => {
                                // the workspace's folders, then its items: each under the folder Fabric keeps it in
                                let notebooks: Vec<cobalt_fabric::FabricItem> = state.fabric.notebooks.get(&w.id).and_then(|l| l.get()).map(|v| v.iter().filter(|n| matches_ws || n.display_name.to_lowercase().contains(&filter)).cloned().collect()).unwrap_or_default();
                                let models: Vec<cobalt_fabric::FabricItem> = state.fabric.semantic_models.get(&w.id).and_then(|l| l.get()).map(|v| v.iter().filter(|n| matches_ws || n.display_name.to_lowercase().contains(&filter)).cloned().collect()).unwrap_or_default();
                                let folders = state.fabric.folders.get(&w.id).cloned().unwrap_or_default();
                                let contents = FolderContents { folders: &folders, items: &matching_items, notebooks: &notebooks, models: &models, filtering: !filter.is_empty() && !matches_ws };
                                folder_children(ui, state, theme, &contents, None, 1, &mut actions);
                            }
                            Some(Loadable::Failed(e)) => {
                                ui.horizontal_wrapped(|ui| {
                                    ui.add_space(28.0);
                                    ui.colored_label(theme.error, e);
                                });
                            }
                            _ => {
                                ui.horizontal(|ui| {
                                    ui.add_space(28.0);
                                    ui.spinner();
                                });
                            }
                        }
                    }
                }
            }
        }
        ui.add_space(8.0);
        if let Some((title, done, total)) = &state.fabric.studio {
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.spinner();
                let text = if *total > 0 { format!("{title}: {done} of {total}") } else { format!("{title}…") };
                ui.label(RichText::new(text).size(11.0).color(theme.text_muted));
            });
        }
        if let Some(t) = state.fabric.last_refresh {
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                let s = t.elapsed().as_secs();
                let ago = if s < 60 { "just now".to_string() } else { format!("{} min ago", s / 60) };
                ui.label(RichText::new(format!("Refreshed {ago}")).size(11.0).color(theme.text_faint));
            });
        }
    });
    actions
}

/// A workspace's folders and the items that belong in them (already filtered by the search box).
struct FolderContents<'a> {
    folders: &'a [cobalt_fabric::Folder],
    items: &'a [SqlItem],
    notebooks: &'a [cobalt_fabric::FabricItem],
    models: &'a [cobalt_fabric::FabricItem],
    /// A search is on: folders holding a match open by themselves.
    filtering: bool,
}

impl FolderContents<'_> {
    /// The folder an item hangs under: its `folder_id` when that folder is known, else the root.
    fn place<'b>(&self, folder_id: &'b Option<String>) -> Option<&'b str> {
        folder_id.as_deref().filter(|id| self.folders.iter().any(|f| f.id == *id))
    }
    fn has_items(&self, folder: Option<&str>) -> bool {
        self.items.iter().any(|i| self.place(&i.folder_id) == folder) || self.notebooks.iter().any(|i| self.place(&i.folder_id) == folder) || self.models.iter().any(|i| self.place(&i.folder_id) == folder)
    }
    /// Anything at all under `folder`, at any depth.
    fn has_descendants(&self, folder: &str) -> bool {
        self.has_items(Some(folder)) || self.folders.iter().filter(|f| f.parent_folder_id.as_deref() == Some(folder)).any(|f| self.has_descendants(&f.id))
    }
    fn count(&self, folder: &str) -> usize {
        let here = self.items.iter().filter(|i| self.place(&i.folder_id) == Some(folder)).count() + self.notebooks.iter().filter(|i| self.place(&i.folder_id) == Some(folder)).count() + self.models.iter().filter(|i| self.place(&i.folder_id) == Some(folder)).count();
        here + self.folders.iter().filter(|f| f.parent_folder_id.as_deref() == Some(folder)).map(|f| self.count(&f.id)).sum::<usize>()
    }
}

/// The rows under `folder` (`None` = the workspace root): subfolders first, then SQL items,
/// notebooks and semantic models, each at `depth`.
fn folder_children(ui: &mut Ui, state: &mut AppState, theme: &Theme, c: &FolderContents<'_>, folder: Option<&str>, depth: usize, actions: &mut Vec<FabricAction>) {
    for f in c.folders.iter().filter(|f| f.parent_folder_id.as_deref() == folder) {
        // a folder with nothing of ours in it (other item types) is not worth a row while searching
        if c.filtering && !c.has_descendants(&f.id) {
            continue;
        }
        let expanded = state.fabric.expanded_folders.contains(&f.id) || (c.filtering && c.has_descendants(&f.id));
        let n = c.count(&f.id);
        let sub = if n == 0 { "empty".to_string() } else { format!("{n}") };
        let r = tree_row(ui, theme, depth, expanded, icons::FOLDER, &f.display_name, &sub, &format!("fabric folder {}", f.display_name));
        if r.clicked() {
            actions.push(FabricAction::ToggleFolder(f.id.clone()));
        }
        if expanded {
            folder_children(ui, state, theme, c, Some(&f.id), depth + 1, actions);
        }
    }
    for it in c.items.iter().filter(|i| c.place(&i.folder_id) == folder) {
        let pinned = state.fabric.is_pinned(&it.id);
        item_row(ui, state, theme, &it.id, &it.display_name, Some(it.kind), None, pinned, true, actions, depth, true);
        // a SQL database's analytics endpoint lives under it (shown with its contents)
        if it.kind == SqlItemKind::SqlDatabase && state.fabric.expanded_items.contains(&it.id) {
            if let Some(ep) = state.fabric.endpoint_child(it).cloned() {
                let ep_pinned = state.fabric.is_pinned(&ep.id);
                item_row(ui, state, theme, &ep.id, "SQL analytics endpoint", Some(SqlItemKind::SqlEndpoint), None, ep_pinned, true, actions, depth + 1, true);
            }
        }
    }
    // notebooks (open in a notebook tab; run on the local Spark session)
    for nb in c.notebooks.iter().filter(|i| c.place(&i.folder_id) == folder) {
        let opening = state.fabric.opening.contains(&nb.id);
        notebook_row(ui, theme, nb, opening, depth, actions);
    }
    // semantic models (DAX query tabs; the model explorer under the row)
    for m in c.models.iter().filter(|i| c.place(&i.folder_id) == folder) {
        semantic_model_row(ui, state, theme, m, depth, actions);
    }
}

fn semantic_model_row(ui: &mut Ui, state: &AppState, theme: &Theme, m: &cobalt_fabric::FabricItem, depth: usize, actions: &mut Vec<FabricAction>) {
    let expanded = state.fabric.expanded_models.contains(&m.id);
    let target = state.fabric.model_target(m);
    let sub = match state.model_catalogs.get(&target.key()) {
        Some(Loadable::Loaded(c)) => format!("semantic model · {} tables · {} measures", c.tables.len(), c.measure_count()),
        Some(Loadable::Loading) => "semantic model · loading…".to_string(),
        _ => "semantic model".to_string(),
    };
    let r = tree_row(ui, theme, depth, expanded, icons::CUBE, &m.display_name, &sub, &format!("fabric semantic model {}", m.display_name));
    if r.clicked() {
        actions.push(FabricAction::ToggleModel { item_id: m.id.clone() });
    }
    if r.double_clicked() {
        actions.push(FabricAction::DaxQuery { item_id: m.id.clone() });
    }
    r.context_menu(|ui| {
        if ui.button(format!("{} New DAX query", icons::CUBE)).clicked() {
            actions.push(FabricAction::DaxQuery { item_id: m.id.clone() });
            ui.close();
        }
        if ui.button(format!("{} Explore", icons::TABLE)).on_hover_text("A pivot-table builder: rows, columns, values, filters; the DAX is generated").clicked() {
            actions.push(FabricAction::Explore { item_id: m.id.clone() });
            ui.close();
        }
        if ui.button(if expanded { "Hide model" } else { "Explore model" }).on_hover_text("Tables, columns, measures and relationships under this row").clicked() {
            actions.push(FabricAction::ToggleModel { item_id: m.id.clone() });
            ui.close();
        }
        ui.separator();
        if ui.button("Copy connection string").on_hover_text("The powerbi:// data source for Excel, SSMS, DAX Studio or Tabular Editor").clicked() {
            ui.ctx().copy_text(target.connection_string());
            ui.close();
        }
        if ui.button(format!("{} Open in Fabric portal", icons::ARROW_SQUARE_OUT)).clicked() {
            let _ = open::that(m.portal_url());
            ui.close();
        }
    });
    r.on_hover_text("Click: the model explorer. Double-click: a DAX query tab (runs through the Power BI Arrow query API as the signed-in account)");
    if expanded {
        let mut model_actions = Vec::new();
        super::model_tree::show(ui, theme, &target, state.model_catalogs.get(&target.key()), &state.model_tree_expanded, state.model_show_hidden, depth + 1, &mut model_actions);
        actions.extend(model_actions.into_iter().map(FabricAction::Model));
    }
}

fn notebook_row(ui: &mut Ui, theme: &Theme, nb: &cobalt_fabric::FabricItem, opening: bool, depth: usize, actions: &mut Vec<FabricAction>) {
    let (icon, sub) = if opening { (icons::CIRCLE_NOTCH, "notebook · opening…") } else { (icons::NOTEBOOK, "notebook") };
    if opening {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(150));
    }
    let r = tree_row(ui, theme, depth, false, icon, &nb.display_name, sub, &format!("fabric notebook {}", nb.display_name));
    if r.double_clicked() {
        actions.push(FabricAction::OpenNotebook { item_id: nb.id.clone(), copy: false });
    }
    r.context_menu(|ui| {
        if ui.button("Open notebook").on_hover_text("Opens bound to the Fabric item: Save writes back").clicked() {
            actions.push(FabricAction::OpenNotebook { item_id: nb.id.clone(), copy: false });
            ui.close();
        }
        if ui.button("Open a copy").on_hover_text("A detached local notebook; saving never touches Fabric").clicked() {
            actions.push(FabricAction::OpenNotebook { item_id: nb.id.clone(), copy: true });
            ui.close();
        }
        if ui.button(format!("{} Open in Fabric portal", icons::ARROW_SQUARE_OUT)).clicked() {
            let _ = open::that(nb.portal_url());
            ui.close();
        }
    });
    r.on_hover_text("Double-click: open in a notebook tab (PySpark cells run on the local Spark session, bound to this workspace's lakehouses)");
}

fn section(ui: &mut Ui, theme: &Theme, label: &str) {
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        ui.label(RichText::new(label).size(11.0).strong().color(theme.text_muted));
    });
}

pub(crate) fn tree_row(ui: &mut Ui, theme: &Theme, depth: usize, expanded: bool, icon: &str, label: &str, subtitle: &str, a11y: &str) -> egui::Response {
    tree_row_opt(ui, theme, depth, Some(expanded), icon, label, subtitle, a11y)
}

/// A row that cannot expand: no caret, same layout.
pub(crate) fn tree_leaf(ui: &mut Ui, theme: &Theme, depth: usize, icon: &str, label: &str, subtitle: &str, a11y: &str) -> egui::Response {
    tree_row_opt(ui, theme, depth, None, icon, label, subtitle, a11y)
}

#[allow(clippy::too_many_arguments)]
fn tree_row_opt(ui: &mut Ui, theme: &Theme, depth: usize, expanded: Option<bool>, icon: &str, label: &str, subtitle: &str, a11y: &str) -> egui::Response {
    // click_and_drag: rows can carry a drag payload (Explore's fields, the model tree's names)
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_H), Sense::click_and_drag());
    crate::fonts::note(ui.ctx(), label);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, a11y.to_string()));
    if resp.hovered() {
        ui.painter().rect_filled(rect, 3.0, theme.bg_hover);
    }
    let x = rect.left() + 8.0 + depth as f32 * 16.0;
    let cy = rect.center().y;
    let font = egui::FontId::proportional(13.0);
    if let Some(expanded) = expanded {
        ui.painter().text(egui::pos2(x, cy), egui::Align2::LEFT_CENTER, if expanded { icons::CARET_DOWN } else { icons::CARET_RIGHT }, egui::FontId::proportional(11.0), theme.text_muted);
    }
    ui.painter().text(egui::pos2(x + 16.0, cy), egui::Align2::LEFT_CENTER, icon, font.clone(), theme.accent);
    let g = ui.painter().layout_no_wrap(label.to_string(), font, theme.text);
    let w = g.size().x;
    ui.painter().galley(egui::pos2(x + 36.0, cy - g.size().y / 2.0), g, theme.text);
    if !subtitle.is_empty() {
        ui.painter().text(egui::pos2(x + 36.0 + w + 8.0, cy), egui::Align2::LEFT_CENTER, subtitle, egui::FontId::proportional(11.0), theme.text_faint);
    }
    resp
}

/// One item row. `expandable` rows get a chevron that opens the inline object explorer.
fn item_row(ui: &mut Ui, state: &mut AppState, theme: &Theme, item_id: &str, name: &str, kind: Option<SqlItemKind>, subtitle: Option<&str>, pinned: bool, known: bool, actions: &mut Vec<FabricAction>, depth: usize, expandable: bool) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_H), Sense::click());
    crate::fonts::note(ui.ctx(), name);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("fabric item {name}")));
    if resp.hovered() {
        ui.painter().rect_filled(rect, 3.0, theme.bg_hover);
    }
    let expanded = expandable && state.fabric.expanded_items.contains(item_id);
    let x = rect.left() + 8.0 + depth as f32 * 16.0;
    let cy = rect.center().y;
    let font = egui::FontId::proportional(13.0);
    // chevron
    let chevron_rect = egui::Rect::from_center_size(egui::pos2(x + 5.0, cy), Vec2::new(16.0, ROW_H));
    let chevron = if expandable && known { ui.interact(chevron_rect, ui.scope_id().with(("fabric-chevron", item_id)), Sense::click()) } else { resp.clone() };
    if expandable && known {
        chevron.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("fabric expand {name}")));
        ui.painter().text(egui::pos2(x, cy), egui::Align2::LEFT_CENTER, if expanded { icons::CARET_DOWN } else { icons::CARET_RIGHT }, egui::FontId::proportional(11.0), theme.text_muted);
    }
    let provisioning = state.fabric.details.get(item_id).and_then(|d| d.get()).and_then(|t| t.provisioning.clone());
    let not_ready = provisioning.as_deref().map(|p| !p.eq_ignore_ascii_case("Success")).unwrap_or(false);
    let color = if known { theme.text } else { theme.text_faint };
    let ix = x + 16.0;
    ui.painter().text(egui::pos2(ix, cy), egui::Align2::LEFT_CENTER, kind.map(kind_icon).unwrap_or(icons::DATABASE), font.clone(), if not_ready { theme.text_faint } else { theme.accent });
    let g = ui.painter().layout_no_wrap(name.to_string(), font, color);
    let w = g.size().x;
    ui.painter().galley(egui::pos2(ix + 20.0, cy - g.size().y / 2.0), g, color);
    let sub = match (subtitle, kind) {
        (Some(s), Some(k)) => format!("{} · {s}", k.label()),
        (Some(s), None) => s.to_string(),
        (None, Some(k)) => k.label().to_string(),
        _ => String::new(),
    };
    let sub = if not_ready { format!("{sub} · provisioning") } else if !known { format!("{sub} · not found") } else { sub };
    ui.painter().text(egui::pos2(ix + 20.0 + w + 8.0, cy), egui::Align2::LEFT_CENTER, sub, egui::FontId::proportional(11.0), theme.text_faint);
    if pinned {
        ui.painter().text(egui::pos2(rect.right() - 10.0, cy), egui::Align2::RIGHT_CENTER, icons::PUSH_PIN, egui::FontId::proportional(11.0), theme.text_faint);
    }
    if expandable && known && chevron.clicked() {
        actions.push(FabricAction::ToggleItem { item_id: item_id.to_string() });
    }
    if resp.double_clicked() && known {
        actions.push(FabricAction::Open { item_id: item_id.to_string() });
    }
    let is_lakehouse = kind == Some(SqlItemKind::Lakehouse);
    resp.context_menu(|ui| {
        if ui.add_enabled(known, egui::Button::new("Open query")).clicked() {
            actions.push(FabricAction::Open { item_id: item_id.to_string() });
            ui.close();
        }
        if expandable && ui.add_enabled(known, egui::Button::new(if expanded { "Collapse" } else { "Explore objects" })).clicked() {
            actions.push(FabricAction::ToggleItem { item_id: item_id.to_string() });
            ui.close();
        }
        if expanded {
            let pid = state.fabric.explorer_profile(item_id);
            let db = state.library.profile(pid).and_then(|p| p.database.clone());
            if let Some(database) = db {
                if ui.button("Refresh objects").clicked() {
                    actions.push(FabricAction::Tree(TreeAction::RefreshDatabase { profile: pid, database }));
                    ui.close();
                }
            }
        }
        if ui.button(if pinned { "Unpin" } else { "Pin" }).clicked() {
            actions.push(FabricAction::TogglePin { item_id: item_id.to_string() });
            ui.close();
        }
        ui.separator();
        if is_lakehouse && ui.button(format!("{} New Spark SQL query", icons::FIRE)).on_hover_text("A query tab on the local Spark session with this lakehouse as its default").clicked() {
            actions.push(FabricAction::SparkQuery { item_id: item_id.to_string() });
            ui.close();
        }
        if is_lakehouse && ui.add_enabled(known, egui::Button::new(format!("{} Export results here…", icons::CLOUD))).clicked() {
            actions.push(FabricAction::ExportHere { item_id: item_id.to_string() });
            ui.close();
        }
        let insights = matches!(kind, Some(SqlItemKind::Lakehouse | SqlItemKind::Warehouse | SqlItemKind::SqlEndpoint | SqlItemKind::MirroredDatabase));
        if insights && studio_on() {
            ui.menu_button(format!("{} Query Insights", icons::GAUGE), |ui| {
                for k in crate::studio::Insights::ALL {
                    let b = ui.add_enabled(known, egui::Button::new(k.title()));
                    b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("fabric studio insights {}", k.key())));
                    if b.on_hover_text(k.hover()).clicked() {
                        actions.push(FabricAction::Insights { item_id: item_id.to_string(), kind: k });
                        ui.close();
                    }
                }
            });
        }
        if is_lakehouse && studio_on() {
            let b = ui.add_enabled(known, egui::Button::new(format!("{} Check SQL endpoint drift", icons::GIT_DIFF)));
            b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "fabric studio drift"));
            if b.on_hover_text("Compare the lakehouse's Delta tables on OneLake with what its SQL analytics endpoint shows: missing tables and columns, type differences").clicked() {
                actions.push(FabricAction::Drift { item_id: item_id.to_string() });
                ui.close();
            }
        }
        if ui.add_enabled(known, egui::Button::new("Save to Servers…")).clicked() {
            actions.push(FabricAction::SaveToServers { item_id: item_id.to_string() });
            ui.close();
        }
        if ui.add_enabled(known, egui::Button::new("Copy connection string")).clicked() {
            actions.push(FabricAction::CopyConnectionString { item_id: item_id.to_string() });
            ui.close();
        }
        if ui.add_enabled(known, egui::Button::new(format!("{} Open in Fabric portal", icons::ARROW_SQUARE_OUT))).clicked() {
            actions.push(FabricAction::OpenInPortal { item_id: item_id.to_string() });
            ui.close();
        }
    });
    resp.on_hover_text("Double-click: open a query · chevron: explore objects · right-click: more");

    // inline object explorer: an item *is* one database on the workspace's shared SQL endpoint,
    // so expanding it shows that database's folders directly (never the endpoint's database list).
    if expanded {
        let pid = state.fabric.explorer_profile(item_id);
        match state.library.profile(pid).cloned() {
            Some(profile) => {
                let db_name = profile.database.clone().unwrap_or_default();
                let node = state.library.server(pid);
                let connected = node.creds.is_some();
                let connect_error = match (&node.databases, connected) {
                    (Loadable::Failed(e), false) => Some(e.lines().next().unwrap_or("").to_string()),
                    _ => None,
                };
                if let Some(err) = connect_error {
                    ui.horizontal(|ui| {
                        ui.add_space(x + 36.0 - ui.min_rect().left());
                        ui.label(RichText::new(icons::WARNING).size(12.0).color(theme.error));
                        ui.label(RichText::new(err).size(12.0).color(theme.error));
                    });
                } else if !connected {
                    ui.horizontal(|ui| {
                        ui.add_space(x + 36.0 - ui.min_rect().left());
                        ui.spinner();
                        ui.label(RichText::new("Connecting…").size(12.0).color(theme.text_muted));
                    });
                } else {
                    let mut tree_actions = Vec::new();
                    let engine = node.engine.clone();
                    let dbn = node.db_nodes.entry(db_name.clone()).or_default();
                    dbn.expanded = true;
                    if dbn.objects.needs_load() {
                        tree_actions.push(TreeAction::ExpandDatabase { profile: pid, database: db_name.clone() });
                    }
                    let db = DatabaseInfo { name: db_name, is_system: false, state: "ONLINE".into(), is_read_only: false };
                    servers::database_children(ui, &mut state.library, theme, &profile, &db, engine.as_ref(), depth + 1, &mut tree_actions);
                    actions.extend(tree_actions.into_iter().map(FabricAction::Tree));
                }
            }
            None => {
                ui.horizontal(|ui| {
                    ui.add_space(x + 36.0 - ui.min_rect().left());
                    ui.spinner();
                    ui.label(RichText::new("Fetching connection details…").size(12.0).color(theme.text_muted));
                });
            }
        }
    }
}

#[cfg(test)]
mod folder_tests {
    use super::*;

    fn folder(id: &str, name: &str, parent: Option<&str>) -> cobalt_fabric::Folder {
        cobalt_fabric::Folder { id: id.into(), display_name: name.into(), workspace_id: "w".into(), parent_folder_id: parent.map(str::to_string) }
    }
    fn item(name: &str, folder: Option<&str>) -> cobalt_fabric::FabricItem {
        cobalt_fabric::FabricItem { id: name.into(), workspace_id: "w".into(), display_name: name.into(), description: String::new(), item_type: "Notebook".into(), folder_id: folder.map(str::to_string) }
    }

    #[test]
    fn items_hang_under_known_folders_and_fall_back_to_the_root() {
        let folders = vec![folder("f1", "Finance", None), folder("f2", "Monthly", Some("f1")), folder("f3", "Empty", None)];
        let notebooks = vec![item("nb_root", None), item("nb_fin", Some("f1")), item("nb_month", Some("f2")), item("nb_gone", Some("deleted-folder"))];
        let c = FolderContents { folders: &folders, items: &[], notebooks: &notebooks, models: &[], filtering: false };
        assert_eq!(c.place(&notebooks[1].folder_id), Some("f1"));
        assert_eq!(c.place(&notebooks[3].folder_id), None, "an unknown folder id means the root");
        assert!(c.has_items(None) && c.has_items(Some("f1")) && c.has_items(Some("f2")) && !c.has_items(Some("f3")));
        assert!(c.has_descendants("f1") && !c.has_descendants("f3"));
        assert_eq!(c.count("f1"), 2, "Finance holds its own notebook and Monthly's");
        assert_eq!(c.count("f3"), 0);
    }
}
