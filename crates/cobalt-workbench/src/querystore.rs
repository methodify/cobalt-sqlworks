//! Query Store insights: a SQL Server database's costly and regressed queries, as query tabs, and
//! their plans in the plan viewer (docs/design/query_store.md). It only reads.

use crate::ops::{self, Ctx};
use crate::state::{AppState, MetaPurpose, PlanView, ResultsTab, RunView, RunViewState, ToastKind};
use cobalt_core::{EngineInfo, EngineKind, ProfileId, RunId, StoredPlan};
use crate::session::MetadataRequest;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Top,
    Regressed,
}

impl View {
    pub const ALL: [View; 2] = [View::Top, View::Regressed];

    pub fn label(self) -> &'static str {
        match self {
            View::Top => "Top queries",
            View::Regressed => "Regressed queries",
        }
    }

    /// The view's SQL for a server that `supports` accepts.
    pub fn sql(self, e: &EngineInfo) -> String {
        // SQL Server 2022 can split a statement into variants, each a query of its own: they count
        // for the query they come from. Older servers don't have the view that says so.
        let variants = e.kind != EngineKind::SqlServer && e.kind != EngineKind::SqlEdge || e.major_version() >= 16;
        let (query, join) = if variants {
            ("COALESCE(v.parent_query_id, p.query_id)", "\n    LEFT JOIN sys.query_store_query_variant AS v ON v.query_variant_query_id = p.query_id")
        } else {
            ("p.query_id", "")
        };
        let text = match self {
            View::Top => include_str!("querystore/top.sql"),
            View::Regressed => include_str!("querystore/regressed.sql"),
        };
        text.replace("\r\n", "\n").replace("{guard}", &include_str!("querystore/guard.sql").replace("\r\n", "\n")).replace("{query}", query).replace("{variants}", join)
    }
}

/// Does this engine have a Query Store? Warehouses and SQL analytics endpoints have Query Insights.
pub fn supports(e: &EngineInfo) -> bool {
    match e.kind {
        EngineKind::SqlServer | EngineKind::SqlEdge => e.major_version() >= 13,
        EngineKind::AzureSqlDb | EngineKind::AzureSqlMi | EngineKind::FabricSqlDb => true,
        _ => false,
    }
}

/// The view as a query tab on that database, run at once.
pub fn view_tab(state: &mut AppState, cx: &Ctx, profile: ProfileId, database: &str, view: View) {
    let Some(sql) = state.library.servers.get(&profile).and_then(|n| n.engine.as_ref()).filter(|e| supports(e)).map(|e| view.sql(e)) else { return };
    open_view(state, cx, profile, database, view, sql);
}

/// The view for the database of the active tab.
pub fn from_tab(state: &mut AppState, cx: &Ctx, idx: Option<usize>, view: View) {
    let tab = idx.and_then(|i| state.tabs.get(i));
    let here = tab.and_then(|t| match &t.conn {
        crate::state::ConnState::Connected { engine, database, .. } if supports(engine) => Some((t.profile.as_ref()?.id, database.clone(), view.sql(engine))),
        _ => None,
    });
    match here {
        Some((profile, database, sql)) => open_view(state, cx, profile, &database, view, sql),
        None => cx.toast(ToastKind::Info, "Query Store needs a tab that is connected to SQL Server 2016 or later, Azure SQL, or a SQL database in Fabric."),
    }
}

fn open_view(state: &mut AppState, cx: &Ctx, profile: ProfileId, database: &str, view: View, sql: String) {
    ops::new_query_tab(state, cx, Some(profile), Some(database.to_string()), Some((format!("{} · {database}", view.label()), sql)), true);
}

/// The plans a row of a view names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plans {
    pub id: i64,
    /// Another plan of the same query.
    pub other: Option<i64>,
    /// The other one is from before the query got slower.
    pub before: bool,
}

/// The plans of a result's row, when the result has the views' columns: also after the SQL was
/// edited.
pub fn plans_of(state: &AppState, idx: usize, set: usize, row: usize) -> Option<Plans> {
    let t = state.tabs.get(idx)?;
    match &t.conn {
        crate::state::ConnState::Connected { engine, .. } if supports(engine) => {}
        _ => return None,
    }
    let rs = &t.run.as_ref()?.result_sets.get(set)?.rs;
    let column = |name: &str| rs.columns.iter().position(|c| c.name.eq_ignore_ascii_case(name));
    let fmt = cobalt_export::export_formatter(&state.formatter);
    let id = |c: usize| rs.cell_text(row, c, &fmt).parse::<i64>().ok();
    column("query_id")?;
    let plan = id(column("plan_id")?)?;
    let before = column("plan_id_before");
    let other = before.or_else(|| column("other_plan_id")).and_then(id).filter(|o| *o != plan);
    Some(Plans { id: plan, other, before: before.is_some() })
}

/// Read a row's plan, or both of them; [`open`] shows what comes.
pub fn ask(state: &mut AppState, cx: &Ctx, idx: usize, set: usize, row: usize, compare: bool) {
    let Some(p) = plans_of(state, idx, set, row) else { return };
    let Some((profile, database)) = state.tabs.get(idx).and_then(|t| Some((t.profile.as_ref()?.id, t.conn.database()?.to_string()))) else { return };
    let ids: Vec<i64> = std::iter::once(p.id).chain(p.other.filter(|_| compare)).collect();
    ops::request_meta(state, cx, profile, MetadataRequest::StoredPlans { database, ids: ids.clone() }, MetaPurpose::StoredPlans { ids, before: p.before });
}

/// The first of `ids` in a new tab's plan viewer, with the second beside it.
pub fn open(state: &mut AppState, ids: &[i64], plans: Vec<StoredPlan>, before: bool) -> Result<(), String> {
    let find = |id: i64| plans.iter().find(|p| p.plan_id == id);
    let gone = |id: i64| format!("Query Store doesn't have plan {id} any more. Run the view again.");
    let first = ids.first().copied().ok_or("no plan")?;
    let plan = find(first).ok_or_else(|| gone(first))?;
    let mut view = PlanView::new(plan.xml.clone().ok_or_else(|| gone(first))?);
    let mut text = format!("-- Query Store: query {}, plan {first}. It is an estimated plan, so it has no actual row counts.\n{}\n", plan.query_id, figures(plan, ""));
    if let Some(&second) = ids.get(1) {
        let other = find(second).ok_or_else(|| gone(second))?;
        let parsed = cobalt_plan::parse(other.xml.as_deref().ok_or_else(|| gone(second))?).map_err(|e| format!("Could not read plan {second}: {e}"))?;
        let (note, label) = if before { (", before", format!("plan {second}, before")) } else { ("", format!("plan {second}")) };
        crate::plan::ensure_parsed(&mut view);
        crate::plan::set_compare(&mut view, std::sync::Arc::new(parsed), label);
        text.push_str(&figures(other, note));
        text.push('\n');
    }
    text.push_str(&plan.query);
    let idx = state.new_tab();
    let t = &mut state.tabs[idx];
    t.title = format!("Query {} · plan {first}", plan.query_id);
    t.custom_title = true;
    t.text = text;
    t.mark_saved();
    let mut run = RunView::new(RunId(0));
    run.state = RunViewState::Done;
    run.plans.push(view);
    t.run = Some(run);
    t.results_tab = ResultsTab::Plan;
    t.results_fraction = 0.85;
    Ok(())
}

/// What Query Store measured for a plan, as a comment.
fn figures(p: &StoredPlan, note: &str) -> String {
    let runs = if p.runs == 1 { "1 run".to_string() } else { format!("{} runs", p.runs) };
    format!("-- Plan {}{note}: {runs}, on average {:.2} ms, {:.2} ms CPU, {:.0} logical reads", p.plan_id, p.avg_ms, p.avg_cpu_ms, p.avg_reads)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine(kind: EngineKind, version: &str) -> EngineInfo {
        EngineInfo { kind, version: version.into(), product_level: String::new(), edition: String::new(), server_name: String::new(), version_text: String::new(), capabilities: kind.capabilities() }
    }

    #[test]
    fn the_sql_fits_the_server() {
        let (old, new, azure) = (engine(EngineKind::SqlServer, "13.0.1"), engine(EngineKind::SqlServer, "16.0.1"), engine(EngineKind::AzureSqlDb, "12.0.2000"));
        assert!(!supports(&engine(EngineKind::SqlServer, "12.0.1")) && supports(&old) && supports(&azure) && !supports(&engine(EngineKind::FabricWarehouse, "12.0.1")));
        for v in View::ALL {
            assert!(!v.sql(&old).contains("variant") && v.sql(&new).contains("query_store_query_variant") && v.sql(&azure).contains("query_store_query_variant"));
            for e in [&old, &new] {
                let sql = v.sql(e);
                assert!(!sql.contains('{') && !sql.contains('\r'), "{sql}");
                assert_eq!(cobalt_sql::readonly::first_write(&sql, cobalt_sql::Dialect::TSql), None, "a guarded connection runs it without asking");
            }
        }
    }
}
