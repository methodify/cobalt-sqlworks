//! Coding agents that query through Cobalt (`docs/design/mcp_server.md`).
//!
//! An agent starts `cobalt mcp` (`cobalt_mcp`), which passes each tool call over a pipe to here.
//! Every rule is applied on this side: which connections an agent sees, what it may run, how much
//! it gets back. The UI pushes the settings and the allowed connections in ([`Agents::sync`]) and
//! reads what happened ([`Agents::present`], [`Agents::activity`]).

mod proposals;
mod run;
mod tools;

pub use proposals::{dismiss, run as run_proposal, Proposal, ProposalState};

use crate::host::Host;
use cobalt_auth::{CredentialResolver, SecretStore};
use cobalt_core::{AgentSettings, ConnectionProfile, EngineFamily, ProfileId, ResolvedCredentials};
use cobalt_driver::Driver;
use cobalt_mcp::{pipe, wire};
use cobalt_store::Store;
use parking_lot::{Mutex, RwLock};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::BufReader;
use tokio::sync::watch;

/// What the list behind the status bar keeps.
const ACTIVITY: usize = 200;

/// A connection the user lets agents query.
#[derive(Clone)]
pub(crate) struct Allowed {
    pub profile: ConnectionProfile,
    /// From connecting to it in Cobalt, where nothing is stored that works without the user.
    pub creds: Option<ResolvedCredentials>,
}

#[derive(Clone, Default)]
pub(crate) struct Rules {
    pub settings: AgentSettings,
    pub capture_history: bool,
    pub entra_ready: bool,
    pub allowed: Vec<Allowed>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Running,
    /// What came back, in a few words.
    Done(String),
    /// Cobalt didn't run it.
    Refused(String),
    Failed(String),
}

/// One tool call, for the list behind the status bar.
#[derive(Clone, Debug)]
pub struct Activity {
    pub id: u64,
    pub at: chrono::DateTime<chrono::Local>,
    pub agent: String,
    pub connection: String,
    pub tool: String,
    /// The query, or the object.
    pub what: String,
    pub outcome: Outcome,
}

pub(crate) struct Inner {
    pub rules: RwLock<Rules>,
    pub driver: Arc<dyn Driver>,
    pub resolver: Arc<CredentialResolver>,
    pub secrets: Arc<dyn SecretStore>,
    pub store: Arc<Store>,
    pub sessions: Mutex<HashMap<ProfileId, run::Slot>>,
    host: Host,
    /// Agents with a connection open: their session, name, and how many.
    present: Mutex<HashMap<uuid::Uuid, (String, usize)>>,
    activity: Mutex<VecDeque<Activity>>,
    next: std::sync::atomic::AtomicU64,
    problem: Mutex<Option<String>>,
    proposals: Mutex<Vec<Proposal>>,
    /// The history got an entry the sidebar doesn't show yet.
    history: std::sync::atomic::AtomicBool,
}

#[derive(Clone)]
pub struct Agents {
    pub(crate) inner: Arc<Inner>,
    on: watch::Sender<bool>,
}

/// Whether agents can be allowed on this kind of connection at all.
pub fn can_allow(engine: EngineFamily) -> bool {
    // nothing keeps a DuckDB server read-only
    !matches!(engine, EngineFamily::Bacpac | EngineFamily::Quack)
}

impl Agents {
    /// Nothing listens until [`Agents::sync`] turns it on.
    pub fn start(rt: &tokio::runtime::Handle, address: String, driver: Arc<dyn Driver>, resolver: Arc<CredentialResolver>, secrets: Arc<dyn SecretStore>, store: Arc<Store>, host: Host) -> Self {
        let inner = Arc::new(Inner { rules: Default::default(), driver, resolver, secrets, store, sessions: Default::default(), host, present: Default::default(), activity: Default::default(), next: Default::default(), problem: Default::default(), proposals: Default::default(), history: Default::default() });
        let (on, listen) = watch::channel(false);
        rt.spawn(serve(Arc::clone(&inner), address, listen));
        Self { inner, on }
    }

    /// Take over the settings and the connections as they are now.
    pub fn sync<'a>(&self, settings: &cobalt_core::Settings, profiles: impl Iterator<Item = (&'a ConnectionProfile, Option<&'a ResolvedCredentials>)>) {
        if settings.agents.enabled {
            let allowed: Vec<Allowed> = profiles.filter(|(p, _)| p.options.agents && can_allow(p.engine)).map(|(p, c)| Allowed { profile: p.clone(), creds: c.cloned() }).collect();
            {
                // a session doesn't outlive the permission, or the connection as it was
                let old = self.inner.rules.read();
                let gone: Vec<ProfileId> = old.allowed.iter().filter(|o| !allowed.iter().any(|n| same_target(&n.profile, &o.profile))).map(|o| o.profile.id).collect();
                let mut sessions = self.inner.sessions.lock();
                for id in gone {
                    sessions.remove(&id);
                }
            }
            *self.inner.rules.write() = Rules { settings: settings.agents.clone(), capture_history: settings.history.capture, entra_ready: !settings.connections.effective_entra_client_id().is_empty(), allowed };
        } else if *self.on.borrow() {
            *self.inner.rules.write() = Rules::default();
        }
        self.on.send_if_modified(|on| std::mem::replace(on, settings.agents.enabled) != settings.agents.enabled);
    }

    /// The names of the agents that are connected.
    pub fn present(&self) -> Vec<String> {
        let mut names: Vec<String> = self.inner.present.lock().values().map(|(n, _)| n.clone()).collect();
        names.sort();
        names
    }

    /// What agents did since Cobalt started, newest first.
    pub fn activity(&self) -> Vec<Activity> {
        self.inner.activity.lock().iter().rev().cloned().collect()
    }

    /// Why nothing listens although it should.
    pub fn problem(&self) -> Option<String> {
        self.inner.problem.lock().clone()
    }
}

fn same_target(a: &ConnectionProfile, b: &ConnectionProfile) -> bool {
    a.id == b.id && a.engine == b.engine && a.server == b.server && a.port == b.port && a.database == b.database && a.auth == b.auth && a.options == b.options
}

impl Inner {
    fn begin(&self, agent: &str, tool: &str, connection: &str, what: &str) -> u64 {
        let id = self.next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut a = self.activity.lock();
        if a.len() == ACTIVITY {
            a.pop_front();
        }
        a.push_back(Activity { id, at: chrono::Local::now(), agent: agent.into(), connection: connection.into(), tool: tool.into(), what: what.into(), outcome: Outcome::Running });
        drop(a);
        self.host.request_repaint();
        id
    }

    fn end(&self, id: u64, outcome: Outcome) {
        if let Some(a) = self.activity.lock().iter_mut().find(|a| a.id == id) {
            a.outcome = outcome;
        }
        self.host.request_repaint();
    }
}

/// Listens while the switch is on. Turning it off ends every connection, and with it every query.
async fn serve(inner: Arc<Inner>, address: String, mut on: watch::Receiver<bool>) {
    let switch = on.clone();
    loop {
        if on.wait_for(|on| *on).await.is_err() {
            return;
        }
        let mut listener = match pipe::Listener::bind(&address) {
            Ok(l) => l,
            Err(e) => {
                tracing::warn!(error = %e, "agents can't connect: the pipe wasn't created");
                *inner.problem.lock() = Some(format!("Agents can't connect to this window: {e}. If another Cobalt is open, they use that one."));
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(5)) => {}
                    _ = on.wait_for(|on| !*on) => {}
                }
                continue;
            }
        };
        *inner.problem.lock() = None;
        tracing::info!("listening for coding agents");
        let mut tidy = tokio::time::interval(Duration::from_secs(30));
        loop {
            tokio::select! {
                s = listener.accept() => match s {
                    Ok(s) => {
                        let (inner, mut off) = (Arc::clone(&inner), switch.clone());
                        tokio::spawn(async move {
                            tokio::select! {
                                _ = attend(&inner, s) => {}
                                _ = off.wait_for(|on| !*on) => {}
                            }
                        });
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "an agent's connection failed");
                        break;
                    }
                },
                _ = tidy.tick() => run::close_idle(&inner),
                r = on.wait_for(|on| !*on) => {
                    inner.sessions.lock().clear();
                    *inner.problem.lock() = None;
                    if r.is_err() {
                        return;
                    }
                    break;
                }
            }
        }
    }
}

/// Counts an agent as connected for as long as it lives.
struct Presence<'a>(&'a Inner, uuid::Uuid);

impl<'a> Presence<'a> {
    fn new(inner: &'a Inner, session: uuid::Uuid, name: &str) -> Self {
        let mut p = inner.present.lock();
        let e = p.entry(session).or_insert_with(|| (name.to_string(), 0));
        e.1 += 1;
        drop(p);
        inner.host.request_repaint();
        Self(inner, session)
    }
}

impl Drop for Presence<'_> {
    fn drop(&mut self) {
        let mut p = self.0.present.lock();
        if let Some(e) = p.get_mut(&self.1) {
            e.1 -= 1;
            if e.1 == 0 {
                p.remove(&self.1);
            }
        }
        drop(p);
        self.0.host.request_repaint();
    }
}

/// One connection: a call and its answer, or an agent that stays.
async fn attend(inner: &Arc<Inner>, s: pipe::ServerStream) {
    let mut s = BufReader::new(s);
    let Ok(Ok(Some(hello))) = tokio::time::timeout(Duration::from_secs(5), wire::read::<wire::Hello, _>(&mut s)).await else { return };
    if hello.protocol != wire::PROTOCOL {
        let _ = wire::write(s.get_mut(), &wire::Reply { ok: false, text: "Cobalt was updated. Restart the agent's connection to it.".into() }).await;
        // until the other side has read it
        let _ = tokio::time::timeout(Duration::from_secs(5), wire::read::<wire::Hello, _>(&mut s)).await;
        return;
    }
    // the name is the agent's own, and is shown: one short line of it
    let name: String = hello.agent.chars().filter(|c| !c.is_control()).take(60).collect();
    let _here = Presence::new(inner, hello.session, &name);
    let Some(call) = hello.call else {
        let _ = wire::read::<wire::Hello, _>(&mut s).await;
        return;
    };
    let reply = {
        let work = tools::call(inner, &name, &call.tool, &call.args);
        tokio::pin!(work);
        tokio::select! {
            r = &mut work => r,
            // the agent went away or cancelled: dropping the work stops the query
            _ = wire::read::<wire::Hello, _>(&mut s) => return,
        }
    };
    let reply = match reply {
        Ok(text) => wire::Reply { ok: true, text },
        Err(text) => wire::Reply { ok: false, text },
    };
    if wire::write(s.get_mut(), &reply).await.is_ok() {
        let _ = tokio::time::timeout(Duration::from_secs(5), wire::read::<wire::Hello, _>(&mut s)).await;
    }
}
