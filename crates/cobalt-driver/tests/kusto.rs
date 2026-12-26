//! The Kusto connection against a stand-in for a cluster, and against a real one with
//! `COBALT_TEST_KUSTO=https://cluster/database` and `COBALT_TEST_KUSTO_TOKEN` (a file with an
//! access token). The real one needs the tables of `tests/seed_eventhouse.kql`; the test adds and
//! drops objects whose names start with `cobalt_test_`.

use arrow::array::AsArray;
use arrow::datatypes::Int64Type;
use cobalt_core::*;
use cobalt_driver::kusto::KustoDriver;
use cobalt_driver::{Connection, Driver, DriverError, ScriptKind, StreamItem};
use futures_util::StreamExt;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

#[derive(Default)]
struct Got {
    sets: Vec<(Vec<String>, u64)>,
    messages: Vec<ServerMessage>,
    batches: Vec<arrow::array::RecordBatch>,
    error: Option<ServerMessage>,
    cancelled: bool,
}

#[tokio::test]
async fn a_plan_request_runs_nothing() {
    let (at, seen) = stand_in().await;
    let mut c = connect(&at, |_| {}).await.unwrap();
    let n = seen.csl().len();
    let opts = ExecOptions { plan: PlanMode::Estimated, ..Default::default() };
    assert!(c.execute(".drop table T", &opts).await.is_err());
    assert_eq!(seen.csl().len(), n);
}

async fn run(c: &mut dyn Connection, kql: &str) -> Got {
    run_with(c, kql, &ExecOptions::default()).await
}

async fn run_with(c: &mut dyn Connection, kql: &str, opts: &ExecOptions) -> Got {
    let mut got = Got::default();
    let mut s = c.execute(kql, opts).await.unwrap();
    let mut done = false;
    while let Some(i) = s.next().await {
        match i {
            StreamItem::ResultSetStart { columns } => got.sets.push((columns.into_iter().map(|c| c.name).collect(), 0)),
            StreamItem::Rows(b) => got.batches.push(b),
            StreamItem::ResultSetEnd { rows } => got.sets.last_mut().unwrap().1 = rows,
            StreamItem::Message(m) => got.messages.push(m),
            StreamItem::RowsAffected(_) => {}
            StreamItem::Done { error, cancelled } => {
                got.error = error;
                got.cancelled = cancelled;
                done = true;
            }
        }
    }
    assert!(done, "the stream ended without Done");
    got
}

// ---------------------------------------------------------------------------------------------
// The stand-in
// ---------------------------------------------------------------------------------------------

#[derive(Default)]
struct Seen(parking_lot::Mutex<Vec<(String, serde_json::Value, String)>>);

impl Seen {
    fn csl(&self) -> Vec<String> {
        self.0.lock().iter().map(|(_, b, _)| b["csl"].as_str().unwrap_or("").to_string()).collect()
    }
}

const HEAD: &str = "[{\"FrameType\":\"DataSetHeader\",\"Version\":\"v2.0\"}\n,{\"FrameType\":\"TableHeader\",\"TableId\":1,\"TableKind\":\"PrimaryResult\",\"TableName\":\"PrimaryResult\",\"Columns\":[{\"ColumnName\":\"id\",\"ColumnType\":\"long\"}]}\n";

async fn answer(mut s: TcpStream, seen: Arc<Seen>) {
    let mut buf = Vec::new();
    let (head, body_at, len) = loop {
        let mut b = [0u8; 4096];
        let n = s.read(&mut b).await.unwrap_or(0);
        if n == 0 {
            return;
        }
        buf.extend_from_slice(&b[..n]);
        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buf[..p]).to_string();
            let len: usize = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap())).unwrap_or(0);
            break (head, p + 4, len);
        }
    };
    while buf.len() < body_at + len {
        let mut b = [0u8; 4096];
        let n = s.read(&mut b).await.unwrap();
        buf.extend_from_slice(&b[..n]);
    }
    let body: serde_json::Value = serde_json::from_slice(&buf[body_at..]).unwrap();
    let csl = body["csl"].as_str().unwrap().to_string();
    let path = head.split(' ').nth(1).unwrap().to_string();
    seen.0.lock().push((path.clone(), body, head));
    let mut status = "200 OK";
    let mut extra = String::new();
    let mut parts: Vec<(u64, String)> = Vec::new();
    let end = ",{\"FrameType\":\"DataSetCompletion\",\"HasErrors\":false,\"Cancelled\":false}\n]";
    let rows = |r: &str| format!(",{{\"FrameType\":\"TableFragment\",\"TableFragmentType\":\"DataAppend\",\"TableId\":1,\"Rows\":[{r}]}}\n");
    let finish = ",{\"FrameType\":\"TableCompletion\",\"TableId\":1,\"RowCount\":0}\n";
    match (path.as_str(), csl.as_str()) {
        ("/v1/rest/mgmt", ".show databases") => parts.push((0, r#"{"Tables":[{"TableName":"Table_0","Columns":[{"ColumnName":"DatabaseName"},{"ColumnName":"DatabaseAccessMode"},{"ColumnName":"PrettyName"}],"Rows":[["1a2b","ReadWrite","Sales"],["plain","ReadOnly",""]]}]}"#.into())),
        ("/v1/rest/mgmt", ".show version") => parts.push((0, r#"{"Tables":[{"Columns":[{"ColumnName":"BuildVersion"},{"ColumnName":"ServiceOffering"}],"Rows":[["1.2.3","{\"Type\":\"Microsoft Fabric Eventhouse\"}"]]}]}"#.into())),
        ("/v1/rest/mgmt", c) if c.starts_with(".ingest") && c.contains("refuse me") => {
            status = "400 Bad Request";
            parts.push((0, r#"{"error":{"@message":"No room"}}"#.into()));
        }
        ("/v1/rest/mgmt", c) if c.starts_with(".ingest") => parts.push((0, r#"{"Tables":[{"Columns":[{"ColumnName":"ExtentId"}],"Rows":[["e"]]}]}"#.into())),
        ("/v1/rest/mgmt", c) if c.starts_with(".cancel") => parts.push((0, r#"{"Tables":[]}"#.into())),
        (_, "bad") => {
            status = "400 Bad Request";
            parts.push((0, r#"{"error":{"code":"x","message":"Request is invalid","@message":"Syntax error: no [line:position=1:2]"}}"#.into()));
        }
        (_, "gateway") => {
            status = "502 Bad Gateway";
            parts.push((0, "<html>oops</html>".into()));
        }
        (_, "expired") => {
            status = "401 Unauthorized";
            parts.push((0, String::new()));
        }
        (_, "moved") => {
            status = "302 Found";
            extra = "Location: http://127.0.0.1:1/\r\n".into();
            parts.push((0, String::new()));
        }
        // the second half comes later, cut in the middle of a line and of a character
        (_, "slow") => parts.extend([(0, HEAD.into()), (0, rows("[1],[2]")), (400, rows("[3]")[..30].into()), (50, rows("[3]")[30..].into()), (0, format!("{finish}{end}"))]),
        (_, "broken") => parts.extend([(0, HEAD.into()), (0, rows("[1],[2]\n,{\"OneApiErrors\":[{\"error\":{\"@message\":\"too much\"}}]}")), (0, format!("{finish},{{\"FrameType\":\"DataSetCompletion\",\"HasErrors\":true,\"Cancelled\":false,\"OneApiErrors\":[{{\"error\":{{\"@message\":\"too much\"}}}}]}}\n]"))]),
        (_, "cut") => parts.extend([(0, HEAD.into()), (0, rows("[1]"))]),
        (_, "forever") => parts.extend([(0, HEAD.into()), (0, rows("[1]")), (20_000, end.into())]),
        _ => parts.extend([(0, HEAD.into()), (0, rows("[7]")), (0, format!("{finish}{end}"))]),
    }
    let _ = s.write_all(format!("HTTP/1.1 {status}\r\n{extra}Content-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n").as_bytes()).await;
    for (wait, p) in parts {
        tokio::time::sleep(Duration::from_millis(wait)).await;
        if !p.is_empty() && s.write_all(format!("{:x}\r\n{p}\r\n", p.len()).as_bytes()).await.is_err() {
            return;
        }
    }
    let _ = s.write_all(b"0\r\n\r\n").await;
}

async fn stand_in() -> (String, Arc<Seen>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = format!("http://{}", l.local_addr().unwrap());
    let seen: Arc<Seen> = Default::default();
    let s = Arc::clone(&seen);
    tokio::spawn(async move {
        while let Ok((c, _)) = l.accept().await {
            tokio::spawn(answer(c, Arc::clone(&s)));
        }
    });
    (at, seen)
}

fn token(secs: i64) -> ResolvedCredentials {
    ResolvedCredentials::EntraToken { token: Secret::new("t0k"), expires_at: Some(chrono::Utc::now() + chrono::Duration::seconds(secs)) }
}

async fn connect(at: &str, change: impl FnOnce(&mut ConnectionProfile)) -> Result<Box<dyn Connection>, DriverError> {
    let mut p = ConnectionProfile::kusto(at, None, AuthMethod::EntraInteractive { tenant: None, account_hint: None });
    change(&mut p);
    KustoDriver.connect(&p, &token(3600), ConnectionRole::Query).await
}

#[tokio::test]
async fn connects_and_picks_the_database() {
    let (at, seen) = stand_in().await;
    let mut c = connect(&at, |_| {}).await.unwrap();
    assert_eq!((c.current_database(), c.engine().version.as_str(), c.engine().short_label().as_str()), ("plain", "1.2.3", "Eventhouse"));
    c.change_database("SALES").await.unwrap();
    assert_eq!(c.current_database(), "Sales");
    assert!(c.change_database("nope").await.is_err());
    assert_eq!(c.list_databases().await.unwrap().iter().map(|d| (d.name.as_str(), d.is_read_only)).collect::<Vec<_>>(), [("plain", true), ("Sales", false)]);
    // the name Fabric keeps to itself works too, and so does one in the address
    assert_eq!(connect(&at, |p| p.database = Some("1a2b".into())).await.unwrap().current_database(), "Sales");
    assert_eq!(connect(&format!("{at}/sales"), |_| {}).await.unwrap().current_database(), "Sales");
    let e = connect(&at, |p| p.database = Some("gone".into())).await.err().unwrap().to_string();
    assert!(e.contains("no database gone"), "{e}");
    let head = seen.0.lock()[0].2.to_ascii_lowercase();
    assert!(head.contains("authorization: bearer t0k") && head.contains("x-ms-client-request-id: cobalt.query;"), "{head}");
}

#[tokio::test]
async fn a_script_runs_block_by_block() {
    let (at, seen) = stand_in().await;
    let mut c = connect(&at, |_| {}).await.unwrap();
    let n = seen.csl().len();
    let g = run(&mut *c, "T\n| take 1\n\n// next\nbad\n\nU").await;
    assert_eq!((g.sets.len(), g.sets[0].1), (1, 1));
    // the line in the script, not in the block; and nothing runs after an error
    assert_eq!((g.error.as_ref().unwrap().line, g.messages.len()), (5, 1));
    assert_eq!(seen.csl()[n..], ["T\n| take 1", "bad"]);
    let g = run_with(&mut *c, "bad\n\nU", &ExecOptions { continue_after_error: true, ..Default::default() }).await;
    assert!(g.error.is_some() && g.sets.len() == 1);
    let g = run(&mut *c, "// nothing\n").await;
    assert!(g.error.is_none() && g.sets.is_empty());
}

#[tokio::test]
async fn rows_arrive_before_the_end() {
    let (at, _) = stand_in().await;
    let mut c = connect(&at, |_| {}).await.unwrap();
    let started = std::time::Instant::now();
    let mut s = c.execute("slow", &ExecOptions::default()).await.unwrap();
    assert!(matches!(s.next().await, Some(StreamItem::ResultSetStart { .. })));
    let Some(StreamItem::Rows(b)) = s.next().await else { panic!() };
    assert_eq!(b.num_rows(), 2);
    assert!(started.elapsed() < Duration::from_millis(350), "{:?}", started.elapsed());
    let Some(StreamItem::Rows(b)) = s.next().await else { panic!() };
    assert_eq!(b.column(0).as_primitive::<Int64Type>().value(0), 3);
    assert!(matches!(s.next().await, Some(StreamItem::ResultSetEnd { rows: 3 })));
    assert!(matches!(s.next().await, Some(StreamItem::Done { error: None, cancelled: false })));
}

#[tokio::test]
async fn failures_keep_the_rows_and_say_why() {
    let (at, _) = stand_in().await;
    let mut c = connect(&at, |_| {}).await.unwrap();
    let g = run(&mut *c, "broken").await;
    assert_eq!((g.sets[0].1, g.error.unwrap().message.as_str(), g.messages.len()), (2, "too much", 1));
    // a partial answer never passes for a whole one
    let g = run(&mut *c, "cut").await;
    assert!(g.sets[0].1 == 1 && g.error.unwrap().message.contains("rows may be missing"));
    let m = run(&mut *c, "gateway").await.error.unwrap().message;
    assert!(m.contains("502") && !m.contains("html"), "{m}");
    assert!(run(&mut *c, "moved").await.error.unwrap().message.contains("another address"));
    assert!(c.is_usable() && !c.needs_reconnect());
    assert!(run(&mut *c, "expired").await.error.unwrap().message.contains("sign-in"));
    assert!(c.needs_reconnect());
}

#[tokio::test]
async fn cancel_reaches_the_cluster() {
    let (at, seen) = stand_in().await;
    // a read-only connection can cancel too
    let mut c = connect(&at, |p| p.options.read_only = true).await.unwrap();
    let handle = c.cancel_handle();
    let started = std::time::Instant::now();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(200)).await;
        handle.cancel();
    });
    let g = run(&mut *c, "forever\n\nT").await;
    assert!(g.cancelled && g.error.is_none() && started.elapsed() < Duration::from_secs(3));
    tokio::time::sleep(Duration::from_millis(200)).await;
    {
        let seen = seen.0.lock();
        let (_, forever, head) = seen.iter().find(|s| s.1["csl"] == "forever").unwrap();
        assert_eq!(forever["properties"]["Options"]["request_readonly"], true);
        let id = head.lines().find_map(|l| l.strip_prefix("x-ms-client-request-id: ")).unwrap();
        let cancel = seen.iter().find(|s| s.1["csl"].as_str().unwrap().starts_with(".cancel")).unwrap();
        assert!(cancel.1["csl"].as_str().unwrap().contains(id) && cancel.1["properties"]["Options"].get("request_readonly").is_none());
        assert!(!seen.iter().any(|s| s.1["csl"] == "T"));
    }
    // the next run isn't cancelled
    assert_eq!(run(&mut *c, "T").await.sets.len(), 1);
}

#[tokio::test]
async fn the_sign_in_goes_only_to_kusto() {
    let p = ConnectionProfile::kusto("https://example.com", None, AuthMethod::AzureCli { tenant: None });
    let e = KustoDriver.connect(&p, &token(3600), ConnectionRole::Query).await.err().unwrap().to_string();
    assert!(e.contains("doesn't send your sign-in"), "{e}");
    let (at, _) = stand_in().await;
    let p = ConnectionProfile::kusto(&at, None, AuthMethod::AzureCli { tenant: None });
    let c = KustoDriver.connect(&p, &token(30), ConnectionRole::Query).await.unwrap();
    assert!(c.needs_reconnect(), "a token about to end is replaced first");
}

// ---------------------------------------------------------------------------------------------
// A real cluster
// ---------------------------------------------------------------------------------------------

/// Rows for a load: a number, a text, and a time.
fn load(batches: Vec<Vec<(Option<i64>, String)>>) -> (Vec<ColumnInfo>, std::sync::mpsc::Receiver<Result<arrow::array::RecordBatch, String>>) {
    use arrow::array::{ArrayRef, Int64Array, RecordBatch, StringArray};
    let (tx, rx) = std::sync::mpsc::channel();
    for b in batches {
        let ids: ArrayRef = Arc::new(b.iter().map(|r| r.0).collect::<Int64Array>());
        let notes: ArrayRef = Arc::new(b.iter().map(|r| Some(r.1.clone())).collect::<StringArray>());
        let when: ArrayRef = Arc::new(b.iter().map(|_| Some("2026-12-25 10:30:00.25")).collect::<StringArray>());
        tx.send(Ok(RecordBatch::try_from_iter([("a", ids), ("b", notes), ("c", when)]).unwrap())).unwrap();
    }
    let col = |n: &str, t, i| ColumnInfo::new(n, t, true, i);
    (vec![col("id", SqlType::BigInt, 0), col("a note", SqlType::NVarChar { len: None }, 1), col("at", SqlType::DateTime2 { scale: 7 }, 2)], rx)
}

#[tokio::test]
async fn a_load_goes_in_as_csv_by_column_name() {
    let (at, seen) = stand_in().await;
    let mut c = connect(&at, |_| {}).await.unwrap();
    let (cols, rx) = load(vec![vec![(Some(1), "say \"hi\", 'you'\nthere".into())], vec![(None, String::new())]]);
    assert_eq!(c.bulk_insert("['my table']", &cols, rx, &mut |_| true).await.unwrap(), 2);
    let sent = seen.csl().pop().unwrap();
    let (head, data) = sent.split_once(" <|\n").unwrap();
    assert!(head.starts_with(".ingest inline into table ['my table'] with (format='csv', ingestionMapping='[{"), "{head}");
    assert!(head.contains(r#""Column":"a note""#) && head.contains(r#""Ordinal":"1""#), "{head}");
    assert_eq!(data, "\"1\",\"say \"\"hi\"\", 'you'\nthere\",\"2026-12-25T10:30:00.250\"\n,\"\",\"2026-12-25T10:30:00.250\"\n");

    // a value that isn't its column's type stops the load, and nothing is sent
    let n = seen.csl().len();
    let (mut cols, rx) = load(vec![vec![(Some(1), "x".into())]]);
    cols[1].sql_type = SqlType::Int;
    assert!(c.bulk_insert("t", &cols, rx, &mut |_| true).await.is_err());
    let mut ro = connect(&at, |p| p.options.read_only = true).await.unwrap();
    let (cols, rx) = load(vec![vec![(Some(1), "x".into())]]);
    assert!(ro.bulk_insert("t", &cols, rx, &mut |_| true).await.is_err());
    assert!(!seen.csl()[n..].iter().any(|s| s.starts_with(".ingest")));
}

#[tokio::test]
async fn a_load_that_stops_says_what_it_left() {
    let (at, _) = stand_in().await;
    let mut c = connect(&at, |_| {}).await.unwrap();
    let big = "x".repeat(3 << 20);
    let (cols, rx) = load(vec![vec![(Some(1), big.clone()), (Some(2), big.clone()), (Some(3), "refuse me".into())]]);
    let e = c.bulk_insert("t", &cols, rx, &mut |_| true).await.unwrap_err().to_string();
    assert!(e.contains("No room") && e.contains("keeps the 2 rows"), "{e}");
    let (cols, rx) = load(vec![vec![(Some(1), big.clone()), (Some(2), big), (Some(3), "x".into())]]);
    let e = c.bulk_insert("t", &cols, rx, &mut |n| n == 0).await.unwrap_err().to_string();
    assert!(e.contains("Cancelled") && e.contains("keeps the 2 rows"), "{e}");
    let (cols, rx) = load(vec![vec![(Some(1), "x".into())]]);
    assert!(matches!(c.bulk_insert("t", &cols, rx, &mut |_| false).await, Err(DriverError::Cancelled)));
}

#[tokio::test]
async fn live() {
    let (Ok(at), Ok(file)) = (std::env::var("COBALT_TEST_KUSTO"), std::env::var("COBALT_TEST_KUSTO_TOKEN")) else { return };
    let creds = ResolvedCredentials::EntraToken { token: Secret::new(std::fs::read_to_string(file).unwrap().trim()), expires_at: None };
    let mut p = ConnectionProfile::kusto(&at, None, AuthMethod::EntraInteractive { tenant: None, account_hint: None });
    let mut c = KustoDriver.connect(&p, &creds, ConnectionRole::Query).await.unwrap();
    println!("{} | {} | {}", c.engine().version_text, c.engine().short_label(), c.current_database());
    let db = c.current_database().to_string();

    let cat = c.load_catalog(&db, true).await.unwrap();
    let find = |n: &str| cat.find(None, n).unwrap_or_else(|| panic!("{n}")).clone();
    let (events, all_types, events_of) = (find("events"), find("all_types"), find("events_of"));
    assert_eq!(cat.columns[&events.object_id.unwrap()].len(), 6);
    assert_eq!(c.table_stats(&events).await.unwrap().rows, 100_000);
    assert_eq!(c.sample_values(&events, "level", 10, 1000).await.unwrap().len(), c.distinct_values(&events, "level", 10).await.unwrap().len());
    assert_eq!(c.list_parameters(&events_of).await.unwrap()[0].name, "k");

    let g = run(&mut *c, "all_types | order by id asc").await;
    assert!(g.error.is_none(), "{:?}", g.error);
    println!("{}", arrow::util::pretty::pretty_format_batches(&g.batches).unwrap());
    let g = run(&mut *c, "events").await;
    assert_eq!((g.sets[0].1, g.batches.iter().map(|b| b.num_rows()).sum::<usize>()), (100_000, 100_000));
    // two results, a command, and an error with its line
    let g = run(&mut *c, "events | count; devices | take 3\n\n.show tables\n| project TableName\n\nevents\n| where id > nofn(1)").await;
    println!("{:?} {:?}", g.sets, g.error);
    assert!(g.sets.len() == 3 && g.sets[1].1 == 3 && g.error.is_some());
    let g = run(&mut *c, "range x from 1 to 600000 step 1").await;
    println!("{} rows, then {:?}", g.sets[0].1, g.error);
    assert!(g.error.unwrap().message.contains("set notruncation;"));

    // every script the tree offers runs
    for o in [&events, &all_types, &events_of] {
        let s = c.script(o, ScriptKind::Create).await.unwrap();
        println!("{s}");
        if o.kind == ObjectKind::Table {
            let sel = c.script(o, ScriptKind::Select).await.unwrap();
            assert!(run(&mut *c, &sel).await.error.is_none(), "{sel}");
        }
    }
    let make = ".create table ['cobalt_test_t 1'] (id:long, ['a b']:string, n:decimal) with (docstring = \"a \\\"quoted\\\" note\", folder = \"x\")\n\n.create materialized-view cobalt_test_v on table ['cobalt_test_t 1'] { ['cobalt_test_t 1'] | summarize take_any(n) by id }\n\n.create-or-alter function cobalt_test_f(t:(id:long), a:int=3) { t | where id > a }";
    let g = run(&mut *c, make).await;
    let outcome = async {
        if let Some(e) = &g.error {
            return Err(format!("after {} results: {}", g.sets.len(), e.message));
        }
        let cat = c.load_catalog(&db, false).await.unwrap();
        for (n, kinds) in [("cobalt_test_t 1", vec![ScriptKind::Create, ScriptKind::Select]), ("cobalt_test_v", vec![ScriptKind::Create, ScriptKind::Select]), ("cobalt_test_f", vec![ScriptKind::Create, ScriptKind::Execute])] {
            let o = cat.find(None, n).ok_or(format!("no {n}"))?.clone();
            for k in kinds {
                let s = c.script(&o, k).await.map_err(|e| e.to_string())?;
                println!("{s}");
                if k == ScriptKind::Select || (k == ScriptKind::Create && o.kind == ObjectKind::TableFunction) {
                    if let Some(e) = run(&mut *c, &s).await.error {
                        return Err(format!("{s}: {}", e.message));
                    }
                }
            }
        }
        Ok(())
    }
    .await;
    // dropped with the scripts the tree offers, then made again from its Create scripts
    let cat = c.load_catalog(&db, false).await.unwrap();
    let mine: Vec<ObjectRef> = ["cobalt_test_v", "cobalt_test_f", "cobalt_test_t 1"].iter().filter_map(|n| cat.find(None, n).cloned()).collect();
    let mut again = Vec::new();
    for o in &mine {
        again.push(c.script(o, ScriptKind::Create).await.unwrap());
    }
    let mut failed = Vec::new();
    for round in 0..2 {
        for o in &mine {
            let drop = c.script(o, ScriptKind::Drop).await.unwrap();
            failed.extend(run(&mut *c, &drop).await.error.map(|e| format!("{drop}: {}", e.message)));
        }
        if round == 0 {
            for s in again.iter().rev() {
                failed.extend(run(&mut *c, s).await.error.map(|e| format!("{s}: {}", e.message)));
            }
        }
    }
    let cat = c.load_catalog(&db, false).await.unwrap();
    assert!(!cat.objects.iter().any(|o| o.name.starts_with("cobalt_test_")));
    outcome.unwrap();
    assert!(failed.is_empty(), "{failed:?}");

    // a load: every type, a line break, nulls, and a part of its full size
    let types = [("n", SqlType::BigInt), ("two words", SqlType::NVarChar { len: None }), ("at", SqlType::DateTime2 { scale: 7 }), ("d", SqlType::Decimal { precision: 18, scale: 2 }), ("b", SqlType::Bit), ("f", SqlType::Float), ("s", SqlType::Time { scale: 7 }), ("j", SqlType::Json)];
    let cols: Vec<ColumnInfo> = types.iter().enumerate().map(|(i, (n, t))| ColumnInfo::new(*n, t.clone(), true, i)).collect();
    let defs: Vec<_> = types.iter().map(|(n, t)| (n.to_string(), t.clone(), true)).collect();
    let g = run(&mut *c, &cobalt_sql::kql::create_table("cobalt_test_load", &defs)).await;
    assert!(g.error.is_none(), "{:?}", g.error);
    let rows = 60_000usize;
    let outcome = async {
        use arrow::array::{ArrayRef, RecordBatch, StringArray};
        let text = |f: &dyn Fn(usize) -> Option<String>| Arc::new((0..rows).map(f).collect::<StringArray>()) as ArrayRef;
        let every = |v: &'static str| move |i: usize| (i != 1).then(|| v.to_string());
        let arrays = [
            text(&|i| (i != 1).then(|| i.to_string())),
            text(&|i| (i != 1).then(|| format!("a \"q\", it's\nline {i} // é {}", "z".repeat(60)))),
            text(&every("2026-12-25 10:30:00.250001")),
            text(&every("12.34")),
            text(&every("true")),
            text(&every("0.5")),
            text(&every("01:02:03")),
            text(&every("{\"k\":[1,null]}")),
        ];
        let b = RecordBatch::try_from_iter(types.iter().map(|t| t.0).zip(arrays)).map_err(|e| e.to_string())?;
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(Ok(b)).unwrap();
        drop(tx);
        let t = std::time::Instant::now();
        let n = c.bulk_insert("cobalt_test_load", &cols, rx, &mut |_| true).await.map_err(|e| e.to_string())?;
        println!("loaded {n} rows in {:?}", t.elapsed());
        let g = run(&mut *c, "cobalt_test_load | summarize count(), countif(isnull(n) and isnull(at) and isnull(d) and isnull(b) and isnull(f) and isnull(s) and isnull(j) and isempty(['two words'])), countif(['two words'] has 'line' and ['two words'] contains '\\n' and ['two words'] has 'é' and ['two words'] contains '\"q\"'), countif(at == datetime(2026-12-25T10:30:00.250001) and d == decimal(12.34) and b and f == 0.5 and s == time(01:02:03) and tostring(j.k[0]) == '1'), sum(n) | project r = strcat_array(pack_array(count_, countif_, countif_1, countif_2, sum_n), ' ')").await;
        if let Some(e) = g.error {
            return Err(e.message);
        }
        let got = arrow::util::display::array_value_to_string(g.batches[0].column(0), 0).unwrap();
        let want = format!("{rows} 1 {} {} {}", rows - 1, rows - 1, (0..rows).sum::<usize>() - 1);
        if got == want { Ok(()) } else { Err(format!("{got}, not {want}")) }
    }
    .await;
    assert!(run(&mut *c, ".drop table cobalt_test_load").await.error.is_none());
    outcome.unwrap();

    // cancel
    let h = c.cancel_handle();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(1500)).await;
        h.cancel();
    });
    let started = std::time::Instant::now();
    let g = run(&mut *c, "range x from 1 to 40000000000 step 1 | summarize sum(x*x) by x%7").await;
    println!("cancelled {} after {:?}", g.cancelled, started.elapsed());
    assert!(g.cancelled && started.elapsed() < Duration::from_secs(4));

    // an agent's session: reads and `.show`, and the cluster refuses the rest
    p.options.agent_session = true;
    let mut c = KustoDriver.connect(&p, &creds, ConnectionRole::Query).await.unwrap();
    assert!(run(&mut *c, "events | count\n\n.show tables").await.error.is_none());
    let e = run(&mut *c, ".create table cobalt_test_no (id:long)").await.error.expect("refused");
    println!("{}", e.message);
    assert!(c.load_catalog(&db, false).await.unwrap().find(None, "cobalt_test_no").is_none());
}
