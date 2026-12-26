//! The capacity usage report against a stand-in for Fabric and Power BI: the figures, and each
//! reason why there are none. Nothing here signs in.

use cobalt_fabric::{FabricClient, Workspace};
use cobalt_results::CellFormatter;
use cobalt_tabular::PowerBiClient;
use cobalt_workbench::capacity::usage;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

const CAP: &str = "aaaaaaaa-0000-0000-0000-00000000000c";
const SALES: &str = "11111111-0000-0000-0000-000000000001";
const APP: &str = "22222222-0000-0000-0000-000000000002";
const APP2: &str = "33333333-0000-0000-0000-000000000003";

/// What the stand-in's models do.
#[derive(Clone, Copy, PartialEq)]
enum Model {
    Works,
    OtherCapacity,
    Refuses,
    Changed,
    NoRows,
}

fn ws(id: &str, name: &str, capacity: Option<&str>) -> Workspace {
    serde_json::from_value(json!({"id": id, "displayName": name, "type": "Workspace", "capacityId": capacity})).unwrap()
}

/// `models`: the workspaces that hold a copy of the app. Returns the address and the queries seen.
fn stand_in(models: Vec<(&'static str, Model)>) -> (String, Arc<Mutex<Vec<String>>>) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://{}", server.server_addr().to_ip().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for mut req in server.incoming_requests() {
            let url = req.url().to_string();
            let (status, body) = if url.starts_with("/workspaces/") {
                let id = url.split('/').nth(2).unwrap();
                let mut items = vec![json!({"id": "m0", "workspaceId": id, "displayName": "Report Usage Metrics Model", "type": "SemanticModel"})];
                if models.iter().any(|(w, _)| *w == id) {
                    items.push(json!({"id": "m1", "workspaceId": id, "displayName": "Fabric Capacity Metrics", "type": "SemanticModel"}));
                }
                (200, json!({ "value": items }))
            } else {
                let model = models.iter().find(|(w, _)| url == format!("/groups/{w}/datasets/m1/executeQueries")).map(|(_, m)| *m);
                let mut text = String::new();
                req.as_reader().read_to_string(&mut text).unwrap();
                let q = serde_json::from_str::<Value>(&text).unwrap()["queries"][0]["query"].as_str().unwrap().to_string();
                log.lock().unwrap().push(q.clone());
                match model {
                    None => (404, json!({})),
                    Some(Model::Refuses) => (401, json!({})),
                    Some(m) => (200, json!({"results": [{"tables": [{"rows": answer(&q, m)}]}]})),
                }
            };
            let _ = req.respond(tiny_http::Response::from_string(body.to_string()).with_status_code(status));
        }
    });
    (base, seen)
}

fn answer(q: &str, model: Model) -> Value {
    if q.contains("INFO.VIEW.COLUMNS") {
        let mut rows = Vec::new();
        for (t, cols) in [
            ("Metrics By Item And Day", &["Date", "Workspace Id", "Item Id", "CU (s)", "Duration (s)", "Operations", "Failed operations", "Rejected operations", "Throttling (min)"][..]),
            ("Usage Summary (Last 14 days)", &["Timestamp", "Average CU %", "Maximum CU %"]),
            ("Items", &["Item Id", "Item name", "Item kind", "Workspace name"]),
            ("Capacities", &["Capacity Id", "Capacity name", "SKU", "State"]),
        ] {
            rows.extend(cols.iter().filter(|c| model != Model::Changed || **c != "CU (s)").map(|c| json!({"[Table]": t, "[Name]": c})));
        }
        return Value::Array(rows);
    }
    if q == "EVALUATE Capacities" {
        let id = if model == Model::OtherCapacity { APP.to_uppercase() } else { CAP.to_uppercase() };
        return json!([{"Capacities[Capacity Id]": id, "Capacities[Capacity name]": "Contoso", "Capacities[SKU]": "F64", "Capacities[State]": "Active"}]);
    }
    if q.contains("SELECTCOLUMNS(Items") {
        return json!([{"[id]": "ITEM-A", "[name]": "Load sales", "[kind]": "SynapseNotebook", "[ws]": "Sales"}]);
    }
    // like the real model, nothing without the capacity
    if model == Model::NoRows || !q.contains(&format!("DEFINE MPARAMETER CapacitiesList = {{\"{}\"}}", CAP.to_uppercase())) {
        return json!([]);
    }
    if q.contains("TOPN(50") {
        return json!([
            {"Metrics By Item And Day[Workspace Id]": SALES.to_uppercase(), "Metrics By Item And Day[Item Id]": "ITEM-B", "[cu]": 100.0, "[dur]": 5.5, "[ops]": 2, "[failed]": null, "[rejected]": 0, "[throttled]": 0.0},
            {"Metrics By Item And Day[Workspace Id]": SALES.to_uppercase(), "Metrics By Item And Day[Item Id]": "ITEM-A", "[cu]": 300.0, "[dur]": 50.0, "[ops]": 7, "[failed]": 1, "[rejected]": 0, "[throttled]": 1.25}
        ]);
    }
    if q.contains("Usage Summary") {
        return json!([{"Usage Summary (Last 14 days)[Timestamp]": "2026-12-13T01:00:00", "[avg]": 27.5, "[peak]": 155.8}]);
    }
    json!([{"Metrics By Item And Day[Date]": "2026-12-13T00:00:00", "[cu]": 400.0, "[ws]": 40.0}])
}

async fn report(capacity: Option<&str>, models: Vec<(&'static str, Model)>) -> (Result<cobalt_workbench::capacity::Usage, String>, Vec<String>) {
    let (base, seen) = stand_in(models);
    let all = [ws(SALES, "Sales", capacity), ws(APP, "Microsoft Fabric Capacity Metrics", None), ws(APP2, "Admin tools", None)];
    let r = usage(&FabricClient::with_base(&base, "t"), &PowerBiClient::with_base(&base, "t".into()), &all[0], &all).await;
    let seen = seen.lock().unwrap().clone();
    (r, seen)
}

fn cells(rs: &cobalt_results::ResultSet) -> Vec<Vec<String>> {
    let f = CellFormatter::default();
    (0..rs.row_count()).map(|r| (0..rs.columns.len()).map(|c| rs.cell_text_global(r, c, &f).to_string()).collect()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_figures() {
    // the copy in the app's own workspace covers another capacity; the renamed one covers this one
    let (r, seen) = report(Some(CAP), vec![(APP, Model::OtherCapacity), (APP2, Model::Works)]).await;
    let u = r.unwrap();
    assert_eq!((u.capacity.as_str(), u.source.as_str(), u.sets.len()), ("Contoso (F64, Active)", "Admin tools", 2));
    let days = cells(&u.sets[0]);
    assert_eq!(days.len(), 1);
    assert_eq!(days[0][0], "2026-12-13");
    let n: Vec<f64> = days[0][1..].iter().map(|v| v.parse().unwrap()).collect();
    assert_eq!(n, [400.0, 40.0, 27.5, 155.8]);
    assert_eq!(days[0][3], "27.50");
    let items = cells(&u.sets[1]);
    assert_eq!(items.len(), 2);
    assert_eq!(items[0][..3], ["Sales", "Load sales", "SynapseNotebook"]);
    assert_eq!((items[0][4].parse::<f64>().unwrap(), items[0][6].as_str(), items[0][7].as_str()), (75.0, "7", "1"));
    // an item the app hasn't listed keeps its CU, its workspace, and its id
    assert_eq!((items[1][0].as_str(), items[1][1].as_str(), items[1][10].as_str()), ("Sales", "(not in the app's list yet)", "ITEM-B"));
    assert!(seen.iter().all(|q| q.starts_with("EVALUATE ") || q.starts_with("DEFINE MPARAMETER ")), "{seen:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn why_there_are_none() {
    let why = |c, m| async move { report(c, m).await.0.err().expect("no figures") };
    assert!(why(None, vec![(APP, Model::Works)]).await.contains("isn't on a Fabric or Premium capacity"));
    assert!(why(Some(CAP), vec![]).await.contains("found no Capacity Metrics app"));
    assert!(why(Some(CAP), vec![(APP, Model::OtherCapacity)]).await.contains("no figures for this workspace's capacity"));
    assert!(why(Some(CAP), vec![(APP, Model::NoRows)]).await.contains("no figures for this workspace's capacity"));
    assert!(why(Some(CAP), vec![(APP, Model::Refuses), (APP2, Model::OtherCapacity)]).await.contains("Build permission"));
    let changed = why(Some(CAP), vec![(APP, Model::Changed)]).await;
    assert!(changed.contains("Missing: Metrics By Item And Day[CU (s)]."), "{changed}");
}
