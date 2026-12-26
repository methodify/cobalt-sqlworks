//! Bacpacs: export a database with its rows to one, and import one as a database.
//!
//! Either takes from seconds to hours, so it runs on a connection of its own, and its dialog can be
//! hidden: the job stays in `AppState::bacpac` until its result has been seen. There is one job at
//! a time. The work is the driver's (`Connection::export_bacpac`, `Connection::import_bacpac`).

use crate::fabric::FabricEvent;
use crate::ops::{self, Ctx};
use crate::session::{actor::run_simple, CredRefresher};
use crate::state::*;
use cobalt_bacpac::Bacpac;
use cobalt_core::{quote_ident, ConnectionProfile, ConnectionRole, EngineKind, ProfileId, ResolvedCredentials};
use cobalt_driver::bacpac::{Exported, Imported, Progress};
use cobalt_driver::{CancelHandle, Connection, Driver, DriverError};
use parking_lot::Mutex;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const EXT: &str = "bacpac";

/// What a new database can be on Azure SQL, where it has a price. The first is what a new one gets
/// if nobody chooses.
pub const TIERS: [(&str, &str); 6] = [
    ("S0", "Standard S0"),
    ("S3", "Standard S3 (columnstore needs S3 or more)"),
    ("GP_S_Gen5_2", "General Purpose, serverless, 2 vCores"),
    ("GP_Gen5_2", "General Purpose, 2 vCores"),
    ("HS_Gen5_2", "Hyperscale, 2 vCores"),
    ("P1", "Premium P1 (memory-optimized tables need Premium)"),
];

pub struct Job {
    id: u64,
    pub import: bool,
    pub profile: ProfileId,
    /// Of an import, what the person types until it starts.
    pub database: String,
    pub path: PathBuf,
    /// An import's file, once it is read.
    pub file: Option<Arc<Bacpac>>,
    /// On Azure SQL.
    pub tier: Option<&'static str>,
    /// The database is there already, or has to be (Fabric).
    pub engine: EngineKind,
    /// The connection asks before it writes.
    pub guarded: bool,
    pub phase: Phase,
    live: Arc<Mutex<Live>>,
    started: Instant,
    /// Of the finished job.
    pub took: Duration,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    /// An import's file is being read.
    Reading,
    /// An import waits for its name.
    Ask,
    Running,
    Stopping,
    Exported(Exported),
    Imported(Imported),
    Failed(String),
}

/// What the task and the window share.
#[derive(Default)]
struct Live {
    progress: Progress,
    cancel: Option<CancelHandle>,
    stop: bool,
}

pub enum BacpacEvent {
    Opened { id: u64, result: Result<Arc<Bacpac>, String> },
    /// `None`: stopped.
    Exported { id: u64, result: Result<Option<Exported>, String> },
    Imported { id: u64, result: Result<Option<Imported>, String> },
}

impl Job {
    pub fn running(&self) -> bool {
        matches!(self.phase, Phase::Running | Phase::Stopping)
    }

    pub fn file_name(&self) -> String {
        self.path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default()
    }

    /// What it is doing, and how much of that is done where somebody knows.
    pub fn progress(&self) -> (String, Option<f32>) {
        let p = self.live.lock().progress.clone();
        if self.phase == Phase::Stopping {
            return ("Stopping".into(), None);
        }
        if p.of == 0 {
            return (if p.doing.is_empty() { "Connecting".into() } else { p.doing.to_string() }, None);
        }
        let of = if p.doing == "Importing rows" { format!("{} of {}", fmt_bytes(p.done), fmt_bytes(p.of)) } else { format!("{} of {}", fmt_count(p.done), fmt_count(p.of)) };
        (format!("{}: {of}", p.doing), Some((p.done as f32 / p.of as f32).min(1.)))
    }

    /// The table or step it is at.
    pub fn at(&self) -> String {
        self.live.lock().progress.at.clone()
    }

    pub fn elapsed(&self) -> Duration {
        if self.running() { self.started.elapsed() } else { self.took }
    }

    /// For the status bar.
    pub fn label(&self) -> String {
        let what = if self.import { "Import" } else { "Export" };
        match &self.phase {
            Phase::Reading | Phase::Ask => format!("{what} of {}", self.file_name()),
            Phase::Running | Phase::Stopping => match self.progress() {
                (_, Some(f)) => format!("{what} of {}: {:.0}%", self.database, f * 100.),
                (text, None) => format!("{what} of {}: {}", self.database, text.to_lowercase()),
            },
            Phase::Exported(_) | Phase::Imported(_) => format!("{what} of {}: done", self.database),
            Phase::Failed(_) => format!("{what} of {}: failed", self.database),
        }
    }
}

/// May this happen, on this connection? Says why not.
fn ready(state: &mut AppState, cx: &Ctx, profile: ProfileId) -> Option<EngineKind> {
    if !cx.settings.features.bacpac_transfer {
        cx.toast(ToastKind::Info, "Bacpac export and import are turned off (Settings › Advanced › Features).");
        return None;
    }
    if let Some(j) = &state.bacpac {
        if j.running() {
            cx.toast(ToastKind::Info, "Cobalt does one bacpac at a time. Wait for this one, or stop it.");
            state.dialog = Dialog::Bacpac;
            return None;
        }
    }
    let node = state.library.server(profile);
    let why = match &node.engine {
        _ if node.creds.is_none() => "Connect to the server first.",
        Some(e) if !crate::dacpac::supports(e) => "A bacpac needs SQL Server, Azure SQL, or SQL database in Fabric.",
        Some(e) => return Some(e.kind),
        None => "Connect to the server first.",
    };
    cx.toast(ToastKind::Info, why);
    None
}

fn job(import: bool, profile: ProfileId, database: String, path: PathBuf, engine: EngineKind, state: &AppState) -> Job {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    Job {
        id: NEXT.fetch_add(1, Ordering::Relaxed),
        import,
        profile,
        database,
        path,
        file: None,
        tier: (engine == EngineKind::AzureSqlDb).then_some(TIERS[0].0),
        engine,
        guarded: state.library.profile(profile).is_some_and(|p| p.read_only_guard),
        phase: if import { Phase::Reading } else { Phase::Running },
        live: Default::default(),
        started: Instant::now(),
        took: Duration::ZERO,
    }
}

/// Export `database` to `to`, or ask where.
pub fn export(state: &mut AppState, cx: &Ctx, profile: ProfileId, database: &str, to: Option<PathBuf>) {
    let Some(engine) = ready(state, cx, profile) else { return };
    let Some(path) = to.or_else(|| rfd::FileDialog::new().add_filter("Bacpac", &[EXT]).set_file_name(format!("{}.{EXT}", crate::dashboard::sanitize(database))).save_file()) else { return };
    let j = job(false, profile, database.into(), path.clone(), engine, state);
    let Some(link) = Link::new(state, cx, &j) else { return };
    let (id, database) = (j.id, database.to_string());
    state.bacpac = Some(Box::new(j));
    state.dialog = Dialog::Bacpac;
    link.spawn(cx, move |link| async move {
        let result = async {
            let mut c = link.open(&database).await?;
            let r = c.export_bacpac(&path, crate::update::CURRENT_VERSION, &mut |p| link.tell(p)).await;
            let _ = c.close().await;
            r
        };
        BacpacEvent::Exported { id, result: answer(result.await) }
    });
}

/// Import `file`, or ask which. `database`: the name to begin with.
pub fn import(state: &mut AppState, cx: &Ctx, profile: ProfileId, database: Option<&str>, file: Option<PathBuf>) {
    let Some(engine) = ready(state, cx, profile) else { return };
    let Some(path) = file.or_else(|| rfd::FileDialog::new().add_filter("Bacpac", &[EXT]).pick_file()) else { return };
    let own = state.library.profile(profile).and_then(|p| p.database.clone());
    let name = match database {
        Some(d) => d.to_string(),
        None if engine == EngineKind::FabricSqlDb => own.unwrap_or_default(),
        None => path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
    };
    let j = job(true, profile, name, path.clone(), engine, state);
    let id = j.id;
    state.bacpac = Some(Box::new(j));
    state.dialog = Dialog::Bacpac;
    let (tx, host) = (cx.fabric_tx.clone(), cx.host.clone());
    cx.session.spawn(async move {
        let result = tokio::task::spawn_blocking(move || Bacpac::open(&path).map(Arc::new).map_err(|e| format!("{} could not be read: {e}", path.display()))).await;
        let _ = tx.send(FabricEvent::Bacpac(BacpacEvent::Opened { id, result: result.unwrap_or_else(|e| Err(e.to_string())) }));
        host.request_repaint();
    });
}

/// The server's list has a database of this name.
pub fn is_there(state: &AppState, j: &Job) -> bool {
    let list = state.library.servers.get(&j.profile).and_then(|n| n.databases.get());
    list.into_iter().flatten().any(|d| d.name.eq_ignore_ascii_case(j.database.trim()))
}

/// Begin the import that the dialog asks about.
pub fn start(state: &mut AppState, cx: &Ctx) {
    let Some(j) = state.bacpac.as_ref().filter(|j| j.phase == Phase::Ask && !j.database.trim().is_empty()) else { return };
    let (Some(link), Some(file)) = (Link::new(state, cx, j), j.file.clone()) else { return };
    let there = j.engine == EngineKind::FabricSqlDb || is_there(state, j);
    let (id, database, tier) = (j.id, j.database.trim().to_string(), j.tier);
    if let Some(j) = &mut state.bacpac {
        j.database.clone_from(&database);
        j.phase = Phase::Running;
        j.started = Instant::now();
    }
    link.spawn(cx, move |link| async move { BacpacEvent::Imported { id, result: answer(run_import(&link, file, &database, there, tier).await) } });
}

async fn run_import(link: &Link, file: Arc<Bacpac>, database: &str, there: bool, tier: Option<&str>) -> Result<Imported, DriverError> {
    if !there {
        link.tell(Progress { doing: "Making the database", ..Default::default() });
        let mut c = link.open("master").await?;
        let collation = &file.reading.schema.options.collation;
        // it goes into the statement as it is
        let collation = if !collation.is_empty() && collation.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') { format!(" COLLATE {collation}") } else { String::new() };
        let tier = tier.map(|t| format!(" (SERVICE_OBJECTIVE = '{t}')")).unwrap_or_default();
        let r = run_simple(&mut *c, &format!("CREATE DATABASE {}{collation}{tier};", quote_ident(database))).await;
        let _ = c.close().await;
        r?;
    }
    let result = async {
        let mut c = link.open_new(database, there).await?;
        let r = c.import_bacpac(file, &mut |p| link.tell(p)).await;
        let _ = c.close().await;
        r
    }
    .await;
    let Err(e) = result else { return result };
    if there {
        return Err(e);
    }
    // half a database is of no use, and it would stand in the way of the next try
    link.tell(Progress { doing: "Removing the database", ..Default::default() });
    let removed = async {
        let mut c = link.connect("master").await?;
        let name = quote_ident(database);
        let sql = if tier.is_some() { format!("DROP DATABASE {name};") } else { format!("ALTER DATABASE {name} SET SINGLE_USER WITH ROLLBACK IMMEDIATE; DROP DATABASE {name};") };
        let r = run_simple(&mut *c, &sql).await;
        let _ = c.close().await;
        r
    };
    match (removed.await, e) {
        (Ok(()), DriverError::Cancelled) => Err(DriverError::Cancelled),
        (Ok(()), e) => Err(DriverError::Other(format!("{} Cobalt removed the new database {database} again.", sentence(e.to_string())))),
        (Err(why), e) => Err(DriverError::Other(format!("{} The new database {database} has a part of the data. Cobalt could not remove it: {why}", sentence(e.to_string())))),
    }
}

/// With a full stop, so that another can follow.
fn sentence(s: String) -> String {
    if s.ends_with(['.', '!', '?']) { s } else { s + "." }
}

fn answer<T>(r: Result<T, DriverError>) -> Result<Option<T>, String> {
    match r {
        Ok(x) => Ok(Some(x)),
        Err(DriverError::Cancelled) => Ok(None),
        Err(e) => Err(match e.hint() {
            Some(h) => format!("{} {h}", sentence(e.to_string())),
            None => e.to_string(),
        }),
    }
}

/// What the task needs to connect and to say how far it is.
#[derive(Clone)]
struct Link {
    driver: Arc<dyn Driver>,
    refresh: CredRefresher,
    profile: ConnectionProfile,
    creds: ResolvedCredentials,
    live: Arc<Mutex<Live>>,
    host: crate::host::Host,
}

impl Link {
    fn new(state: &AppState, cx: &Ctx, j: &Job) -> Option<Link> {
        let profile = state.library.profile(j.profile)?.clone();
        let creds = state.library.servers.get(&j.profile)?.creds.clone()?;
        Some(Link { driver: cx.session.driver(), refresh: cx.session.refresher(), profile, creds, live: j.live.clone(), host: cx.host.clone() })
    }

    fn spawn<F: std::future::Future<Output = BacpacEvent> + Send + 'static>(self, cx: &Ctx, work: impl FnOnce(Link) -> F) {
        let (tx, host) = (cx.fabric_tx.clone(), self.host.clone());
        let work = work(self);
        cx.session.spawn(async move {
            let _ = tx.send(FabricEvent::Bacpac(work.await));
            host.request_repaint();
        });
    }

    async fn connect(&self, database: &str) -> Result<Box<dyn Connection>, DriverError> {
        let creds = (self.refresh)(self.profile.clone(), self.creds.clone()).await.map_err(DriverError::Other)?;
        let mut p = self.profile.clone();
        p.database = Some(database.into());
        self.driver.connect(&p, &creds, ConnectionRole::Query).await
    }

    /// A connection that **Stop** reaches.
    async fn open(&self, database: &str) -> Result<Box<dyn Connection>, DriverError> {
        let c = self.connect(database).await?;
        let mut live = self.live.lock();
        live.cancel = Some(c.cancel_handle());
        if live.stop { Err(DriverError::Cancelled) } else { Ok(c) }
    }

    /// The same, to a database that may be new: Azure SQL takes a while to let anyone in.
    async fn open_new(&self, database: &str, there: bool) -> Result<Box<dyn Connection>, DriverError> {
        for _ in 0..24 {
            match self.open(database).await {
                Err(e) if !there && e.to_string().contains("Cannot open database") => tokio::time::sleep(Duration::from_secs(5)).await,
                r => return r,
            }
        }
        self.open(database).await
    }

    fn tell(&self, p: Progress) {
        let mut live = self.live.lock();
        live.progress = p;
        // the driver forgets a cancel that came before it began
        if let (true, Some(c)) = (live.stop, live.cancel.clone()) {
            drop(live);
            c.reset();
            c.cancel();
        }
        self.host.request_repaint();
    }
}

/// Stop the job. It ends when the server has let go.
pub fn stop(state: &mut AppState) {
    let Some(j) = state.bacpac.as_mut().filter(|j| j.phase == Phase::Running) else { return };
    j.phase = Phase::Stopping;
    let cancel = {
        let mut live = j.live.lock();
        live.stop = true;
        live.cancel.clone()
    };
    if let Some(c) = cancel {
        c.cancel();
    }
}

/// The dialog closes. A job that runs goes on.
pub fn close(state: &mut AppState) {
    state.dialog = Dialog::None;
    if state.bacpac.as_ref().is_some_and(|j| !j.running()) {
        state.bacpac = None;
    }
}

/// May Cobalt quit? Shows the job if one runs.
pub fn hold_quit(state: &mut AppState) -> bool {
    let running = state.bacpac.as_ref().is_some_and(|j| j.running());
    if running {
        state.dialog = Dialog::Bacpac;
    }
    running
}

/// A query tab on the imported database.
pub fn open_database(state: &mut AppState, cx: &Ctx) {
    let Some(j) = state.bacpac.take() else { return };
    state.dialog = Dialog::None;
    ops::new_query_tab(state, cx, Some(j.profile), Some(j.database.clone()), None, false);
}

/// What the server refused, in a query tab, to correct and to run.
pub fn open_failed(state: &mut AppState, cx: &Ctx) {
    let Some(j) = state.bacpac.take() else { return };
    state.dialog = Dialog::None;
    let Phase::Imported(x) = &j.phase else { return };
    let script: Vec<String> = x.failed.iter().map(|f| format!("-- {}\n-- {}\n{}\nGO\n", f.what, f.error.replace(['\r', '\n'], " "), f.sql)).collect();
    ops::new_query_tab(state, cx, Some(j.profile), Some(j.database.clone()), Some((format!("Not in {}", j.database), script.join("\n"))), false);
}

pub fn on_event(state: &mut AppState, cx: &Ctx, ev: BacpacEvent) {
    let id = match &ev {
        BacpacEvent::Opened { id, .. } | BacpacEvent::Exported { id, .. } | BacpacEvent::Imported { id, .. } => *id,
    };
    let Some(j) = state.bacpac.as_mut().filter(|j| j.id == id) else { return };
    j.took = j.started.elapsed();
    let (phase, imported) = match ev {
        BacpacEvent::Opened { result: Ok(b), .. } => {
            j.file = Some(b);
            (Some(Phase::Ask), false)
        }
        BacpacEvent::Opened { result: Err(e), .. } | BacpacEvent::Exported { result: Err(e), .. } | BacpacEvent::Imported { result: Err(e), .. } => (Some(Phase::Failed(e)), false),
        BacpacEvent::Exported { result: Ok(x), .. } => (x.map(Phase::Exported), false),
        BacpacEvent::Imported { result: Ok(x), .. } => {
            let done = x.is_some();
            (x.map(Phase::Imported), done)
        }
    };
    let what = if j.import { "import" } else { "export" };
    let profile = j.profile;
    // its file is as large as the model of a database can be
    if phase != Some(Phase::Ask) {
        j.file = None;
    }
    match phase {
        Some(p) => {
            j.phase = p;
            if !matches!(state.dialog, Dialog::Bacpac) {
                let (kind, label) = (if matches!(j.phase, Phase::Failed(_)) { ToastKind::Error } else { ToastKind::Success }, j.label());
                cx.toast(kind, format!("{label}. To see the result, click it in the status bar."));
            }
        }
        None => {
            state.bacpac = None;
            if matches!(state.dialog, Dialog::Bacpac) {
                state.dialog = Dialog::None;
            }
            cx.toast(ToastKind::Info, format!("The {what} is stopped."));
        }
    }
    if imported {
        ops::tree_action(state, cx, crate::actions::TreeAction::RefreshServer(profile));
    }
}
