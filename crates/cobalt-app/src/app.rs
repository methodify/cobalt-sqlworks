//! `CobaltApp`: owns services (store, session, auth), settings, theme, and the UI state;
//! runs the per-frame loop: drain events → apply → shortcuts → shell → toasts → housekeeping.

use crate::commands::Keymap;
use crate::ops;
use crate::state::ToastKind;
use crate::ui::shell::{self, Frame};
use crate::ui::theme::Theme;
use cobalt_core::{Settings, ThemeChoice};
use cobalt_workbench::workbench::{SettingsChange, Tick, Workbench};
use std::cell::RefCell;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub struct CobaltApp {
    /// Services, settings and state, shared with the GPUI front end.
    pub wb: Workbench,
    /// Synthetic input from the agent (`press` / `type_text` verbs), injected next frame.
    pub injected_events: Vec<egui::Event>,
    /// Agent-injected pointer input, one frame per entry. Fed through eframe's `raw_input_hook`
    /// so egui sees it before `begin_pass` (hover, press, drag all work like a real mouse).
    pub injected_pointer: std::collections::VecDeque<Vec<egui::Event>>,
    pub theme: Theme,
    pub keymap: Keymap,
    pub toasts: egui_notify::Toasts,
    pub(crate) applied_scale: f32,
    pub(crate) applied_theme: Option<bool>,
    pub perf: PerfStats,
    /// Diagnostics: request a repaint every frame until this instant (the `spin` agent verb), so
    /// the measured fps is the renderer's real maximum.
    pub spin_until: Option<Instant>,
}

/// Frame-rate and per-frame CPU cost over a rolling 2-second window (for the `perf` agent verb
/// and the `COBALT_PERF=1` log line): the first thing to look at when the app feels slow.
#[derive(Debug, Default, Clone)]
pub struct PerfStats {
    window_start: Option<Instant>,
    frames: u32,
    cpu_sum: f32,
    cpu_max: f32,
    /// Last completed window: (frames per second, mean frame CPU ms, max frame CPU ms).
    pub last: (f32, f32, f32),
    /// Mean wall-clock ms between consecutive frames (only frames < 500 ms apart count), i.e.
    /// what the user feels: CPU work + rasterization + presentation.
    pub last_wall_ms: f32,
    pub total_frames: u64,
    prev_frame: Option<Instant>,
    wall_sum: f32,
    wall_n: u32,
}

impl PerfStats {
    fn frame(&mut self, cpu_secs: Option<f32>) {
        let now = Instant::now();
        let start = *self.window_start.get_or_insert(now);
        self.frames += 1;
        self.total_frames += 1;
        if let Some(c) = cpu_secs {
            self.cpu_sum += c;
            self.cpu_max = self.cpu_max.max(c);
        }
        if let Some(prev) = self.prev_frame {
            let dt = now.duration_since(prev).as_secs_f32();
            if dt < 0.5 {
                self.wall_sum += dt;
                self.wall_n += 1;
            }
        }
        self.prev_frame = Some(now);
        let elapsed = now.duration_since(start).as_secs_f32();
        if elapsed >= 2.0 {
            let fps = self.frames as f32 / elapsed;
            let mean_ms = if self.frames > 0 { self.cpu_sum / self.frames as f32 * 1000.0 } else { 0.0 };
            let wall_ms = if self.wall_n > 0 { self.wall_sum / self.wall_n as f32 * 1000.0 } else { 0.0 };
            self.last = (fps, mean_ms, self.cpu_max * 1000.0);
            self.last_wall_ms = wall_ms;
            if std::env::var_os("COBALT_PERF").is_some() {
                tracing::info!(fps = format!("{fps:.1}"), mean_frame_ms = format!("{mean_ms:.2}"), max_frame_ms = format!("{:.2}", self.cpu_max * 1000.0), wall_ms = format!("{wall_ms:.1}"), adapter = crate::gpu::adapter_label().unwrap_or("?"), "perf");
            }
            self.window_start = Some(now);
            self.frames = 0;
            self.cpu_sum = 0.0;
            self.cpu_max = 0.0;
            self.wall_sum = 0.0;
            self.wall_n = 0;
        }
    }
}

impl CobaltApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let (wb, startup_toasts) = Workbench::start(egui_host(&cc.egui_ctx));
        if let Some(gl) = &cc.gl {
            use eframe::glow::HasContext;
            let (renderer, version) = unsafe { (gl.get_parameter_string(eframe::glow::RENDERER), gl.get_parameter_string(eframe::glow::VERSION)) };
            crate::gpu::note_gl(&renderer, &version);
        }
        // pictures in notebook outputs (a kept chart, matplotlib from Fabric) draw through egui's image loaders
        egui_extras::install_image_loaders(&cc.egui_ctx);
        let settings = &wb.settings;
        // fonts: the bundled set, the chosen UI / editor fonts, the downloaded packs (crate::fonts)
        cc.egui_ctx.set_fonts(crate::fonts::definitions(settings, &wb.paths));

        let system_dark = cc.egui_ctx.system_theme().map(|t| t == egui::Theme::Dark).unwrap_or(true);
        let theme = Theme::for_choice(settings.appearance.theme, system_dark);
        cc.egui_ctx.set_visuals(theme.visuals());
        cc.egui_ctx.set_zoom_factor(settings.appearance.ui_scale);
        // egui's built-in Cmd+Q and Ctrl+plus / minus / 0 accept extra modifiers, and AltGr
        // arrives as Ctrl+Alt: on a German or French layout AltGr+Q (`@`) would quit and AltGr+0
        // (`}`) would reset the zoom. Cobalt binds Ctrl+Q and the zoom keys itself, exactly.
        cc.egui_ctx.options_mut(|o| {
            o.quit_shortcuts.clear();
            o.zoom_with_keyboard = false;
        });
        let mut style = (*cc.egui_ctx.global_style()).clone();
        style.spacing.item_spacing = egui::vec2(6.0, 4.0);
        style.spacing.button_padding = egui::vec2(8.0, 3.0);
        style.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(settings.appearance.ui_font_size));
        style.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(settings.appearance.ui_font_size));
        style.text_styles.insert(egui::TextStyle::Monospace, egui::FontId::monospace(settings.appearance.ui_font_size));
        cc.egui_ctx.set_global_style(style);

        let toasts = egui_notify::Toasts::default().with_anchor(egui_notify::Anchor::BottomRight).with_margin(egui::vec2(12.0, 32.0));
        let mut app = Self {
            applied_scale: settings.appearance.ui_scale,
            applied_theme: Some(theme.is_dark()),
            keymap: Keymap::from_settings(settings),
            wb,
            injected_events: Vec::new(),
            injected_pointer: std::collections::VecDeque::new(),
            theme,
            toasts,
            perf: PerfStats::default(),
            spin_until: None,
        };
        app.flush_toasts(startup_toasts);
        if crate::gpu::warp_without_mesa() {
            app.flush_toasts(vec![(ToastKind::Warning, format!("No GPU found: drawing falls back to Windows' slow software rasterizer. Put Mesa's {} next to cobalt.exe for a much faster one (Help › Running without a GPU).", crate::gpu::MESA_DLL))]);
        }
        app
    }

    fn flush_toasts(&mut self, list: Vec<(ToastKind, String)>) {
        self.wb.note_toasts(&list);
        self.show_toasts(list);
    }

    /// Show toasts the workbench already noted (a tick's).
    fn show_toasts(&mut self, list: Vec<(ToastKind, String)>) {
        for (kind, msg) in list {
            let t = match kind {
                ToastKind::Info => self.toasts.info(msg),
                ToastKind::Success => self.toasts.success(msg),
                ToastKind::Warning => self.toasts.warning(msg),
                ToastKind::Error => self.toasts.error(msg),
            };
            t.duration(Some(Duration::from_secs(if kind == ToastKind::Error { 9 } else { 4 }))).closable(true);
        }
    }

    pub fn apply_settings(&mut self, ctx: &egui::Context, new: Settings) {
        let change = self.wb.apply_settings(new);
        self.follow_settings(ctx, change);
    }

    /// The egui side of new settings: fonts, keymap, theme, zoom.
    fn follow_settings(&mut self, ctx: &egui::Context, change: SettingsChange) {
        let CobaltApp { wb, keymap, theme, applied_theme, applied_scale, .. } = self;
        follow_settings_with(ctx, wb, keymap, theme, applied_theme, applied_scale, change);
    }

    /// The font manager's housekeeping: pending downloads / removals / registry fetches, finished
    /// downloads (reload the fonts), and the suggestion when a script has no font here.
    fn font_manager_tick(&mut self, ctx: &egui::Context) {
        use crate::state::{FontAction, FontSuggest, ToastKind};
        let dir = crate::fonts::fonts_dir(&self.wb.paths);
        let actions = std::mem::take(&mut self.wb.state.fonts.actions);
        for a in actions {
            match a {
                FontAction::Download(id) => {
                    if self.wb.state.fonts.downloads.contains_key(&id) {
                        continue;
                    }
                    if let Some(e) = crate::fonts::registry().entries.into_iter().find(|e| e.id == id) {
                        let progress = Arc::new(parking_lot::Mutex::new(crate::update::DownloadProgress::default()));
                        self.wb.state.fonts.downloads.insert(id, Arc::clone(&progress));
                        crate::fonts::download(&self.wb.session, ctx.clone(), e, dir.clone(), progress);
                    }
                }
                FontAction::Remove(id) => {
                    if let Some(e) = crate::fonts::registry().entries.iter().find(|e| e.id == id) {
                        match crate::fonts::remove(e, &dir) {
                            Ok(()) => {
                                self.toasts.info(format!("{} removed", e.name));
                                let mut s = self.wb.settings.clone();
                                if s.fonts.ui_font == id {
                                    s.fonts.ui_font.clear();
                                }
                                if s.fonts.mono_font == id {
                                    s.fonts.mono_font.clear();
                                }
                                if s != self.wb.settings {
                                    self.apply_settings(ctx, s);
                                }
                                crate::fonts::reload(ctx, &self.wb.settings, &self.wb.paths);
                            }
                            Err(err) => {
                                self.toasts.error(err);
                            }
                        }
                    }
                }
                FontAction::Refresh => {
                    let done = Arc::new(parking_lot::Mutex::new(None));
                    self.wb.state.fonts.registry_fetch = Some(Arc::clone(&done));
                    self.wb.state.fonts.registry_note = Some("Fetching the list…".into());
                    crate::fonts::fetch_registry(&self.wb.session, ctx.clone(), done);
                }
            }
        }
        let finished: Vec<(String, Result<std::path::PathBuf, String>)> = self.wb.state.fonts.downloads.iter().filter_map(|(id, p)| p.lock().finished.clone().map(|r| (id.clone(), r))).collect();
        for (id, r) in finished {
            self.wb.state.fonts.downloads.remove(&id);
            let name = crate::fonts::registry().entries.iter().find(|e| e.id == id).map(|e| e.name.clone()).unwrap_or(id.clone());
            match r {
                Ok(_) => {
                    crate::fonts::reload(ctx, &self.wb.settings, &self.wb.paths);
                    self.toasts.success(format!("{name} installed; text in its scripts now draws"));
                    if self.wb.state.fonts.suggest.as_ref().map(|s| s.entry_id == id).unwrap_or(false) {
                        self.wb.state.fonts.suggest = None;
                    }
                }
                Err(e) => {
                    self.toasts.error(format!("{name}: {e}"));
                }
            }
        }
        if let Some(d) = self.wb.state.fonts.registry_fetch.clone() {
            if let Some(r) = d.lock().take() {
                self.wb.state.fonts.registry_fetch = None;
                self.wb.state.fonts.registry_note = Some(match r {
                    Ok(n) => format!("List refreshed from cobaltsql.org: {n} packs"),
                    Err(e) => format!("Could not fetch the list ({e}); the bundled list is in use"),
                });
            }
        }
        for p in crate::fonts::take_missing() {
            if !self.wb.settings.fonts.suggest_downloads {
                continue;
            }
            let reg = crate::fonts::registry();
            let Some(e) = reg.entries.iter().find(|e| e.kind == "fallback" && e.covers(p) && !e.is_installed(&dir)) else { continue };
            if self.wb.state.fonts.declined.contains(&e.id) || self.wb.state.fonts.downloads.contains_key(&e.id) {
                continue;
            }
            match &mut self.wb.state.fonts.suggest {
                Some(s) if s.entry_id == e.id => {
                    if !s.packs.contains(&p) {
                        s.packs.push(p);
                    }
                }
                Some(_) => {}
                None => self.wb.state.fonts.suggest = Some(FontSuggest { packs: vec![p], entry_id: e.id.clone() }),
            }
        }
        let _ = ToastKind::Info;
    }

    /// One frame of logic: the workbench's tick, then what it asks of the window.
    fn logic(&mut self, ctx: &egui::Context) {
        self.font_manager_tick(ctx);
        // files dropped on the window (the OS drag-and-drop; the hover overlay is in ui/shell.rs)
        let dropped: Vec<std::path::PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        let Tick { toasts, raise_window, close, settings } = self.wb.tick(&dropped);
        self.show_toasts(toasts);
        if raise_window {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        if let Some(change) = settings {
            self.follow_settings(ctx, change);
        }
        crate::ui::fabric::STUDIO.store(self.wb.settings.features.fabric_studio, std::sync::atomic::Ordering::Relaxed);
        crate::ui::plan::PLAN_FINDINGS.store(self.wb.settings.features.plan_findings, std::sync::atomic::Ordering::Relaxed);
        crate::ui::plan::MINIMAP.store(self.wb.settings.features.plan_minimap, std::sync::atomic::Ordering::Relaxed);
        if close {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        // follow the OS theme when set to System
        if self.wb.settings.appearance.theme == ThemeChoice::System {
            let system_dark = ctx.system_theme().map(|t| t == egui::Theme::Dark).unwrap_or(true);
            if self.applied_theme != Some(system_dark) {
                self.theme = Theme::for_choice(ThemeChoice::System, system_dark);
                ctx.set_visuals(self.theme.visuals());
                self.applied_theme = Some(system_dark);
            }
        }
    }

    fn handle_settings_patches(&mut self, ctx: &egui::Context) {
        let (change, toasts) = self.wb.apply_settings_patches();
        if let Some(change) = change {
            self.follow_settings(ctx, change);
        }
        self.flush_toasts(toasts);
    }
}

/// The egui side of new settings over the app's parts (the agent's `settings` verb borrows them
/// apart from the workbench): fonts, keymap, theme, zoom.
pub(crate) fn follow_settings_with(ctx: &egui::Context, wb: &Workbench, keymap: &mut Keymap, theme: &mut Theme, applied_theme: &mut Option<bool>, applied_scale: &mut f32, change: SettingsChange) {
    if change.fonts {
        crate::fonts::reload(ctx, &wb.settings, &wb.paths);
    }
    *keymap = Keymap::from_settings(&wb.settings);
    if change.theme || applied_theme.is_none() {
        let system_dark = ctx.system_theme().map(|t| t == egui::Theme::Dark).unwrap_or(true);
        *theme = Theme::for_choice(wb.settings.appearance.theme, system_dark);
        ctx.set_visuals(theme.visuals());
        *applied_theme = Some(theme.is_dark());
    }
    if (wb.settings.appearance.ui_scale - *applied_scale).abs() > 0.001 {
        ctx.set_zoom_factor(wb.settings.appearance.ui_scale);
        *applied_scale = wb.settings.appearance.ui_scale;
    }
}

impl eframe::App for CobaltApp {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        // typed or pasted text in any box: its scripts get their fonts
        for ev in &raw_input.events {
            if let egui::Event::Text(t) | egui::Event::Paste(t) = ev {
                crate::fonts::note(ctx, t);
            }
        }
        // the agent's simulated file hover (the drop overlay cannot be driven through the OS)
        for p in &self.wb.state.simulated_hover {
            raw_input.hovered_files.push(egui::HoveredFile { path: Some(p.clone()), mime: String::new() });
        }
        // the frame a chart capture asked for: crop the plot's rect and hand it on
        if self.wb.state.pending_capture.as_ref().map(|p| p.requested).unwrap_or(false) {
            let captured: Option<std::sync::Arc<egui::ColorImage>> = ctx.data_mut(|d| d.remove_temp(egui::Id::unique("cobalt::capture-image")));
            if let Some(image) = captured {
                if let Some(pc) = self.wb.state.pending_capture.take() {
                    let region = image.region(&pc.rect, Some(ctx.pixels_per_point()));
                    let [w, h] = region.size;
                    match pc.purpose {
                        crate::state::CapturePurpose::Clipboard => {
                            ctx.copy_image(region);
                            self.toasts.info(format!("Chart copied as an image ({w}×{h})"));
                        }
                        crate::state::CapturePurpose::Cell { cell_id } => {
                            let raw: Vec<u8> = region.pixels.iter().flat_map(|c| [c.r(), c.g(), c.b(), 255u8]).collect();
                            let mut png: Vec<u8> = Vec::new();
                            let encoded = image::RgbaImage::from_raw(w as u32, h as u32, raw).ok_or_else(|| "bad image size".to_string()).and_then(|img| img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).map_err(|e| e.to_string()));
                            match encoded {
                                Ok(()) => {
                                    let stored = self.wb.state.tabs.iter_mut().find(|t| t.id == pc.tab).and_then(|t| t.notebook.as_deref_mut()).and_then(|nb| {
                                        let ci = nb.cell_index(&cell_id)?;
                                        let c = nb.cells[ci].run.as_mut()?.result_sets.get_mut(pc.set)?.chart.as_mut()?;
                                        c.png = Some(std::sync::Arc::new(png));
                                        nb.dirty = true;
                                        Some(())
                                    });
                                    if stored.is_some() {
                                        self.toasts.info(format!("Chart kept in the notebook as a picture ({w}×{h}); Save writes it with the outputs"));
                                    }
                                }
                                Err(e) => {
                                    self.toasts.error(format!("Could not keep the chart: {e}"));
                                }
                            }
                        }
                        crate::state::CapturePurpose::SaveFile => {
                            let title = self.wb.state.tabs.iter().find(|t| t.id == pc.tab).map(|t| t.title.clone()).unwrap_or_else(|| "chart".into());
                            let name = format!("{}-chart{}.png", title.trim_end_matches(".sql"), if pc.set > 0 { format!("-{}", pc.set + 1) } else { String::new() });
                            if let Some(path) = rfd::FileDialog::new().add_filter("PNG image", &["png"]).set_file_name(name).save_file() {
                                let raw: Vec<u8> = region.pixels.iter().flat_map(|c| [c.r(), c.g(), c.b(), 255u8]).collect();
                                match image::RgbaImage::from_raw(w as u32, h as u32, raw).ok_or_else(|| "bad image size".to_string()).and_then(|img| img.save(&path).map_err(|e| e.to_string())) {
                                    Ok(()) => {
                                        self.toasts.info(format!("Chart saved to {}", path.display()));
                                    }
                                    Err(e) => {
                                        self.toasts.error(format!("Could not save the chart: {e}"));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if let Some(step) = self.injected_pointer.pop_front() {
            // widgets read Shift/Ctrl from the frame's modifier state, which egui derives from
            // ModifiersChanged events rather than from the button event itself
            let (mods, released) = match step.iter().find(|e| matches!(e, egui::Event::PointerButton { .. })) {
                Some(egui::Event::PointerButton { modifiers, pressed, .. }) => (Some(*modifiers), !*pressed),
                _ => (None, false),
            };
            if let Some(m) = mods {
                raw_input.events.push(egui::Event::ModifiersChanged(m));
            }
            raw_input.events.extend(step);
            if released {
                raw_input.events.push(egui::Event::ModifiersChanged(egui::Modifiers::default()));
            }
            ctx.request_repaint();
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.perf.frame(frame.info().cpu_usage);
        let ctx = ui.ctx().clone();
        if let Some(until) = self.spin_until {
            if Instant::now() < until {
                ctx.request_repaint();
            } else {
                self.spin_until = None;
            }
        }
        self.logic(&ctx);
        if !self.injected_events.is_empty() {
            let evs = std::mem::take(&mut self.injected_events);
            ctx.input_mut(|i| {
                for e in evs {
                    if let egui::Event::Key { key, pressed: true, modifiers, .. } = &e {
                        i.keys_down.insert(*key);
                        i.modifiers = *modifiers;
                    }
                    i.events.push(e);
                }
            });
            ctx.request_repaint();
        }

        // keyboard shortcuts (not while a modal dialog or the palette owns the keyboard)
        let mut cmds = Vec::new();
        let mut query_shortcut: Option<String> = None;
        if !self.wb.state.dialog.is_open() && !self.wb.state.palette_open {
            // a text editor had the keyboard last frame: its own keys (Ctrl+Alt+Up/Down…) are not commands
            let editor_focused = ctx.data(|d| d.get_temp::<u64>(crate::ui::editor::widget::editor_focus_frame_id())).map(|f| f + 1 >= ctx.cumulative_frame_nr()).unwrap_or(false);
            cmds = self.keymap.consume_scoped(&ctx, editor_focused);
            // query shortcuts (Alt+F1 = sp_help …): only while the editor or nothing has the keyboard
            for q in &self.wb.settings.execution.query_shortcuts {
                if let Some(sc) = crate::commands::parse_shortcut(&q.keys) {
                    if ctx.input_mut(|i| crate::commands::consume_exact(i, &sc)) {
                        query_shortcut = Some(q.sql.clone());
                    }
                }
            }
        } else if self.wb.state.palette_open {
            // allow toggling the palette off
            if ctx.input_mut(|i| i.consume_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::P))) {
                self.wb.state.palette_open = false;
            }
        }
        // Ctrl+C on a focused grid
        if !self.wb.state.dialog.is_open() && !self.wb.state.palette_open {
            let copy_event = ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy)));
            if copy_event && ctx.memory(|m| m.focused()).is_none() {
                let grid_focused = self.wb.state.active().and_then(|t| t.run.as_ref()).map(|r| r.result_sets.iter().any(|s| s.grid.focused)).unwrap_or(false);
                if grid_focused {
                    cmds.push(crate::commands::Command::CopySelection);
                }
            }
        }

        let toasts = RefCell::new(Vec::new());
        {
            let theme = self.theme.clone();
            let keymap = &self.keymap;
            let (state, cx) = self.wb.split(&toasts);
            let mut f = Frame { state, cx: &cx, theme: &theme, keymap, egui: &ctx };
            for c in cmds {
                shell::dispatch(&mut f, c);
            }
            if let Some(sql) = query_shortcut {
                ops::run_query_shortcut(f.state, f.cx, &sql);
            }
            shell::show(ui, &mut f);
        }
        self.flush_toasts(toasts.into_inner());

        // settings window
        if self.wb.state.settings_open {
            if self.wb.state.settings_draft.is_none() {
                self.wb.state.settings_draft = Some(self.wb.settings.clone());
                if self.wb.state.runtime.status.is_none() {
                    crate::runtime::refresh_status(&mut self.wb.state.runtime, &self.wb.settings, &self.wb.paths, &self.wb.host);
                }
            }
            let info = format!("Settings: {}\nData: {}\nSpill: {}\nSpark runtime: {}", self.wb.paths.settings_file().display(), self.wb.paths.db_file().display(), self.wb.paths.spill_dir().display(), crate::runtime::dirs(&self.wb.settings, &self.wb.paths).root.display());
            let mut draft = self.wb.state.settings_draft.take().unwrap();
            let theme = self.theme.clone();
            let scroll_to = self.wb.state.settings_scroll_to.take();
            let fonts_dir = crate::fonts::fonts_dir(&self.wb.paths);
            match crate::ui::settings::show(&ctx, &mut draft, &theme, &info, &mut self.wb.state.runtime, &mut self.wb.state.fonts, &fonts_dir, scroll_to) {
                Some(crate::ui::settings::SettingsAction::Apply(s)) => {
                    self.apply_settings(&ctx, s);
                    self.wb.state.settings_open = false;
                    self.wb.state.settings_draft = None;
                }
                Some(crate::ui::settings::SettingsAction::Close) => {
                    self.wb.state.settings_open = false;
                    self.wb.state.settings_draft = None;
                }
                Some(crate::ui::settings::SettingsAction::Runtime(a, s)) => {
                    self.apply_settings(&ctx, s);
                    if let Some(err) = crate::runtime::action(&mut self.wb.state.runtime, &self.wb.settings, &self.wb.paths, &self.wb.host, a) {
                        self.toasts.warning(err);
                    }
                    self.wb.state.settings_draft = Some(draft);
                }
                Some(crate::ui::settings::SettingsAction::RuntimeStatusFor(s)) => {
                    crate::runtime::refresh_status(&mut self.wb.state.runtime, &s, &self.wb.paths, &self.wb.host);
                    self.wb.state.settings_draft = Some(draft);
                }
                None => self.wb.state.settings_draft = Some(draft),
            }
        }
        self.handle_settings_patches(&ctx);
        // a chart image capture: ask for the frame once; raw_input_hook gets the pixels next frame
        if let Some(pc) = self.wb.state.pending_capture.as_mut() {
            if !pc.requested {
                pc.requested = true;
                let ctx2 = ctx.clone();
                ctx.request_screenshot(move |image| {
                    ctx2.data_mut(|d| d.insert_temp(egui::Id::unique("cobalt::capture-image"), image));
                    ctx2.request_repaint();
                });
                ctx.request_repaint();
            }
        }
        self.toasts.show(&ctx);

        // keep animating while anything is live
        let live = self.wb.is_live();
        if live {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.wb.shutdown();
    }
}

/// The workbench's view of an egui window.
struct EguiHost(egui::Context);

impl cobalt_workbench::host::HostImpl for EguiHost {
    fn request_repaint(&self) {
        self.0.request_repaint();
    }
    fn request_repaint_after(&self, after: std::time::Duration) {
        self.0.request_repaint_after(after);
    }
    fn copy_text(&self, text: String) {
        self.0.copy_text(text);
    }
}

pub fn egui_host(ctx: &egui::Context) -> cobalt_workbench::Host {
    cobalt_workbench::Host::new(EguiHost(ctx.clone()))
}
