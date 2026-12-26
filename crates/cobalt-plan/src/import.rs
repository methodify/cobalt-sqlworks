//! Other engines' plans in the showplan model: PostgreSQL `EXPLAIN (FORMAT JSON)` and DuckDB
//! `EXPLAIN (FORMAT JSON)`, with or without ANALYZE, so the graph, the operators table and the
//! findings work on them.
//!
//! Mapping notes:
//! - PostgreSQL counts rows and times per loop; the model's actual rows and elapsed time are
//!   totals over executions, so they are multiplied by `Actual Loops` (and `executions` is the
//!   loop count). Costs are the planner's own units.
//! - DuckDB has no costs. An estimated plan's operator cost is its estimated cardinality (the
//!   rows it handles); an analyzed plan's is its own time, which DuckDB reports per operator
//!   (so the operators are marked batch mode: their times do not include their children's).

use crate::error::PlanError;
use crate::model::*;
use crate::parse::finish_statement;
use serde_json::Value;

fn num(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(text).collect::<Vec<_>>().join(", "),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Every scalar (and list of scalars) of an object, as properties.
fn properties(o: &serde_json::Map<String, Value>, skip: &[&str]) -> Vec<(String, String)> {
    o.iter()
        .filter(|(k, v)| !skip.contains(&k.as_str()) && !matches!(v, Value::Object(_)) && !(matches!(v, Value::Array(a) if a.iter().any(|x| x.is_object()))))
        .map(|(k, v)| (k.clone(), text(v)))
        .collect()
}

// ───────────────────────────────── PostgreSQL ─────────────────────────────────

/// A PostgreSQL `EXPLAIN (FORMAT JSON)` document (the one-element array the server returns).
pub fn from_postgres_json(json: &str, statement_text: &str) -> Result<Plan, PlanError> {
    let v: Value = serde_json::from_str(json.trim()).map_err(|e| PlanError::Json(e.to_string()))?;
    let top = match &v {
        Value::Array(a) => a.first().cloned().unwrap_or(Value::Null),
        other => other.clone(),
    };
    let root = top.get("Plan").ok_or_else(|| PlanError::Json("no \"Plan\" in the EXPLAIN output".into()))?;
    let mut stmt = Statement {
        id: 1,
        text: statement_text.to_string(),
        statement_type: statement_text.split_whitespace().next().unwrap_or("SELECT").to_ascii_uppercase(),
        source: PlanSource::Postgres,
        ..Default::default()
    };
    let r = pg_node(root, None, &mut stmt.nodes);
    stmt.root = Some(r);
    stmt.subtree_cost = stmt.nodes[r].est_subtree_cost;
    stmt.est_rows = Some(stmt.nodes[r].est_rows);
    let planning = num(top.get("Planning Time"));
    let execution = num(top.get("Execution Time"));
    if let Some(p) = planning {
        stmt.compile_time_ms = Some(p.round() as u64);
        stmt.properties.push(("Planning Time (ms)".into(), format!("{p}")));
    }
    if let Some(e) = execution {
        stmt.query_time_ms = Some((e.round() as u64, e.round() as u64));
        stmt.properties.push(("Execution Time (ms)".into(), format!("{e}")));
    }
    if let Some(Value::Object(o)) = top.get("Settings") {
        for (k, v) in o {
            stmt.properties.push((format!("Settings.{k}"), text(v)));
        }
    }
    finish_statement(&mut stmt);
    Ok(Plan { statements: vec![stmt], source_xml: json.to_string(), version: String::new(), build: String::new(), source: PlanSource::Postgres })
}

fn pg_node(v: &Value, parent: Option<usize>, nodes: &mut Vec<Node>) -> usize {
    let index = nodes.len();
    let o = v.as_object().cloned().unwrap_or_default();
    let s = |k: &str| o.get(k).and_then(Value::as_str).map(str::to_string);
    let node_type = s("Node Type").unwrap_or_else(|| "Operator".into());
    // "Hash Join", "Seq Scan", "Aggregate (Hashed)": the strategy says which aggregate
    let physical = match (node_type.as_str(), s("Strategy")) {
        ("Aggregate", Some(st)) if st != "Plain" => format!("{st} Aggregate"),
        _ => node_type.clone(),
    };
    let logical = s("Join Type").map(|j| format!("{j} Join")).or_else(|| s("Partial Mode").map(|p| format!("{p} {node_type}"))).unwrap_or_else(|| node_type.clone());
    let loops = num(o.get("Actual Loops"));
    let mut n = Node {
        index,
        node_id: index as i32,
        parent,
        physical_op: physical,
        logical_op: logical,
        est_rows: num(o.get("Plan Rows")).unwrap_or(0.0),
        est_subtree_cost: num(o.get("Total Cost")).unwrap_or(0.0),
        parallel: false, // per-loop figures: compare like a serial operator
        avg_row_size: num(o.get("Plan Width")).map(|w| w as u32),
        ..Default::default()
    };
    if s("Relation Name").is_some() || s("Index Name").is_some() || s("CTE Name").is_some() || s("Function Name").is_some() {
        n.object = Some(PlanObject {
            schema: s("Schema"),
            table: s("Relation Name").or_else(|| s("CTE Name")).or_else(|| s("Function Name")),
            index: s("Index Name"),
            alias: s("Alias").filter(|a| Some(a) != s("Relation Name").as_ref()),
            ..Default::default()
        });
    }
    let filters: Vec<String> = ["Filter", "Join Filter"].iter().filter_map(|k| s(k)).collect();
    n.predicate = (!filters.is_empty()).then(|| filters.join(" AND "));
    let conds: Vec<String> = ["Index Cond", "Hash Cond", "Merge Cond", "Recheck Cond", "TID Cond"].iter().filter_map(|k| s(k).map(|c| format!("{k}: {c}"))).collect();
    n.seek_predicates = (!conds.is_empty()).then(|| conds.join("; "));
    if let Some(Value::Array(out)) = o.get("Output") {
        n.output_list = out.iter().map(text).collect();
    }
    if let Some(loops) = loops {
        let per_loop_rows = num(o.get("Actual Rows")).unwrap_or(0.0);
        let total_ms = num(o.get("Actual Total Time")).unwrap_or(0.0) * loops;
        let removed = num(o.get("Rows Removed by Filter")).map(|r| r * loops);
        let rows = (per_loop_rows * loops).round() as u64;
        let hit = num(o.get("Shared Hit Blocks"));
        let read = num(o.get("Shared Read Blocks"));
        n.actual = Some(ActualStats {
            rows,
            rows_read: removed.map(|r| rows + r.round() as u64),
            executions: loops.round() as u64,
            elapsed_ms: total_ms.round() as u64,
            elapsed_exact_ms: Some(total_ms),
            logical_reads: match (hit, read) {
                (None, None) => None,
                (h, r) => Some((h.unwrap_or(0.0) + r.unwrap_or(0.0)) as u64),
            },
            physical_reads: read.map(|r| r as u64),
            threads: 1,
            execution_mode: Some("Row".into()),
            ..Default::default()
        });
    }
    // a sort or hash that went to disk is the spill the findings look for
    if s("Sort Space Type").as_deref() == Some("Disk") {
        n.warnings.push(Warning {
            kind: WarningKind::SortSpill,
            detail: format!("Sort Method={}, Sort Space Used={} kB", s("Sort Method").unwrap_or_default(), num(o.get("Sort Space Used")).unwrap_or(0.0)),
        });
    }
    if num(o.get("Hash Batches")).is_some_and(|b| b > 1.0) {
        n.warnings.push(Warning {
            kind: WarningKind::HashSpill,
            detail: format!("Hash Batches={}, Original Hash Batches={}, Peak Memory Usage={} kB", num(o.get("Hash Batches")).unwrap_or(0.0), num(o.get("Original Hash Batches")).unwrap_or(0.0), num(o.get("Peak Memory Usage")).unwrap_or(0.0)),
        });
    }
    n.properties = properties(&o, &["Plans"]);
    nodes.push(n);
    if let Some(Value::Array(kids)) = o.get("Plans") {
        for k in kids {
            let c = pg_node(k, Some(index), nodes);
            nodes[index].children.push(c);
        }
    }
    index
}

// ───────────────────────────────── DuckDB ─────────────────────────────────

/// A DuckDB `EXPLAIN (FORMAT JSON)` (an array of operators) or `EXPLAIN (ANALYZE, FORMAT JSON)`
/// (a profile object whose operator tree hangs under `operator`, or under `children` before DuckDB
/// 2.0, which also named most of the measures differently).
pub fn from_duckdb_json(json: &str, statement_text: &str) -> Result<Plan, PlanError> {
    let v: Value = serde_json::from_str(json.trim()).map_err(|e| PlanError::Json(e.to_string()))?;
    let mut stmt = Statement {
        id: 1,
        text: statement_text.to_string(),
        statement_type: statement_text.split_whitespace().next().unwrap_or("SELECT").to_ascii_uppercase(),
        source: PlanSource::DuckDb,
        ..Default::default()
    };
    let query = v.get("query").filter(|_| v.get("operator").is_some());
    let analyzed = v.is_object() && (query.is_some() || v.get("latency").is_some());
    let root_val = if analyzed {
        // profile → RESULT_COLLECTOR (2.0) → EXPLAIN_ANALYZE → the query's root operator
        let mut cur = v.get(if query.is_some() { "operator" } else { "children" }).and_then(|c| c.get(0)).cloned();
        while let Some(c) = &cur {
            if ["type", "operator_type", "operator_name"].iter().any(|k| matches!(c.get(*k).and_then(Value::as_str), Some("EXPLAIN_ANALYZE" | "RESULT_COLLECTOR"))) {
                cur = c.get("children").and_then(|k| k.get(0)).cloned();
            } else {
                break;
            }
        }
        cur
    } else {
        match &v {
            Value::Array(a) => a.first().cloned(),
            Value::Object(_) => Some(v.clone()),
            _ => None,
        }
    };
    let root_val = root_val.ok_or_else(|| PlanError::Json("no operators in the EXPLAIN output".into()))?;
    let r = duck_node(&root_val, None, &mut stmt.nodes, analyzed);
    stmt.root = Some(r);
    // costs: own cost per operator → subtree sums
    fn subtree(nodes: &mut Vec<Node>, i: usize) -> f64 {
        let kids = nodes[i].children.clone();
        let below: f64 = kids.iter().map(|&c| subtree(nodes, c)).sum();
        nodes[i].est_subtree_cost += below;
        nodes[i].est_subtree_cost
    }
    subtree(&mut stmt.nodes, r);
    stmt.subtree_cost = stmt.nodes[r].est_subtree_cost;
    stmt.est_rows = Some(stmt.nodes[r].est_rows);
    if analyzed {
        let latency_ms = num(query.map_or(v.get("latency"), |q| q.get("total_time"))).unwrap_or(0.0) * 1000.0;
        let cpu_ms = num(query.unwrap_or(&v).get("cpu_time")).unwrap_or(0.0) * 1000.0;
        stmt.query_time_ms = Some((cpu_ms.round() as u64, latency_ms.round() as u64));
        // 2.0 groups its measures: these are the ones about the query as a whole
        let groups = if query.is_some() { vec![query, v.get("system"), v.get("io")] } else { vec![Some(&v)] };
        for o in groups.into_iter().flatten().filter_map(Value::as_object) {
            stmt.properties.extend(properties(o, &["children", "query_name", "sql"]));
        }
    }
    finish_statement(&mut stmt);
    Ok(Plan { statements: vec![stmt], source_xml: json.to_string(), version: String::new(), build: String::new(), source: PlanSource::DuckDb })
}

fn duck_name(raw: &str) -> String {
    // HASH_GROUP_BY → Hash Group By; SEQ_SCAN → Seq Scan
    raw.split(['_', ' '])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let lower = w.to_ascii_lowercase();
            let mut c = lower.chars();
            match c.next() {
                Some(f) => f.to_ascii_uppercase().to_string() + c.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn duck_node(v: &Value, parent: Option<usize>, nodes: &mut Vec<Node>, analyzed: bool) -> usize {
    let index = nodes.len();
    let o = v.as_object().cloned().unwrap_or_default();
    let extra = o.get("extra_info").and_then(Value::as_object).cloned().unwrap_or_default();
    let ex = |k: &str| extra.get(k).map(text).filter(|s| !s.is_empty());
    let raw = o.get("operator_name").or_else(|| o.get("name")).or_else(|| o.get("operator_type")).and_then(Value::as_str).unwrap_or("OPERATOR").trim().to_string();
    let mut physical = duck_name(&raw);
    // DuckDB's scan of a table: read as a table scan
    if physical == "Seq Scan" || physical == "Table Scan" {
        physical = "Seq Scan".into();
    }
    let est = ex("Estimated Cardinality").and_then(|s| s.parse::<f64>().ok());
    let mut n = Node {
        index,
        node_id: index as i32,
        parent,
        logical_op: ex("Join Type").map(|j| format!("{} Join", duck_name(&j))).unwrap_or_else(|| physical.clone()),
        physical_op: physical,
        est_rows: est.unwrap_or(0.0),
        execution_mode: Some("Batch".into()),
        ..Default::default()
    };
    if let Some(t) = ex("Table") {
        // shop.main.orders → schema main, table orders
        let parts: Vec<&str> = t.split('.').collect();
        let (schema, table) = match parts.as_slice() {
            [.., s, t] => (Some(s.to_string()), t.to_string()),
            [t] => (None, t.to_string()),
            _ => (None, t.clone()),
        };
        n.object = Some(PlanObject { schema, table: Some(table), ..Default::default() });
    }
    n.predicate = ex("Filters").or_else(|| ex("Filter"));
    n.seek_predicates = ex("Conditions");
    if analyzed {
        let either = |old: &str, new: &str| num(o.get(old).or_else(|| o.get(new)));
        let rows = either("operator_cardinality", "intermediate_rows").unwrap_or(0.0) as u64;
        let scanned = either("operator_rows_scanned", "rows_scanned").filter(|r| *r > 0.0).map(|r| r as u64);
        let own_ms = either("operator_timing", "timing").unwrap_or(0.0) * 1000.0;
        n.actual = Some(ActualStats {
            rows,
            // a filtered scan reads more rows than it returns
            rows_read: scanned.filter(|_| n.predicate.is_some()),
            executions: 1,
            elapsed_ms: own_ms.round() as u64,
            elapsed_exact_ms: Some(own_ms),
            cpu_ms: (either("cpu_time", "timing").unwrap_or(0.0) * 1000.0).round() as u64,
            threads: 1,
            execution_mode: Some("Batch".into()),
            ..Default::default()
        });
        n.est_subtree_cost = own_ms; // the share of time is the share of cost
    } else {
        n.est_subtree_cost = est.unwrap_or(0.0).max(1.0);
    }
    if !analyzed && est.is_none() {
        // operators without an estimate (aggregates, projections over them): pass the child's along
        n.est_rows = 0.0;
    }
    let mut props = properties(&extra, &[]);
    props.extend(properties(&o, &["children", "extra_info", "name", "operator_name"]));
    n.properties = props;
    nodes.push(n);
    if let Some(Value::Array(kids)) = o.get("children") {
        for k in kids {
            let c = duck_node(k, Some(index), nodes, analyzed);
            nodes[index].children.push(c);
        }
    }
    // an operator with no estimate shows its first child's
    if est.is_none() {
        if let Some(&c) = nodes[index].children.first() {
            nodes[index].est_rows = nodes[c].est_rows;
        }
    }
    index
}

#[cfg(test)]
mod tests {
    use super::*;

    const PG: &str = include_str!("../tests/fixtures/pg_analyze.json");
    const DUCK_EST: &str = include_str!("../tests/fixtures/duckdb_estimated.json");
    const DUCK_AN: &str = include_str!("../tests/fixtures/duckdb_analyze.json");

    #[test]
    fn postgres_analyze() {
        let p = from_postgres_json(PG, "SELECT b.id, count(*) FROM big b …").unwrap();
        let s = &p.statements[0];
        assert_eq!(s.source, PlanSource::Postgres);
        assert!(s.is_actual);
        assert_eq!(s.nodes[s.root.unwrap()].physical_op, "Limit");
        let scan = s.nodes.iter().find(|n| n.physical_op == "Seq Scan").unwrap();
        assert_eq!(scan.object.as_ref().unwrap().table.as_deref(), Some("big"));
        assert_eq!(scan.predicate.as_deref(), Some("((id % 7) = 1)"));
        let a = scan.actual.as_ref().unwrap();
        assert_eq!((a.rows, a.executions, a.rows_read), (28572, 2, Some(200000)));
        let ios = s.nodes.iter().find(|n| n.physical_op == "Index Only Scan").unwrap();
        assert_eq!(ios.actual.as_ref().unwrap().executions, 28572);
        assert!(ios.seek_predicates.as_deref().unwrap().contains("id = b.id"));
        assert!(s.nodes.iter().any(|n| n.physical_op == "Sorted Aggregate"));
        let total: f64 = s.nodes.iter().map(|n| n.cost_pct).sum();
        assert!((total - 100.0).abs() < 1.0, "{total}");
        assert!(s.query_time_ms.is_some_and(|(c, e)| c == e && e > 0));
    }

    #[test]
    fn duckdb_estimated() {
        let p = from_duckdb_json(DUCK_EST, "SELECT …").unwrap();
        let s = &p.statements[0];
        assert!(!s.is_actual);
        assert_eq!(s.nodes[s.root.unwrap()].physical_op, "Top N");
        let scans: Vec<&Node> = s.nodes.iter().filter(|n| n.physical_op == "Seq Scan").collect();
        assert_eq!(scans.len(), 2);
        assert_eq!(scans[0].object.as_ref().unwrap().table_name(), "main.orders");
        assert_eq!(scans[0].est_rows, 400.0);
        assert!(s.nodes.iter().any(|n| n.physical_op == "Hash Join" && n.logical_op == "Inner Join"));
    }

    #[test]
    fn duckdb_analyzed() {
        let p = from_duckdb_json(DUCK_AN, "SELECT …").unwrap();
        let s = &p.statements[0];
        assert!(s.is_actual);
        assert_eq!(s.nodes[s.root.unwrap()].physical_op, "Top N", "the EXPLAIN_ANALYZE wrapper is skipped");
        let scan = s.nodes.iter().find(|n| n.physical_op == "Seq Scan" && n.predicate.is_some()).unwrap();
        assert!(scan.actual.as_ref().unwrap().rows > 0);
        assert!(s.query_time_ms.is_some());
    }

    #[test]
    fn duckdb_2_analyzed() {
        let p = from_duckdb_json(include_str!("../tests/fixtures/duckdb2_analyze.json"), "SELECT …").unwrap();
        let s = &p.statements[0];
        assert!(s.is_actual);
        assert_eq!(s.nodes[s.root.unwrap()].physical_op, "Top N", "the wrappers are skipped");
        let scan = s.nodes.iter().find(|n| n.object.as_ref().is_some_and(|o| o.table_name() == "shop.orders")).unwrap();
        let a = scan.actual.as_ref().unwrap();
        assert_eq!((a.rows, a.rows_read, scan.predicate.as_deref()), (32088, Some(50000), Some("(amount > 20.0)")));
        assert!(a.elapsed_exact_ms.unwrap() > 0.0);
        assert!(s.query_time_ms.is_some_and(|(cpu, all)| cpu > 0 && all >= cpu));
        assert!(!s.properties.is_empty());
        let total: f64 = s.nodes.iter().map(|n| n.cost_pct).sum();
        assert!((total - 100.0).abs() < 1.0, "{total}");
    }

    #[test]
    fn findings_run_on_imported_plans() {
        let p = from_postgres_json(PG, "SELECT …").unwrap();
        let ins = crate::insights::analyze(&p.statements[0]);
        assert!(!ins.verdict.is_empty());
        // the scan's estimate (588 a loop) against 14,286 a loop starts the estimate error
        let e = ins.findings.iter().find(|f| f.kind == crate::insights::FindingKind::EstimateError).expect("estimate error");
        assert!(e.title.starts_with("Seq Scan"), "{}", e.title);
        assert_eq!(e.sql.as_deref(), Some("ANALYZE big;"));
    }
}
