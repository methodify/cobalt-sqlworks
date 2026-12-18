//! `CobaltApp`: owns services (store, session, auth), settings, theme, and the UI state;
//! runs the per-frame loop: drain events → apply → shortcuts → shell → toasts → housekeeping.

use crate::commands::Keymap;
use crate::session::protocol::Event;
use crate::ops::{self, AuthDone, Ctx, ExportDone};
use crate::session::SessionManager;
use crate::state::{AppState, SettingsPatch, ToastKind};
use crate::ui::shell::{self, Frame};
use crate::ui::theme::Theme;
use cobalt_auth::{CredentialResolver, SecretStore};
use cobalt_core::{Settings, ThemeChoice};
use cobalt_results::{CellFormatter, MemoryBudget};
use cobalt_store::{AppPaths, Store};
use crossbeam_channel::{Receiver, Sender};
use std::cell::RefCell;
use std::sync::Arc;
use std::time::{Duration, Instant};


/// Build a `Ctx` borrowing only the service fields (never `state`), so callers can hold
/// `&mut self.state` at the same time.
macro_rules! make_ctx {
    ($app:expr, $toasts:expr) => {
        Ctx {
            session: &$app.session,
            store: &$app.store,
            resolver: &$app.resolver,
            secrets: &$app.secrets,
            settings: &$app.settings,
            paths: &$app.paths,
            auth_tx: &$app.auth_tx,
            export_tx: &$app.export_tx,
            fabric_tx: &$app.fabric_tx,
            host: &$app.host,
            toasts: $toasts,
            local: &$app.local,
        }
    };
}

pub struct CobaltApp {
    pub state: AppState,
    /// The workbench's handle back to this window (repaint, clipboard).
    pub host: cobalt_workbench::Host,
    /// Synthetic input from the agent (`press` / `type_text` verbs), injected next frame.
    pub injected_events: Vec<egui::Event>,
    /// Agent-injected pointer input, one frame per entry. Fed through eframe's `raw_input_hook`
    /// so egui sees it before `begin_pass` (hover, press, drag all work like a real mouse).
    pub injected_pointer: std::collections::VecDeque<Vec<egui::Event>>,
    pub session: SessionManager,
    /// The local query engine (DataFusion) over result sets and files.
    pub local: Arc<cobalt_local::Engine>,
    pub store: Arc<Store>,
    pub resolver: Arc<CredentialResolver>,
    pub secrets: Arc<dyn SecretStore>,
    pub settings: Settings,
    pub paths: AppPaths,
    pub theme: Theme,
    pub keymap: Keymap,
    pub toasts: egui_notify::Toasts,
    pub budget: Arc<MemoryBudget>,
    auth_tx: Sender<AuthDone>,
    auth_rx: Receiver<AuthDone>,
    export_tx: Sender<ExportDone>,
    export_rx: Receiver<ExportDone>,
    fabric_tx: crossbeam_channel::Sender<crate::fabric::FabricEvent>,
    fabric_rx: Receiver<crate::fabric::FabricEvent>,
    update_tx: crossbeam_channel::Sender<crate::update::UpdateOutcome>,
    update_rx: Receiver<crate::update::UpdateOutcome>,
    update_started: bool,
    spark_early_started: bool,
    last_maintenance: Instant,
    /// `snippets.toml` is polled for changes every few seconds.
    snippets_checked: Instant,
    snippets_mtime: Option<std::time::SystemTime>,
    applied_scale: f32,
    applied_theme: Option<bool>,
    frames: u64,
    /// Command-line request, applied on the first frame.
    launch: Option<ops::LaunchArgs>,
    /// Command lines handed over by later launches (one Cobalt per user).
    pub instance: Option<crate::instance::Receiver>,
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
        let paths = AppPaths::new().expect("app directories");
        let _ = paths.ensure_dirs();
        let _ = paths.clean_spill_dir();
        let settings = cobalt_store::load_settings(&paths.settings_file());
        let store = Arc::new(Store::open(&paths.db_file()).unwrap_or_else(|e| {
            tracing::error!(error = %e, "could not open the store; using in-memory");
            Store::open_in_memory().expect("in-memory store")
        }));
        let secrets: Arc<dyn SecretStore> = cobalt_auth::default_secret_store().unwrap_or_else(|e| {
            tracing::warn!(error = %e, "no secret store; passwords will not be remembered");
            Arc::new(cobalt_auth::MemoryStore::new())
        });
        let resolver = Arc::new(CredentialResolver::new(secrets.clone(), cobalt_auth::entra::EntraConfig::from_settings(&settings.connections)));
        let budget = Arc::new(MemoryBudget::new(settings.advanced.memory_budget_bytes as usize));
        if let Some(gl) = &cc.gl {
            use eframe::glow::HasContext;
            let (renderer, version) = unsafe { (gl.get_parameter_string(eframe::glow::RENDERER), gl.get_parameter_string(eframe::glow::VERSION)) };
            crate::gpu::note_gl(&renderer, &version);
        }
        let egui_ctx = cc.egui_ctx.clone();
        // pictures in notebook outputs (a kept chart, matplotlib from Fabric) draw through egui's image loaders
        egui_extras::install_image_loaders(&cc.egui_ctx);
        let repaint: Arc<dyn Fn() + Send + Sync> = Arc::new(move || egui_ctx.request_repaint());
        let driver: Arc<dyn cobalt_driver::Driver> = Arc::new(cobalt_driver::MultiDriver { tds: Arc::new(cobalt_driver::mssql::MssqlDriver::new()), sqlite: Arc::new(cobalt_driver::sqlite::SqliteDriver), duckdb: Arc::new(cobalt_driver::duckdb::DuckDbDriver { root: paths.local_data_dir.clone() }), postgres: Arc::new(cobalt_driver::postgres::PostgresDriver) });
        let session = SessionManager::start(driver, budget.clone(), paths.spill_dir(), repaint, crate::ops::cred_refresher(resolver.clone()));
        let local = Arc::new(cobalt_local::Engine::new(budget.clone(), settings.advanced.memory_budget_bytes as usize, paths.spill_dir().join("local")).expect("local query engine"));
        {
            // scratch tables saved earlier come back
            let scratch_dir = paths.data_dir.join("local").join("scratch");
            let l = Arc::clone(&local);
            let n = session.handle().block_on(async move { l.load_scratch(scratch_dir).await });
            if n > 0 {
                tracing::info!(n, "scratch tables loaded");
            }
        }

        // fonts: the bundled set, the chosen UI / editor fonts, the downloaded packs (crate::fonts)
        cc.egui_ctx.set_fonts(crate::fonts::definitions(&settings, &paths));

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

        let (auth_tx, auth_rx) = crossbeam_channel::unbounded();
        let (export_tx, export_rx) = crossbeam_channel::unbounded();
        let (update_tx, update_rx) = crossbeam_channel::unbounded();
        let (fabric_tx, fabric_rx) = crossbeam_channel::unbounded();
        let mut state = AppState::new();
        state.formatter = CellFormatter::from_settings(&settings.results);
        let toasts = egui_notify::Toasts::default().with_anchor(egui_notify::Anchor::BottomRight).with_margin(egui::vec2(12.0, 32.0));
        let mut app = Self {
            host: egui_host(&cc.egui_ctx),
            injected_events: Vec::new(),
            injected_pointer: std::collections::VecDeque::new(),
            state,
            session,
            store,
            resolver,
            secrets,
            settings,
            paths,
            theme,
            keymap: Keymap::default(),
            toasts,
            budget,
            local,
            auth_tx,
            auth_rx,
            export_tx,
            export_rx,
            fabric_tx,
            fabric_rx,
            update_tx,
            update_rx,
            update_started: false,
            spark_early_started: false,
            last_maintenance: Instant::now(),
            snippets_checked: Instant::now(),
            snippets_mtime: None,
            applied_scale: 1.0,
            applied_theme: None,
            frames: 0,
            launch: ops::LaunchArgs::parse(std::env::args().skip(1)),
            instance: None,
            perf: PerfStats::default(),
            spin_until: None,
        };
        app.applied_scale = app.settings.appearance.ui_scale;
        app.applied_theme = Some(app.theme.is_dark());
        app.keymap = Keymap::from_settings(&app.settings);
        if let Ok(Some((root, _))) = app.store.fabric_cache_get(ops::FILES_ROOT_KEY) {
            if !root.is_empty() {
                app.state.files.root = Some(std::path::PathBuf::from(root));
            }
        }
        {
            let (snips, mtime) = ops::load_user_snippets(&app.paths);
            tracing::info!(count = snips.len(), "user snippets loaded");
            *crate::ui::editor::USER_SNIPPETS.write().unwrap() = snips;
            app.snippets_mtime = mtime;
        }
        {
            let toasts = RefCell::new(Vec::new());
            let cx = make_ctx!(app, &toasts);
            ops::load_library(&mut app.state, &cx);
            ops::ensure_scratch_profile(&mut app.state, &cx);
            ops::restore_tabs(&mut app.state, &cx);
            crate::tabular_root::ensure_loaded(&mut app.state, &cx);
            ops::maintenance(&mut app.state, &cx);
            app.flush_toasts(toasts.into_inner());
        }
        if app.state.tabs.is_empty() {
            app.state.new_tab();
        }
        if crate::gpu::warp_without_mesa() {
            app.flush_toasts(vec![(ToastKind::Warning, format!("No GPU found: drawing falls back to Windows' slow software rasterizer. Put Mesa's {} next to cobalt.exe for a much faster one (Help › Running without a GPU).", crate::gpu::MESA_DLL))]);
        }
        app
    }

    fn flush_toasts(&mut self, list: Vec<(ToastKind, String)>) {
        for (k, m) in &list {
            tracing::info!(target: "cobalt::toast", "{k:?}: {m}");
            self.state.recent_toasts.push_back(format!("{k:?}: {m}"));
            if self.state.recent_toasts.len() > 20 {
                self.state.recent_toasts.pop_front();
            }
        }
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
        let theme_changed = new.appearance.theme != self.settings.appearance.theme;
        let fonts_changed = new.fonts != self.settings.fonts;
        self.settings = new;
        if fonts_changed {
            crate::fonts::reload(ctx, &self.settings, &self.paths);
        }
        let _ = cobalt_store::save_settings(&self.paths.settings_file(), &self.settings);
        self.keymap = Keymap::from_settings(&self.settings);
        self.state.formatter = CellFormatter::from_settings(&self.settings.results);
        self.budget.set_limit(self.settings.advanced.memory_budget_bytes as usize);
        self.resolver.set_config(cobalt_auth::entra::EntraConfig::from_settings(&self.settings.connections));
        if theme_changed || self.applied_theme.is_none() {
            let system_dark = ctx.system_theme().map(|t| t == egui::Theme::Dark).unwrap_or(true);
            self.theme = Theme::for_choice(self.settings.appearance.theme, system_dark);
            ctx.set_visuals(self.theme.visuals());
            self.applied_theme = Some(self.theme.is_dark());
        }
        if (self.settings.appearance.ui_scale - self.applied_scale).abs() > 0.001 {
            ctx.set_zoom_factor(self.settings.appearance.ui_scale);
            self.applied_scale = self.settings.appearance.ui_scale;
        }
    }

    /// The font manager's housekeeping: pending downloads / removals / registry fetches, finished
    /// downloads (reload the fonts), and the suggestion when a script has no font here.
    fn font_manager_tick(&mut self, ctx: &egui::Context) {
        use crate::state::{FontAction, FontSuggest, ToastKind};
        let dir = crate::fonts::fonts_dir(&self.paths);
        let actions = std::mem::take(&mut self.state.fonts.actions);
        for a in actions {
            match a {
                FontAction::Download(id) => {
                    if self.state.fonts.downloads.contains_key(&id) {
                        continue;
                    }
                    if let Some(e) = crate::fonts::registry().entries.into_iter().find(|e| e.id == id) {
                        let progress = Arc::new(parking_lot::Mutex::new(crate::update::DownloadProgress::default()));
                        self.state.fonts.downloads.insert(id, Arc::clone(&progress));
                        crate::fonts::download(&self.session, ctx.clone(), e, dir.clone(), progress);
                    }
                }
                FontAction::Remove(id) => {
                    if let Some(e) = crate::fonts::registry().entries.iter().find(|e| e.id == id) {
                        match crate::fonts::remove(e, &dir) {
                            Ok(()) => {
                                self.toasts.info(format!("{} removed", e.name));
                                let mut s = self.settings.clone();
                                if s.fonts.ui_font == id {
                                    s.fonts.ui_font.clear();
                                }
                                if s.fonts.mono_font == id {
                                    s.fonts.mono_font.clear();
                                }
                                if s != self.settings {
                                    self.apply_settings(ctx, s);
                                }
                                crate::fonts::reload(ctx, &self.settings, &self.paths);
                            }
                            Err(err) => {
                                self.toasts.error(err);
                            }
                        }
                    }
                }
                FontAction::Refresh => {
                    let done = Arc::new(parking_lot::Mutex::new(None));
                    self.state.fonts.registry_fetch = Some(Arc::clone(&done));
                    self.state.fonts.registry_note = Some("Fetching the list…".into());
                    crate::fonts::fetch_registry(&self.session, ctx.clone(), done);
                }
            }
        }
        let finished: Vec<(String, Result<std::path::PathBuf, String>)> = self.state.fonts.downloads.iter().filter_map(|(id, p)| p.lock().finished.clone().map(|r| (id.clone(), r))).collect();
        for (id, r) in finished {
            self.state.fonts.downloads.remove(&id);
            let name = crate::fonts::registry().entries.iter().find(|e| e.id == id).map(|e| e.name.clone()).unwrap_or(id.clone());
            match r {
                Ok(_) => {
                    crate::fonts::reload(ctx, &self.settings, &self.paths);
                    self.toasts.success(format!("{name} installed; text in its scripts now draws"));
                    if self.state.fonts.suggest.as_ref().map(|s| s.entry_id == id).unwrap_or(false) {
                        self.state.fonts.suggest = None;
                    }
                }
                Err(e) => {
                    self.toasts.error(format!("{name}: {e}"));
                }
            }
        }
        if let Some(d) = self.state.fonts.registry_fetch.clone() {
            if let Some(r) = d.lock().take() {
                self.state.fonts.registry_fetch = None;
                self.state.fonts.registry_note = Some(match r {
                    Ok(n) => format!("List refreshed from cobaltsql.org: {n} packs"),
                    Err(e) => format!("Could not fetch the list ({e}); the bundled list is in use"),
                });
            }
        }
        for p in crate::fonts::take_missing() {
            if !self.settings.fonts.suggest_downloads {
                continue;
            }
            let reg = crate::fonts::registry();
            let Some(e) = reg.entries.iter().find(|e| e.kind == "fallback" && e.covers(p) && !e.is_installed(&dir)) else { continue };
            if self.state.fonts.declined.contains(&e.id) || self.state.fonts.downloads.contains_key(&e.id) {
                continue;
            }
            match &mut self.state.fonts.suggest {
                Some(s) if s.entry_id == e.id => {
                    if !s.packs.contains(&p) {
                        s.packs.push(p);
                    }
                }
                Some(_) => {}
                None => self.state.fonts.suggest = Some(FontSuggest { packs: vec![p], entry_id: e.id.clone() }),
            }
        }
        let _ = ToastKind::Info;
    }

    /// One frame of logic: events, auth/export completions, shortcuts, housekeeping.
    fn logic(&mut self, ctx: &egui::Context) {
        self.frames += 1;
        self.font_manager_tick(ctx);
        let toasts = RefCell::new(Vec::new());
        let mut update_outcomes: Vec<crate::update::UpdateOutcome> = Vec::new();
        let skip_request: Option<String>;
        {
            let cx = make_ctx!(self, &toasts);
            // command-line launch (files to open, -S server -d database), once the UI exists
            if let Some(launch) = self.launch.take() {
                ops::apply_launch(&mut self.state, &cx, launch);
            }
            // a later launch handed its command line over: open its files here, come forward
            let handed: Vec<Vec<String>> = self.instance.as_ref().map(|r| std::iter::from_fn(|| r.rx.try_recv().ok()).collect()).unwrap_or_default();
            for args in handed {
                if let Some(launch) = ops::LaunchArgs::parse(args.into_iter()) {
                    ops::apply_launch(&mut self.state, &cx, launch);
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            // files dropped on the window (the OS drag-and-drop; the hover overlay is in ui/shell.rs)
            let dropped: Vec<std::path::PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
            if !dropped.is_empty() {
                crate::drop::drop_files(&mut self.state, &cx, &dropped);
            }
            // Spark runtime jobs (Settings → Spark runtime) and the Spark kernel
            crate::runtime::poll(&mut self.state.runtime, &self.settings, &self.paths, &self.host);
            crate::notebook::poll_kernel(&mut self.state, &cx);
            crate::dashboard::tick(&mut self.state, &cx);
            let fmt = self.state.formatter.clone();
            crate::exploreq::tick(&mut self.state, &cx, &fmt);
            // session events
            let events = self.session.drain();
            // every result set of every tab is a local table the moment it starts arriving
            for ev in &events {
                match ev {
                    Event::RunStarted { tab, .. } => {
                        // a notebook cell's run replaces that cell's tables only; a tab's run replaces its tables
                        let cell = self.state.tab_mut(*tab).and_then(|t| t.notebook.as_deref()).and_then(|nb| nb.running_cell());
                        match cell {
                            Some(c) => self.local.deregister_tab_prefix(&tab.to_string(), &format!("cell_{}", c + 1)),
                            None => self.local.deregister_tab(&tab.to_string()),
                        }
                    }
                    Event::ResultSetStarted { tab, rs, .. } => {
                        if let Some(t) = self.state.tab_mut(*tab) {
                            let title = match t.notebook.as_deref().and_then(|nb| nb.running_cell()) {
                                Some(c) => format!("cell_{}", c + 1),
                                None => t.title.clone(),
                            };
                            crate::localq::register_result(&self.local, *tab, &title, rs);
                        }
                    }
                    _ => {}
                }
            }
            let mut followups = Vec::new();
            for ev in events {
                followups.extend(self.state.apply_event(ev));
            }
            ops::handle_followups(&mut self.state, &cx, followups);
            ops::write_views(&mut self.state, &cx);
            crate::fabric::studio_tick(&mut self.state, &cx);
            if self.state.local_functions.is_empty() {
                self.state.local_functions = Arc::new(self.local.functions());
            }
            if self.local.generation() != self.state.local_generation {
                self.state.local_generation = self.local.generation();
                crate::localq::refresh_all_catalogs(&mut self.state, &cx);
            }
            // auth completions
            while let Ok(done) = self.auth_rx.try_recv() {
                if ops::on_test_result(&mut self.state, &done) {
                    continue;
                }
                ops::on_auth_done(&mut self.state, &cx, done);
            }
            while let Ok(done) = self.export_rx.try_recv() {
                ops::on_export_done(&mut self.state, &cx, done);
            }
            while let Ok(ev) = self.fabric_rx.try_recv() {
                crate::fabric::on_event(&mut self.state, &cx, ev);
            }
            // early start of the local Spark session at app start (Settings → Notebooks & Spark)
            if !self.spark_early_started && self.frames > 60 {
                self.spark_early_started = true;
                if self.settings.spark.early_start == "app_start" {
                    let _ = crate::kernel::start(&mut self.state.kernel, &self.settings, &self.paths, cx.host, None);
                }
            }
            // update check: once shortly after start-up (if enabled), or on request from Help
            let startup_due = !self.update_started && self.frames > 120 && self.settings.updates.check_on_startup;
            if startup_due || self.state.update_check_requested {
                let manual = self.state.update_check_requested;
                self.state.update_check_requested = false;
                self.update_started = true;
                crate::update::spawn_check(&self.session, self.update_tx.clone(), manual);
            }
            while let Ok(outcome) = self.update_rx.try_recv() {
                update_outcomes.push(outcome);
            }
            skip_request = self.state.skip_version_request.take();
            // hot exit
            if self.state.last_hot_exit_save.elapsed() > Duration::from_secs(5) {
                ops::snapshot_tabs(&mut self.state, &cx, false);
            }
            *crate::ui::editor::COMPLETION_OPTIONS.write().unwrap() = crate::ui::editor::completion_options(&self.settings.editor);
            if crate::ui::editor::REPORT_DIR.read().map(|d| d.is_none()).unwrap_or(false) {
                *crate::ui::editor::REPORT_DIR.write().unwrap() = Some(self.paths.data_dir.join("completion-reports"));
            }
            ops::completion_values(&mut self.state, &cx);
            crate::ui::fabric::STUDIO.store(self.settings.features.fabric_studio, std::sync::atomic::Ordering::Relaxed);
            crate::ui::plan::PLAN_FINDINGS.store(self.settings.features.plan_findings, std::sync::atomic::Ordering::Relaxed);
            crate::ui::plan::MINIMAP.store(self.settings.features.plan_minimap, std::sync::atomic::Ordering::Relaxed);
            if self.last_maintenance.elapsed() > Duration::from_secs(600) {
                ops::maintenance(&mut self.state, &cx);
                self.last_maintenance = Instant::now();
            }
            if self.snippets_checked.elapsed() > Duration::from_secs(3) {
                self.snippets_checked = Instant::now();
                let mtime = std::fs::metadata(self.paths.config_dir.join("snippets.toml")).and_then(|m| m.modified()).ok();
                if mtime != self.snippets_mtime {
                    let (snips, m) = ops::load_user_snippets(&self.paths);
                    tracing::info!(count = snips.len(), "user snippets reloaded");
                    *crate::ui::editor::USER_SNIPPETS.write().unwrap() = snips;
                    self.snippets_mtime = m;
                }
            }
        }
        self.flush_toasts(toasts.into_inner());
        for outcome in update_outcomes {
            use crate::update::UpdateOutcome::*;
            match outcome {
                Available { info, manual } => {
                    let skipped = self.settings.updates.skipped_version.as_deref() == Some(info.version.as_str());
                    if manual || !skipped {
                        self.state.dialog = crate::state::Dialog::UpdateAvailable { info };
                    }
                }
                UpToDate { manual: true } => {
                    self.toasts.success(format!("You're on the latest version ({}).", crate::update::CURRENT_VERSION)).closable(true);
                }
                Failed { error, manual: true } => {
                    self.toasts.warning(format!("Could not check for updates: {error}")).closable(true);
                }
                UpToDate { manual: false } | Failed { manual: false, .. } => {}
            }
        }
        if let Some(v) = skip_request {
            let mut s = self.settings.clone();
            s.updates.skipped_version = Some(v);
            self.apply_settings(ctx, s);
        }
        // a finished installer download: arm it for exit, and close now when asked to
        if let Some(d) = self.state.update_download.clone() {
            let finished = d.progress.lock().finished.clone();
            if let Some(Ok(path)) = finished {
                if self.state.pending_installer.as_ref() != Some(&path) {
                    self.state.pending_installer = Some(path.clone());
                    match d.when {
                        crate::update::InstallWhen::Now => self.state.close_for_update = true,
                        crate::update::InstallWhen::OnExit => {
                            self.toasts.success(format!("Cobalt {} is downloaded and verified; the installer starts when you close Cobalt.", d.version)).closable(true);
                        }
                    }
                }
            } else if let Some(Err(e)) = finished {
                if !self.state.dialog.is_open() {
                    self.toasts.warning(format!("The update download failed: {e}")).closable(true);
                    self.state.update_download = None;
                }
            }
        }
        if std::mem::take(&mut self.state.close_for_update) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        // follow the OS theme when set to System
        if self.settings.appearance.theme == ThemeChoice::System {
            let system_dark = ctx.system_theme().map(|t| t == egui::Theme::Dark).unwrap_or(true);
            if self.applied_theme != Some(system_dark) {
                self.theme = Theme::for_choice(ThemeChoice::System, system_dark);
                ctx.set_visuals(self.theme.visuals());
                self.applied_theme = Some(system_dark);
            }
        }
    }

    fn handle_settings_patches(&mut self, ctx: &egui::Context) {
        let patches = std::mem::take(&mut self.state.settings_patch);
        if patches.is_empty() {
            return;
        }
        let mut s = self.settings.clone();
        for p in patches {
            match p {
                SettingsPatch::LastExportDir(d) => s.export.last_dir = Some(d),
                SettingsPatch::LastExportFormat(f) => s.export.last_format = Some(f),
                SettingsPatch::Theme(t) => s.appearance.theme = t,
                SettingsPatch::UiScale(z) => s.appearance.ui_scale = z,
                SettingsPatch::ShowWelcome(v) => s.appearance.show_welcome = v,
                SettingsPatch::SparkEngine(e) => s.spark.engine = e,
                SettingsPatch::NewTabKind(k) => s.appearance.new_tab_kind = k,
                SettingsPatch::SuggestFonts(v) => s.fonts.suggest_downloads = v,
                SettingsPatch::UiFont(v) => s.fonts.ui_font = v,
                SettingsPatch::MonoFont(v) => s.fonts.mono_font = v,
                SettingsPatch::AddPythonPackages(specs) => {
                    for spec in specs {
                        let name = cobalt_runtime::libraries::python_dist_name(&spec);
                        if !s.spark.python_packages.iter().any(|x| cobalt_runtime::libraries::python_dist_name(x) == name) {
                            s.spark.python_packages.push(spec);
                        }
                    }
                }
            }
        }
        self.apply_settings(ctx, s);
        if std::mem::take(&mut self.state.install_libraries_requested) {
            if let Some(err) = crate::runtime::action(&mut self.state.runtime, &self.settings, &self.paths, &self.host, crate::runtime::RuntimeAction::InstallLibraries) {
                self.toasts.warning(err);
            }
        }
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
        for p in &self.state.simulated_hover {
            raw_input.hovered_files.push(egui::HoveredFile { path: Some(p.clone()), mime: String::new() });
        }
        // the frame a chart capture asked for: crop the plot's rect and hand it on
        if self.state.pending_capture.as_ref().map(|p| p.requested).unwrap_or(false) {
            let captured: Option<std::sync::Arc<egui::ColorImage>> = ctx.data_mut(|d| d.remove_temp(egui::Id::unique("cobalt::capture-image")));
            if let Some(image) = captured {
                if let Some(pc) = self.state.pending_capture.take() {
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
                                    let stored = self.state.tabs.iter_mut().find(|t| t.id == pc.tab).and_then(|t| t.notebook.as_deref_mut()).and_then(|nb| {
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
                            let title = self.state.tabs.iter().find(|t| t.id == pc.tab).map(|t| t.title.clone()).unwrap_or_else(|| "chart".into());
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
        if !self.state.dialog.is_open() && !self.state.palette_open {
            // a text editor had the keyboard last frame: its own keys (Ctrl+Alt+Up/Down…) are not commands
            let editor_focused = ctx.data(|d| d.get_temp::<u64>(crate::ui::editor::widget::editor_focus_frame_id())).map(|f| f + 1 >= ctx.cumulative_frame_nr()).unwrap_or(false);
            cmds = self.keymap.consume_scoped(&ctx, editor_focused);
            // query shortcuts (Alt+F1 = sp_help …): only while the editor or nothing has the keyboard
            for q in &self.settings.execution.query_shortcuts {
                if let Some(sc) = crate::commands::parse_shortcut(&q.keys) {
                    if ctx.input_mut(|i| crate::commands::consume_exact(i, &sc)) {
                        query_shortcut = Some(q.sql.clone());
                    }
                }
            }
        } else if self.state.palette_open {
            // allow toggling the palette off
            if ctx.input_mut(|i| i.consume_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::P))) {
                self.state.palette_open = false;
            }
        }
        // Ctrl+C on a focused grid
        if !self.state.dialog.is_open() && !self.state.palette_open {
            let copy_event = ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy)));
            if copy_event && ctx.memory(|m| m.focused()).is_none() {
                let grid_focused = self.state.active().and_then(|t| t.run.as_ref()).map(|r| r.result_sets.iter().any(|s| s.grid.focused)).unwrap_or(false);
                if grid_focused {
                    cmds.push(crate::commands::Command::CopySelection);
                }
            }
        }

        let toasts = RefCell::new(Vec::new());
        {
            let theme = self.theme.clone();
            let keymap = &self.keymap;
            let cx = Ctx {
                session: &self.session,
                store: &self.store,
                resolver: &self.resolver,
                secrets: &self.secrets,
                settings: &self.settings,
                paths: &self.paths,
                auth_tx: &self.auth_tx,
                export_tx: &self.export_tx,
                fabric_tx: &self.fabric_tx,
                host: &self.host,
                toasts: &toasts,
                local: &self.local,
            };
            let mut f = Frame { state: &mut self.state, cx: &cx, theme: &theme, keymap, egui: &ctx };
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
        if self.state.settings_open {
            if self.state.settings_draft.is_none() {
                self.state.settings_draft = Some(self.settings.clone());
                if self.state.runtime.status.is_none() {
                    crate::runtime::refresh_status(&mut self.state.runtime, &self.settings, &self.paths, &self.host);
                }
            }
            let info = format!("Settings: {}\nData: {}\nSpill: {}\nSpark runtime: {}", self.paths.settings_file().display(), self.paths.db_file().display(), self.paths.spill_dir().display(), crate::runtime::dirs(&self.settings, &self.paths).root.display());
            let mut draft = self.state.settings_draft.take().unwrap();
            let theme = self.theme.clone();
            let scroll_to = self.state.settings_scroll_to.take();
            let fonts_dir = crate::fonts::fonts_dir(&self.paths);
            match crate::ui::settings::show(&ctx, &mut draft, &theme, &info, &mut self.state.runtime, &mut self.state.fonts, &fonts_dir, scroll_to) {
                Some(crate::ui::settings::SettingsAction::Apply(s)) => {
                    self.apply_settings(&ctx, s);
                    self.state.settings_open = false;
                    self.state.settings_draft = None;
                }
                Some(crate::ui::settings::SettingsAction::Close) => {
                    self.state.settings_open = false;
                    self.state.settings_draft = None;
                }
                Some(crate::ui::settings::SettingsAction::Runtime(a, s)) => {
                    self.apply_settings(&ctx, s);
                    if let Some(err) = crate::runtime::action(&mut self.state.runtime, &self.settings, &self.paths, &self.host, a) {
                        self.toasts.warning(err);
                    }
                    self.state.settings_draft = Some(draft);
                }
                Some(crate::ui::settings::SettingsAction::RuntimeStatusFor(s)) => {
                    crate::runtime::refresh_status(&mut self.state.runtime, &s, &self.paths, &self.host);
                    self.state.settings_draft = Some(draft);
                }
                None => self.state.settings_draft = Some(draft),
            }
        }
        self.handle_settings_patches(&ctx);
        // a chart image capture: ask for the frame once; raw_input_hook gets the pixels next frame
        if let Some(pc) = self.state.pending_capture.as_mut() {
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
        let live = self.state.tabs.iter().any(|t| t.is_running() || matches!(t.conn, crate::state::ConnState::Connecting)) || self.state.kernel.state.is_starting() || self.state.kernel.busy.is_some();
        if live {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        let toasts = RefCell::new(Vec::new());
        let cx = make_ctx!(self, &toasts);
        ops::snapshot_tabs(&mut self.state, &cx, true);
        self.session.send(crate::session::Command::Shutdown);
        // "Install when I close Cobalt" / "Download and install": the verified installer starts now
        if let Some(p) = self.state.pending_installer.take() {
            if let Err(e) = crate::update::launch_installer(&p) {
                tracing::warn!("could not start the installer {}: {e}", p.display());
            }
        }
    }
}

/// Channel handles for the agent, which builds its own `Ctx` outside the frame loop.
#[cfg(feature = "agent")]
impl CobaltApp {
    pub(crate) fn auth_tx_ref(&self) -> Sender<AuthDone> {
        self.auth_tx.clone()
    }
    pub(crate) fn export_tx_ref(&self) -> Sender<ExportDone> {
        self.export_tx.clone()
    }
    pub(crate) fn fabric_tx_ref(&self) -> Sender<crate::fabric::FabricEvent> {
        self.fabric_tx.clone()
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
