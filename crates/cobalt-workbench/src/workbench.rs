//! [`Workbench`]: the services (store, sessions, credentials, the local engine), the settings,
//! and the app state, plus the per-frame pump every front end calls: drain session events, apply
//! auth / export / Fabric completions, housekeeping, the update check.
//!
//! A front end owns one, calls [`Workbench::tick`] before drawing, draws from `state`, and passes
//! a [`Ctx`] (from [`Workbench::split`]) to `ops::*` for anything the user does.

use crate::host::Host;
use crate::ops::{self, AuthDone, Ctx, ExportDone};
use crate::session::protocol::Event;
use crate::session::SessionManager;
use crate::state::{AppState, SettingsPatch, ToastKind};
use cobalt_auth::{CredentialResolver, SecretStore};
use cobalt_core::Settings;
use cobalt_results::{CellFormatter, MemoryBudget};
use cobalt_store::{AppPaths, Store};
use crossbeam_channel::{Receiver, Sender};
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Toasts raised while handling something; the front end shows them.
pub type Toasts = RefCell<Vec<(ToastKind, String)>>;

pub struct Workbench {
    pub state: AppState,
    /// The front end's handle (repaint, clipboard).
    pub host: Host,
    pub session: SessionManager,
    /// The local query engine (DataFusion) over result sets and files.
    pub local: Arc<cobalt_local::Engine>,
    pub store: Arc<Store>,
    pub resolver: Arc<CredentialResolver>,
    pub secrets: Arc<dyn SecretStore>,
    pub settings: Settings,
    pub paths: AppPaths,
    pub budget: Arc<MemoryBudget>,
    pub auth_tx: Sender<AuthDone>,
    auth_rx: Receiver<AuthDone>,
    pub export_tx: Sender<ExportDone>,
    export_rx: Receiver<ExportDone>,
    pub fabric_tx: Sender<crate::fabric::FabricEvent>,
    fabric_rx: Receiver<crate::fabric::FabricEvent>,
    update_tx: Sender<crate::update::UpdateOutcome>,
    update_rx: Receiver<crate::update::UpdateOutcome>,
    update_started: bool,
    spark_early_started: bool,
    last_maintenance: Instant,
    /// `snippets.toml` is polled for changes every few seconds.
    snippets_checked: Instant,
    snippets_mtime: Option<std::time::SystemTime>,
    /// Ticks so far (start-up work waits a few).
    pub frames: u64,
    /// Command-line request, applied on the first tick.
    pub launch: Option<ops::LaunchArgs>,
    /// Command lines handed over by later launches (one Cobalt per user).
    pub instance: Option<crate::instance::Receiver>,
    /// Coding agents that query through Cobalt.
    pub agents: crate::agents::Agents,
}

/// What changed when settings were applied, for the front end to follow (fonts, theme, zoom).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SettingsChange {
    pub theme: bool,
    pub fonts: bool,
    pub scale: bool,
}

/// What a tick asks of the front end.
#[derive(Debug, Default)]
pub struct Tick {
    pub toasts: Vec<(ToastKind, String)>,
    /// A later launch handed its command line over: bring the window forward.
    pub raise_window: bool,
    /// Close the window (an update is ready to install now).
    pub close: bool,
    /// Settings were applied during the tick.
    pub settings: Option<SettingsChange>,
    /// A font pack was installed or removed: the front end reloads its fonts.
    pub fonts_reload: bool,
}

impl Workbench {
    /// Open the store, start the session runtime and the local engine, load the connection
    /// library and restore the last session's tabs. Returns start-up toasts.
    pub fn start(host: Host) -> (Self, Vec<(ToastKind, String)>) {
        let paths = AppPaths::new().expect("app directories");
        let _ = paths.ensure_dirs();
        crate::font_packs::set_host(host.clone());
        crate::font_packs::set_installed(crate::font_packs::installed_bits(&crate::font_packs::fonts_dir(&paths)));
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
        let wake = host.clone();
        let repaint: Arc<dyn Fn() + Send + Sync> = Arc::new(move || wake.request_repaint());
        let driver: Arc<dyn cobalt_driver::Driver> = Arc::new(cobalt_driver::MultiDriver { tds: Arc::new(cobalt_driver::mssql::MssqlDriver::new()), sqlite: Arc::new(cobalt_driver::sqlite::SqliteDriver), duckdb: Arc::new(cobalt_driver::duckdb::DuckDbDriver { root: paths.local_data_dir.clone() }), postgres: Arc::new(cobalt_driver::postgres::PostgresDriver), kusto: Arc::new(cobalt_driver::kusto::KustoDriver), bacpac: Arc::new(cobalt_local::bacpac::BacpacDriver::new(settings.advanced.memory_budget_bytes as usize, paths.spill_dir().join("bacpac")).expect("bacpac engine")), secrets: { let secrets = secrets.clone(); Arc::new(move |r| secrets.get(r).ok().flatten()) } });
        let session = SessionManager::start(driver, budget.clone(), paths.spill_dir(), repaint, ops::cred_refresher(resolver.clone()));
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
        let agents = crate::agents::Agents::start(&session.handle(), cobalt_mcp::pipe::address(&paths.data_dir), session.driver(), resolver.clone(), secrets.clone(), store.clone(), host.clone());
        let (auth_tx, auth_rx) = crossbeam_channel::unbounded();
        let (export_tx, export_rx) = crossbeam_channel::unbounded();
        let (update_tx, update_rx) = crossbeam_channel::unbounded();
        let (fabric_tx, fabric_rx) = crossbeam_channel::unbounded();
        let mut state = AppState::new();
        state.formatter = CellFormatter::from_settings(&settings.results);
        let mut wb = Self {
            state,
            host,
            session,
            local,
            store,
            resolver,
            secrets,
            settings,
            paths,
            budget,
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
            frames: 0,
            launch: ops::LaunchArgs::parse(std::env::args().skip(1)),
            instance: None,
            agents,
        };
        if let Ok(Some((root, _))) = wb.store.fabric_cache_get(ops::FILES_ROOT_KEY) {
            if !root.is_empty() {
                wb.state.files.root = Some(PathBuf::from(root));
            }
        }
        {
            let (snips, mtime) = ops::load_user_snippets(&wb.paths);
            tracing::info!(count = snips.len(), "user snippets loaded");
            *crate::editor_text::USER_SNIPPETS.write().unwrap() = snips;
            wb.snippets_mtime = mtime;
        }
        *crate::editor_text::REPORT_DIR.write().unwrap() = Some(wb.paths.data_dir.join("completion-reports"));
        let toasts = Toasts::default();
        {
            let (state, cx) = wb.split(&toasts);
            ops::load_library(state, &cx);
            ops::ensure_scratch_profile(state, &cx);
            ops::restore_tabs(state, &cx);
            crate::tabular_root::ensure_loaded(state, &cx);
            ops::maintenance(state, &cx);
        }
        if wb.state.tabs.is_empty() {
            wb.state.new_tab();
        }
        (wb, toasts.into_inner())
    }

    /// The state, and a `Ctx` over everything else, borrowed at once.
    pub fn split<'a>(&'a mut self, toasts: &'a Toasts) -> (&'a mut AppState, Ctx<'a>) {
        let Workbench { state, session, store, resolver, secrets, settings, paths, auth_tx, export_tx, fabric_tx, host, local, .. } = self;
        (state, Ctx { session, store, resolver, secrets, settings, paths, auth_tx, export_tx, fabric_tx, host, toasts, local })
    }

    /// Run `f` with the state and a `Ctx`; returns its result and the toasts it raised.
    pub fn with_cx<R>(&mut self, f: impl FnOnce(&mut AppState, &Ctx) -> R) -> (R, Vec<(ToastKind, String)>) {
        let toasts = Toasts::default();
        let r = {
            let (state, cx) = self.split(&toasts);
            f(state, &cx)
        };
        (r, toasts.into_inner())
    }

    /// One frame of logic: the command line, handed-over launches, dropped files, session events,
    /// completions, the update check, hot exit, housekeeping.
    pub fn tick(&mut self, dropped: &[PathBuf]) -> Tick {
        self.frames += 1;
        {
            let library = &self.state.library;
            self.agents.sync(&self.settings, library.profiles.iter().map(|p| (p, library.servers.get(&p.id).and_then(|s| s.creds.as_ref()))));
        }
        let mut out = Tick::default();
        let toasts = Toasts::default();
        let mut update_outcomes: Vec<crate::update::UpdateOutcome> = Vec::new();
        let skip_request: Option<String>;
        {
            let frames = self.frames;
            let launch = self.launch.take();
            let handed: Vec<Vec<String>> = self.instance.as_ref().map(|r| std::iter::from_fn(|| r.rx.try_recv().ok()).collect()).unwrap_or_default();
            let events = self.session.drain();
            let local = Arc::clone(&self.local);
            let Workbench { state, session, store, resolver, secrets, settings, paths, auth_tx, export_tx, fabric_tx, host, local: local_ref, auth_rx, export_rx, fabric_rx, update_tx, update_rx, update_started, spark_early_started, last_maintenance, snippets_checked, snippets_mtime, agents, .. } = self;
            let cx = Ctx { session, store, resolver, secrets, settings, paths, auth_tx, export_tx, fabric_tx, host, toasts: &toasts, local: local_ref };
            // command-line launch (files to open, -S server -d database), once the UI exists
            if let Some(launch) = launch {
                ops::apply_launch(state, &cx, launch);
            }
            // a later launch handed its command line over: open its files here, come forward
            for args in handed {
                if let Some(launch) = ops::LaunchArgs::parse(args.into_iter()) {
                    ops::apply_launch(state, &cx, launch);
                }
                out.raise_window = true;
            }
            if !dropped.is_empty() {
                crate::drop::drop_files(state, &cx, dropped);
            }
            // Spark runtime jobs (Settings → Spark runtime) and the Spark kernel
            crate::runtime::poll(&mut state.runtime, cx.settings, cx.paths, cx.host);
            crate::notebook::poll_kernel(state, &cx);
            crate::dashboard::tick(state, &cx);
            let fmt = state.formatter.clone();
            crate::exploreq::tick(state, &cx, &fmt);
            // every result set of every tab is a local table the moment it starts arriving
            for ev in &events {
                match ev {
                    Event::RunStarted { tab, .. } => {
                        // a notebook cell's run replaces that cell's tables only; a tab's run replaces its tables
                        let cell = state.tab_mut(*tab).and_then(|t| t.notebook.as_deref()).and_then(|nb| nb.running_cell());
                        match cell {
                            Some(c) => local.deregister_tab_prefix(&tab.to_string(), &format!("cell_{}", c + 1)),
                            None => local.deregister_tab(&tab.to_string()),
                        }
                    }
                    Event::ResultSetStarted { tab, rs, .. } => {
                        if let Some(t) = state.tab_mut(*tab) {
                            let title = match t.notebook.as_deref().and_then(|nb| nb.running_cell()) {
                                Some(c) => format!("cell_{}", c + 1),
                                None => t.title.clone(),
                            };
                            crate::localq::register_result(&local, *tab, &title, rs);
                        }
                    }
                    _ => {}
                }
            }
            let mut followups = Vec::new();
            for ev in events {
                followups.extend(state.apply_event(ev));
            }
            ops::handle_followups(state, &cx, followups);
            ops::write_views(state, &cx);
            agents.follow_proposals(state, &cx);
            crate::fabric::studio_tick(state, &cx);
            if state.local_functions.is_empty() {
                state.local_functions = Arc::new(local.functions());
            }
            if local.generation() != state.local_generation {
                state.local_generation = local.generation();
                crate::localq::refresh_all_catalogs(state, &cx);
            }
            crate::plan::PLAN_FINDINGS.store(cx.settings.features.plan_findings, std::sync::atomic::Ordering::Relaxed);
            *crate::editor_text::COMPLETION_OPTIONS.write().unwrap() = crate::editor_text::completion_options(&cx.settings.editor);
            ops::completion_values(state, &cx);
            // early start of the local Spark session at app start (Settings → Notebooks & Spark)
            if !*spark_early_started && frames > 60 {
                *spark_early_started = true;
                if cx.settings.spark.early_start == "app_start" {
                    let _ = crate::kernel::start(&mut state.kernel, cx.settings, cx.paths, cx.host, None);
                }
            }
            // update check: once shortly after start-up (if enabled), or on request from Help
            let startup_due = !*update_started && frames > 120 && cx.settings.updates.check_on_startup;
            if startup_due || state.update_check_requested {
                let manual = state.update_check_requested;
                state.update_check_requested = false;
                *update_started = true;
                crate::update::spawn_check(cx.session, update_tx.clone(), manual);
            }
            while let Ok(outcome) = update_rx.try_recv() {
                update_outcomes.push(outcome);
            }
            // auth completions
            while let Ok(mut done) = auth_rx.try_recv() {
                if let Some(key) = done.host_key.take() {
                    ops::on_host_key(state, &cx, done, key);
                    continue;
                }
                if ops::on_test_result(state, &cx, &done) {
                    continue;
                }
                ops::on_auth_done(state, &cx, done);
            }
            while let Ok(done) = export_rx.try_recv() {
                ops::on_export_done(state, &cx, done);
            }
            while let Ok(ev) = fabric_rx.try_recv() {
                crate::fabric::on_event(state, &cx, ev);
            }
            skip_request = state.skip_version_request.take();
            // hot exit
            if state.last_hot_exit_save.elapsed() > Duration::from_secs(5) {
                ops::snapshot_tabs(state, &cx, false);
            }
            if last_maintenance.elapsed() > Duration::from_secs(600) {
                ops::maintenance(state, &cx);
                *last_maintenance = Instant::now();
            }
            if snippets_checked.elapsed() > Duration::from_secs(3) {
                *snippets_checked = Instant::now();
                let mtime = std::fs::metadata(cx.paths.config_dir.join("snippets.toml")).and_then(|m| m.modified()).ok();
                if mtime != *snippets_mtime {
                    let (snips, m) = ops::load_user_snippets(cx.paths);
                    tracing::info!(count = snips.len(), "user snippets reloaded");
                    *crate::editor_text::USER_SNIPPETS.write().unwrap() = snips;
                    *snippets_mtime = m;
                }
            }
        }
        out.toasts = toasts.into_inner();
        for outcome in update_outcomes {
            use crate::update::UpdateOutcome::*;
            match outcome {
                Available { info, manual } => {
                    let skipped = self.settings.updates.skipped_version.as_deref() == Some(info.version.as_str());
                    if manual || !skipped {
                        self.state.dialog = crate::state::Dialog::UpdateAvailable { info };
                    }
                }
                UpToDate { manual: true } => out.toasts.push((ToastKind::Success, format!("You're on the latest version ({}).", crate::update::CURRENT_VERSION))),
                Failed { error, manual: true } => out.toasts.push((ToastKind::Warning, format!("Could not check for updates: {error}"))),
                UpToDate { manual: false } | Failed { manual: false, .. } => {}
            }
        }
        if let Some(v) = skip_request {
            let mut s = self.settings.clone();
            s.updates.skipped_version = Some(v);
            out.settings = Some(self.apply_settings(s));
        }
        // a finished installer download: arm it for exit, and close now when asked to
        if let Some(d) = self.state.update_download.clone() {
            let finished = d.progress.lock().finished.clone();
            if let Some(Ok(path)) = finished {
                if self.state.pending_installer.as_ref() != Some(&path) {
                    self.state.pending_installer = Some(path.clone());
                    match d.when {
                        crate::update::InstallWhen::Now => self.state.close_for_update = true,
                        crate::update::InstallWhen::OnExit => out.toasts.push((ToastKind::Success, format!("Cobalt {} is downloaded and verified; the installer starts when you close Cobalt.", d.version))),
                    }
                }
            } else if let Some(Err(e)) = finished {
                if !self.state.dialog.is_open() {
                    out.toasts.push((ToastKind::Warning, format!("The update download failed: {e}")));
                    self.state.update_download = None;
                }
            }
        }
        out.close = std::mem::take(&mut self.state.close_for_update);
        self.font_manager_tick(&mut out);
        out
    }

    /// The font manager's housekeeping: pending downloads / removals / registry fetches, finished
    /// downloads (the front end reloads its fonts), and the suggestion when a script has no font
    /// on this computer.
    fn font_manager_tick(&mut self, out: &mut Tick) {
        use crate::font_packs as fp;
        use crate::state::{FontAction, FontSuggest};
        let dir = fp::fonts_dir(&self.paths);
        let actions = std::mem::take(&mut self.state.fonts.actions);
        for a in actions {
            match a {
                FontAction::Download(id) => {
                    if self.state.fonts.downloads.contains_key(&id) {
                        continue;
                    }
                    if let Some(e) = fp::registry().entries.into_iter().find(|e| e.id == id) {
                        let progress = Arc::new(parking_lot::Mutex::new(crate::update::DownloadProgress::default()));
                        self.state.fonts.downloads.insert(id, Arc::clone(&progress));
                        fp::download(&self.session, self.host.clone(), e, dir.clone(), progress);
                    }
                }
                FontAction::Remove(id) => {
                    if let Some(e) = fp::registry().entries.iter().find(|e| e.id == id) {
                        match fp::remove(e, &dir) {
                            Ok(()) => {
                                out.toasts.push((ToastKind::Info, format!("{} removed", e.name)));
                                let mut s = self.settings.clone();
                                if s.fonts.ui_font == id {
                                    s.fonts.ui_font.clear();
                                }
                                if s.fonts.mono_font == id {
                                    s.fonts.mono_font.clear();
                                }
                                if s != self.settings {
                                    let change = self.apply_settings(s);
                                    let prev = out.settings.unwrap_or_default();
                                    out.settings = Some(SettingsChange { theme: prev.theme || change.theme, fonts: prev.fonts || change.fonts, scale: prev.scale || change.scale });
                                }
                                out.fonts_reload = true;
                            }
                            Err(err) => out.toasts.push((ToastKind::Error, err)),
                        }
                    }
                }
                FontAction::Refresh => {
                    let done = Arc::new(parking_lot::Mutex::new(None));
                    self.state.fonts.registry_fetch = Some(Arc::clone(&done));
                    self.state.fonts.registry_note = Some("Fetching the list…".into());
                    fp::fetch_registry(&self.session, self.host.clone(), done);
                }
            }
        }
        let finished: Vec<(String, Result<PathBuf, String>)> = self.state.fonts.downloads.iter().filter_map(|(id, p)| p.lock().finished.clone().map(|r| (id.clone(), r))).collect();
        for (id, r) in finished {
            self.state.fonts.downloads.remove(&id);
            let name = fp::registry().entries.iter().find(|e| e.id == id).map(|e| e.name.clone()).unwrap_or(id.clone());
            match r {
                Ok(_) => {
                    out.fonts_reload = true;
                    out.toasts.push((ToastKind::Success, format!("{name} installed; text in its scripts now draws")));
                    if self.state.fonts.suggest.as_ref().map(|s| s.entry_id == id).unwrap_or(false) {
                        self.state.fonts.suggest = None;
                    }
                }
                Err(e) => out.toasts.push((ToastKind::Error, format!("{name}: {e}"))),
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
        if out.fonts_reload {
            fp::set_installed(fp::installed_bits(&dir));
        }
        for p in fp::take_missing() {
            if !self.settings.fonts.suggest_downloads {
                continue;
            }
            let reg = fp::registry();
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
    }

    /// Keep the last toasts for diagnostics (the agent's `state`) and the log. The front end calls
    /// this with every toast it shows, a tick's included.
    pub fn note_toasts(&mut self, list: &[(ToastKind, String)]) {
        for (k, m) in list {
            tracing::info!(target: "cobalt::toast", "{k:?}: {m}");
            self.state.recent_toasts.push_back(format!("{k:?}: {m}"));
            if self.state.recent_toasts.len() > 20 {
                self.state.recent_toasts.pop_front();
            }
        }
    }

    /// Save new settings and apply the parts the workbench owns; the front end follows the rest.
    pub fn apply_settings(&mut self, new: Settings) -> SettingsChange {
        let change = SettingsChange {
            theme: new.appearance.theme != self.settings.appearance.theme,
            fonts: new.fonts != self.settings.fonts,
            scale: (new.appearance.ui_scale - self.settings.appearance.ui_scale).abs() > 0.001,
        };
        self.settings = new;
        let _ = cobalt_store::save_settings(&self.paths.settings_file(), &self.settings);
        self.state.formatter = CellFormatter::from_settings(&self.settings.results);
        self.budget.set_limit(self.settings.advanced.memory_budget_bytes as usize);
        self.local.set_memory(self.settings.advanced.memory_budget_bytes as usize);
        self.resolver.set_config(cobalt_auth::entra::EntraConfig::from_settings(&self.settings.connections));
        change
    }

    /// Settings changes the panels asked for this frame (theme toggle, last export folder…).
    pub fn apply_settings_patches(&mut self) -> (Option<SettingsChange>, Vec<(ToastKind, String)>) {
        let patches = std::mem::take(&mut self.state.settings_patch);
        if patches.is_empty() {
            return (None, Vec::new());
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
        let change = self.apply_settings(s);
        let mut toasts = Vec::new();
        if std::mem::take(&mut self.state.install_libraries_requested) {
            if let Some(err) = crate::runtime::action(&mut self.state.runtime, &self.settings, &self.paths, &self.host, crate::runtime::RuntimeAction::InstallLibraries) {
                toasts.push((ToastKind::Warning, err));
            }
        }
        (Some(change), toasts)
    }

    /// Anything live that needs frames (a run, a connect, the Spark session starting).
    pub fn is_live(&self) -> bool {
        self.state.tabs.iter().any(|t| t.is_running() || matches!(t.conn, crate::state::ConnState::Connecting)) || self.state.kernel.state.is_starting() || self.state.kernel.busy.is_some()
    }

    /// The window is closing: save the tabs, stop the sessions, start a pending installer.
    pub fn shutdown(&mut self) {
        let _ = self.with_cx(|state, cx| ops::snapshot_tabs(state, cx, true));
        self.session.send(crate::session::Command::Shutdown);
        // "Install when I close Cobalt" / "Download and install": the verified installer starts now
        if let Some(p) = self.state.pending_installer.take() {
            if let Err(e) = crate::update::launch_installer(&p) {
                tracing::warn!("could not start the installer {}: {e}", p.display());
            }
        }
    }
}
