//! Fabric Studio: what a workspace's capacity used in the last 14 days, in CU seconds
//! (docs/design/fabric_studio.md §5). The figures come from the semantic model of the Fabric
//! Capacity Metrics app, the only place that keeps them. Microsoft doesn't support reading that
//! model, so its tables and columns are checked before each report, and a changed app gives a
//! message instead of a DAX error. Everything here reads: the capacity is a parameter of the
//! query (`DEFINE MPARAMETER`), and the model is never updated.

use crate::studio::typed_table;
use cobalt_core::SqlType;
use cobalt_fabric::{FabricClient, FabricItem, Workspace};
use cobalt_results::ResultSet;
use cobalt_tabular::{PowerBiClient, TabularError};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

const METRICS: &str = "Metrics By Item And Day";
const SUMMARY: &str = "Usage Summary (Last 14 days)";
/// Two decimals on every figure, so that they line up.
const FIGURE: SqlType = SqlType::Decimal { precision: 18, scale: 2 };
/// How many items the second result set holds.
const TOP: usize = 50;

/// The columns the queries use, by table.
const NEEDED: [(&str, &[&str]); 4] = [
    (METRICS, &["Date", "Workspace Id", "Item Id", "CU (s)", "Duration (s)", "Operations", "Failed operations", "Rejected operations", "Throttling (min)"]),
    // its own `CU (s)` column adds up to about ten times the use, so only the percentages count
    (SUMMARY, &["Timestamp", "Average CU %", "Maximum CU %"]),
    ("Items", &["Item Id", "Item name", "Item kind", "Workspace name"]),
    ("Capacities", &["Capacity Id", "Capacity name", "SKU", "State"]),
];

pub const DAY_COLUMNS: [(&str, SqlType); 5] =
    [("Day", SqlType::Date), ("CU seconds", FIGURE), ("This workspace", FIGURE), ("Average % of capacity", FIGURE), ("Peak % of capacity", FIGURE)];

pub const ITEM_COLUMNS: [(&str, SqlType); 11] = [
    ("Workspace", SqlType::NVarChar { len: None }),
    ("Item", SqlType::NVarChar { len: None }),
    ("Type", SqlType::NVarChar { len: None }),
    ("CU seconds", FIGURE),
    ("% of use", FIGURE),
    ("Duration (s)", FIGURE),
    ("Operations", SqlType::BigInt),
    ("Failed", SqlType::BigInt),
    ("Rejected", SqlType::BigInt),
    ("Throttling (min)", FIGURE),
    ("Item id", SqlType::NVarChar { len: None }),
];

/// What a report found.
pub struct Usage {
    /// `Contoso F64 (F64, Active)`.
    pub capacity: String,
    /// The workspace whose copy of the app answered.
    pub source: String,
    pub sets: Vec<Arc<ResultSet>>,
}

type Row = Map<String, Value>;

/// Is this the app's semantic model? Installs can be renamed, so the name only has to contain it.
fn is_metrics_name(name: &str) -> bool {
    name.to_lowercase().contains("capacity metrics")
}

/// The needed columns a model lacks, as `Table[Column]`, from `INFO.VIEW.COLUMNS()`.
fn missing_columns(rows: &[Row]) -> Vec<String> {
    let have: HashSet<(String, String)> = rows.iter().filter_map(|r| Some((r.get("[Table]")?.as_str()?.to_lowercase(), r.get("[Name]")?.as_str()?.to_lowercase()))).collect();
    NEEDED.iter().flat_map(|(t, cols)| cols.iter().map(move |c| (*t, *c))).filter(|(t, c)| !have.contains(&(t.to_lowercase(), c.to_lowercase()))).map(|(t, c)| format!("{t}[{c}]")).collect()
}

fn day_query(capacity: &str, workspace: &str) -> String {
    format!(
        "DEFINE MPARAMETER CapacitiesList = {{\"{capacity}\"}}\nEVALUATE SUMMARIZECOLUMNS('{METRICS}'[Date], \"cu\", SUM('{METRICS}'[CU (s)]), \"ws\", CALCULATE(SUM('{METRICS}'[CU (s)]), '{METRICS}'[Workspace Id] = \"{workspace}\"))"
    )
}

/// The hours' percentages; the days are put together here.
fn percent_query(capacity: &str) -> String {
    format!("DEFINE MPARAMETER CapacitiesList = {{\"{capacity}\"}}\nEVALUATE SUMMARIZECOLUMNS('{SUMMARY}'[Timestamp], \"avg\", AVERAGE('{SUMMARY}'[Average CU %]), \"peak\", MAX('{SUMMARY}'[Maximum CU %]))")
}

/// By id, without the model's `Items` table: joined there, items the app hasn't listed yet
/// disappear along with their CU.
fn item_query(capacity: &str) -> String {
    let sums = [("cu", "CU (s)"), ("dur", "Duration (s)"), ("ops", "Operations"), ("failed", "Failed operations"), ("rejected", "Rejected operations"), ("throttled", "Throttling (min)")];
    let sums: Vec<String> = sums.iter().map(|(n, c)| format!("\"{n}\", SUM('{METRICS}'[{c}])")).collect();
    format!("DEFINE MPARAMETER CapacitiesList = {{\"{capacity}\"}}\nEVALUATE TOPN({TOP}, SUMMARIZECOLUMNS('{METRICS}'[Workspace Id], '{METRICS}'[Item Id], {}), [cu], DESC)", sums.join(", "))
}

const NAMES_QUERY: &str = "EVALUATE SELECTCOLUMNS(Items, \"id\", Items[Item Id], \"name\", Items[Item name], \"kind\", Items[Item kind], \"ws\", Items[Workspace name])";

fn text(r: &Row, key: &str) -> Option<String> {
    r.get(key).and_then(Value::as_str).map(str::to_string).filter(|s| !s.is_empty())
}

fn num(r: &Row, key: &str) -> Option<f64> {
    r.get(key).and_then(Value::as_f64)
}

fn fixed(v: Option<f64>) -> Option<String> {
    v.map(|v| format!("{v:.2}"))
}

/// `2026-12-13` of `2026-12-13T00:00:00`.
fn day(r: &Row, key: &str) -> Option<String> {
    r.get(key).and_then(Value::as_str).and_then(|s| s.get(..10)).map(str::to_string)
}

/// One row per day, oldest first.
fn day_rows(days: &[Row], hours: &[Row]) -> Vec<Vec<Option<String>>> {
    let mut by_day: HashMap<String, (f64, usize, f64)> = HashMap::new();
    for h in hours {
        let (Some(d), Some(avg)) = (day(h, &format!("{SUMMARY}[Timestamp]")), num(h, "[avg]")) else { continue };
        let e = by_day.entry(d).or_default();
        e.0 += avg;
        e.1 += 1;
        e.2 = e.2.max(num(h, "[peak]").unwrap_or(0.0));
    }
    let mut rows: Vec<Vec<Option<String>>> = days
        .iter()
        .filter_map(|r| {
            let d = day(r, &format!("{METRICS}[Date]"))?;
            let p = by_day.get(&d);
            // no value for the workspace means that it used nothing that day
            Some(vec![Some(d), fixed(Some(num(r, "[cu]").unwrap_or(0.0))), fixed(Some(num(r, "[ws]").unwrap_or(0.0))), fixed(p.map(|p| p.0 / p.1 as f64)), fixed(p.map(|p| p.2))])
        })
        .collect();
    rows.sort();
    rows
}

/// The items that used the most, with names from the app's list and then from `workspaces`.
fn item_rows(items: &[Row], names: &[Row], workspaces: &[Workspace], total: f64) -> Vec<Vec<Option<String>>> {
    let names: HashMap<String, &Row> = names.iter().filter_map(|r| Some((text(r, "[id]")?.to_lowercase(), r))).collect();
    let mut items: Vec<&Row> = items.iter().collect();
    items.sort_by(|a, b| num(b, "[cu]").unwrap_or(0.0).total_cmp(&num(a, "[cu]").unwrap_or(0.0)));
    items
        .into_iter()
        .map(|r| {
            let id = text(r, &format!("{METRICS}[Item Id]"));
            let ws = text(r, &format!("{METRICS}[Workspace Id]"));
            let n = id.as_ref().and_then(|i| names.get(&i.to_lowercase()));
            let ws_name = n.and_then(|n| text(n, "[ws]")).or_else(|| workspaces.iter().find(|w| ws.as_ref().is_some_and(|i| w.id.eq_ignore_ascii_case(i))).map(|w| w.display_name.clone())).or(ws);
            let whole = |k: &str| Some(format!("{:.0}", num(r, k).unwrap_or(0.0)));
            let cu = num(r, "[cu]").unwrap_or(0.0);
            vec![
                ws_name,
                n.and_then(|n| text(n, "[name]")).or_else(|| Some("(not in the app's list yet)".into())),
                n.and_then(|n| text(n, "[kind]")),
                fixed(Some(cu)),
                fixed((total > 0.0).then(|| cu / total * 100.0)),
                fixed(num(r, "[dur]")),
                whole("[ops]"),
                whole("[failed]"),
                whole("[rejected]"),
                fixed(Some(num(r, "[throttled]").unwrap_or(0.0))),
                id,
            ]
        })
        .collect()
}

/// Why one copy of the app gave no figures, least useful first: with several copies, the last
/// one here is shown.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Miss {
    OtherCapacity(String),
    Failed(String),
    Refused(String),
    Changed(String),
}

impl Miss {
    fn from_error(e: TabularError, source: &str) -> Miss {
        match e {
            TabularError::Unauthorized(..) => Miss::Refused(format!(
                "Your account can see the Capacity Metrics app in the workspace {source}, but can't query its semantic model. That needs Build permission on the model \"Fabric Capacity Metrics\", and the tenant setting \"Dataset Execute Queries REST API\". Ask the app's owner for the permission, and a Fabric administrator about the setting."
            )),
            TabularError::Throttled { .. } => Miss::Failed("Power BI limits how many queries you can send in a minute. Wait a minute, then try again.".into()),
            e => Miss::Failed(format!("The Capacity Metrics app in the workspace {source} didn't answer: {e}")),
        }
    }

    fn sentence(self) -> String {
        match self {
            Miss::Failed(s) | Miss::Refused(s) | Miss::OtherCapacity(s) | Miss::Changed(s) => s,
        }
    }
}

const NO_CAPACITY: &str = "This workspace isn't on a Fabric or Premium capacity, so it has no CU use to show.";
const NO_APP: &str = "Cobalt found no Capacity Metrics app in the workspaces you can open. The CU figures are only in that app. Ask a capacity administrator for access to its workspace, or to install it: search for \"Microsoft Fabric Capacity Metrics\" in AppSource.";

/// A sentence as comment lines that fit beside an open sidebar.
pub fn comment(text: &str) -> String {
    let mut out = String::from("--");
    let mut len = 2;
    for word in text.split_whitespace() {
        let n = word.chars().count() + 1;
        if len + n > 100 && len > 2 {
            out.push_str("\n--");
            len = 2;
        }
        out.push(' ');
        out.push_str(word);
        len += n;
    }
    out
}

/// The report for `workspace`, or the sentence that says why there is none.
pub async fn usage(fabric: &FabricClient, power_bi: &PowerBiClient, workspace: &Workspace, all: &[Workspace]) -> Result<Usage, String> {
    // the ids go into the query text, so they have to be ids
    let guid = |s: &str| uuid::Uuid::parse_str(s).ok().map(|u| u.to_string().to_uppercase());
    let Some(capacity) = workspace.capacity_id.as_deref().and_then(guid) else { return Err(NO_CAPACITY.into()) };
    let Some(ws_id) = guid(&workspace.id) else { return Err("This workspace has an id that Cobalt can't read.".into()) };
    // the app's own workspace keeps its name in most installs, so look there first
    let (named, others): (Vec<&Workspace>, Vec<&Workspace>) = all.iter().partition(|w| is_metrics_name(&w.display_name));
    let mut misses: Vec<Miss> = Vec::new();
    let mut unlisted = 0usize;
    for group in std::iter::once(&named[..]).chain(others.chunks(8)).filter(|g| !g.is_empty()) {
        let lists = futures_util::future::join_all(group.iter().map(|w| fabric.list_items(&w.id, Some("SemanticModel")))).await;
        for (w, list) in group.iter().zip(lists) {
            let Ok(models) = list else {
                unlisted += 1;
                continue;
            };
            for m in models.iter().filter(|m| is_metrics_name(&m.display_name)) {
                match read_model(power_bi, w, m, &capacity, &ws_id, all).await {
                    Ok(u) => return Ok(u),
                    Err(e) => misses.push(e),
                }
            }
        }
    }
    Err(match misses.into_iter().max() {
        Some(m) => m.sentence(),
        None if unlisted > 0 => format!("{NO_APP} Cobalt couldn't read {unlisted} of your workspaces, so it may be in one of those."),
        None => NO_APP.into(),
    })
}

async fn read_model(client: &PowerBiClient, ws: &Workspace, model: &FabricItem, capacity: &str, for_workspace: &str, all: &[Workspace]) -> Result<Usage, Miss> {
    let source = ws.display_name.as_str();
    let run = |q: String| async move { client.execute_json(&ws.id, &model.id, &q).await.map_err(|e| Miss::from_error(e, source)) };
    let missing = missing_columns(&run("EVALUATE INFO.VIEW.COLUMNS()".into()).await?);
    if !missing.is_empty() {
        return Err(Miss::Changed(format!(
            "The Capacity Metrics app in the workspace {source} is a version that Cobalt can't read. Microsoft can change its tables with any update. Missing: {}.",
            missing.join(", ")
        )));
    }
    let other = || Miss::OtherCapacity(format!("The Capacity Metrics app in the workspace {source} has no figures for this workspace's capacity. The app shows only the capacities that the person who connected it administers. Ask an administrator of this capacity for access to their app."));
    let capacities = run("EVALUATE Capacities".into()).await?;
    let Some(c) = capacities.iter().find(|r| text(r, "Capacities[Capacity Id]").is_some_and(|i| i.eq_ignore_ascii_case(capacity))) else { return Err(other()) };
    let (days, hours, items, names) = futures_util::future::try_join4(run(day_query(capacity, for_workspace)), run(percent_query(capacity)), run(item_query(capacity)), run(NAMES_QUERY.into())).await?;
    if days.is_empty() {
        return Err(other());
    }
    let total: f64 = days.iter().filter_map(|r| num(r, "[cu]")).sum();
    let about: Vec<String> = ["SKU", "State"].iter().filter_map(|k| text(c, &format!("Capacities[{k}]"))).collect();
    let name = text(c, "Capacities[Capacity name]").unwrap_or_else(|| capacity.to_string());
    Ok(Usage {
        capacity: if about.is_empty() { name } else { format!("{name} ({})", about.join(", ")) },
        source: source.to_string(),
        sets: vec![typed_table(&DAY_COLUMNS, day_rows(&days, &hours)), typed_table(&ITEM_COLUMNS, item_rows(&items, &names, all, total))],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rows(v: Value) -> Vec<Row> {
        v.as_array().unwrap().iter().map(|r| r.as_object().unwrap().clone()).collect()
    }

    #[test]
    fn days_take_their_percentages_from_the_hours() {
        let days = rows(json!([
            {"Metrics By Item And Day[Date]": "2026-12-14T00:00:00", "[cu]": 200.0, "[ws]": null},
            {"Metrics By Item And Day[Date]": "2026-12-13T00:00:00", "[cu]": 100.5, "[ws]": 20.0}
        ]));
        let hours = rows(json!([
            {"Usage Summary (Last 14 days)[Timestamp]": "2026-12-13T01:00:00", "[avg]": 10.0, "[peak]": 40.0},
            {"Usage Summary (Last 14 days)[Timestamp]": "2026-12-13T02:00:00", "[avg]": 20.0, "[peak]": 130.0},
            {"Usage Summary (Last 14 days)[Timestamp]": "2026-12-11T02:00:00", "[avg]": 90.0, "[peak]": 95.0}
        ]));
        let s = |v: &str| Some(v.to_string());
        assert_eq!(day_rows(&days, &hours), vec![vec![s("2026-12-13"), s("100.50"), s("20.00"), s("15.00"), s("130.00")], vec![s("2026-12-14"), s("200.00"), s("0.00"), None, None]]);
    }

    #[test]
    fn notes_wrap() {
        assert_eq!(comment("short"), "-- short");
        let c = comment(NO_APP);
        assert!(c.lines().count() > 2 && c.lines().all(|l| l.starts_with("-- ") && l.len() <= 100), "{c}");
        assert_eq!(c.replace("\n--", "").trim_start_matches("-- "), NO_APP);
    }

    #[test]
    fn a_changed_app_names_what_is_missing() {
        let mut have: Vec<Value> = NEEDED.iter().flat_map(|(t, c)| c.iter().map(move |c| json!({"[Table]": t, "[Name]": c}))).collect();
        assert!(missing_columns(&rows(Value::Array(have.clone()))).is_empty());
        have.retain(|r| r["[Name]"] != "Maximum CU %" && r["[Table]"] != "Capacities");
        assert_eq!(missing_columns(&rows(Value::Array(have))), ["Usage Summary (Last 14 days)[Maximum CU %]", "Capacities[Capacity Id]", "Capacities[Capacity name]", "Capacities[SKU]", "Capacities[State]"]);
    }
}
