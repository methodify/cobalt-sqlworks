//! Dacpacs: extract a database's schema into one, and publish one to a database.
//!
//! Both read the database over the connection's metadata session. Publishing runs nothing itself:
//! it opens the script in a query tab and runs it there, so cancelling, the messages, the history
//! and the read-only guard are those of any run.

use crate::fabric::FabricEvent;
use crate::ops::{self, Ctx};
use crate::session::MetadataRequest;
use crate::state::*;
use cobalt_core::{EngineInfo, EngineKind, ProfileId};
use cobalt_schema::pack::{write_package, About, Platform};
use cobalt_schema::publish::{plan, Choices, Plan, Risk};
use cobalt_schema::{dac, Reading};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

pub const EXT: &str = "dacpac";

static NEXT: AtomicU64 = AtomicU64::new(1);

fn next() -> u64 {
    NEXT.fetch_add(1, Ordering::Relaxed)
}

pub struct ExtractDialog {
    id: u64,
    pub database: String,
    pub path: PathBuf,
    pub phase: ExtractPhase,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ExtractPhase {
    Reading,
    Writing,
    Done(Extracted),
    Failed(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extracted {
    pub tables: usize,
    pub modules: usize,
    /// What the package does not have, one line each.
    pub left_out: Vec<String>,
}

pub struct PublishDialog {
    id: u64,
    /// Of the plan being made: an older one is no longer wanted.
    asked: u64,
    pub profile: ProfileId,
    pub database: String,
    pub path: PathBuf,
    package: Option<Arc<Reading>>,
    target: Option<(Arc<Reading>, Platform)>,
    pub choices: Choices,
    pub plan: Option<Arc<Plan>>,
    pub error: Option<String>,
    /// Show only the steps that aren't safe.
    pub risky_only: bool,
    /// The step whose SQL shows.
    pub picked: Option<usize>,
}

impl PublishDialog {
    /// What the package has and Cobalt could not read.
    pub fn unread(&self) -> Vec<String> {
        self.package.iter().flat_map(|r| lines(&r.unread)).collect()
    }

    /// What the dialog lists: the numbers of the steps in the plan.
    pub fn shown(&self) -> Vec<usize> {
        let Some(p) = &self.plan else { return Vec::new() };
        p.all().enumerate().filter(|(_, s)| !self.risky_only || s.risk > Risk::Safe).map(|(i, _)| i).collect()
    }

    /// `12 steps: 9 safe, 2 can fail, 1 loses data.`
    pub fn summary(&self) -> String {
        let Some(p) = &self.plan else { return String::new() };
        let n = p.all().count();
        if n == 0 {
            return "The database already has everything in the package.".into();
        }
        let counts = [(Risk::Safe, "safe", "safe"), (Risk::Depends, "can fail", "can fail"), (Risk::Drops, "drops something", "drop something"), (Risk::LosesData, "loses data", "lose data")];
        let counts: Vec<String> = counts.iter().map(|(r, one, many)| (p.count(*r), one, many)).filter(|(k, ..)| *k > 0).map(|(k, one, many)| format!("{k} {}", if k == 1 { one } else { many })).collect();
        format!("{n} step{}: {}.", if n == 1 { "" } else { "s" }, counts.join(", "))
    }
}

/// Results from the background tasks.
pub enum DacpacEvent {
    Extracted { id: u64, result: Result<Extracted, String> },
    Package { id: u64, result: Result<Box<Reading>, String> },
    Plan { id: u64, asked: u64, plan: Box<Plan> },
}

/// Can a database of this engine be read as a schema?
pub fn supports(e: &EngineInfo) -> bool {
    platform(e).is_some()
}

fn platform(e: &EngineInfo) -> Option<Platform> {
    match e.kind {
        EngineKind::SqlServer | EngineKind::SqlEdge => Some(Platform::SqlServer(e.major_version())),
        // its version number stays 12, whatever it can do
        EngineKind::AzureSqlMi => Some(Platform::SqlServer(16)),
        EngineKind::AzureSqlDb => Some(Platform::AzureSql),
        EngineKind::FabricSqlDb => Some(Platform::FabricSql),
        _ => None,
    }
}

fn lines(counts: &std::collections::BTreeMap<String, usize>) -> Vec<String> {
    counts.iter().map(|(what, n)| if *n == 1 { what.clone() } else { format!("{what} ({n} times)") }).collect()
}

/// Work that takes a moment, off the window's thread.
fn background(cx: &Ctx, f: impl FnOnce() -> DacpacEvent + Send + 'static) {
    let (tx, host) = (cx.fabric_tx.clone(), cx.host.clone());
    cx.session.spawn(async move {
        if let Ok(ev) = tokio::task::spawn_blocking(f).await {
            let _ = tx.send(FabricEvent::Dacpac(ev));
            host.request_repaint();
        }
    });
}

/// May this happen, on this connection? Says why not.
fn ready(state: &mut AppState, cx: &Ctx, profile: ProfileId) -> bool {
    if !cx.settings.features.dacpac {
        cx.toast(ToastKind::Info, "Dacpacs are turned off (Settings › Advanced › Features).");
        return false;
    }
    let node = state.library.server(profile);
    let why = match &node.engine {
        _ if node.creds.is_none() => "Connect to the server first.",
        Some(e) if !supports(e) => "A dacpac needs SQL Server, Azure SQL, or SQL database in Fabric.",
        _ => return true,
    };
    cx.toast(ToastKind::Info, why);
    false
}

// ---- extract ----

/// Extract to `to`, or ask where.
pub fn extract(state: &mut AppState, cx: &Ctx, profile: ProfileId, database: &str, to: Option<PathBuf>) {
    if !ready(state, cx, profile) {
        return;
    }
    let Some(path) = to.or_else(|| rfd::FileDialog::new().add_filter("Dacpac", &[EXT]).set_file_name(format!("{}.{EXT}", crate::dashboard::sanitize(database))).save_file()) else { return };
    let id = next();
    if ops::request_meta(state, cx, profile, MetadataRequest::ReadSchema { database: database.into() }, MetaPurpose::Dacpac { id }).is_some() {
        state.dialog = Dialog::Extract(Box::new(ExtractDialog { id, database: database.into(), path, phase: ExtractPhase::Reading }));
    }
}

fn write(reading: &Reading, about: &About, path: &Path) -> Result<Extracted, String> {
    // a file that is there stays whole until the new one is
    let part = path.with_extension(format!("{EXT}.part"));
    let written = std::fs::File::create(&part).map_err(cobalt_schema::Error::from).and_then(|f| {
        let mut f = std::io::BufWriter::new(f);
        let left_out = write_package(&reading.schema, about, &mut f)?;
        std::io::Write::flush(&mut f)?;
        Ok(left_out)
    });
    let left_out = written.and_then(|l| std::fs::rename(&part, path).map(|_| l).map_err(Into::into)).map_err(|e| {
        let _ = std::fs::remove_file(&part);
        format!("{} could not be written: {e}", path.display())
    })?;
    let mut all = lines(&reading.unread);
    all.extend(lines(&left_out));
    Ok(Extracted { tables: reading.schema.tables.len(), modules: reading.schema.modules.len(), left_out: all })
}

// ---- publish ----

/// Publish `file`, or ask which.
pub fn publish(state: &mut AppState, cx: &Ctx, profile: ProfileId, database: &str, file: Option<PathBuf>) {
    if !ready(state, cx, profile) {
        return;
    }
    let Some(path) = file.or_else(|| rfd::FileDialog::new().add_filter("Dacpac", &[EXT]).pick_file()) else { return };
    let id = next();
    if ops::request_meta(state, cx, profile, MetadataRequest::ReadSchema { database: database.into() }, MetaPurpose::Dacpac { id }).is_none() {
        return;
    }
    state.dialog = Dialog::Publish(Box::new(PublishDialog {
        id,
        asked: 0,
        profile,
        database: database.into(),
        path: path.clone(),
        package: None,
        target: None,
        choices: Choices::default(),
        plan: None,
        error: None,
        risky_only: false,
        picked: None,
    }));
    background(cx, move || {
        let result = std::fs::File::open(&path).map_err(cobalt_schema::Error::from).and_then(|f| dac::read_package(std::io::BufReader::new(f)));
        DacpacEvent::Package { id, result: result.map(Box::new).map_err(|e| format!("{} could not be read: {e}", path.display())) }
    });
}

/// Another choice in the open dialog: the plan is made again.
pub fn choose(state: &mut AppState, cx: &Ctx, choices: Choices) {
    if let Dialog::Publish(d) = &mut state.dialog {
        d.choices = choices;
        make_plan(d, cx);
    }
}

/// Once both sides are read.
fn make_plan(d: &mut PublishDialog, cx: &Ctx) {
    let (Some(package), Some((target, platform))) = (d.package.clone(), d.target.clone()) else { return };
    d.plan = None;
    d.picked = None;
    d.asked = next();
    let (id, asked, choices) = (d.id, d.asked, d.choices);
    background(cx, move || DacpacEvent::Plan { id, asked, plan: Box::new(plan(&package.schema, &target.schema, platform, choices)) });
}

/// Open the script in a tab on the database, and run it there if `run`.
pub fn open_script(state: &mut AppState, cx: &Ctx, run: bool) {
    let Dialog::Publish(d) = &state.dialog else { return };
    let Some(p) = d.plan.clone().filter(|p| !p.is_empty()) else { return };
    let file = d.path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    let mut heading = vec![format!("Publishes {file} to {}.", d.database), d.summary()];
    if !p.transaction {
        heading.push("Not in a transaction: if a step fails, the steps before it stay.".into());
    }
    heading.push("Where a step fails, the script has to go on to undo the others: Cobalt runs it with Continue after an error (Execution options).".into());
    let (profile, database, script) = (d.profile, d.database.clone(), p.script(&heading));
    state.dialog = Dialog::None;
    let i = ops::new_query_tab(state, cx, Some(profile), Some(database), Some((format!("Publish {file}"), script)), run);
    if let Some(t) = state.tabs.get_mut(i) {
        t.exec.continue_after_error = true;
        if run {
            t.results_tab = ResultsTab::Messages;
        }
    }
}

// ---- answers ----

/// The database was read.
pub fn on_read(state: &mut AppState, cx: &Ctx, id: u64, result: Result<(EngineInfo, Box<Reading>), String>) {
    let result = result.and_then(|(e, r)| platform(&e).map(|p| (p, r)).ok_or_else(|| "A dacpac needs SQL Server, Azure SQL, or SQL database in Fabric.".into()));
    match &mut state.dialog {
        Dialog::Extract(d) if d.id == id => match result {
            Ok((platform, reading)) => {
                d.phase = ExtractPhase::Writing;
                let about = About { name: d.database.clone(), platform, at: chrono::Local::now().to_rfc3339(), product_version: crate::update::CURRENT_VERSION.into() };
                let path = d.path.clone();
                background(cx, move || DacpacEvent::Extracted { id, result: write(&reading, &about, &path) });
            }
            Err(e) => d.phase = ExtractPhase::Failed(e),
        },
        Dialog::Publish(d) if d.id == id => match result {
            Ok((platform, reading)) => {
                d.target = Some((Arc::from(reading), platform));
                make_plan(d, cx);
            }
            Err(e) => d.error = Some(e),
        },
        // closed meanwhile
        _ => {}
    }
}

pub fn on_event(state: &mut AppState, cx: &Ctx, ev: DacpacEvent) {
    match (ev, &mut state.dialog) {
        (DacpacEvent::Extracted { id, result }, Dialog::Extract(d)) if d.id == id => d.phase = result.map_or_else(ExtractPhase::Failed, ExtractPhase::Done),
        (DacpacEvent::Extracted { result, .. }, _) => match result {
            Ok(x) if x.left_out.is_empty() => cx.toast(ToastKind::Success, "The dacpac is written."),
            Ok(x) => cx.toast(ToastKind::Info, format!("The dacpac is written, without: {}", x.left_out.join(", "))),
            Err(e) => cx.toast(ToastKind::Error, e),
        },
        (DacpacEvent::Package { id, result }, Dialog::Publish(d)) if d.id == id => match result {
            Ok(r) => {
                d.package = Some(Arc::from(r));
                make_plan(d, cx);
            }
            Err(e) => d.error = Some(e),
        },
        (DacpacEvent::Plan { id, asked, plan }, Dialog::Publish(d)) if d.id == id && d.asked == asked => d.plan = Some(Arc::from(plan)),
        _ => {}
    }
}
