//! Scripts an agent proposes. Each opens a query tab that nothing connects or runs until the user
//! does; the agent then learns how it went.

use super::run::{Limits, Rows};
use super::Inner;
use crate::ops::{self, Ctx};
use crate::state::{AppState, ConnState, ConnectPurpose, RunMode, RunView, RunViewState, ToastKind};
use cobalt_core::{AgentSettings, ProfileId, RunId, TabId};
use std::fmt::Write as _;

/// Proposals that can wait at a time.
const WAITING: usize = 5;
/// Proposals whose outcome is kept.
const KEPT: usize = 50;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProposalState {
    Waiting,
    Running,
    Dismissed,
    /// What the agent is told.
    Done(String),
}

#[derive(Clone, Debug)]
pub struct Proposal {
    pub id: uuid::Uuid,
    pub agent: String,
    pub reason: String,
    pub script: String,
    pub connection: ProfileId,
    pub connection_name: String,
    pub database: Option<String>,
    pub state: ProposalState,
    tab: Option<TabId>,
    /// The run that was in the tab already.
    seen: Option<RunId>,
}

impl Proposal {
    pub(super) fn new(agent: &str, reason: &str, script: &str, connection: ProfileId, connection_name: String, database: Option<String>) -> Self {
        Self { id: uuid::Uuid::new_v4(), agent: agent.into(), reason: reason.into(), script: script.into(), connection, connection_name, database, state: ProposalState::Waiting, tab: None, seen: None }
    }

    fn open(&self) -> bool {
        matches!(self.state, ProposalState::Waiting | ProposalState::Running)
    }
}

impl Inner {
    pub(super) fn propose(&self, p: Proposal) -> Result<uuid::Uuid, String> {
        let mut all = self.proposals.lock();
        if all.iter().filter(|p| p.open()).count() >= WAITING {
            return Err(format!("{WAITING} proposals are waiting for the user already. Wait for an answer to one."));
        }
        if all.len() >= KEPT {
            if let Some(i) = all.iter().position(|p| !p.open()) {
                all.remove(i);
            }
        }
        let id = p.id;
        all.push(p);
        drop(all);
        self.host.request_repaint();
        Ok(id)
    }

    pub(super) fn proposal_state(&self, id: &str) -> Option<ProposalState> {
        let id = uuid::Uuid::parse_str(id.trim()).ok()?;
        self.proposals.lock().iter().find(|p| p.id == id).map(|p| p.state.clone())
    }
}

impl super::Agents {
    pub fn proposal(&self, id: uuid::Uuid) -> Option<Proposal> {
        self.inner.proposals.lock().iter().find(|p| p.id == id).cloned()
    }

    /// Open the tabs of new proposals, and note what became of the others. Once per frame.
    pub fn follow_proposals(&self, state: &mut AppState, cx: &Ctx) {
        if self.inner.history.swap(false, std::sync::atomic::Ordering::Relaxed) {
            state.history.loaded = false;
        }
        let on = cx.settings.agents.enabled;
        let allowed: Vec<ProfileId> = self.inner.rules.read().allowed.iter().map(|a| a.profile.id).collect();
        for p in self.inner.proposals.lock().iter_mut().filter(|p| p.open()) {
            if !on {
                p.state = ProposalState::Dismissed;
                if let Some(t) = p.tab.and_then(|t| state.tab_mut(t)) {
                    t.proposal = None;
                }
                continue;
            }
            let Some(tab) = p.tab else {
                open_tab(p, state, cx);
                continue;
            };
            let Some(t) = state.tab_mut(tab) else {
                // closed without running it
                p.state = ProposalState::Dismissed;
                continue;
            };
            // on another connection, or on this one once agents aren't allowed there, a run is the
            // user's own and the agent learns nothing of it
            if t.profile.as_ref().map(|c| c.id) != Some(p.connection) || !allowed.contains(&p.connection) {
                p.state = ProposalState::Dismissed;
                t.proposal = None;
                continue;
            }
            // however it was started: the bar's Run, or F5. A plan doesn't run the script
            let Some(r) = t.run.as_ref().filter(|r| Some(r.id) != p.seen && t.last_run_mode != Some(RunMode::EstimatedPlan)) else { continue };
            if r.is_live() && r.state != RunViewState::Paused {
                p.state = ProposalState::Running;
                continue;
            }
            p.state = ProposalState::Done(outcome(p, r, &cx.settings.agents));
            t.proposal = None;
            state.flash(format!("{} was told how the script went", p.agent));
        }
    }
}

fn open_tab(p: &mut Proposal, state: &mut AppState, cx: &Ctx) {
    let before = state.active_tab;
    let i = state.new_tab();
    let t = &mut state.tabs[i];
    t.title = format!("Proposal: {}", p.agent);
    t.custom_title = true;
    t.text = p.script.clone();
    t.mark_saved();
    t.proposal = Some(p.id);
    // connecting could ask for a password, so it waits for Run
    t.profile = state.library.profile(p.connection).cloned();
    t.last_database = p.database.clone();
    p.tab = Some(t.id);
    p.seen = None;
    if before.is_some() {
        state.active_tab = before;
    }
    cx.toast(ToastKind::Info, format!("{} proposed a script for {}. It's in a new tab, and runs only if you run it.", p.agent, p.connection_name));
}

/// The bar's **Run**: connects with what the user signed in with before, or asks them.
pub fn run(state: &mut AppState, cx: &Ctx, tab: TabId) {
    let Some(i) = state.tab_index(tab) else { return };
    let t = &state.tabs[i];
    let creds = t.profile.as_ref().and_then(|p| state.library.servers.get(&p.id)).and_then(|s| s.creds.clone());
    if let (false, false, Some(profile), Some(creds)) = (t.conn.is_connected(), matches!(t.conn, ConnState::Connecting), t.profile.clone(), creds) {
        let database = t.reconnect_database();
        state.tabs[i].pending_run = Some(RunMode::All);
        return ops::finish_connect(state, cx, profile, creds, ConnectPurpose::Tab { tab, database });
    }
    ops::run(state, cx, i, RunMode::All);
}

/// The bar's **Dismiss**: the tab goes too, unless the user changed the script.
pub fn dismiss(agents: &super::Agents, state: &mut AppState, cx: &Ctx, tab: TabId) {
    let Some(i) = state.tab_index(tab) else { return };
    let Some(id) = state.tabs[i].proposal.take() else { return };
    let mut same = false;
    if let Some(p) = agents.inner.proposals.lock().iter_mut().find(|p| p.id == id) {
        p.state = ProposalState::Dismissed;
        same = p.script == state.tabs[i].text;
    }
    if same {
        ops::close_tab(state, cx, i, true);
    }
}

fn outcome(p: &Proposal, r: &RunView, settings: &AgentSettings) -> String {
    let mut out = String::from(match r.state {
        RunViewState::Failed => "The user ran it, and it failed.",
        RunViewState::Cancelled => "The user ran it, and cancelled it before it finished.",
        _ => "The user ran it, and it succeeded.",
    });
    if r.script.trim() != p.script.trim() {
        let _ = write!(out, "\n\nThe user changed the script first. This ran:\n{}", r.script.trim());
    }
    if !r.rows_affected.is_empty() {
        let _ = write!(out, "\n\nRows affected: {}", r.rows_affected.iter().take(50).map(u64::to_string).collect::<Vec<_>>().join(", "));
    }
    let messages: Vec<&str> = r.messages.iter().filter(|m| m.is_error || settings.proposal_rows).map(|m| m.text.as_str()).take(50).collect();
    if !messages.is_empty() {
        let _ = write!(out, "\n\nMessages:\n{}", messages.join("\n"));
    }
    let sets: Vec<_> = r.result_sets.iter().filter(|s| !s.is_plan).collect();
    if sets.is_empty() {
        return out;
    }
    if !settings.proposal_rows {
        let _ = write!(out, "\n\nIt returned rows, which only the user sees. Settings > Agents > Return a proposal's rows changes that.");
        return out;
    }
    let mut left = settings.max_chars as usize;
    for s in sets {
        let limits = Limits { rows: settings.rows as usize, chars: left, cell_chars: settings.max_cell_chars as usize, timeout: Default::default() };
        let mut rows = Rows::new(&limits);
        for b in s.rs.raw_batches() {
            if !rows.push(&b, &s.rs.columns) {
                break;
            }
        }
        left = left.saturating_sub(rows.size);
        let _ = write!(out, "\n\n{}", super::tools::rows_text(&s.rs.columns, &rows, &limits, limits.rows, &[]));
    }
    out
}
