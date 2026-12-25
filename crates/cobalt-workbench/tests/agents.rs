//! Coding agents through the real pipe and the real drivers.
//!
//! SQLite always runs. `COBALT_TEST_MSSQL=1` and `COBALT_TEST_POSTGRES=1` add the Docker databases,
//! and `COBALT_TEST_DUCKDB=<Cobalt's data folder>` adds DuckDB.

use cobalt_core::{AuthMethod, ConnectionProfile, ResolvedCredentials, Secret, Settings};
use cobalt_mcp::{pipe, wire};
use cobalt_store::Store;
use cobalt_workbench::agents::{Agents, Outcome};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::BufReader;

const PASSWORD: &str = "Cobalt!Dev2026pw";

struct Rig {
    agents: Agents,
    store: Arc<Store>,
    address: String,
    settings: Settings,
    profiles: Vec<(ConnectionProfile, Option<ResolvedCredentials>)>,
    session: uuid::Uuid,
    _dir: tempfile::TempDir,
}

struct NoBacpac;
#[async_trait::async_trait]
impl cobalt_driver::Driver for NoBacpac {
    fn name(&self) -> &'static str {
        "none"
    }
    async fn connect(&self, _: &ConnectionProfile, _: &ResolvedCredentials, _: cobalt_core::ConnectionRole) -> cobalt_driver::Result<Box<dyn cobalt_driver::Connection>> {
        Err(cobalt_driver::DriverError::Unsupported("bacpac"))
    }
}

impl Rig {
    async fn new(profiles: Vec<(ConnectionProfile, Option<ResolvedCredentials>)>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let address = pipe::address(dir.path());
        let store = Arc::new(Store::open_in_memory().unwrap());
        let secrets: Arc<dyn cobalt_auth::SecretStore> = Arc::new(cobalt_auth::MemoryStore::new());
        let mut settings = Settings::default();
        settings.agents.enabled = true;
        let resolver = Arc::new(cobalt_auth::CredentialResolver::new(secrets.clone(), cobalt_auth::entra::EntraConfig::from_settings(&settings.connections)));
        let driver = Arc::new(cobalt_driver::MultiDriver {
            tds: Arc::new(cobalt_driver::mssql::MssqlDriver::new()),
            sqlite: Arc::new(cobalt_driver::sqlite::SqliteDriver),
            duckdb: Arc::new(cobalt_driver::duckdb::DuckDbDriver { root: std::env::var_os("COBALT_TEST_DUCKDB").map(PathBuf::from).unwrap_or_default() }),
            postgres: Arc::new(cobalt_driver::postgres::PostgresDriver),
            kusto: Arc::new(cobalt_driver::kusto::KustoDriver),
            bacpac: Arc::new(NoBacpac),
            secrets: Arc::new(|_| None),
        });
        let agents = Agents::start(&tokio::runtime::Handle::current(), address.clone(), driver, resolver, secrets, store.clone(), cobalt_workbench::host::Host::none());
        let rig = Self { agents, store, address, settings, profiles, session: uuid::Uuid::new_v4(), _dir: dir };
        rig.sync();
        for _ in 0..100 {
            if pipe::connect(&rig.address).await.is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        rig
    }

    fn sync(&self) {
        self.agents.sync(&self.settings, self.profiles.iter().map(|(p, c)| (p, c.as_ref())));
    }

    async fn send(&self, call: Option<wire::Call>) -> BufReader<impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin> {
        let mut p = BufReader::new(pipe::connect(&self.address).await.expect("listening"));
        wire::write(p.get_mut(), &wire::Hello { protocol: wire::PROTOCOL, session: self.session, agent: "Test agent".into(), call }).await.unwrap();
        p
    }

    async fn call(&self, tool: &str, args: Value) -> Result<String, String> {
        let mut p = self.send(Some(wire::Call { tool: tool.into(), args: args.as_object().unwrap().clone() })).await;
        let r: wire::Reply = wire::read(&mut p).await.unwrap().expect("an answer");
        if r.ok {
            Ok(r.text)
        } else {
            Err(r.text)
        }
    }

    async fn query(&self, connection: &str, sql: &str) -> Result<Value, String> {
        self.call("query", json!({ "connection": connection, "sql": sql })).await.map(|t| serde_json::from_str(&t).unwrap())
    }
}

fn allow(mut p: ConnectionProfile, name: &str) -> ConnectionProfile {
    p.name = Some(name.into());
    p.options.agents = true;
    p
}

fn sqlite_file(dir: &std::path::Path) -> PathBuf {
    let path = dir.join("shop.db");
    let c = rusqlite::Connection::open(&path).unwrap();
    c.execute_batch(
        "CREATE TABLE people (id INTEGER PRIMARY KEY, name TEXT NOT NULL, note TEXT);
         INSERT INTO people (name, note) VALUES ('Ann', NULL), ('Bo', 'two'), ('Cy', 'three');
         CREATE VIEW names AS SELECT name FROM people;
         CREATE TABLE orders (id INTEGER PRIMARY KEY, person INTEGER REFERENCES people(id));",
    )
    .unwrap();
    path
}

#[tokio::test(flavor = "multi_thread")]
async fn sqlite_from_end_to_end() {
    let dir = tempfile::tempdir().unwrap();
    let path = sqlite_file(dir.path()).to_string_lossy().into_owned();
    let mut hidden = ConnectionProfile::sqlite(path.clone());
    hidden.name = Some("Hidden".into());
    let mut r = Rig::new(vec![(allow(ConnectionProfile::sqlite(path.clone()), "Shop"), None), (hidden, None)]).await;

    let list = r.call("list_connections", json!({})).await.unwrap();
    assert!(list.contains("Shop") && !list.contains("Hidden") && !list.contains(&path), "{list}");
    let e = r.query("Hidden", "SELECT 1").await.unwrap_err();
    assert_eq!(e, r.query("Nothing", "SELECT 1").await.unwrap_err().replace("Nothing", "Hidden"), "a hidden one can't be told from none");

    let list = r.call("list_objects", json!({ "connection": "shop" })).await.unwrap();
    assert_eq!(list.trim().lines().collect::<Vec<_>>(), ["table orders", "table people", "view names"]);
    let d = r.call("describe_object", json!({ "connection": "Shop", "name": "people" })).await.unwrap();
    assert!(d.contains("  name ") && d.contains("not null"), "{d}");

    let v = r.query("Shop", "SELECT id, name, note FROM people ORDER BY id").await.unwrap();
    assert_eq!(v["rows"], json!([[1, "Ann", null], [2, "Bo", "two"], [3, "Cy", "three"]]));
    assert_eq!(v.get("cut"), None);
    let cut: Value = serde_json::from_str(&r.call("query", json!({ "connection": "Shop", "sql": "SELECT id FROM people ORDER BY id", "max_rows": 2 })).await.unwrap()).unwrap();
    assert_eq!((&cut["row_count"], cut["rows"].as_array().unwrap().len()), (&json!(2), 2));
    assert!(cut["cut"].as_str().unwrap().contains("first 2 rows"), "{cut}");
    // as many as there are is not cut
    let all = r.call("query", json!({ "connection": "Shop", "sql": "SELECT id FROM people", "max_rows": 3 })).await.unwrap();
    assert!(!all.contains("\"cut\""), "{all}");

    let plan = r.call("explain", json!({ "connection": "Shop", "sql": "SELECT * FROM people WHERE id = 1" })).await.unwrap();
    assert!(plan.contains("people"), "{plan}");

    for sql in ["DELETE FROM people", "SELECT 1; DELETE FROM people", "PRAGMA user_version = 3"] {
        r.query("Shop", sql).await.unwrap_err();
    }
    let seen = r.agents.activity();
    assert!(matches!(seen[0].outcome, Outcome::Refused(_)), "{:?}", seen[0]);
    assert_eq!(seen[0].agent, "Test agent");

    // only what ran is in the history, under the agent's name
    let h = r.store.search_history(&Default::default()).unwrap();
    assert_eq!(h.len(), 3);
    assert!(h.iter().all(|e| e.agent.as_deref() == Some("Test agent") && e.status == cobalt_store::HistoryStatus::Success));

    // the size of an answer
    r.settings.agents.max_chars = 1000;
    r.settings.agents.max_cell_chars = 20;
    r.sync();
    let v = r.query("Shop", "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 150) SELECT i, printf('%.50c', 'x') AS x FROM n").await.unwrap();
    assert!(v["cut"].as_str().unwrap().contains("1000 characters") && v["cut"].as_str().unwrap().contains("longer than 20"), "{}", v["cut"]);
    assert_eq!(v["rows"][0][1].as_str().unwrap().chars().count(), 21);

    // a query that never ends: stopped by the limit, and by the agent going away
    let endless = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT max(i) FROM n";
    r.settings.agents.timeout_secs = 1;
    r.sync();
    let t = Instant::now();
    assert!(r.query("Shop", endless).await.unwrap_err().contains("Stopped after 1 second"));
    assert!(t.elapsed() < Duration::from_secs(4), "{:?}", t.elapsed());
    r.settings.agents.timeout_secs = 60;
    r.sync();
    let p = r.send(Some(wire::Call { tool: "query".into(), args: json!({ "connection": "Shop", "sql": endless }).as_object().unwrap().clone() })).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(r.agents.activity()[0].outcome, Outcome::Running);
    drop(p);
    let t = Instant::now();
    r.query("Shop", "SELECT 1").await.unwrap();
    assert!(t.elapsed() < Duration::from_secs(4), "the session is free again: {:?}", t.elapsed());

    // the agent is shown for as long as it stays, and turning agents off ends it
    let mut p = r.send(None).await;
    for _ in 0..50 {
        if !r.agents.present().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(r.agents.present(), ["Test agent"]);
    r.settings.agents.enabled = false;
    r.sync();
    assert_eq!(wire::read::<wire::Reply, _>(&mut p).await.ok().flatten(), None);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(r.agents.present().is_empty());
    assert!(pipe::connect(&r.address).await.is_err(), "nothing listens");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_password_that_isnt_stored_needs_the_user() {
    let p = ConnectionProfile::new("localhost", AuthMethod::SqlLogin { user: "sa".into(), password: None });
    let r = Rig::new(vec![(allow(p, "Typed"), None)]).await;
    let e = r.query("Typed", "SELECT 1").await.unwrap_err();
    assert!(e.contains("Connect to Typed in Cobalt first"), "{e}");
}

#[tokio::test(flavor = "multi_thread")]
async fn sql_server() {
    if std::env::var("COBALT_TEST_MSSQL").is_err() {
        return;
    }
    let mut p = ConnectionProfile::new("localhost", AuthMethod::SqlLogin { user: "sa".into(), password: None });
    p.port = Some(1433);
    p.database = Some("cobalt_test".into());
    p.options.trust_server_certificate = true;
    let creds = ResolvedCredentials::SqlLogin { user: "sa".into(), password: Secret::new(PASSWORD) };
    let mut r = Rig::new(vec![(allow(p, "Server"), Some(creds))]).await;
    let v = r.query("Server", "SELECT CAST(1.50 AS decimal(9,2)) AS d, CAST(1 AS bit) AS b, CAST(0x0AFF AS varbinary(2)) AS x, N'é' AS s, @@TRANCOUNT AS t, APP_NAME() AS a, DB_NAME() AS db").await.unwrap();
    assert_eq!(v["rows"], json!([["1.50", true, "0x0AFF", "é", 1, "Cobalt SQL Works (agent)", "cobalt_test"]]));
    // the transaction ended, and the session is the same
    let v = r.query("Server", "SELECT transaction_count_test = COUNT(*) FROM sys.dm_tran_session_transactions WHERE session_id <> @@SPID AND session_id IN (SELECT session_id FROM sys.dm_exec_sessions WHERE program_name = 'Cobalt SQL Works (agent)')").await.unwrap();
    assert_eq!(v["rows"], json!([[0]]));
    let e = r.query("Server", "SELECT 1/0 AS x").await.unwrap_err();
    assert!(e.contains("Divide by zero"), "{e}");
    let v = r.query("Server", "SELECT @@TRANCOUNT AS t").await.unwrap();
    assert_eq!(v["rows"], json!([[1]]), "the failed query's transaction was undone");
    // cut in the middle, then used again
    let v = r.query("Server", "SELECT a.object_id FROM sys.all_objects a CROSS JOIN sys.all_objects b").await.unwrap();
    assert_eq!(v["row_count"], 200);
    assert_eq!(r.query("Server", "SELECT @@TRANCOUNT AS t").await.unwrap()["rows"], json!([[1]]));
    let v: Value = serde_json::from_str(&r.call("query", json!({ "connection": "Server", "database": "master", "sql": "SELECT DB_NAME() AS d" })).await.unwrap()).unwrap();
    assert_eq!(v["rows"], json!([["master"]]));
    let plan = r.call("explain", json!({ "connection": "Server", "sql": "SELECT o.name FROM sys.objects o JOIN sys.columns c ON c.object_id = o.object_id" })).await.unwrap();
    assert!(plan.contains("Operators") && plan.contains('%'), "{plan}");
    let list = r.call("list_objects", json!({ "connection": "Server", "kind": "table" })).await.unwrap();
    let first = list.lines().next().unwrap().trim_start_matches("table ").to_string();
    let d = r.call("describe_object", json!({ "connection": "Server", "name": first })).await.unwrap();
    assert!(d.contains("Columns:"), "{d}");
    r.settings.agents.timeout_secs = 1;
    r.sync();
    let t = Instant::now();
    let e = r.query("Server", "SELECT COUNT_BIG(*) AS n FROM sys.all_columns a CROSS JOIN sys.all_columns b CROSS JOIN sys.all_columns c").await.unwrap_err();
    assert!(e.contains("Stopped after 1 second") && t.elapsed() < Duration::from_secs(8), "{e} {:?}", t.elapsed());
    r.query("Server", "SELECT 1 AS one").await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn postgres() {
    if std::env::var("COBALT_TEST_POSTGRES").is_err() {
        return;
    }
    let mut p = ConnectionProfile::postgres("localhost", Some("cobalt_test".into()), "postgres");
    p.port = Some(5433);
    let creds = ResolvedCredentials::SqlLogin { user: "postgres".into(), password: Secret::new(PASSWORD) };
    let r = Rig::new(vec![(allow(p, "Pg"), Some(creds))]).await;
    let v = r.query("Pg", "SELECT current_setting('transaction_read_only') AS ro, 1::int AS one, true AS yes").await.unwrap();
    assert_eq!(v["rows"], json!([["on", 1, true]]));
    let e = r.query("Pg", "SELECT 1/0 AS x").await.unwrap_err();
    assert!(e.contains("division by zero"), "{e}");
    assert_eq!(r.query("Pg", "SELECT 2 AS two").await.unwrap()["rows"], json!([[2]]), "the failed transaction was left");
    let plan = r.call("explain", json!({ "connection": "Pg", "sql": "SELECT * FROM pg_class" })).await.unwrap();
    assert!(plan.contains("Operators"), "{plan}");
    let list = r.call("list_objects", json!({ "connection": "Pg", "kind": "table" })).await.unwrap();
    let first = list.lines().next().unwrap().trim_start_matches("table ").to_string();
    assert!(r.call("describe_object", json!({ "connection": "Pg", "name": first })).await.unwrap().contains("Columns:"));
}

#[tokio::test(flavor = "multi_thread")]
async fn duckdb() {
    let Some(root) = std::env::var_os("COBALT_TEST_DUCKDB").map(PathBuf::from) else { return };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("d.duckdb");
    std::fs::write(dir.path().join("other.csv"), "a,b\n1,2\n").unwrap();
    let make = |sql: &str| {
        let db = cobalt_duckdb::open(&root, &path, false)?;
        let c = cobalt_duckdb::Connection::new(&db)?;
        c.execute(sql).map(|_| ())
    };
    make("CREATE TABLE t AS SELECT 1 AS id, 'x' AS s").unwrap();
    let r = Rig::new(vec![(allow(ConnectionProfile::duckdb(path.to_string_lossy()), "Duck"), None)]).await;
    assert_eq!(r.query("Duck", "SELECT * FROM t").await.unwrap()["rows"], json!([[1, "x"]]));
    let plan = r.call("explain", json!({ "connection": "Duck", "sql": "SELECT * FROM t WHERE id = 1" })).await.unwrap();
    assert!(plan.contains("Operators"), "{plan}");
    assert!(r.call("describe_object", json!({ "connection": "Duck", "name": "t" })).await.unwrap().contains("Columns:"));
    // another file can't be read, however its name is written
    let csv = dir.path().join("other.csv").to_string_lossy().replace('\\', "/");
    r.query("Duck", &format!("SELECT * FROM \"{csv}\"")).await.unwrap_err();
    // the user can write while no query of an agent runs, and an agent waits its turn
    make("INSERT INTO t VALUES (2, 'y')").unwrap();
    let held = cobalt_duckdb::open(&root, &path, false).unwrap();
    let e = r.query("Duck", "SELECT * FROM t").await.unwrap_err();
    assert!(e.contains("open in Cobalt"), "{e}");
    drop(held);
    assert_eq!(r.query("Duck", "SELECT count(*) AS n FROM t").await.unwrap()["rows"], json!([[2]]));
}
