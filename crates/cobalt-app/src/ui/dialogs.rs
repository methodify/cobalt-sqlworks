//! Modal dialogs: connection editor, password, auth waiting, group editor, confirmations,
//! export, change connection, execution options, rename, error, ADS import — plus the
//! About and Keyboard Shortcuts windows.

use crate::ops::{self, AUTH_LABELS, FORMAT_LABELS};
use crate::state::*;
use crate::ui::shell::Frame;
use crate::ui::theme::Theme;
use crate::ui::widgets::{key_chip, mnemonic_button, primary_button, ButtonStyle};
use cobalt_core::*;
use egui::{Key, RichText, Ui, Vec2};
use egui_phosphor::regular as icons;

fn modal<R>(ctx: &egui::Context, theme: &Theme, id: &str, width: f32, add: impl FnOnce(&mut Ui) -> R) -> (R, bool) {
    let max_h = ctx.content_rect().height() - 60.0;
    let m = egui::Modal::new(egui::Id::unique(id)).frame(egui::Frame::window(&ctx.global_style()).fill(theme.bg_panel).inner_margin(16.0)).show(ctx, |ui| {
        ui.set_width(width);
        ui.set_max_height(max_h);
        add(ui)
    });
    let close = m.should_close();
    (m.inner, close)
}

pub fn show(ctx: &egui::Context, f: &mut Frame<'_>) {
    let theme = f.theme;
    match std::mem::take(&mut f.state.dialog) {
        Dialog::None => {}
        Dialog::Connection(d) => connection_dialog(ctx, f, d),
        Dialog::TabularProfile { draft, password, editing, test } => tabular_profile_dialog(ctx, f, *draft, password, editing, test),
        Dialog::Password { profile, mut password, mut remember, purpose, error } => {
            let mut submit = false;
            let mut cancel = false;
            let (_, close) = modal(ctx, theme, "pw", 380.0, |ui| {
                let heading = ui.heading(format!("Password for {}", profile.display_name()));
                ui.label(RichText::new(format!("{} on {}", profile.auth.user_name().unwrap_or(""), profile.server)).color(theme.text_muted));
                ui.add_space(8.0);
                // labelled by the heading, so a screen reader (and cobalt-uia) finds the box by name
                let r = ui.add(egui::TextEdit::singleline(&mut password).password(true).desired_width(f32::INFINITY).id(egui::Id::unique("pw-field"))).labelled_by(heading.id);
                r.request_focus();
                if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    submit = true;
                }
                ui.checkbox(&mut remember, "Remember in the OS keychain");
                if let Some(e) = &error {
                    ui.colored_label(theme.error, e);
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if primary_button(ui, theme, "Connect", !password.is_empty()).clicked() {
                        submit = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
            if submit {
                f.state.dialog = Dialog::Password { profile, password, remember, purpose, error };
                ops::submit_password(f.state, f.cx);
            } else if cancel || close {
                if let ConnectPurpose::Tab { tab, .. } = &purpose {
                    if let Some(t) = f.state.tab_mut(*tab) {
                        t.conn = ConnState::Disconnected;
                        t.pending_run = None;
                    }
                }
            } else {
                f.state.dialog = Dialog::Password { profile, password, remember, purpose, error };
            }
        }
        Dialog::AuthWaiting { profile, purpose, message, device, url, cancel, started } => {
            let mut cancelled = false;
            let (_, close) = modal(ctx, theme, "auth", 420.0, |ui| {
                ui.heading(format!("Signing in to {}", profile.display_name()));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(18.0));
                    ui.label(&message);
                });
                let secs = started.elapsed().as_secs();
                ui.label(RichText::new(format!("Waiting {}:{:02} — the sign-in link stays valid for 15 minutes.", secs / 60, secs % 60)).size(11.0).color(theme.text_muted));
                if let Some(u) = url.lock().clone() {
                    ui.horizontal(|ui| {
                        if ui.small_button(format!("{} Open browser again", icons::ARROW_SQUARE_OUT)).clicked() {
                            cobalt_auth::entra::open_in_browser(&u);
                        }
                        if ui.small_button(format!("{} Copy sign-in link", icons::COPY)).clicked() {
                            ui.ctx().copy_text(u.clone());
                        }
                    });
                }
                if let Some((code, url)) = device.lock().clone() {
                    ui.add_space(8.0);
                    ui.label("Open this page and enter the code:");
                    ui.horizontal(|ui| {
                        ui.hyperlink(&url);
                        if ui.small_button("Open").clicked() {
                            cobalt_auth::entra::open_in_browser(&url);
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&code).size(22.0).strong().family(egui::FontFamily::Monospace));
                        if ui.small_button(icons::COPY).clicked() {
                            ui.ctx().copy_text(code.clone());
                        }
                    });
                }
                ui.add_space(10.0);
                if ui.button("Cancel").clicked() {
                    cancelled = true;
                }
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
            });
            if cancelled || close {
                cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                if let ConnectPurpose::Tab { tab, .. } = &purpose {
                    if let Some(t) = f.state.tab_mut(*tab) {
                        t.conn = ConnState::Disconnected;
                        t.pending_run = None;
                    }
                }
            } else {
                f.state.dialog = Dialog::AuthWaiting { profile, purpose, message, device, url, cancel, started };
            }
        }
        Dialog::Group { mut group, is_new } => {
            let mut save = false;
            let mut cancel = false;
            let (_, close) = modal(ctx, theme, "group", 380.0, |ui| {
                ui.heading(if is_new { "New server group" } else { "Edit server group" });
                ui.add_space(6.0);
                ui.label("Name");
                let r = ui.add(egui::TextEdit::singleline(&mut group.name).desired_width(f32::INFINITY));
                if is_new {
                    r.request_focus();
                }
                ui.label("Color");
                ui.horizontal(|ui| {
                    for c in Color::PALETTE {
                        let (rect, resp) = ui.allocate_exact_size(Vec2::new(24.0, 24.0), egui::Sense::click());
                        ui.painter().rect_filled(rect.shrink(2.0), 5.0, Theme::color32(c));
                        if group.color == c {
                            ui.painter().rect_stroke(rect, 6.0, egui::Stroke::new(2.0, theme.text), egui::StrokeKind::Inside);
                        }
                        if resp.clicked() {
                            group.color = c;
                        }
                    }
                });
                ui.label("Description");
                let mut d = group.description.clone().unwrap_or_default();
                if ui.add(egui::TextEdit::singleline(&mut d).desired_width(f32::INFINITY)).changed() {
                    group.description = if d.trim().is_empty() { None } else { Some(d) };
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if primary_button(ui, theme, "Save", !group.name.trim().is_empty()).clicked() {
                        save = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
            if save {
                ops::save_group(f.state, f.cx, &group);
            } else if !cancel && !close {
                f.state.dialog = Dialog::Group { group, is_new };
            }
        }
        Dialog::ConfirmFabricSave { tab_index } => {
            let (name, ws) = f.state.tabs.get(tab_index).and_then(|t| t.fabric_item.as_ref()).map(|fi| (fi.item.display_name.clone(), f.state.fabric.workspace(&fi.item.workspace_id).map(|w| w.display_name.clone()).unwrap_or_default())).unwrap_or_default();
            let mut choice = 0;
            let (_, close) = modal(ctx, theme, "confirm-fabric-save", 420.0, |ui| {
                ui.heading("Save to Fabric");
                ui.label(format!("Replace the notebook \"{name}\" in workspace \"{ws}\" with this version? Fabric keeps no history of the previous definition."));
                ui.add_space(4.0);
                ui.label(RichText::new("Save As… writes a local .ipynb instead and detaches the tab from Fabric.").size(11.0).color(theme.text_faint));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if mnemonic_button(ui, theme, "&Save to Fabric", ButtonStyle::Primary, true, Some(Key::Enter)) {
                        choice = 1;
                    }
                    if mnemonic_button(ui, theme, "Save &As…", ButtonStyle::Normal, true, None) {
                        choice = 2;
                    }
                    if mnemonic_button(ui, theme, "&Cancel", ButtonStyle::Normal, true, Some(Key::Escape)) {
                        choice = 3;
                    }
                });
            });
            match choice {
                1 => crate::fabric::save_notebook(f.state, f.cx, tab_index),
                2 => crate::notebook::save(f.state, f.cx, tab_index, true),
                3 => {}
                _ => {
                    if !close {
                        f.state.dialog = Dialog::ConfirmFabricSave { tab_index };
                    }
                }
            }
        }
        Dialog::ConfirmClose { tab_index } => {
            let title = f.state.tabs.get(tab_index).map(|t| t.title.clone()).unwrap_or_default();
            let mut choice = 0;
            let (_, close) = modal(ctx, theme, "confirm-close", 380.0, |ui| {
                ui.heading("Unsaved changes");
                ui.label(format!("\"{title}\" has unsaved changes. Save before closing?"));
                ui.add_space(4.0);
                ui.label(RichText::new("Closed tabs can be restored with Ctrl+Shift+T for a while.").size(11.0).color(theme.text_faint));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if mnemonic_button(ui, theme, "&Save", ButtonStyle::Primary, true, Some(Key::Enter)) {
                        choice = 1;
                    }
                    if mnemonic_button(ui, theme, "Do&n't save", ButtonStyle::Normal, true, None) {
                        choice = 2;
                    }
                    if mnemonic_button(ui, theme, "&Cancel", ButtonStyle::Normal, true, Some(Key::Escape)) {
                        choice = 3;
                    }
                });
            });
            match choice {
                1 => {
                    ops::save_file(f.state, f.cx, tab_index, false);
                    if !f.state.tabs.get(tab_index).map(|t| t.is_dirty()).unwrap_or(false) {
                        ops::close_tab(f.state, f.cx, tab_index, true);
                    }
                }
                2 => ops::close_tab(f.state, f.cx, tab_index, true),
                3 => {}
                _ => {
                    if !close {
                        f.state.dialog = Dialog::ConfirmClose { tab_index };
                    }
                }
            }
        }
        Dialog::ConfirmCloseMany { tab_ids, dirty } => {
            let mut choice = 0;
            let n = tab_ids.len();
            let (_, close) = modal(ctx, theme, "confirm-close-many", 420.0, |ui| {
                ui.heading("Unsaved changes");
                ui.label(format!("{} of the {n} tab{} to close {} unsaved changes:", dirty.len(), if n == 1 { "" } else { "s" }, if dirty.len() == 1 { "has" } else { "have" }));
                egui::ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
                    for t in &dirty {
                        ui.label(RichText::new(format!("  {t}")).size(12.0));
                    }
                });
                ui.add_space(4.0);
                ui.label(RichText::new("Closed tabs can be restored with Ctrl+Shift+T for a while; their text is kept.").size(11.0).color(theme.text_faint));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if mnemonic_button(ui, theme, "Do&n't save", ButtonStyle::Primary, true, Some(Key::Enter)) {
                        choice = 2;
                    }
                    if mnemonic_button(ui, theme, "&Cancel", ButtonStyle::Normal, true, Some(Key::Escape)) {
                        choice = 3;
                    }
                });
            });
            match choice {
                2 => ops::close_tabs(f.state, f.cx, &tab_ids),
                3 => {}
                _ => {
                    if !close {
                        f.state.dialog = Dialog::ConfirmCloseMany { tab_ids, dirty };
                    }
                }
            }
        }
        Dialog::RunWithParameters { tab_index, params } => {
            let mut params = params;
            let mut choice = 0;
            let (_, close) = modal(ctx, theme, "run-with-parameters", 460.0, |ui| {
                ui.heading("Run with parameters");
                ui.label(RichText::new("The parameters cell's assignments; a changed value is applied for this run only (the cell keeps its text), then every code cell runs.").size(12.0).color(theme.text_muted));
                ui.add_space(6.0);
                if params.is_empty() {
                    ui.label(RichText::new("The parameters cell has no `name = value` lines.").color(theme.warning));
                } else {
                    egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                        egui::Grid::new("run-params").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                            for (i, (name, value)) in params.iter_mut().enumerate() {
                                ui.label(RichText::new(name.as_str()).monospace());
                                let r = ui.add(egui::TextEdit::singleline(value).desired_width(300.0).font(egui::TextStyle::Monospace));
                                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, format!("parameter {name}")));
                                if i == 0 {
                                    r.request_focus();
                                }
                                ui.end_row();
                            }
                        });
                    });
                    ui.label(RichText::new("Values are Python expressions, as in the cell: '2026-01-01', 100, True.").size(11.0).color(theme.text_faint));
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if mnemonic_button(ui, theme, "&Run", ButtonStyle::Primary, !params.is_empty(), Some(Key::Enter)) {
                        choice = 1;
                    }
                    if mnemonic_button(ui, theme, "&Cancel", ButtonStyle::Normal, true, Some(Key::Escape)) {
                        choice = 2;
                    }
                });
            });
            match choice {
                1 => crate::notebook::run_with_parameters(f.state, f.cx, tab_index, params),
                2 => {}
                _ => {
                    if !close {
                        f.state.dialog = Dialog::RunWithParameters { tab_index, params };
                    }
                }
            }
        }
        Dialog::TileEditor { tab_index, tile, draft, profile } => {
            let mut draft = draft;
            let mut profile = profile;
            let mut choice = 0;
            let profiles: Vec<(cobalt_core::ProfileId, String, Option<String>)> = f.state.library.profiles.iter().map(|p| (p.id, p.display_name(), p.database.clone())).collect();
            let (_, close) = modal(ctx, theme, "tile-editor", 620.0, |ui| {
                ui.heading(if tile.is_some() { "Edit tile" } else { "New tile" });
                egui::Grid::new("tile-editor-grid").num_columns(2).spacing([10.0, 8.0]).show(ui, |ui| {
                    ui.label("Title");
                    let r = ui.add(egui::TextEdit::singleline(&mut draft.title).desired_width(440.0));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "tile title"));
                    ui.end_row();
                    ui.label(if draft.source.is_model() { "Model" } else { "Connection" });
                    if let cobalt_core::TileSource::SemanticModel { target } = &draft.source {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(egui_phosphor::regular::CUBE).color(theme.accent));
                            ui.label(format!("{} · {}", target.model(), target.host_label()));
                            ui.label(RichText::new("DAX, through the Fabric panel's sign-in").size(11.0).color(theme.text_faint));
                        });
                        ui.end_row();
                    } else {
                    let current = profile.and_then(|id| profiles.iter().find(|(pid, _, _)| *pid == id)).map(|(_, n, _)| n.clone()).unwrap_or_else(|| if draft.profile.name.is_empty() { "choose…".into() } else { format!("{} (not in the library)", draft.profile.name) });
                    let cb = egui::ComboBox::from_id_salt("tile-profile").width(440.0).selected_text(current).show_ui(ui, |ui| {
                        for (pid, name, db) in &profiles {
                            if ui.selectable_label(profile == Some(*pid), name).clicked() {
                                profile = Some(*pid);
                                if draft.database.is_none() {
                                    draft.database = db.clone();
                                }
                            }
                        }
                    });
                    cb.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "tile connection"));
                    ui.end_row();
                    ui.label("Database");
                    let mut db = draft.database.clone().unwrap_or_default();
                    let r = ui.add(egui::TextEdit::singleline(&mut db).hint_text("the connection's default").desired_width(440.0));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "tile database"));
                    if r.changed() {
                        draft.database = if db.trim().is_empty() { None } else { Some(db) };
                    }
                    ui.end_row();
                    }
                    ui.label("Query");
                    let r = ui.add(egui::TextEdit::multiline(&mut draft.sql).desired_width(440.0).desired_rows(6).font(egui::TextStyle::Monospace).hint_text("SELECT … (a number tile shows the first cell; a chart or grid the first result set)"));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "tile query"));
                    ui.end_row();
                    ui.label("Show as");
                    ui.horizontal(|ui| {
                        for k in cobalt_core::TileKind::ALL {
                            let r = ui.add(egui::Button::selectable(draft.kind == k, k.label()).small());
                            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("tile kind {}", k.key())));
                            if r.clicked() {
                                draft.kind = k;
                            }
                        }
                        if draft.kind == cobalt_core::TileKind::Chart {
                            ui.label(RichText::new("the chart's settings are on the tile (the sliders button)").size(11.0).color(theme.text_faint));
                        }
                    });
                    ui.end_row();
                    ui.label("Refresh");
                    ui.horizontal(|ui| {
                        egui::ComboBox::from_id_salt("tile-interval").width(120.0).selected_text(cobalt_core::interval_label(draft.interval_secs)).show_ui(ui, |ui| {
                            for (secs, label) in cobalt_core::INTERVALS {
                                if ui.selectable_label(draft.interval_secs == secs, label).clicked() {
                                    draft.interval_secs = secs;
                                }
                            }
                        }).response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "tile interval"));
                        ui.label(RichText::new("Size").size(12.0).color(theme.text_muted));
                        for s in cobalt_core::TileSize::ALL {
                            let r = ui.add(egui::Button::selectable(draft.size == s, s.label()).small());
                            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("tile size {}", s.key())));
                            if r.clicked() {
                                draft.size = s;
                            }
                        }
                    });
                    ui.end_row();
                });
                ui.add_space(10.0);
                let ok = profile.is_some() && !draft.sql.trim().is_empty();
                ui.horizontal(|ui| {
                    if mnemonic_button(ui, theme, if tile.is_some() { "&Save" } else { "&Add" }, ButtonStyle::Primary, ok, Some(Key::Enter)) {
                        choice = 1;
                    }
                    if mnemonic_button(ui, theme, "&Cancel", ButtonStyle::Normal, true, Some(Key::Escape)) {
                        choice = 2;
                    }
                    if !ok {
                        ui.label(RichText::new("pick a connection and write a query").size(11.0).color(theme.text_faint));
                    }
                });
            });
            match choice {
                1 => {
                    if let Some(p) = profile.and_then(|id| f.state.library.profile(id).cloned()) {
                        draft.profile = crate::dashboard::profile_ref(&p);
                    }
                    if draft.title.trim().is_empty() {
                        draft.title = "Tile".into();
                    }
                    match tile {
                        Some(k) => crate::dashboard::update_tile(f.state, f.cx, tab_index, k, draft),
                        None => {
                            crate::dashboard::add_tile(f.state, f.cx, tab_index, draft);
                        }
                    }
                }
                2 => {}
                _ => {
                    if !close {
                        f.state.dialog = Dialog::TileEditor { tab_index, tile, draft, profile };
                    }
                }
            }
        }
        Dialog::PinTile { tab_index, set, title, target, interval_secs, kind } => {
            let mut title = title;
            let mut target = target;
            let mut interval_secs = interval_secs;
            let mut kind = kind;
            let mut choice = 0;
            let dashboards: Vec<(usize, String)> = f.state.tabs.iter().enumerate().filter(|(_, t)| t.is_dashboard()).map(|(i, t)| (i, t.dashboard.as_deref().map(|d| d.file.title.clone()).unwrap_or_else(|| t.title.clone()))).collect();
            let (_, close) = modal(ctx, theme, "pin-tile", 460.0, |ui| {
                ui.heading("Pin to dashboard");
                ui.label(RichText::new("The tab's query runs on its connection as a tile, refreshed on the interval; the chart settings come along.").size(12.0).color(theme.text_muted));
                ui.add_space(6.0);
                egui::Grid::new("pin-tile-grid").num_columns(2).spacing([10.0, 8.0]).show(ui, |ui| {
                    ui.label("Title");
                    let r = ui.add(egui::TextEdit::singleline(&mut title).desired_width(300.0));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "pin title"));
                    ui.end_row();
                    ui.label("Dashboard");
                    let current = target.and_then(|i| dashboards.iter().find(|(j, _)| *j == i)).map(|(_, n)| n.clone()).unwrap_or_else(|| "a new dashboard".into());
                    egui::ComboBox::from_id_salt("pin-target").width(300.0).selected_text(current).show_ui(ui, |ui| {
                        if ui.selectable_label(target.is_none(), "a new dashboard").clicked() {
                            target = None;
                        }
                        for (i, name) in &dashboards {
                            if ui.selectable_label(target == Some(*i), name).clicked() {
                                target = Some(*i);
                            }
                        }
                    }).response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "pin target"));
                    ui.end_row();
                    ui.label("Show as");
                    ui.horizontal(|ui| {
                        for k in cobalt_core::TileKind::ALL {
                            let r = ui.add(egui::Button::selectable(kind == k, k.label()).small());
                            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("pin kind {}", k.key())));
                            if r.clicked() {
                                kind = k;
                            }
                        }
                    });
                    ui.end_row();
                    ui.label("Refresh");
                    egui::ComboBox::from_id_salt("pin-interval").width(120.0).selected_text(cobalt_core::interval_label(interval_secs)).show_ui(ui, |ui| {
                        for (secs, label) in cobalt_core::INTERVALS {
                            if ui.selectable_label(interval_secs == secs, label).clicked() {
                                interval_secs = secs;
                            }
                        }
                    }).response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "pin interval"));
                    ui.end_row();
                });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if mnemonic_button(ui, theme, "&Pin", ButtonStyle::Primary, true, Some(Key::Enter)) {
                        choice = 1;
                    }
                    if mnemonic_button(ui, theme, "&Cancel", ButtonStyle::Normal, true, Some(Key::Escape)) {
                        choice = 2;
                    }
                });
            });
            match choice {
                1 => crate::dashboard::pin(f.state, f.cx, tab_index, set, title, target, interval_secs, kind),
                2 => {}
                _ => {
                    if !close {
                        f.state.dialog = Dialog::PinTile { tab_index, set, title, target, interval_secs, kind };
                    }
                }
            }
        }
        Dialog::ConfirmDeleteProfile { profile } => {
            let name = f.state.library.profile(profile).map(|p| p.display_name()).unwrap_or_default();
            let (choice, close) = modal(ctx, theme, "del-profile", 380.0, |ui| {
                ui.heading("Delete connection");
                ui.label(format!("Delete \"{name}\"? Its saved password is removed from the keychain too."));
                ui.add_space(10.0);
                let mut c = 0;
                ui.horizontal(|ui| {
                    if mnemonic_button(ui, theme, "&Delete", ButtonStyle::Danger, true, None) {
                        c = 1;
                    }
                    if mnemonic_button(ui, theme, "&Cancel", ButtonStyle::Normal, true, Some(Key::Escape)) {
                        c = 2;
                    }
                });
                c
            });
            match choice {
                1 => ops::delete_profile(f.state, f.cx, profile),
                2 => {}
                _ => {
                    if !close {
                        f.state.dialog = Dialog::ConfirmDeleteProfile { profile };
                    }
                }
            }
        }
        Dialog::ConfirmEmptyScratch => {
            let (choice, close) = modal(ctx, theme, "empty-scratch", 420.0, |ui| {
                ui.heading("Empty scratch database");
                ui.label("Delete every table in the scratch database? Tabs connected to it are disconnected; the file is made again on the next connection.");
                ui.add_space(10.0);
                let mut c = 0;
                ui.horizontal(|ui| {
                    if mnemonic_button(ui, theme, "&Empty", ButtonStyle::Danger, true, None) {
                        c = 1;
                    }
                    if mnemonic_button(ui, theme, "&Cancel", ButtonStyle::Normal, true, Some(Key::Escape)) {
                        c = 2;
                    }
                });
                c
            });
            match choice {
                1 => ops::empty_scratch(f.state, f.cx),
                2 => {}
                _ => {
                    if !close {
                        f.state.dialog = Dialog::ConfirmEmptyScratch;
                    }
                }
            }
        }
        Dialog::ConfirmDeleteGroup { group } => {
            let name = f.state.library.group(group).map(|g| g.name.clone()).unwrap_or_default();
            let (choice, close) = modal(ctx, theme, "del-group", 380.0, |ui| {
                ui.heading("Delete group");
                ui.label(format!("Delete group \"{name}\"? Its connections are kept (ungrouped)."));
                ui.add_space(10.0);
                let mut c = 0;
                ui.horizontal(|ui| {
                    if mnemonic_button(ui, theme, "&Delete", ButtonStyle::Danger, true, None) {
                        c = 1;
                    }
                    if mnemonic_button(ui, theme, "&Cancel", ButtonStyle::Normal, true, Some(Key::Escape)) {
                        c = 2;
                    }
                });
                c
            });
            match choice {
                1 => ops::delete_group(f.state, f.cx, group),
                2 => {}
                _ => {
                    if !close {
                        f.state.dialog = Dialog::ConfirmDeleteGroup { group };
                    }
                }
            }
        }
        Dialog::ConfirmWrite { tab_index, statement_preview, script, opts, start_line } => {
            let (choice, close) = modal(ctx, theme, "confirm-write", 460.0, |ui| {
                ui.heading(format!("{} Read-only guard", icons::SHIELD_WARNING));
                ui.label("This connection is marked read-only and the script contains a statement that may modify data:");
                ui.add_space(4.0);
                ui.label(RichText::new(&statement_preview).family(egui::FontFamily::Monospace).color(theme.warning));
                ui.add_space(10.0);
                let mut c = 0;
                ui.horizontal(|ui| {
                    if mnemonic_button(ui, theme, "&Run anyway", ButtonStyle::Warning, true, None) {
                        c = 1;
                    }
                    if mnemonic_button(ui, theme, "&Cancel", ButtonStyle::Normal, true, Some(Key::Escape)) {
                        c = 2;
                    }
                });
                c
            });
            match choice {
                1 => ops::execute(f.state, f.cx, tab_index, script, opts, start_line),
                2 => {}
                _ => {
                    if !close {
                        f.state.dialog = Dialog::ConfirmWrite { tab_index, statement_preview, script, opts, start_line };
                    }
                }
            }
        }
        Dialog::Export(d) => export_dialog(ctx, f, d),
        Dialog::Import(d) => import_dialog(ctx, f, d),
        Dialog::ChangeConnection { tab_index } => {
            let mut pick: Option<ProfileId> = None;
            let mut new_conn = false;
            let mut cancel = false;
            let profiles = f.state.library.profiles.clone();
            let groups = f.state.library.groups.clone();
            let (_, close) = modal(ctx, theme, "change-conn", 460.0, |ui| {
                ui.heading("Choose a connection");
                ui.add_space(6.0);
                egui::ScrollArea::vertical().max_height(360.0).auto_shrink([false, true]).show(ui, |ui| {
                    let mut list = |ui: &mut Ui, ps: Vec<&ConnectionProfile>| {
                        for p in ps {
                            let color = p.color.or_else(|| p.group.and_then(|g| groups.iter().find(|x| x.id == g)).map(|g| g.color));
                            let r = ui.add(egui::Button::new(format!("{}  {}   {}", icons::HARD_DRIVES, p.display_name(), p.database.clone().unwrap_or_default())).frame(false).min_size(Vec2::new(ui.available_width(), 26.0)));
                            if let Some(c) = color {
                                ui.painter().rect_filled(egui::Rect::from_min_size(r.rect.min, Vec2::new(3.0, r.rect.height())), 2.0, Theme::color32(c));
                            }
                            if r.clicked() {
                                pick = Some(p.id);
                            }
                        }
                    };
                    let ungrouped: Vec<&ConnectionProfile> = profiles.iter().filter(|p| p.group.is_none()).collect();
                    list(ui, ungrouped);
                    for g in &groups {
                        ui.label(RichText::new(&g.name).size(11.0).color(Theme::color32(g.color)).strong());
                        list(ui, profiles.iter().filter(|p| p.group == Some(g.id)).collect());
                    }
                    if profiles.is_empty() {
                        ui.label(RichText::new("No saved connections yet.").color(theme.text_faint));
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button(format!("{} New connection…", icons::PLUS)).clicked() {
                        new_conn = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
            if let Some(id) = pick {
                let tab = f.state.tabs[tab_index].id;
                if let Some(p) = f.state.library.profile(id).cloned() {
                    ops::begin_connect(f.state, f.cx, p, ConnectPurpose::Tab { tab, database: None });
                }
            } else if new_conn {
                let tab = f.state.tabs[tab_index].id;
                ops::open_connection_dialog(f.state, f.cx, None, None, Some(ConnectPurpose::Tab { tab, database: None }));
            } else if cancel || close {
                if let Some(t) = f.state.tabs.get_mut(tab_index) {
                    t.pending_run = None;
                }
            } else {
                f.state.dialog = Dialog::ChangeConnection { tab_index };
            }
        }
        Dialog::ExecOptions { tab_index, mut opts } => {
            let mut apply = false;
            let mut cancel = false;
            let (_, close) = modal(ctx, theme, "exec-opts", 420.0, |ui| {
                ui.heading("Execution options for this tab");
                ui.add_space(6.0);
                egui::Grid::new("exec-grid").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                    ui.label("Row cap (0 = unlimited)");
                    ui.add(egui::DragValue::new(&mut opts.row_cap).speed(1000));
                    ui.end_row();
                    ui.label("Timeout seconds (0 = none)");
                    ui.add(egui::DragValue::new(&mut opts.timeout_secs));
                    ui.end_row();
                    ui.label("Isolation level");
                    let labels = ["(session default)", "READ UNCOMMITTED", "READ COMMITTED", "REPEATABLE READ", "SERIALIZABLE", "SNAPSHOT"];
                    let mut idx = match opts.isolation {
                        None => 0,
                        Some(IsolationLevel::ReadUncommitted) => 1,
                        Some(IsolationLevel::ReadCommitted) => 2,
                        Some(IsolationLevel::RepeatableRead) => 3,
                        Some(IsolationLevel::Serializable) => 4,
                        Some(IsolationLevel::Snapshot) => 5,
                    };
                    egui::ComboBox::from_id_salt("iso").selected_text(labels[idx]).show_ui(ui, |ui| {
                        for (i, l) in labels.iter().enumerate() {
                            ui.selectable_value(&mut idx, i, *l);
                        }
                    });
                    opts.isolation = match idx {
                        1 => Some(IsolationLevel::ReadUncommitted),
                        2 => Some(IsolationLevel::ReadCommitted),
                        3 => Some(IsolationLevel::RepeatableRead),
                        4 => Some(IsolationLevel::Serializable),
                        5 => Some(IsolationLevel::Snapshot),
                        _ => None,
                    };
                    ui.end_row();
                });
                ui.checkbox(&mut opts.nocount, "SET NOCOUNT ON");
                ui.checkbox(&mut opts.arithabort, "SET ARITHABORT ON");
                ui.checkbox(&mut opts.xact_abort, "SET XACT_ABORT ON");
                ui.checkbox(&mut opts.statistics_io, "SET STATISTICS IO ON");
                ui.checkbox(&mut opts.statistics_time, "SET STATISTICS TIME ON");
                ui.add_space(6.0);
                ui.label(RichText::new("Session options ((default) = leave the server's setting; the Settings page holds the defaults for new tabs)").size(11.0).color(theme.text_muted));
                egui::Grid::new("exec-tri").num_columns(4).spacing([12.0, 4.0]).show(ui, |ui| {
                    crate::ui::settings::tri_state(ui, "ANSI_NULLS", &mut opts.ansi_nulls);
                    crate::ui::settings::tri_state(ui, "ANSI_PADDING", &mut opts.ansi_padding);
                    ui.end_row();
                    crate::ui::settings::tri_state(ui, "ANSI_WARNINGS", &mut opts.ansi_warnings);
                    crate::ui::settings::tri_state(ui, "QUOTED_IDENTIFIER", &mut opts.quoted_identifier);
                    ui.end_row();
                    crate::ui::settings::tri_state(ui, "CONCAT_NULL_YIELDS_NULL", &mut opts.concat_null_yields_null);
                    crate::ui::settings::tri_state(ui, "NUMERIC_ROUNDABORT", &mut opts.numeric_roundabort);
                    ui.end_row();
                    crate::ui::settings::tri_state(ui, "IMPLICIT_TRANSACTIONS", &mut opts.implicit_transactions);
                    ui.end_row();
                });
                crate::ui::settings::lock_and_deadlock(ui, &mut opts);
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if primary_button(ui, theme, "Apply", true).clicked() {
                        apply = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
            if apply {
                if let Some(t) = f.state.tabs.get_mut(tab_index) {
                    t.exec = opts;
                }
            } else if !cancel && !close {
                f.state.dialog = Dialog::ExecOptions { tab_index, opts };
            }
        }
        Dialog::SparkLakehouse { tab_index, workspace } => {
            let mut workspace = workspace;
            let mut pick: Option<(String, String)> = None; // (workspace id, lakehouse id)
            let mut cancel = false;
            let mut open_fabric = false;
            let signed_in = f.state.fabric.slot.is_some();
            let workspaces: Vec<(String, String)> = f.state.fabric.workspaces.get().map(|v| v.iter().map(|w| (w.id.clone(), w.display_name.clone())).collect()).unwrap_or_default();
            let lakehouses: Option<Vec<(String, String)>> = workspace.as_ref().and_then(|w| f.state.fabric.lakehouses(w));
            let mut load_ws: Option<String> = None;
            let (_, close) = modal(ctx, theme, "spark-lakehouse", 560.0, |ui| {
                ui.heading(if tab_index.is_some() { "Bind a lakehouse" } else { "New Spark SQL query on a lakehouse" });
                ui.label(RichText::new("The session sees the workspace's lakehouses; the one you pick is the default for unqualified names.").size(12.0).color(theme.text_muted));
                ui.add_space(8.0);
                if !signed_in {
                    ui.label(RichText::new("Sign in on the Fabric panel first.").color(theme.warning));
                    if ui.button("Open the Fabric panel").clicked() {
                        open_fabric = true;
                    }
                }
                ui.columns(2, |cols| {
                    cols[0].label(RichText::new("Workspace").strong());
                    egui::ScrollArea::vertical().id_salt("spark-lh-ws").max_height(300.0).auto_shrink([false, true]).show(&mut cols[0], |ui| {
                        if workspaces.is_empty() && signed_in {
                            ui.label(RichText::new("Loading workspaces…").size(11.0).color(theme.text_faint));
                        }
                        for (id, name) in &workspaces {
                            if ui.selectable_label(workspace.as_deref() == Some(id.as_str()), name).clicked() {
                                workspace = Some(id.clone());
                                load_ws = Some(id.clone());
                            }
                        }
                    });
                    cols[1].label(RichText::new("Lakehouse").strong());
                    egui::ScrollArea::vertical().id_salt("spark-lh-lh").max_height(300.0).auto_shrink([false, true]).show(&mut cols[1], |ui| match (&workspace, &lakehouses) {
                        (None, _) => {
                            ui.label(RichText::new("Pick a workspace").size(11.0).color(theme.text_faint));
                        }
                        (Some(_), None) => {
                            ui.label(RichText::new("Loading lakehouses…").size(11.0).color(theme.text_faint));
                        }
                        (Some(ws), Some(lhs)) => {
                            if lhs.is_empty() {
                                ui.label(RichText::new("No lakehouses in this workspace").size(11.0).color(theme.text_faint));
                            }
                            for (name, id) in lhs {
                                let r = ui.add(egui::Button::new(format!("{} {name}", icons::DROP)).frame(false).min_size(Vec2::new(ui.available_width(), 24.0)));
                                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("lakehouse {name}")));
                                if r.clicked() {
                                    pick = Some((ws.clone(), id.clone()));
                                }
                            }
                        }
                    });
                });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
            if open_fabric {
                f.state.sidebar_visible = true;
                f.state.sidebar_view = crate::state::SidebarView::Fabric;
                crate::fabric::on_panel_shown(f.state, f.cx);
            }
            if signed_in && workspaces.is_empty() && f.state.fabric.workspaces.get().is_none() && !f.state.fabric.workspaces.is_loading() {
                crate::fabric::load_workspaces(f.state, f.cx);
            }
            if let Some(ws) = load_ws.clone().or_else(|| workspace.clone()) {
                if f.state.fabric.lakehouses(&ws).is_none() && !f.state.fabric.items.get(&ws).map(|l| l.is_loading()).unwrap_or(false) {
                    crate::fabric::load_items(f.state, f.cx, &ws);
                }
            }
            if let Some((ws, lh)) = pick {
                let binding = crate::state::NotebookFabric { workspace_id: ws, lakehouse_id: Some(lh), write_mode: "sandbox".into(), preload: false };
                match tab_index.filter(|&i| f.state.tabs.get(i).map(|t| t.spark.is_some()).unwrap_or(false)) {
                    Some(i) => crate::sparkq::set_binding(f.state, f.cx, i, Some(binding)),
                    None => {
                        crate::sparkq::new_tab(f.state, f.cx, Some(binding), None, None);
                    }
                }
            } else if !cancel && !close {
                f.state.dialog = Dialog::SparkLakehouse { tab_index, workspace };
            }
        }
        Dialog::ChooseModel { tab_index, explore, source, mut search, file } => {
            use crate::state::{Loadable, ModelSource};
            crate::tabular_root::ensure_loaded(f.state, f.cx);
            let mut source = source;
            let mut pick: Option<(cobalt_core::tabular::TabularTarget, Option<uuid::Uuid>)> = None;
            let mut cancel = false;
            let mut open_fabric = false;
            let mut add_endpoint = false;
            let mut load_ws: Option<String> = None;
            let mut load_profile: Option<uuid::Uuid> = None;
            let signed_in = f.state.fabric.slot.is_some();
            let workspaces: Vec<(String, String)> = f.state.fabric.workspaces.get().map(|v| v.iter().map(|w| (w.id.clone(), w.display_name.clone())).collect()).unwrap_or_default();
            let profiles: Vec<(uuid::Uuid, String, &'static str)> = f.state.tabular.profiles.iter().map(|p| (p.id, p.name.clone(), p.kind_label())).collect();
            let recent = crate::tabularq::recent_models(f.cx);
            let rebinding = tab_index.and_then(|i| f.state.tabs.get(i)).and_then(|t| t.tabular.as_ref()).map(|tt| tt.target.clone());
            // the models of the selected source: (label, target, profile) or a status line
            enum Models {
                Ready(Vec<(String, cobalt_core::tabular::TabularTarget, Option<uuid::Uuid>)>),
                Loading,
                Failed(String),
                None,
            }
            let models = match &source {
                Some(ModelSource::Recent) => Models::Ready(recent.iter().map(|r| (format!("{}   {}", r.target.model(), r.target.host_label()), r.target.clone(), r.profile)).collect()),
                Some(ModelSource::Workspace(ws)) => match f.state.fabric.semantic_models.get(ws) {
                    Some(Loadable::Loaded(items)) => Models::Ready(items.iter().filter(|i| i.is_semantic_model()).map(|i| (i.display_name.clone(), f.state.fabric.model_target(i), None)).collect()),
                    Some(Loadable::Loading) => Models::Loading,
                    Some(Loadable::Failed(e)) => Models::Failed(e.clone()),
                    _ => Models::None,
                },
                Some(ModelSource::Profile(id)) => match (f.state.tabular.profile(*id), f.state.tabular.catalogs.get(id)) {
                    (Some(p), Some(Loadable::Loaded(names))) => Models::Ready(names.iter().map(|n| (n.clone(), p.target_for(n), Some(*id))).collect()),
                    (Some(_), Some(Loadable::Loading)) => Models::Loading,
                    (Some(_), Some(Loadable::Failed(e))) => Models::Failed(e.clone()),
                    _ => Models::None,
                },
                None => Models::None,
            };
            let (_, close) = modal(ctx, theme, "choose-model", 620.0, |ui| {
                ui.heading(match (tab_index, explore) {
                    (Some(_), true) => "Explore another semantic model",
                    (Some(_), false) => "Query another semantic model",
                    (None, true) => "Explore a semantic model",
                    (None, false) => "New DAX query on a semantic model",
                });
                ui.label(RichText::new(if tab_index.is_some() && explore { "The wells start over on the new model; the tab keeps its title and settings." } else { "A Power BI / Fabric semantic model from a workspace, or a model of a saved Analysis Services endpoint." }).size(12.0).color(theme.text_muted));
                ui.add_space(8.0);
                ui.columns(2, |cols| {
                    cols[0].label(RichText::new("From").strong());
                    egui::ScrollArea::vertical().id_salt("choose-model-src").max_height(320.0).auto_shrink([false, true]).show(&mut cols[0], |ui| {
                        if !recent.is_empty() {
                            let r = ui.selectable_label(source == Some(ModelSource::Recent), format!("{} Recent models", icons::CLOCK));
                            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "model source recent"));
                            if r.clicked() {
                                source = Some(ModelSource::Recent);
                            }
                            ui.add_space(4.0);
                        }
                        ui.label(RichText::new("Fabric workspaces").size(11.0).color(theme.text_muted));
                        if !signed_in {
                            ui.label(RichText::new("Sign in on the Fabric panel to list them.").size(11.0).color(theme.warning));
                            if ui.small_button("Open the Fabric panel").clicked() {
                                open_fabric = true;
                            }
                        } else if workspaces.is_empty() {
                            ui.label(RichText::new("Loading workspaces…").size(11.0).color(theme.text_faint));
                        }
                        for (id, name) in &workspaces {
                            let r = ui.selectable_label(source == Some(ModelSource::Workspace(id.clone())), name);
                            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("model source {name}")));
                            if r.clicked() {
                                source = Some(ModelSource::Workspace(id.clone()));
                                load_ws = Some(id.clone());
                            }
                        }
                        ui.add_space(4.0);
                        ui.label(RichText::new("Analysis Services").size(11.0).color(theme.text_muted));
                        for (id, name, kind) in &profiles {
                            let r = ui.selectable_label(source == Some(ModelSource::Profile(*id)), name).on_hover_text(*kind);
                            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("model source {name}")));
                            if r.clicked() {
                                source = Some(ModelSource::Profile(*id));
                                load_profile = Some(*id);
                            }
                        }
                        if ui.add(egui::Button::new(RichText::new(format!("{} Add an endpoint…", icons::PLUS)).size(12.0)).frame(false)).on_hover_text("Azure Analysis Services, an HTTP (msmdpump) endpoint, or a Power BI workspace over XMLA").clicked() {
                            add_endpoint = true;
                        }
                    });
                    cols[1].label(RichText::new("Semantic model").strong());
                    let r = cols[1].add(egui::TextEdit::singleline(&mut search).hint_text("Filter").desired_width(f32::INFINITY));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "model filter"));
                    egui::ScrollArea::vertical().id_salt("choose-model-models").max_height(296.0).auto_shrink([false, true]).show(&mut cols[1], |ui| match &models {
                        Models::None if source.is_none() => {
                            ui.label(RichText::new("Pick a workspace or an endpoint").size(11.0).color(theme.text_faint));
                        }
                        Models::None | Models::Loading => {
                            ui.label(RichText::new("Loading models…").size(11.0).color(theme.text_faint));
                        }
                        Models::Failed(e) => {
                            ui.label(RichText::new(format!("{} {e}", icons::WARNING)).size(11.0).color(theme.warning));
                        }
                        Models::Ready(list) => {
                            let needle = search.trim().to_lowercase();
                            let mut shown = 0;
                            for (label, target, profile) in list {
                                if !needle.is_empty() && !label.to_lowercase().contains(&needle) {
                                    continue;
                                }
                                shown += 1;
                                let current = rebinding.as_ref().map(|t| t.key() == target.key()).unwrap_or(false);
                                let r = ui.add(egui::Button::new(RichText::new(format!("{} {label}", icons::CUBE)).color(if current { theme.accent } else { theme.text })).frame(false).min_size(Vec2::new(ui.available_width(), 24.0)));
                                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("model {}", target.model())));
                                if r.clicked() {
                                    pick = Some((target.clone(), *profile));
                                }
                            }
                            if shown == 0 {
                                ui.label(RichText::new(if list.is_empty() { "No semantic models here" } else { "No model matches the filter" }).size(11.0).color(theme.text_faint));
                            }
                        }
                    });
                });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
            if open_fabric {
                f.state.sidebar_visible = true;
                f.state.sidebar_view = crate::state::SidebarView::Fabric;
                crate::fabric::on_panel_shown(f.state, f.cx);
            }
            if signed_in && workspaces.is_empty() && f.state.fabric.workspaces.get().is_none() && !f.state.fabric.workspaces.is_loading() {
                crate::fabric::load_workspaces(f.state, f.cx);
            }
            if let Some(ws) = load_ws.or_else(|| match &source { Some(ModelSource::Workspace(w)) => Some(w.clone()), _ => None }) {
                if f.state.fabric.semantic_models.get(&ws).map(|l| l.needs_load()).unwrap_or(true) && signed_in {
                    crate::fabric::load_items(f.state, f.cx, &ws);
                }
            }
            if let Some(id) = load_profile.or(match &source { Some(ModelSource::Profile(p)) => Some(*p), _ => None }) {
                if f.state.tabular.catalogs.get(&id).map(|l| l.needs_load()).unwrap_or(true) {
                    crate::tabular_root::load_catalogs(f.state, f.cx, id, false);
                }
            }
            if add_endpoint {
                crate::tabular_root::edit_dialog(f.state, None);
            } else if let Some((target, profile)) = pick {
                let i = crate::tabularq::choose(f.state, f.cx, tab_index, explore, target, profile);
                f.state.active_tab = Some(i);
                if let Some(p) = &file {
                    // a dropped query file waiting for its model
                    crate::drop::load_into_tab(f.state, f.cx, i, p);
                }
            } else if !cancel && !close {
                f.state.dialog = Dialog::ChooseModel { tab_index, explore, source, search, file };
            }
        }
        Dialog::ConfirmForgetLocal { name } => {
            let info = f.cx.local.tables().into_iter().find(|t| t.name == name);
            let (title, body) = match info.as_ref().map(|t| &t.source) {
                Some(cobalt_local::TableSource::Scratch { path }) => ("Delete the scratch table?".to_string(), format!("{name} is deleted with its file:\n{}\nThis cannot be undone.", path.display())),
                Some(cobalt_local::TableSource::Result { title, .. }) => ("Forget the table?".to_string(), format!("{name} is forgotten; the tab {title} keeps its results and the table comes back the next time that tab runs.")),
                Some(cobalt_local::TableSource::File { path }) => ("Forget the table?".to_string(), format!("{name} is forgotten; the file stays:\n{}", path.display())),
                Some(cobalt_local::TableSource::OneLake { .. }) => ("Forget the table?".to_string(), format!("{name} is forgotten; nothing changes in the lakehouse.")),
                Some(cobalt_local::TableSource::Sqlite { path, table }) | Some(cobalt_local::TableSource::DuckDb { path, table }) => ("Forget the table?".to_string(), format!("{name} is forgotten; {table} stays in\n{}", path.display())),
                Some(cobalt_local::TableSource::Statement) => ("Drop the table?".to_string(), format!("{name} was made by a statement and is dropped.")),
                None => ("Forget the table?".to_string(), format!("{name} is no longer listed.")),
            };
            let mut ok = false;
            let mut cancel = false;
            let (_, close) = modal(ctx, theme, "forget-local", 420.0, |ui| {
                ui.heading(title);
                ui.label(RichText::new(body).size(12.0).color(theme.text_muted));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let r = primary_button(ui, theme, "Forget", true);
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "forget local go"));
                    if r.clicked() {
                        ok = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
            if ok {
                crate::ops::forget_local_table(f.state, f.cx, &name);
            } else if !cancel && !close {
                f.state.dialog = Dialog::ConfirmForgetLocal { name };
            }
        }
        Dialog::SaveScratch { from, mut name } => {
            let mut ok = false;
            let mut cancel = false;
            let dir = f.cx.local.scratch_dir().map(|d| d.display().to_string()).unwrap_or_default();
            let (_, close) = modal(ctx, theme, "save-scratch", 420.0, |ui| {
                ui.heading("Save as local table");
                ui.label(RichText::new(format!("The rows are written as Parquet to {dir} and the table is scratch.<name> in every session until you delete it (Servers › Local).")).size(12.0).color(theme.text_muted));
                ui.horizontal(|ui| {
                    ui.label("scratch.");
                    let r = ui.add(egui::TextEdit::singleline(&mut name).desired_width(260.0));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "scratch name"));
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        ok = true;
                    }
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let r = primary_button(ui, theme, "Save", !name.trim().is_empty());
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "scratch save"));
                    if r.clicked() {
                        ok = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
            if ok {
                crate::localq::save_scratch(f.state, f.cx, from, name);
            } else if !cancel && !close {
                f.state.dialog = Dialog::SaveScratch { from, name };
            }
        }
        Dialog::DiffSetup { mut a, mut b, mut keys, mut compare } => {
            let tables = f.cx.local.tables();
            let names: Vec<String> = tables.iter().map(|t| t.name.clone()).collect();
            let cols = |n: &str| tables.iter().find(|t| t.name == n).map(|t| t.columns.clone()).unwrap_or_default();
            let (ca, cb) = (cols(&a), cols(&b));
            let shared = cobalt_local::diff::shared_columns(&ca, &cb);
            let mut go = false;
            let mut cancel = false;
            let mut reguess = false;
            let (_, close) = modal(ctx, theme, "diff-setup", 560.0, |ui| {
                ui.heading("Diff two local tables");
                ui.label(RichText::new("Rows only in B are added, only in A removed; rows in both whose compared columns differ are changed (nulls equal). The result lands in a Diff tab with the rows tinted and a chip per class.").size(12.0).color(theme.text_muted));
                ui.add_space(8.0);
                for (label, field, salt) in [("A (was)", &mut a, "diff-a"), ("B (now)", &mut b, "diff-b")] {
                    ui.horizontal(|ui| {
                        ui.label(label);
                        let r = egui::ComboBox::from_id_salt(salt).selected_text(field.clone()).width(300.0).show_ui(ui, |ui| {
                            for n in &names {
                                if ui.selectable_label(*field == *n, n).clicked() {
                                    *field = n.clone();
                                    reguess = true;
                                }
                            }
                        });
                        r.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, salt.to_string()));
                    });
                }
                ui.add_space(6.0);
                if shared.is_empty() {
                    ui.label(RichText::new("These tables share no column names; a diff needs at least one shared key column.").color(theme.warning));
                } else {
                    ui.label(RichText::new("Key columns (rows match on these)").strong());
                    ui.horizontal_wrapped(|ui| {
                        for c in &shared {
                            let mut on = keys.iter().any(|k| k == c);
                            let r = ui.checkbox(&mut on, c);
                            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::CheckBox, true, format!("diff key {c}")));
                            if r.changed() {
                                if on { keys.push(c.clone()) } else { keys.retain(|k| k != c) }
                            }
                        }
                    });
                    ui.add_space(4.0);
                    ui.label(RichText::new("Compared columns (none ticked = every other shared column)").strong());
                    ui.horizontal_wrapped(|ui| {
                        for c in shared.iter().filter(|c| !keys.iter().any(|k| k == *c)) {
                            let mut on = compare.iter().any(|k| k == c);
                            if ui.checkbox(&mut on, c).changed() {
                                if on { compare.push(c.clone()) } else { compare.retain(|k| k != c) }
                            }
                        }
                    });
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let r = primary_button(ui, theme, "Diff", !keys.is_empty() && a != b);
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "diff go"));
                    if r.clicked() {
                        go = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
            if reguess {
                keys = cobalt_local::diff::guess_keys(&cols(&a), &cols(&b));
                compare.clear();
            }
            if go {
                let spec = cobalt_local::diff::DiffSpec { a, b, keys, compare };
                if let Err(e) = crate::localq::new_diff_tab(f.state, f.cx, spec) {
                    f.cx.toast(crate::state::ToastKind::Warning, e);
                }
            } else if !cancel && !close {
                f.state.dialog = Dialog::DiffSetup { a, b, keys, compare };
            }
        }
        Dialog::RenameLocalTable { name, mut to } => {
            let mut ok = false;
            let mut cancel = false;
            let (_, close) = modal(ctx, theme, "rename-local-table", 380.0, |ui| {
                ui.heading("Rename local table");
                ui.label(RichText::new(format!("{name} → a name of letters, digits and underscores (lower-cased)")).size(12.0).color(theme.text_muted));
                let r = ui.add(egui::TextEdit::singleline(&mut to).desired_width(f32::INFINITY));
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "local table new name"));
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    ok = true;
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if primary_button(ui, theme, "Rename", true).clicked() {
                        ok = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
            if ok {
                if let Err(e) = f.cx.local.rename(&name, &to) {
                    f.cx.toast(crate::state::ToastKind::Warning, e);
                }
            } else if !cancel && !close {
                f.state.dialog = Dialog::RenameLocalTable { name, to };
            }
        }
        Dialog::Rename { tab_index, mut title } => {
            let mut ok = false;
            let mut cancel = false;
            let (_, close) = modal(ctx, theme, "rename", 360.0, |ui| {
                ui.heading("Rename tab");
                let r = ui.add(egui::TextEdit::singleline(&mut title).desired_width(f32::INFINITY));
                r.request_focus();
                if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    ok = true;
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if primary_button(ui, theme, "OK", !title.trim().is_empty()).clicked() {
                        ok = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
            if ok {
                if let Some(t) = f.state.tabs.get_mut(tab_index) {
                    t.title = title.trim().to_string();
                    t.custom_title = true;
                }
            } else if !cancel && !close {
                f.state.dialog = Dialog::Rename { tab_index, title };
            }
        }
        Dialog::UpdateAvailable { info } => {
            use crate::update::InstallWhen;
            let version = info.version.clone();
            let mut done = false;
            let mut skip = false;
            let mut start: Option<InstallWhen> = None;
            let mut cancel_download = false;
            // the download in flight (or done) for this version, if any
            let dl = f.state.update_download.clone().filter(|d| d.version == version);
            let snapshot = dl.as_ref().map(|d| {
                let p = d.progress.lock();
                (p.done, p.total, p.stage.clone(), p.finished.clone(), d.when, d.name.clone())
            });
            let (_, close) = modal(ctx, theme, "update", 540.0, |ui| {
                ui.heading(format!("Cobalt SQL Works {version} is available"));
                ui.label(RichText::new(format!("You have {}.", crate::update::CURRENT_VERSION)).color(theme.text_muted));
                if !info.notes.trim().is_empty() {
                    ui.add_space(6.0);
                    egui::ScrollArea::vertical().max_height(200.0).show(ui, |ui| {
                        let shown: String = info.notes.chars().take(4000).collect();
                        ui.label(RichText::new(shown).size(12.0));
                    });
                }
                ui.add_space(10.0);
                match &snapshot {
                    Some((done_b, total, stage, None, when, name)) => {
                        let frac = if *total > 0 { (*done_b as f32 / *total as f32).min(1.0) } else { 0.0 };
                        let text = if *total > 0 { format!("{stage} — {} / {}", cobalt_runtime::fmt_bytes(*done_b), cobalt_runtime::fmt_bytes(*total)) } else { stage.clone() };
                        ui.add(egui::ProgressBar::new(frac).text(RichText::new(text).size(12.0)).animate(*total == 0));
                        ui.label(RichText::new(format!("{name} · {}", match when { InstallWhen::Now => "Cobalt closes and the installer starts as soon as the download is verified.", InstallWhen::OnExit => "The installer starts when you close Cobalt." })).size(11.0).color(theme.text_muted));
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            if ui.button("Cancel download").clicked() {
                                cancel_download = true;
                                done = true;
                            }
                            if ui.button("Hide").on_hover_text("The download goes on; Help › Check for updates brings this back.").clicked() {
                                done = true;
                            }
                        });
                    }
                    Some((_, _, _, Some(Ok(path)), when, _)) => {
                        ui.label(RichText::new(format!("{} Downloaded and verified: {}", icons::CHECK_CIRCLE, path.display())).size(12.0).color(theme.success));
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            if *when == InstallWhen::OnExit {
                                ui.label(RichText::new("The installer starts when you close Cobalt.").size(12.0));
                                if mnemonic_button(ui, theme, "&Install now", ButtonStyle::Primary, true, Some(Key::Enter)) {
                                    start = Some(InstallWhen::Now);
                                }
                            }
                            if ui.button("Later").clicked() {
                                done = true;
                            }
                        });
                    }
                    Some((_, _, _, Some(Err(e)), _, _)) => {
                        ui.add(egui::Label::new(RichText::new(format!("Download failed: {e}")).size(12.0).color(theme.error)).wrap());
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            if mnemonic_button(ui, theme, "&Try again", ButtonStyle::Primary, info.asset.is_some(), None) {
                                start = Some(InstallWhen::Now);
                            }
                            if ui.button("Open download page").clicked() {
                                cobalt_auth::entra::open_in_browser(&info.url);
                                done = true;
                            }
                            if ui.button("Later").clicked() {
                                cancel_download = true;
                                done = true;
                            }
                        });
                    }
                    None => {
                        match &info.asset {
                            Some(a) => {
                                ui.label(RichText::new(format!("{} ({})", a.name, cobalt_runtime::fmt_bytes(a.size))).size(11.0).color(theme.text_faint));
                                ui.add_space(4.0);
                            }
                            None => {
                                ui.label(RichText::new("No installer for this platform in the release; the download page has every build.").size(12.0).color(theme.warning));
                                ui.add_space(4.0);
                            }
                        }
                        ui.horizontal_wrapped(|ui| {
                            if mnemonic_button(ui, theme, "&Download and install", ButtonStyle::Primary, info.asset.is_some(), Some(Key::Enter)) {
                                start = Some(InstallWhen::Now);
                            }
                            if mnemonic_button(ui, theme, "Install &when I close Cobalt", ButtonStyle::Normal, info.asset.is_some(), None) {
                                start = Some(InstallWhen::OnExit);
                            }
                            if ui.button("Open download page").clicked() {
                                cobalt_auth::entra::open_in_browser(&info.url);
                                done = true;
                            }
                            if ui.button("Skip this version").clicked() {
                                skip = true;
                                done = true;
                            }
                            if ui.button("Later").clicked() {
                                done = true;
                            }
                        });
                        ui.label(RichText::new(if cfg!(windows) { "The installer is checked against the release's SHA256SUMS before it runs; it updates in place and keeps your settings." } else { "The package is checked against the release's SHA256SUMS, then opened with the system installer." }).size(11.0).color(theme.text_faint));
                    }
                }
                false
            });
            if skip {
                f.state.skip_version_request = Some(version.clone());
            }
            if cancel_download {
                f.state.update_download = None;
                f.state.pending_installer = None;
            }
            if let Some(when) = start {
                match snapshot.as_ref().and_then(|s| s.3.clone()) {
                    Some(Ok(path)) => {
                        // already on disk and verified: install now
                        f.state.pending_installer = Some(path);
                        f.state.close_for_update = true;
                        done = true;
                    }
                    _ => {
                        let progress = std::sync::Arc::new(parking_lot::Mutex::new(crate::update::DownloadProgress::default()));
                        let name = info.asset.as_ref().map(|a| a.name.clone()).unwrap_or_default();
                        f.state.update_download = Some(crate::update::UpdateDownload { version: version.clone(), name, when, progress: progress.clone() });
                        f.state.pending_installer = None;
                        crate::update::spawn_download(f.cx.session, f.cx.egui.clone(), &info, f.cx.paths.local_data_dir.join("updates"), progress);
                        if when == InstallWhen::OnExit {
                            f.cx.toast(ToastKind::Info, format!("Downloading Cobalt {version}; the installer starts when you close Cobalt."));
                        }
                    }
                }
            }
            if !done && !close {
                f.state.dialog = Dialog::UpdateAvailable { info };
            }
        }
        Dialog::AdsImport { mut path, summary, error } => {
            let mut import = false;
            let mut done = false;
            let (_, close) = modal(ctx, theme, "ads", 520.0, |ui| {
                ui.heading("Import Azure Data Studio connections");
                ui.label(RichText::new("Reads server groups and connections from ADS's settings.json. Passwords stay in the OS credential store under ADS's name and aren't migrated; you'll be asked once per connection.").size(12.0).color(theme.text_muted));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut path).desired_width(380.0));
                    if ui.button("Browse…").clicked() {
                        if let Some(p) = rfd::FileDialog::new().add_filter("settings.json", &["json"]).pick_file() {
                            path = p.to_string_lossy().to_string();
                        }
                    }
                });
                if let Some(s) = &summary {
                    ui.colored_label(theme.success, s);
                }
                if let Some(e) = &error {
                    ui.colored_label(theme.error, e);
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if primary_button(ui, theme, "Import", !path.trim().is_empty() && summary.is_none()).clicked() {
                        import = true;
                    }
                    if ui.button(if summary.is_some() { "Close" } else { "Cancel" }).clicked() {
                        done = true;
                    }
                });
            });
            if import {
                match ops::import_ads(f.state, f.cx, path.trim()) {
                    Ok(s) => f.state.dialog = Dialog::AdsImport { path, summary: Some(s), error: None },
                    Err(e) => f.state.dialog = Dialog::AdsImport { path, summary: None, error: Some(e) },
                }
            } else if !done && !close {
                f.state.dialog = Dialog::AdsImport { path, summary, error };
            }
        }
    }

    // non-modal windows
    if f.state.about_open {
        let mut open = true;
        crate::ui::chrome::Window::new("About Cobalt SQL Works").open(&mut open).resizable(false).collapsible(false).show(ctx, theme, |ui| {
            ui.label(RichText::new(format!("{}  Cobalt SQL Works", icons::DATABASE)).size(20.0).color(theme.accent));
            ui.label(format!("Version {}", env!("CARGO_PKG_VERSION")));
            ui.label("A fast, focused SQL client for SQL Server, Azure SQL and Microsoft Fabric.");
            ui.label(RichText::new("MIT OR Apache-2.0 · Rust + egui").size(11.0).color(theme.text_muted));
            ui.hyperlink("https://github.com/methodify/cobalt-sqlworks");
        });
        f.state.about_open = open;
    }
    if f.state.shortcuts_open {
        let mut open = true;
        crate::ui::chrome::Window::new("Keyboard shortcuts").open(&mut open).default_size([520.0, 520.0]).show(ctx, theme, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                let mut cat = None;
                for c in crate::commands::COMMANDS {
                    if cat != Some(c.category) {
                        cat = Some(c.category);
                        ui.add_space(6.0);
                        ui.label(RichText::new(c.category.label()).strong().color(theme.accent));
                    }
                    ui.horizontal(|ui| {
                        ui.label(c.label);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            key_chip(ui, theme, &f.keymap.shortcut_text(ui.ctx(), c.cmd));
                        });
                    });
                }
            });
        });
        f.state.shortcuts_open = open;
    }
}

fn connection_dialog(ctx: &egui::Context, f: &mut Frame<'_>, mut d: Box<ConnectionDialog>) {
    let theme = f.theme;
    let groups = f.state.library.groups.clone();
    let mut action = 0; // 1 save, 2 save+connect, 3 cancel, 4 test
    let mut load_recent: Option<ConnectionProfile> = None;
    let (_, close) = modal(ctx, theme, "conn", 720.0, |ui| {
        ui.heading(if d.is_new { "New connection" } else { "Edit connection" });
        ui.add_space(6.0);
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(440.0);
                egui::Grid::new("conn-grid").num_columns(2).spacing([10.0, 7.0]).min_col_width(120.0).show(ui, |ui| {
                    ui.label("Engine");
                    let engine_labels = ["SQL Server, Azure SQL, Fabric", "SQLite database file", "DuckDB database file", "PostgreSQL"];
                    egui::ComboBox::from_id_salt("engine").width(300.0).selected_text(engine_labels[d.engine_index.min(3)]).show_ui(ui, |ui| {
                        for (i, l) in engine_labels.iter().enumerate() {
                            if ui.selectable_value(&mut d.engine_index, i, *l).clicked() {
                                if i == 1 || i == 2 {
                                    d.auth_index = 7;
                                } else if i == 3 {
                                    d.auth_index = 0;
                                    if d.profile.options.encrypt == cobalt_core::Encrypt::Mandatory {
                                        d.profile.options.encrypt = cobalt_core::Encrypt::Optional;
                                    }
                                } else if d.auth_index == 7 {
                                    d.auth_index = 0;
                                }
                            }
                        }
                    });
                    ui.end_row();
                    let postgres = d.engine_index == 3;
                    if d.engine_index == 1 || d.engine_index == 2 {
                        let duck = d.engine_index == 2;
                        ui.label("Database file");
                        ui.horizontal(|ui| {
                            let r = ui.add(egui::TextEdit::singleline(&mut d.profile.server).hint_text(if duck { "C:\\path\\to\\file.duckdb" } else { "C:\\path\\to\\file.sqlite" }).desired_width(230.0));
                            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "database file"));
                            if ui.button("Browse…").clicked() {
                                let dlg = if duck { rfd::FileDialog::new().add_filter("DuckDB databases", &["duckdb", "ddb", "db"]) } else { rfd::FileDialog::new().add_filter("SQLite databases", &["sqlite", "db", "sqlite3", "db3"]) };
                                if let Some(p) = dlg.add_filter("All files", &["*"]).pick_file() {
                                    d.profile.server = p.to_string_lossy().to_string();
                                }
                            }
                        });
                        ui.end_row();
                        ui.label("");
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut d.profile.options.read_only, "Read-only");
                            ui.checkbox(&mut d.profile.options.create_if_missing, "Create if missing");
                        });
                        ui.end_row();
                        ui.label("");
                        let note = if duck {
                            let installed = cobalt_duckdb::is_installed(&f.cx.paths.local_data_dir);
                            format!("No server, port or sign-in: the file is the database. {}", if installed { format!("DuckDB {} engine installed.", cobalt_duckdb::VERSION) } else { format!("The DuckDB {} engine (about 20 MB) downloads on the first connection.", cobalt_duckdb::VERSION) })
                        } else {
                            "No server, port or sign-in: the file is the database. Attached databases show in the tree.".to_string()
                        };
                        ui.label(RichText::new(note).size(11.0).color(theme.text_muted));
                        ui.end_row();
                    }
                    if d.engine_index == 0 || postgres {
                    ui.label("Server");
                    let r = ui.add(egui::TextEdit::singleline(&mut d.profile.server).hint_text(if postgres { "host or host:port" } else { "host, host,port, host\\instance, or Fabric endpoint" }).desired_width(300.0));
                    // focus Server once when a new dialog opens (not every frame: that would keep
                    // stealing focus from the other fields, e.g. the connection-string box)
                    if d.is_new && !d.focus_done {
                        r.request_focus();
                        d.focus_done = true;
                    }
                    ui.end_row();
                    ui.label("Port");
                    ui.add(egui::TextEdit::singleline(&mut d.port_text).hint_text(if postgres { "5432" } else { "1433" }).desired_width(80.0));
                    ui.end_row();
                    if postgres {
                        d.auth_index = 0;
                        ui.label("Authentication");
                        ui.label("User name and password");
                        ui.end_row();
                    } else {
                    ui.label("Connection string").on_hover_text("Paste an ADO.NET / SqlClient connection string and click Apply to fill the fields above");
                    ui.horizontal(|ui| {
                        let r = ui.add(egui::TextEdit::singleline(&mut d.conn_string).hint_text("Server=…;Database=…;User ID=…;Password=…").desired_width(230.0));
                        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "connection string"));
                        let apply = ui.add_enabled(!d.conn_string.trim().is_empty(), egui::Button::new("Apply"));
                        apply.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "apply connection string"));
                        if apply.clicked() {
                            match d.profile.apply_connection_string(&d.conn_string) {
                                Ok(secrets) => {
                                    d.auth_index = ops::auth_index_of(&d.profile.auth);
                                    d.port_text = d.profile.port.map(|p| p.to_string()).unwrap_or_default();
                                    if let Some(pw) = secrets.password {
                                        d.password = pw;
                                    }
                                    if let Some(sec) = secrets.client_secret {
                                        d.sp_secret = sec;
                                    }
                                    match &d.profile.auth {
                                        AuthMethod::EntraInteractive { account_hint, .. } => d.account_hint = account_hint.clone().unwrap_or_default(),
                                        AuthMethod::EntraServicePrincipal { client_id, .. } => d.sp_client_id = client_id.clone(),
                                        _ => {}
                                    }
                                    d.conn_string_note = Some(if secrets.ignored.is_empty() { "Applied.".to_string() } else { format!("Applied; ignored: {}", secrets.ignored.join(", ")) });
                                    d.error = None;
                                }
                                Err(e) => d.conn_string_note = Some(e),
                            }
                        }
                    });
                    ui.end_row();
                    if let Some(n) = &d.conn_string_note {
                        ui.label("");
                        ui.label(RichText::new(n).size(11.0).color(theme.text_muted));
                        ui.end_row();
                    }
                    ui.label("Authentication");
                    egui::ComboBox::from_id_salt("auth").width(300.0).selected_text(AUTH_LABELS[d.auth_index]).show_ui(ui, |ui| {
                        for (i, l) in AUTH_LABELS.iter().enumerate() {
                            ui.selectable_value(&mut d.auth_index, i, *l);
                        }
                    });
                    ui.end_row();
                    }
                    match d.auth_index {
                        0 => {
                            ui.label("User name");
                            let mut user = d.profile.auth.user_name().unwrap_or("").to_string();
                            if ui.add(egui::TextEdit::singleline(&mut user).desired_width(300.0)).changed() {
                                let pw = match &d.profile.auth {
                                    AuthMethod::SqlLogin { password, .. } => password.clone(),
                                    _ => None,
                                };
                                d.profile.auth = AuthMethod::SqlLogin { user, password: pw };
                            }
                            ui.end_row();
                            ui.label("Password");
                            ui.horizontal(|ui| {
                                ui.add(egui::TextEdit::singleline(&mut d.password).password(true).desired_width(200.0).hint_text(if matches!(d.profile.auth, AuthMethod::SqlLogin { password: Some(_), .. }) { "(saved)" } else { "" }));
                                ui.checkbox(&mut d.remember_password, "Remember");
                            });
                            ui.end_row();
                        }
                        1..=3 => {
                            ui.label("Tenant");
                            ui.add(egui::TextEdit::singleline(&mut d.tenant).hint_text("optional: tenant ID or domain").desired_width(300.0));
                            ui.end_row();
                            if d.auth_index == 1 {
                                ui.label("Account hint");
                                ui.add(egui::TextEdit::singleline(&mut d.account_hint).hint_text("optional: you@company.com").desired_width(300.0));
                                ui.end_row();
                            }
                        }
                        5 => {
                            ui.label("Tenant");
                            ui.add(egui::TextEdit::singleline(&mut d.tenant).desired_width(300.0));
                            ui.end_row();
                            ui.label("Client ID");
                            ui.add(egui::TextEdit::singleline(&mut d.sp_client_id).desired_width(300.0));
                            ui.end_row();
                            ui.label("Client secret");
                            ui.add(egui::TextEdit::singleline(&mut d.sp_secret).password(true).desired_width(300.0).hint_text(if matches!(d.profile.auth, AuthMethod::EntraServicePrincipal { secret: Some(_), .. }) { "(saved)" } else { "" }));
                            ui.end_row();
                            ui.label("Certificate (.pem)");
                            ui.horizontal(|ui| {
                                ui.add(egui::TextEdit::singleline(&mut d.sp_cert).desired_width(230.0).hint_text("optional: instead of the secret"));
                                if ui.button("Browse…").clicked() {
                                    if let Some(p) = rfd::FileDialog::new().add_filter("PEM", &["pem", "crt", "key"]).add_filter("All files", &["*"]).pick_file() {
                                        d.sp_cert = p.to_string_lossy().to_string();
                                    }
                                }
                            });
                            ui.end_row();
                            ui.label("");
                            ui.label(RichText::new("The PEM holds the certificate and its unencrypted RSA private key (as az ad sp create-for-rbac --create-cert writes it).").size(11.0).color(theme.text_muted));
                            ui.end_row();
                        }
                        6 => {
                            ui.label("Client ID");
                            ui.add(egui::TextEdit::singleline(&mut d.sp_client_id).desired_width(300.0).hint_text("optional: a user-assigned identity"));
                            ui.end_row();
                            ui.label("");
                            ui.label(RichText::new("Works on an Azure VM, VM scale set, AKS node, App Service or Functions with an identity assigned; the token comes from the instance metadata endpoint.").size(11.0).color(theme.text_muted));
                            ui.end_row();
                        }
                        _ => {}
                    }
                    ui.label("Database");
                    let mut db = d.profile.database.clone().unwrap_or_default();
                    if ui.add(egui::TextEdit::singleline(&mut db).hint_text(if postgres { "postgres" } else { "<default>" }).desired_width(300.0)).changed() {
                        d.profile.database = if db.trim().is_empty() { None } else { Some(db) };
                    }
                    ui.end_row();
                    }
                    ui.label("Name");
                    let mut name = d.profile.name.clone().unwrap_or_default();
                    if ui.add(egui::TextEdit::singleline(&mut name).hint_text("optional friendly name").desired_width(300.0)).changed() {
                        d.profile.name = if name.trim().is_empty() { None } else { Some(name) };
                    }
                    ui.end_row();
                    ui.label("Server group");
                    let gname = if d.group_index == 0 { "(none)".to_string() } else { groups.get(d.group_index - 1).map(|g| g.name.clone()).unwrap_or_default() };
                    egui::ComboBox::from_id_salt("grp").width(300.0).selected_text(gname).show_ui(ui, |ui| {
                        ui.selectable_value(&mut d.group_index, 0, "(none)");
                        for (i, g) in groups.iter().enumerate() {
                            ui.selectable_value(&mut d.group_index, i + 1, &g.name);
                        }
                    });
                    ui.end_row();
                    ui.label("Color");
                    ui.horizontal(|ui| {
                        let (rect, resp) = ui.allocate_exact_size(Vec2::new(24.0, 24.0), egui::Sense::click());
                        ui.painter().rect_stroke(rect.shrink(2.0), 5.0, egui::Stroke::new(1.0, theme.border_strong), egui::StrokeKind::Inside);
                        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "–", egui::FontId::proportional(12.0), theme.text_muted);
                        if resp.on_hover_text("Use the group's color").clicked() {
                            d.color_index = None;
                        }
                        for (i, c) in Color::PALETTE.iter().enumerate() {
                            let (rect, resp) = ui.allocate_exact_size(Vec2::new(24.0, 24.0), egui::Sense::click());
                            ui.painter().rect_filled(rect.shrink(2.0), 5.0, Theme::color32(*c));
                            if d.color_index == Some(i) {
                                ui.painter().rect_stroke(rect, 6.0, egui::Stroke::new(2.0, theme.text), egui::StrokeKind::Inside);
                            }
                            if resp.clicked() {
                                d.color_index = Some(i);
                            }
                        }
                    });
                    ui.end_row();
                    ui.label("");
                    ui.checkbox(&mut d.profile.read_only_guard, "Read-only guard (confirm before non-read statements)");
                    ui.end_row();
                });
                ui.add_space(4.0);
                // `open(Some(..))` pins the header to our flag every frame, so the click must
                // toggle the flag or the header snaps shut again.
                let adv = egui::CollapsingHeader::new("Advanced").open(Some(d.show_advanced)).show(ui, |ui| {
                    let o = &mut d.profile.options;
                    egui::Grid::new("adv-grid").num_columns(2).spacing([10.0, 6.0]).min_col_width(120.0).show(ui, |ui| {
                        ui.label("Encrypt");
                        egui::ComboBox::from_id_salt("enc").selected_text(format!("{:?}", o.encrypt)).show_ui(ui, |ui| {
                            ui.selectable_value(&mut o.encrypt, Encrypt::Strict, "Strict (TDS 8)");
                            ui.selectable_value(&mut o.encrypt, Encrypt::Mandatory, "Mandatory");
                            ui.selectable_value(&mut o.encrypt, Encrypt::Optional, "Optional");
                        });
                        ui.end_row();
                        ui.label("");
                        ui.checkbox(&mut o.trust_server_certificate, "Trust server certificate");
                        ui.end_row();
                        ui.label("Host name in certificate");
                        let mut h = o.host_name_in_certificate.clone().unwrap_or_default();
                        if ui.add(egui::TextEdit::singleline(&mut h).desired_width(250.0)).changed() {
                            o.host_name_in_certificate = if h.trim().is_empty() { None } else { Some(h) };
                        }
                        ui.end_row();
                        ui.label("Application name");
                        ui.add(egui::TextEdit::singleline(&mut o.application_name).desired_width(250.0));
                        ui.end_row();
                        ui.label("Connect timeout (s)");
                        ui.add(egui::DragValue::new(&mut o.connect_timeout_secs).range(1..=600));
                        ui.end_row();
                        ui.label("Command timeout (s, 0 = none)");
                        ui.add(egui::DragValue::new(&mut o.command_timeout_secs).range(0..=86400));
                        ui.end_row();
                        ui.label("Application intent");
                        egui::ComboBox::from_id_salt("intent").selected_text(format!("{:?}", o.application_intent)).show_ui(ui, |ui| {
                            ui.selectable_value(&mut o.application_intent, ApplicationIntent::ReadWrite, "ReadWrite");
                            ui.selectable_value(&mut o.application_intent, ApplicationIntent::ReadOnly, "ReadOnly");
                        });
                        ui.end_row();
                        ui.label("");
                        ui.checkbox(&mut o.multi_subnet_failover, "Multi-subnet failover");
                        ui.end_row();
                    });
                });
                if adv.header_response.clicked() {
                    d.show_advanced = !d.show_advanced;
                }
            });
            ui.add_space(16.0);
            ui.vertical(|ui| {
                ui.label(RichText::new("Recent").strong().color(theme.text_muted));
                for p in d.recent.clone() {
                    if ui.add(egui::Button::new(format!("{}\n{}", p.display_name(), p.server)).frame(false).min_size(Vec2::new(200.0, 34.0))).clicked() {
                        load_recent = Some(p);
                    }
                }
                if d.recent.is_empty() {
                    ui.label(RichText::new("—").color(theme.text_faint));
                }
            });
        });
        if let Some((e, hint)) = &d.error {
            ui.colored_label(theme.error, e);
            if let Some(h) = hint {
                ui.label(RichText::new(h).color(theme.text_muted));
            }
        }
        match &d.test_result {
            Some(Ok(m)) => {
                ui.colored_label(theme.success, format!("{} {m}", icons::CHECK_CIRCLE));
            }
            Some(Err(e)) => {
                ui.colored_label(theme.error, format!("{} {e}", icons::X_CIRCLE));
            }
            None => {}
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if primary_button(ui, theme, "Save & Connect", !d.testing).clicked() {
                action = 2;
            }
            if ui.button("Save").clicked() {
                action = 1;
            }
            if ui.add_enabled(!d.testing, egui::Button::new("Test connection")).clicked() {
                action = 4;
            }
            if d.testing {
                ui.add(egui::Spinner::new().size(14.0));
            }
            if ui.button("Cancel").clicked() {
                action = 3;
            }
        });
    });
    if let Some(p) = load_recent {
        let after = d.connect_after_save.clone();
        f.state.dialog = Dialog::None;
        ops::open_connection_dialog(f.state, f.cx, Some(p.id), None, after);
        return;
    }
    match action {
        1 | 2 => {
            let after = d.connect_after_save.clone();
            f.state.dialog = Dialog::Connection(d);
            if action == 2 {
                if let Dialog::Connection(dd) = &mut f.state.dialog {
                    if dd.connect_after_save.is_none() {
                        // connect into a new tab
                        let idx = f.state.new_tab();
                        let tab = f.state.tabs[idx].id;
                        if let Dialog::Connection(dd) = &mut f.state.dialog {
                            dd.connect_after_save = Some(ConnectPurpose::Tab { tab, database: None });
                        }
                    }
                }
                let _ = after;
            } else if let Dialog::Connection(dd) = &mut f.state.dialog {
                dd.connect_after_save = None;
            }
            ops::save_connection_dialog(f.state, f.cx);
        }
        3 => {
            if let Some(ConnectPurpose::Tab { tab, .. }) = &d.connect_after_save {
                if let Some(t) = f.state.tab_mut(*tab) {
                    t.conn = ConnState::Disconnected;
                }
            }
        }
        4 => {
            f.state.dialog = Dialog::Connection(d);
            ops::test_connection(f.state, f.cx);
        }
        _ => {
            if !close {
                f.state.dialog = Dialog::Connection(d);
            }
        }
    }
}

fn import_dialog(ctx: &egui::Context, f: &mut Frame<'_>, mut d: Box<ImportDialog>) {
    let theme = f.theme;
    let mut start = false;
    let mut done = false;
    let mut reinspect = false;
    let running = d.running;
    let (connected, db_name) = f.state.tabs.get(d.tab_index).map(|t| (t.conn.is_connected(), t.conn.database().unwrap_or("").to_string())).unwrap_or((false, String::new()));
    let file_target = f.state.tabs.get(d.tab_index).and_then(|t| t.profile.as_ref()).map(|p| p.is_file()).unwrap_or(false);
    let mut open_scratch = false;
    if !connected && d.destination == 0 && matches!(d.source, ImportSource::File) {
        d.destination = 1;
    }
    let is_results = matches!(d.source, ImportSource::Results { .. });
    if is_results {
        d.destination = 0;
    }
    let to_table = d.destination == 0;
    let connected_tabs: Vec<(usize, String)> = f.state.tabs.iter().enumerate().filter(|(_, t)| t.conn.is_connected()).map(|(i, t)| (i, t.title.to_string())).collect();
    let (_, close) = modal(ctx, theme, "import", 760.0, |ui| {
        ui.heading(if is_results { "Save results as table" } else { "Import data from file" });
        ui.label(RichText::new(if is_results { "The rows stream through the target tab's connection as a bulk insert, in one transaction — any connected tab, so results can land on another server." } else if to_table { "The file streams through the target tab's connection as a bulk insert, in one transaction." } else { "The file streams to any export target: a local file in any format, or a OneLake lakehouse (Delta table or Files)." }).size(12.0).color(theme.text_muted));
        ui.add_space(6.0);
        egui::Grid::new("import-grid").num_columns(2).spacing([10.0, 6.0]).min_col_width(90.0).show(ui, |ui| {
            if let ImportSource::Results { label, .. } = &d.source {
                ui.label("Source");
                ui.label(RichText::new(label).strong());
                ui.end_row();
            }
            if !is_results {
            ui.label("File");
            ui.horizontal(|ui| {
                let r = ui.add_enabled(!running, egui::TextEdit::singleline(&mut d.path).desired_width(460.0));
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "import path"));
                if r.lost_focus() {
                    reinspect = true;
                }
                if ui.add_enabled(!running, egui::Button::new("Browse…")).clicked() {
                    if let Some(p) = rfd::FileDialog::new().add_filter("Data files", &["csv", "tsv", "txt", "parquet", "pq", "arrow", "feather", "ipc"]).add_filter("All files", &["*"]).pick_file() {
                        d.path = p.to_string_lossy().to_string();
                        d.delimiter.clear();
                        d.table_name = cobalt_import::table_name_from(&p);
                        reinspect = true;
                    }
                }
            });
            ui.end_row();
            let format_label = d.inspection.as_ref().map(|i| i.format.label()).unwrap_or_else(|| "?".into());
            let is_csv = d.inspection.as_ref().map(|i| matches!(i.format, cobalt_import::FileFormat::Csv { .. })).unwrap_or(true);
            ui.label("Format");
            ui.horizontal(|ui| {
                ui.label(RichText::new(format_label).strong());
                if is_csv {
                    ui.add_space(12.0);
                    ui.label("Delimiter");
                    let r = ui.add_enabled(!running, egui::TextEdit::singleline(&mut d.delimiter).desired_width(36.0).hint_text(","));
                    if r.lost_focus() {
                        reinspect = true;
                    }
                    if ui.add_enabled(!running, egui::Checkbox::new(&mut d.has_header, "First row is the header")).changed() {
                        reinspect = true;
                    }
                }
                if let Some(ins) = &d.inspection {
                    let size = humansize::format_size(ins.file_bytes, humansize::DECIMAL);
                    let rows = ins.row_estimate.map(|n| format!("{}{} rows", if ins.estimate_is_exact { "" } else { "≈ " }, fmt_count(n))).unwrap_or_default();
                    ui.label(RichText::new(format!("{size}{}{rows}", if rows.is_empty() { "" } else { " · " })).size(11.0).color(theme.text_faint));
                }
            });
            ui.end_row();
            }
            if to_table {
                ui.label("Target connection");
                let current = f.state.tabs.get(d.tab_index).map(|t| t.title.to_string()).unwrap_or_else(|| "choose…".into());
                let before = d.tab_index;
                egui::ComboBox::from_id_salt("import-target").width(360.0).selected_text(current).show_ui(ui, |ui| {
                    for (i, label) in &connected_tabs {
                        ui.selectable_value(&mut d.tab_index, *i, label);
                    }
                    if ui.selectable_label(false, format!("{} Scratch database (opens a tab)", icons::FILE_SQL)).on_hover_text("The built-in SQLite file in the app data folder: a place for tables you will index, edit and come back to.").clicked() {
                        open_scratch = true;
                    }
                });
                if d.tab_index != before && d.existing {
                    d.want_existing_columns = true;
                }
                if !connected {
                    ui.label(RichText::new("connecting…").size(11.0).color(theme.text_faint));
                }
                ui.end_row();
            }
            if !is_results {
            ui.label("Destination");
            ui.horizontal(|ui| {
                let table_label = if db_name.is_empty() { "Table in this database".to_string() } else { format!("Table in {db_name}") };
                let r = ui.add_enabled(!running && connected, egui::Button::selectable(to_table, table_label));
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "import destination table"));
                if r.clicked() {
                    d.destination = 0;
                }
                let r = ui.add_enabled(!running, egui::Button::selectable(!to_table, format!("{} File or lakehouse…", icons::EXPORT)));
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "import destination file"));
                if r.clicked() {
                    d.destination = 1;
                }
                if !connected {
                    ui.label(RichText::new("connect the tab to load into a table").size(11.0).color(theme.text_faint));
                }
            });
            ui.end_row();
            }
            if to_table {
            ui.label("Target table");
            ui.horizontal(|ui| {
                let r1 = ui.add_enabled(!running && !file_target, egui::TextEdit::singleline(&mut d.schema_name).desired_width(if file_target { 0.0 } else { 90.0 }).hint_text("dbo"));
                r1.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "import schema"));
                if file_target {
                    // a file database has no schemas: the field stays (for the agent) but takes no room
                    r1.surrender_focus();
                } else {
                    ui.label(".");
                }
                let r2 = ui.add_enabled(!running, egui::TextEdit::singleline(&mut d.table_name).desired_width(220.0).hint_text("table"));
                r2.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "import table"));
                ui.add_space(10.0);
                let was = d.existing;
                if ui.add_enabled(!running, egui::RadioButton::new(!d.existing, "Create new table")).clicked() {
                    d.existing = false;
                }
                let r = ui.add_enabled(!running, egui::RadioButton::new(d.existing, "Append to existing table"));
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "import existing table"));
                if r.clicked() {
                    d.existing = true;
                }
                if d.existing && (!was || (r1.lost_focus() || r2.lost_focus())) {
                    d.want_existing_columns = true;
                }
                if !d.existing && was {
                    // back to a new table: restore the file's suggested types
                    reinspect = true;
                }
            });
            ui.end_row();
            }
        });
        if d.existing && to_table {
            match &d.existing_columns {
                Loadable::Loading => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new("Reading the table's columns…").size(11.0).color(theme.text_muted));
                    });
                }
                Loadable::Failed(e) => {
                    ui.colored_label(theme.error, format!("Could not read the table: {e}"));
                }
                Loadable::Loaded(cols) => {
                    let missing: Vec<&str> = cols.iter().filter(|t| !t.is_computed && !t.is_identity && !t.nullable && !d.columns.iter().any(|c| c.include && c.name.eq_ignore_ascii_case(&t.name))).map(|t| t.name.as_str()).collect();
                    if !missing.is_empty() {
                        ui.colored_label(theme.warning, format!("Table columns not in the file and NOT NULL: {} — the load will fail unless they have defaults.", missing.join(", ")));
                    }
                }
                Loadable::NotLoaded => {}
            }
        }
        if let Some(e) = &d.inspect_error {
            ui.colored_label(theme.error, format!("Could not read the file: {e}"));
        }
        ui.add_space(4.0);
        // columns
        ui.label(RichText::new(if to_table { "Columns" } else { "Columns (names and types as they will be written)" }).strong());
        egui::ScrollArea::vertical().id_salt("import-cols").max_height(200.0).auto_shrink([false, true]).show(ui, |ui| {
            egui::Grid::new("import-columns").num_columns(5).spacing([10.0, 3.0]).striped(true).show(ui, |ui| {
                ui.label(RichText::new("").small());
                ui.label(RichText::new("Column").small().color(theme.text_muted));
                ui.label(RichText::new("SQL type").small().color(theme.text_muted));
                ui.label(RichText::new("Nullable").small().color(theme.text_muted));
                ui.label(RichText::new("In the file").small().color(theme.text_muted));
                ui.end_row();
                let lock_types = d.existing && to_table;
                for (i, c) in d.columns.iter_mut().enumerate() {
                    ui.add_enabled(!running, egui::Checkbox::without_text(&mut c.include));
                    let r = ui.add_enabled_ui(!running && !lock_types, |ui| ui.add_sized([200.0, 20.0], egui::TextEdit::singleline(&mut c.name))).inner;
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, format!("import column {i}")));
                    let r = ui.add_enabled_ui(!running && !lock_types, |ui| ui.add_sized([170.0, 20.0], egui::TextEdit::singleline(&mut c.sql_type).font(egui::FontId::monospace(12.0)))).inner;
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, format!("import type {i}")));
                    ui.add_enabled(!running && !lock_types, egui::Checkbox::without_text(&mut c.nullable));
                    ui.label(RichText::new(&c.source).size(11.0).color(theme.text_faint));
                    ui.end_row();
                }
            });
        });
        // preview
        if let Some(ins) = &d.inspection {
            if !ins.preview.is_empty() {
                ui.add_space(4.0);
                ui.label(RichText::new(format!("Preview (first {} rows)", ins.preview.len())).strong());
                egui::ScrollArea::horizontal().id_salt("import-preview").max_height(150.0).show(ui, |ui| {
                    egui::Grid::new("import-preview-grid").striped(true).spacing([12.0, 2.0]).show(ui, |ui| {
                        for c in &d.columns {
                            ui.label(RichText::new(&c.name).small().strong());
                        }
                        ui.end_row();
                        for row in &ins.preview {
                            for v in row {
                                let shown: String = if v.chars().count() > 40 { format!("{}…", v.chars().take(40).collect::<String>()) } else { v.clone() };
                                ui.label(RichText::new(shown).monospace().size(11.0));
                            }
                            ui.end_row();
                        }
                    });
                });
            }
        }
        if let ImportSource::Results { rs, .. } = &d.source {
            let n = rs.visible_count().min(12);
            if n > 0 {
                ui.add_space(4.0);
                ui.label(RichText::new(format!("Preview (first {n} rows)")).strong());
                egui::ScrollArea::horizontal().id_salt("import-preview-rs").max_height(150.0).show(ui, |ui| {
                    egui::Grid::new("import-preview-rs-grid").striped(true).spacing([12.0, 2.0]).show(ui, |ui| {
                        for c in &d.columns {
                            ui.label(RichText::new(&c.name).small().strong());
                        }
                        ui.end_row();
                        for row in 0..n {
                            for col in 0..d.columns.len() {
                                let v = rs.cell_text(row, col, &f.state.formatter);
                                let shown: String = if v.chars().count() > 40 { format!("{}…", v.chars().take(40).collect::<String>()) } else { v.to_string() };
                                ui.label(RichText::new(shown).monospace().size(11.0));
                            }
                            ui.end_row();
                        }
                    });
                });
            }
        }
        ui.add_space(6.0);
        if running || d.result.is_some() {
            let total = if let ImportSource::Results { rs, .. } = &d.source { Some(rs.visible_count() as u64) } else { d.inspection.as_ref().and_then(|i| i.row_estimate) }.unwrap_or(0);
            let frac = if total > 0 { (d.rows_done as f32 / total as f32).min(1.0) } else { 0.0 };
            let elapsed = d.started.map(|s| s.elapsed().as_secs_f32()).unwrap_or(0.0);
            let text = if running { format!("{} rows · {elapsed:.0}s", fmt_count(d.rows_done)) } else { format!("{} rows", fmt_count(d.rows_done)) };
            ui.add(egui::ProgressBar::new(if running { frac } else { 1.0 }).text(text));
            if running {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(150));
            }
        }
        match &d.result {
            Some(Ok(m)) => {
                ui.colored_label(theme.success, m);
            }
            Some(Err(e)) => {
                ui.colored_label(theme.error, e);
            }
            None => {}
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let can = !running && (d.inspection.is_some() || is_results) && !matches!(d.result, Some(Ok(_))) && (connected || !to_table);
            let b = primary_button(ui, theme, if is_results { "Save rows" } else if to_table { "Import" } else { "Choose target…" }, can);
            if b.clicked() {
                start = true;
            }
            if running {
                if ui.button("Cancel import").clicked() {
                    d.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            } else if ui.button(if matches!(d.result, Some(Ok(_))) { "Close" } else { "Cancel" }).clicked() {
                done = true;
            }
        });
    });
    if open_scratch {
        if let Some(i) = ops::open_scratch_tab(f.state, f.cx) {
            d.tab_index = i;
            d.want_existing_columns = d.existing;
        }
    }
    if start {
        f.state.dialog = Dialog::Import(d);
        ops::start_import(f.state, f.cx);
    } else if done || (close && !running) {
        // closed
    } else {
        if reinspect && !running && !is_results {
            ops::inspect_import(&mut d);
        }
        let want = d.want_existing_columns && d.existing;
        f.state.dialog = Dialog::Import(d);
        if want {
            ops::import_request_existing_columns(f.state, f.cx);
        }
    }
}

fn export_dialog(ctx: &egui::Context, f: &mut Frame<'_>, mut d: Box<ExportDialog>) {
    let theme = f.theme;
    let mut start = false;
    let mut done = false;
    let running = d.running;
    let mut picked_lakehouse: Option<String> = None;
    let run_to_file = d.run_mode.is_some();
    let importing = d.import.is_some();
    let import_file = d.import.as_ref().and_then(|s| s.path.file_name().map(|n| n.to_string_lossy().to_string())).unwrap_or_default();
    let (_, close) = modal(ctx, theme, "export", 560.0, |ui| {
        ui.heading(if importing { "Write file to" } else if run_to_file { "Run to file" } else { "Save results as" });
        if importing {
            ui.label(RichText::new(format!("Rows stream from {import_file} to the target as they are read, with the column names and types you set.")).size(12.0).color(theme.text_muted));
        } else if run_to_file {
            ui.label(RichText::new(format!("The query streams straight to the target as it runs; the grid keeps a {}-row preview of each result set.", fmt_count(ops::RUN_EXPORT_PREVIEW_ROWS))).size(12.0).color(theme.text_muted));
        }
        ui.add_space(6.0);
        egui::Grid::new("export-grid").num_columns(2).spacing([10.0, 8.0]).min_col_width(110.0).show(ui, |ui| {
            ui.label("Format");
            let mut fi = d.format_index;
            egui::ComboBox::from_id_salt("fmt").width(260.0).selected_text(FORMAT_LABELS[fi].0).show_ui(ui, |ui| {
                for (i, (l, _)) in FORMAT_LABELS.iter().enumerate() {
                    ui.selectable_value(&mut fi, i, *l);
                }
            });
            if fi != d.format_index {
                d.format_index = fi;
                let ext = FORMAT_LABELS[fi].1;
                let p = std::path::Path::new(&d.path);
                d.path = if ext == "delta" { p.with_extension("").to_string_lossy().to_string() } else { p.with_extension(ext).to_string_lossy().to_string() };
            }
            ui.end_row();
            let is_delta = FORMAT_LABELS[d.format_index].1 == "delta";
            ui.label("Destination");
            ui.horizontal(|ui| {
                ui.selectable_value(&mut d.destination, 0, "Local file");
                ui.selectable_value(&mut d.destination, 1, format!("{} OneLake lakehouse", icons::CLOUD));
            });
            ui.end_row();
            if d.destination == 1 {
                let lakehouses: Vec<(String, String, String)> = f.state.fabric.items.iter().flat_map(|(ws, l)| l.get().into_iter().flatten().filter(|i| matches!(i.kind, cobalt_fabric::SqlItemKind::Lakehouse)).map(move |i| (i.id.clone(), i.display_name.clone(), ws.clone()))).collect();
                ui.label("Lakehouse");
                if lakehouses.is_empty() {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(match f.state.fabric.status() {
                            crate::fabric::FabricStatus::Ready => "Loading lakehouses…",
                            _ => "Sign in to Fabric to list lakehouses.",
                        }).color(theme.text_muted));
                        if ui.small_button("Open Fabric panel").clicked() {
                            f.state.sidebar_visible = true;
                            f.state.sidebar_view = SidebarView::Fabric;
                        }
                    });
                    crate::fabric::ensure_lakehouses_loaded(f.state, f.cx);
                } else {
                    let selected = d.onelake_item.as_ref().and_then(|id| lakehouses.iter().find(|(i, _, _)| i == id)).map(|(_, n, ws)| format!("{n}  ({})", f.state.fabric.workspace(ws).map(|w| w.display_name.clone()).unwrap_or_default())).unwrap_or_else(|| "choose…".into());
                    egui::ComboBox::from_id_salt("onelake-lh").width(300.0).selected_text(selected).show_ui(ui, |ui| {
                        for (id, name, ws) in &lakehouses {
                            let wsn = f.state.fabric.workspace(ws).map(|w| w.display_name.clone()).unwrap_or_default();
                            if ui.selectable_label(d.onelake_item.as_deref() == Some(id), format!("{name}  ({wsn})")).clicked() {
                                d.onelake_item = Some(id.clone());
                                d.onelake_schema.clear();
                                picked_lakehouse = Some(id.clone());
                            }
                        }
                    });
                }
                ui.end_row();
                // schema-enabled lakehouse? (the item detail says so via defaultSchema)
                if is_delta {
                    if let Some(id) = d.onelake_item.clone() {
                        match f.state.fabric.details.get(&id) {
                            Some(Loadable::Loaded(t)) => {
                                if let Some(default_schema) = &t.default_schema {
                                    if d.onelake_schema.is_empty() {
                                        d.onelake_schema = default_schema.clone();
                                    }
                                    ui.label("Schema");
                                    ui.horizontal(|ui| {
                                        ui.add(egui::TextEdit::singleline(&mut d.onelake_schema).desired_width(140.0));
                                        ui.label(RichText::new("schema-enabled lakehouse").size(11.0).color(theme.text_muted));
                                    });
                                    ui.end_row();
                                }
                            }
                            Some(Loadable::Loading) => {
                                ui.label("");
                                ui.label(RichText::new("Checking lakehouse schema support…").size(11.0).color(theme.text_muted));
                                ui.end_row();
                            }
                            _ => {
                                picked_lakehouse = Some(id);
                            }
                        }
                    }
                }
                ui.label(if is_delta { "Table name" } else { "File name" });
                ui.add(egui::TextEdit::singleline(&mut d.onelake_name).hint_text(if is_delta { "e.g. sales_export" } else { "e.g. sales_export.parquet" }).desired_width(300.0));
                ui.end_row();
            }
            ui.label(if is_delta { "Table folder" } else { "File" });
            ui.add_enabled_ui(d.destination == 0, |ui| ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut d.path).desired_width(300.0));
                if ui.button("Browse…").clicked() {
                    let ext = FORMAT_LABELS[d.format_index].1;
                    let picked = if is_delta {
                        rfd::FileDialog::new().pick_folder().map(|p| p.join("new_table"))
                    } else {
                        let name = std::path::Path::new(&d.path).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                        rfd::FileDialog::new().add_filter(FORMAT_LABELS[d.format_index].0, &[ext]).set_file_name(name).save_file()
                    };
                    if let Some(p) = picked {
                        d.path = p.to_string_lossy().to_string();
                    }
                }
            }));
            ui.end_row();
            if !run_to_file && !importing {
                ui.label("");
                ui.checkbox(&mut d.selection_only, "Selected cells only");
                ui.end_row();
            }
            match FORMAT_LABELS[d.format_index].1 {
                "csv" | "tsv" => {
                    ui.label("Delimiter");
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut d.csv_delimiter).desired_width(40.0));
                        ui.checkbox(&mut d.csv_headers, "Header row");
                    });
                    ui.end_row();
                }
                "json" => {
                    ui.label("");
                    ui.checkbox(&mut d.json_lines, "One object per line (JSON Lines)");
                    ui.end_row();
                }
                "sqlite" | "duckdb" => {
                    ui.label("Table");
                    ui.horizontal(|ui| {
                        let r = ui.add(egui::TextEdit::singleline(&mut d.sqlite_table).hint_text("named after the file").desired_width(220.0));
                        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "sqlite table"));
                        ui.label(RichText::new("a second result set gets _2, a third _3…").size(11.0).color(theme.text_faint));
                    });
                    ui.end_row();
                    ui.label("If it exists");
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut d.sqlite_mode, 0, "Fail");
                        ui.selectable_value(&mut d.sqlite_mode, 1, "Replace table");
                        ui.selectable_value(&mut d.sqlite_mode, 2, "Append rows");
                    });
                    ui.end_row();
                }
                "delta" => {
                    ui.label("Mode");
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut d.delta_mode, 0, "Create new");
                        ui.selectable_value(&mut d.delta_mode, 1, "Overwrite");
                        ui.selectable_value(&mut d.delta_mode, 2, "Append");
                    });
                    ui.end_row();
                    ui.label("Partition by");
                    ui.add(egui::TextEdit::singleline(&mut d.delta_partition).hint_text("optional: col1, col2").desired_width(300.0));
                    ui.end_row();
                }
                _ => {}
            }
        });
        if let Some(p) = &f.state.export_progress {
            let (done_rows, total) = *p.lock();
            ui.add(egui::ProgressBar::new(if total == 0 { 0.0 } else { done_rows as f32 / total as f32 }).text(if total == 0 { format!("{} rows", fmt_count(done_rows as u64)) } else { format!("{} / {}", fmt_count(done_rows as u64), fmt_count(total as u64)) }));
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        }
        match &d.result {
            Some(Ok(m)) => {
                ui.colored_label(theme.success, m);
            }
            Some(Err(e)) => {
                ui.colored_label(theme.error, e);
            }
            None => {}
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if primary_button(ui, theme, if importing { "Write" } else if run_to_file { "Run and export" } else { "Export" }, !running).clicked() {
                start = true;
            }
            if running {
                if ui.button("Cancel export").clicked() {
                    d.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            } else if ui.button(if matches!(d.result, Some(Ok(_))) { "Close" } else { "Cancel" }).clicked() {
                done = true;
            }
            if let (Some(Ok(_)), 0) = (&d.result, d.destination) {
                if ui.button("Open folder").clicked() {
                    if let Some(parent) = std::path::Path::new(&d.path).parent() {
                        let _ = open::that(parent);
                    }
                }
            }
        });
    });
    if let Some(id) = picked_lakehouse {
        crate::fabric::load_detail(f.state, f.cx, &id);
    }
    if start {
        f.state.dialog = Dialog::Export(d);
        if importing {
            ops::start_import_export(f.state, f.cx);
        } else if run_to_file {
            ops::start_run_export(f.state, f.cx);
        } else {
            ops::start_export(f.state, f.cx);
        }
    } else if done || (close && !running) {
        // closed
    } else {
        f.state.dialog = Dialog::Export(d);
    }
}


/// Add or edit a saved Analysis Services endpoint (Azure AS, SSAS over HTTP, Power BI over XMLA).
fn tabular_profile_dialog(ctx: &egui::Context, f: &mut Frame<'_>, draft: cobalt_core::tabular::TabularProfile, password: String, editing: bool, test: Option<crate::state::Loadable<String>>) {
    use cobalt_core::tabular::{TabularAuthKind, TabularTarget};
    let theme = f.theme;
    let mut draft = draft;
    let mut password = password;
    let mut choice = 0; // 1 save, 2 cancel, 3 test
    let signed_in = f.state.fabric.account.as_ref().map(|a| a.username.clone());
    let (_, close) = modal(ctx, theme, "tabular-profile", 560.0, |ui| {
        ui.heading(if editing { "Edit Analysis Services endpoint" } else { "Add Analysis Services endpoint" });
        ui.label(RichText::new("Queries go to the XMLA endpoint over HTTPS. Fabric semantic models are on the Fabric panel already; this is for Azure Analysis Services, SQL Server Analysis Services through its HTTP endpoint (msmdpump.dll on IIS), and Power BI workspaces over XMLA.").size(12.0).color(theme.text_muted));
        ui.add_space(6.0);
        egui::Grid::new("tabular-profile-grid").num_columns(2).spacing([10.0, 8.0]).show(ui, |ui| {
            ui.label("Name");
            let r = ui.add(egui::TextEdit::singleline(&mut draft.name).desired_width(380.0).hint_text("how it shows in the tree"));
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "tabular name"));
            ui.end_row();
            ui.label("Kind");
            ui.horizontal(|ui| {
                let is_aas = matches!(draft.target, TabularTarget::AzureAs { .. });
                let is_http = matches!(draft.target, TabularTarget::Http { .. });
                let is_pbi = matches!(draft.target, TabularTarget::PowerBi { .. });
                let r = ui.add(egui::Button::selectable(is_aas, "Azure Analysis Services").small());
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "tabular kind asazure"));
                if r.clicked() && !is_aas {
                    draft.target = TabularTarget::AzureAs { region: "westus".into(), server: String::new(), model: String::new() };
                    draft.auth = TabularAuthKind::Entra;
                }
                let r = ui.add(egui::Button::selectable(is_http, "HTTP (msmdpump)").small());
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "tabular kind http"));
                if r.clicked() && !is_http {
                    draft.target = TabularTarget::Http { url: "https://".into(), model: String::new() };
                    draft.auth = TabularAuthKind::Basic { user: String::new() };
                }
                let r = ui.add(egui::Button::selectable(is_pbi, "Power BI workspace").small());
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "tabular kind powerbi"));
                if r.clicked() && !is_pbi {
                    draft.target = TabularTarget::PowerBi { workspace_id: String::new(), workspace_name: String::new(), dataset_id: String::new(), model_name: String::new() };
                    draft.auth = TabularAuthKind::Entra;
                }
            });
            ui.end_row();
            match &mut draft.target {
                TabularTarget::AzureAs { region, server, model } => {
                    ui.label("Region");
                    let r = ui.add(egui::TextEdit::singleline(region).desired_width(160.0).hint_text("westus"));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "tabular region"));
                    ui.end_row();
                    ui.label("Server");
                    let r = ui.add(egui::TextEdit::singleline(server).desired_width(380.0).hint_text("the server name after asazure://<region>.asazure.windows.net/"));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "tabular server"));
                    ui.end_row();
                    ui.label("Model");
                    let r = ui.add(egui::TextEdit::singleline(model).desired_width(380.0).hint_text("optional: the tree lists the server's models"));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "tabular model"));
                    ui.end_row();
                }
                TabularTarget::Http { url, model } => {
                    ui.label("URL");
                    let r = ui.add(egui::TextEdit::singleline(url).desired_width(380.0).hint_text("https://host/olap/msmdpump.dll"));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "tabular url"));
                    ui.end_row();
                    ui.label("Model");
                    let r = ui.add(egui::TextEdit::singleline(model).desired_width(380.0).hint_text("optional: the tree lists the server's databases"));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "tabular model"));
                    ui.end_row();
                }
                TabularTarget::PowerBi { workspace_id, workspace_name, model_name, .. } => {
                    ui.label("Workspace");
                    let r = ui.add(egui::TextEdit::singleline(workspace_name).desired_width(380.0).hint_text("the workspace name (powerbi://api.powerbi.com/v1.0/myorg/<name>)"));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "tabular workspace"));
                    ui.end_row();
                    ui.label("Workspace id");
                    let r = ui.add(egui::TextEdit::singleline(workspace_id).desired_width(380.0).hint_text("the workspace GUID (from the portal URL)"));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "tabular workspace id"));
                    ui.end_row();
                    ui.label("Model");
                    let r = ui.add(egui::TextEdit::singleline(model_name).desired_width(380.0).hint_text("optional"));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "tabular model"));
                    ui.end_row();
                }
            }
            ui.label("Sign in");
            ui.horizontal(|ui| {
                let entra = matches!(draft.auth, TabularAuthKind::Entra);
                let basic = matches!(draft.auth, TabularAuthKind::Basic { .. });
                let anon = matches!(draft.auth, TabularAuthKind::Anonymous);
                let r = ui.add(egui::Button::selectable(entra, "Microsoft Entra").small()).on_hover_text("The Fabric panel's sign-in (Azure AS and Power BI)");
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "tabular auth entra"));
                if r.clicked() {
                    draft.auth = TabularAuthKind::Entra;
                }
                let r = ui.add(egui::Button::selectable(basic, "Basic").small()).on_hover_text("User name and password (IIS basic authentication over HTTPS)");
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "tabular auth basic"));
                if r.clicked() && !basic {
                    draft.auth = TabularAuthKind::Basic { user: String::new() };
                }
                let r = ui.add(egui::Button::selectable(anon, "Anonymous").small());
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "tabular auth anonymous"));
                if r.clicked() {
                    draft.auth = TabularAuthKind::Anonymous;
                }
            });
            ui.end_row();
            match &mut draft.auth {
                TabularAuthKind::Entra => {
                    ui.label("");
                    ui.label(RichText::new(match &signed_in {
                        Some(a) => format!("as {a} (the Fabric panel's account)"),
                        None => "sign in on the Fabric panel first".to_string(),
                    }).size(12.0).color(theme.text_muted));
                    ui.end_row();
                }
                TabularAuthKind::Basic { user } => {
                    ui.label("User");
                    let r = ui.add(egui::TextEdit::singleline(user).desired_width(380.0));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "tabular user"));
                    ui.end_row();
                    ui.label("Password");
                    let r = ui.add(egui::TextEdit::singleline(&mut password).password(true).desired_width(380.0).hint_text(if editing { "unchanged unless typed" } else { "" }));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "tabular password"));
                    ui.end_row();
                }
                TabularAuthKind::Anonymous => {}
            }
        });
        ui.add_space(6.0);
        match &test {
            Some(crate::state::Loadable::Loading) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new("Connecting…").size(12.0).color(theme.text_muted));
                });
            }
            Some(crate::state::Loadable::Loaded(s)) => {
                ui.label(RichText::new(format!("{} {s}", egui_phosphor::regular::CHECK)).size(12.0).color(theme.success));
            }
            Some(crate::state::Loadable::Failed(e)) => {
                ui.label(RichText::new(format!("{} {}", egui_phosphor::regular::WARNING, e.lines().next().unwrap_or(""))).size(12.0).color(theme.warning)).on_hover_text(e);
            }
            _ => {}
        }
        ui.add_space(8.0);
        let complete = !draft.name.trim().is_empty() && match &draft.target {
            TabularTarget::AzureAs { region, server, .. } => !region.trim().is_empty() && !server.trim().is_empty(),
            TabularTarget::Http { url, .. } => url.trim().len() > 8,
            TabularTarget::PowerBi { workspace_name, .. } => !workspace_name.trim().is_empty(),
        };
        ui.horizontal(|ui| {
            if mnemonic_button(ui, theme, if editing { "&Save" } else { "&Add" }, ButtonStyle::Primary, complete, Some(Key::Enter)) {
                choice = 1;
            }
            if mnemonic_button(ui, theme, "&Test", ButtonStyle::Normal, complete && !matches!(test, Some(crate::state::Loadable::Loading)), None) {
                choice = 3;
            }
            if mnemonic_button(ui, theme, "&Cancel", ButtonStyle::Normal, true, Some(Key::Escape)) {
                choice = 2;
            }
        });
    });
    match choice {
        1 => {
            let pw = if password.is_empty() { None } else { Some(password) };
            crate::tabular_root::save_profile(f.state, f.cx, draft, pw);
        }
        2 => {}
        3 => {
            let pw = if password.is_empty() { None } else { Some(password.clone()) };
            f.state.dialog = Dialog::TabularProfile { draft: Box::new(draft.clone()), password, editing, test: Some(crate::state::Loadable::Loading) };
            crate::tabular_root::test_profile(f.state, f.cx, draft, pw);
        }
        _ => {
            if !close {
                f.state.dialog = Dialog::TabularProfile { draft: Box::new(draft), password, editing, test };
            }
        }
    }
}
