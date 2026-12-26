//! A DuckDB server over Quack, against real ones this test starts on localhost. Set
//! `COBALT_TEST_DUCKDB` to the folder Cobalt keeps DuckDB in (the app's data folder). The first run
//! downloads DuckDB's `quack` extension into `target/duckdb-server-test`.

use cobalt_core::*;
use cobalt_driver::duckdb::DuckDbDriver;
use cobalt_driver::*;
use futures_util::StreamExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const TOKEN: &str = "a-test-token's";
/// Slow for each row, so that rows arrive for several seconds. A join without end isn't safe here: a
/// DuckDB 2.0.1 server can take all of the computer's memory before it sends a row of one.
const MANY_ROWS: &str = "SELECT n, list_sum(list_transform(range(60), lambda x: x * n)) AS s FROM big";

fn root() -> Option<PathBuf> {
    let Some(from) = std::env::var_os("COBALT_TEST_DUCKDB").map(PathBuf::from) else {
        eprintln!("skipped (set COBALT_TEST_DUCKDB to run with the DuckDB library)");
        return None;
    };
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/duckdb-server-test");
    let lib = cobalt_duckdb::lib_path(&root);
    if !lib.exists() {
        std::fs::create_dir_all(lib.parent().unwrap()).unwrap();
        std::fs::copy(cobalt_duckdb::lib_path(&from), &lib).unwrap();
    }
    Some(root)
}

/// A server on a free port. It stops when the connection drops.
fn serve(root: &Path, foreign_key: bool) -> (cobalt_duckdb::Connection, u16) {
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let c = cobalt_duckdb::Connection::new(&cobalt_duckdb::open_memory(root).unwrap()).unwrap();
    cobalt_duckdb::ensure_extension(&c, root, "quack").unwrap();
    for sql in [
        "SET memory_limit = '2GB'",
        "SET GLOBAL quack_target_batch_bytes = 1000000",
        "CREATE SCHEMA shop",
        "CREATE TABLE shop.customers(id INTEGER PRIMARY KEY, name VARCHAR NOT NULL)",
        "INSERT INTO shop.customers VALUES (1, 'Ann'), (2, 'Bob')",
        "CREATE TABLE plain(x INTEGER, tags VARCHAR[], d DECIMAL(10,2) DEFAULT 1)",
        "CREATE VIEW shop.names AS SELECT name FROM shop.customers",
    ] {
        c.execute(sql).unwrap();
    }
    if foreign_key {
        c.execute("CREATE TABLE shop.orders(id INTEGER PRIMARY KEY, customer_id INTEGER REFERENCES shop.customers(id))").unwrap();
    }
    c.query(&format!("CALL quack_serve('quack:localhost:{port}', token = {})", cobalt_duckdb::lit(TOKEN))).unwrap();
    (c, port)
}

fn profile(port: u16) -> ConnectionProfile {
    let mut p = ConnectionProfile::new("localhost", AuthMethod::SqlLogin { user: "token".into(), password: None });
    p.engine = EngineFamily::Quack;
    p.port = Some(port);
    p
}

async fn connect(root: &Path, port: u16, token: &str, role: ConnectionRole) -> Result<Box<dyn Connection>> {
    let creds = ResolvedCredentials::SqlLogin { user: "token".into(), password: Secret::new(token.to_string()) };
    DuckDbDriver { root: root.to_path_buf() }.connect(&profile(port), &creds, role).await
}

#[derive(Default, Debug)]
struct Ran {
    /// Each result set: its columns and rows.
    sets: Vec<(Vec<String>, usize)>,
    changed: Vec<u64>,
    messages: Vec<ServerMessage>,
    error: Option<ServerMessage>,
    cancelled: bool,
}

async fn run(c: &mut dyn Connection, sql: &str, plan: PlanMode) -> Ran {
    let opts = ExecOptions { plan, ..Default::default() };
    let mut s = c.execute(sql, &opts).await.unwrap();
    let mut r = Ran::default();
    while let Some(i) = s.next().await {
        match i {
            StreamItem::ResultSetStart { columns } => r.sets.push((columns.into_iter().map(|c| c.name).collect(), 0)),
            StreamItem::Rows(b) => r.sets.last_mut().unwrap().1 += b.num_rows(),
            StreamItem::RowsAffected(n) => r.changed.push(n),
            StreamItem::Message(m) => r.messages.push(m),
            StreamItem::Done { error, cancelled } => (r.error, r.cancelled) = (error, cancelled),
            _ => {}
        }
    }
    r
}

#[tokio::test(flavor = "multi_thread")]
async fn browse_and_query() {
    let Some(root) = root() else { return };
    for fk in [false, true] {
        let (_server, port) = serve(&root, fk);
        let mut m = connect(&root, port, TOKEN, ConnectionRole::Metadata).await.unwrap();
        let db = m.current_database().to_string();
        assert_eq!(m.list_databases().await.unwrap().iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), [db.as_str()]);
        assert_eq!(m.list_schemas(&db).await.unwrap(), ["shop"]);
        let objects = m.list_objects(&db).await.unwrap();
        let customers = objects.iter().find(|o| o.name == "customers").unwrap().clone();
        assert_eq!((customers.schema.as_str(), objects.iter().any(|o| o.name == "names" && o.kind == ObjectKind::View)), ("shop", true));
        let cols = m.list_columns(&customers).await.unwrap();
        assert_eq!(cols.iter().map(|c| (c.name.as_str(), c.in_primary_key, c.nullable)).collect::<Vec<_>>(), [("id", true, false), ("name", false, false)]);
        let cat = m.load_catalog(&db, true).await.unwrap();
        assert_eq!(cat.foreign_keys.len(), usize::from(fk));
        assert!(m.script(&customers, ScriptKind::Create).await.unwrap().contains("CREATE TABLE shop.customers"));
        assert_eq!(m.table_stats(&customers).await.unwrap().rows, 2);
        assert_eq!(m.distinct_values(&customers, "name", 10).await.unwrap(), ["Ann", "Bob"]);

        let mut c = connect(&root, port, TOKEN, ConnectionRole::Query).await.unwrap();
        let r = run(c.as_mut(), "SELECT * FROM shop.customers; -- it's a comment; still one\nINSERT INTO plain VALUES (1, ['a;b'], 2), (2, NULL, 3);\nUPDATE plain SET x = 5 WHERE x = 1;\nCREATE TABLE more(a INT);\nFROM plain", PlanMode::None).await;
        assert!(r.error.is_none(), "{r:?}");
        assert_eq!(r.sets.iter().map(|s| (s.0.len(), s.1)).collect::<Vec<_>>(), [(2, 2), (3, 2)]);
        assert_eq!(r.changed, [2, 1]);

        // the error is the server's, on the script's line, without the statement Cobalt wraps it in
        let e = run(c.as_mut(), "SELECT 1;\n\nSELECT\n  nope", PlanMode::None).await.error.unwrap();
        assert_eq!(e.line, 4, "{e:?}");
        assert!(e.message.contains("nope") && !e.message.contains("quack") && !e.message.contains(TOKEN), "{e:?}");

        let r = run(c.as_mut(), "SELECT * FROM shop.customers WHERE id = 1", PlanMode::Actual).await;
        assert!(r.messages.iter().any(|m| m.procedure.as_deref() == Some("plan:duckdb") && m.message.starts_with("SELECT * FROM shop.customers")), "{r:?}");

        // one session, with a foreign key or without
        let r = run(c.as_mut(), "BEGIN; DELETE FROM shop.customers WHERE id = 2; ROLLBACK; CREATE TEMP TABLE t AS SELECT 1 AS a; SELECT * FROM t", PlanMode::None).await;
        assert!(c.engine().capabilities.transactions && r.error.is_none(), "{r:?}");
        assert_eq!((r.changed.first(), r.sets.len()), (Some(&1), 1), "{r:?}");
        assert_eq!(m.table_stats(&customers).await.unwrap().rows, 2, "nothing was deleted");
        // and it lasts from one script to the next
        run(c.as_mut(), "BEGIN; DELETE FROM shop.customers WHERE id = 2", PlanMode::None).await;
        assert_eq!(m.table_stats(&customers).await.unwrap().rows, 2, "another session doesn't see it");
        run(c.as_mut(), "COMMIT", PlanMode::None).await;
        assert_eq!(m.table_stats(&customers).await.unwrap().rows, 1);
        assert_eq!(run(c.as_mut(), "FROM t", PlanMode::None).await.sets, [(vec!["a".to_string()], 1)]);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn refusals() {
    let Some(root) = root() else { return };
    let (_server, port) = serve(&root, false);
    let why = |r: Result<Box<dyn Connection>>| r.err().unwrap().to_string();
    for role in [ConnectionRole::Query, ConnectionRole::Metadata] {
        let e = why(connect(&root, port, "not the token", role).await);
        assert!(e.contains("refused the token") && !e.contains("not the token"), "{e}");
    }
    let e = why(connect(&root, 1, TOKEN, ConnectionRole::Query).await);
    assert!(e.contains("No DuckDB server answers at localhost:1"), "{e}");
    let mut p = profile(port);
    p.options.agent_session = true;
    let creds = ResolvedCredentials::SqlLogin { user: "token".into(), password: Secret::new(TOKEN) };
    let e = why(DuckDbDriver { root }.connect(&p, &creds, ConnectionRole::Query).await);
    assert!(e.contains("read-only"), "{e}");
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel() {
    let Some(root) = root() else { return };
    for fk in [false, true] {
        let (server, port) = serve(&root, fk);
        server.execute("CREATE TABLE big AS SELECT range::INT AS n FROM range(60000000)").unwrap();
        let mut c = connect(&root, port, TOKEN, ConnectionRole::Query).await.unwrap();
        run(c.as_mut(), "CREATE TEMP TABLE kept AS SELECT 1 AS a", PlanMode::None).await;
        // no row for a minute, then rows for several seconds
        for sql in ["SELECT count(*) FROM range(200000) a, range(200000) b WHERE (a.range * b.range) % 7 = 3", MANY_ROWS] {
            let h = c.cancel_handle();
            h.reset();
            let started = Instant::now();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(700)).await;
                h.cancel();
            });
            let r = run(c.as_mut(), sql, PlanMode::None).await;
            assert!(r.cancelled && started.elapsed() < Duration::from_secs(5), "{sql}: {:?} {:?}", started.elapsed(), r.messages);
            assert!(!r.messages.iter().any(|m| m.message.contains("The server may go on")), "{sql}: {:?}", r.messages);
            eprintln!("cancelled {:?} after the start: {sql}", started.elapsed());
            // the session is still there
            c.cancel_handle().reset();
            let r = run(c.as_mut(), "FROM kept", PlanMode::None).await;
            assert!(r.error.is_none() && r.sets.len() == 1, "{r:?}");
        }
    }
}

/// A server on another computer, over TLS, whose certificate is its own. `COBALT_TEST_QUACK_SERVER`
/// is its address, with `COBALT_TEST_QUACK_TOKEN` and `COBALT_TEST_QUACK_FINGERPRINT`.
#[tokio::test(flavor = "multi_thread")]
async fn another_computer() {
    let (Some(root), Ok(address)) = (root(), std::env::var("COBALT_TEST_QUACK_SERVER")) else { return };
    let var = |n: &str| std::env::var(n).unwrap();
    let driver = DuckDbDriver { root };
    let creds = ResolvedCredentials::SqlLogin { user: "token".into(), password: Secret::new(var("COBALT_TEST_QUACK_TOKEN")) };
    let mut p = profile(9494);
    p.server = address;
    let e = driver.connect(&p, &creds, ConnectionRole::Query).await.err().unwrap().to_string();
    assert!(e.contains("enter its fingerprint"), "{e}");
    p.options.certificate_fingerprint = Some("0".repeat(64));
    let e = driver.connect(&p, &creds, ConnectionRole::Query).await.err().unwrap().to_string();
    assert!(e.contains("may not be the one"), "{e}");
    p.options.certificate_fingerprint = Some(var("COBALT_TEST_QUACK_FINGERPRINT"));
    let mut m = driver.connect(&p, &creds, ConnectionRole::Metadata).await.unwrap();
    let db = m.current_database().to_string();
    m.load_catalog(&db, true).await.unwrap();
    let mut c = driver.connect(&p, &creds, ConnectionRole::Query).await.unwrap();
    let r = run(c.as_mut(), "BEGIN; CREATE TABLE cobalt_check(a INT); INSERT INTO cobalt_check VALUES (1), (2); FROM cobalt_check; ROLLBACK", PlanMode::None).await;
    assert!(r.error.is_none() && r.sets.len() == 1 && r.sets[0].1 == 2, "{r:?}");
    let h = c.cancel_handle();
    h.reset();
    let started = Instant::now();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(700)).await;
        h.cancel();
    });
    let r = run(c.as_mut(), "SELECT count(*) FROM range(200000) a, range(200000) b WHERE (a.range * b.range) % 7 = 3", PlanMode::None).await;
    assert!(r.cancelled && started.elapsed() < Duration::from_secs(5), "{:?} {:?}", started.elapsed(), r.messages);
}

/// A cancel reaches the query it was meant for, and never the next one.
#[tokio::test(flavor = "multi_thread")]
async fn cancel_spares_the_next_query() {
    let Some(root) = root() else { return };
    let (server, port) = serve(&root, true);
    server.execute("CREATE TABLE big AS SELECT range::INT AS n FROM range(60000000)").unwrap();
    let mut c = connect(&root, port, TOKEN, ConnectionRole::Query).await.unwrap();
    run(c.as_mut(), "CREATE TEMP TABLE kept AS SELECT range AS n FROM range(20000000)", PlanMode::None).await;
    let mut wrong = Vec::new();
    for i in 0..60u64 {
        let sql = ["SELECT count(*) FROM range(200000) a, range(200000) b WHERE (a.range * b.range) % 7 = 3", MANY_ROWS, "SELECT count(*) FROM big"][i as usize % 3];
        let h = c.cancel_handle();
        h.reset();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(i % 20 * 5)).await;
            h.cancel();
        });
        run(c.as_mut(), sql, PlanMode::None).await;
        // let the cancel of a query that ended early go out before the next one starts
        tokio::time::sleep(Duration::from_millis(100 * u64::from(i % 3 == 2))).await;
        c.cancel_handle().reset();
        let r = run(c.as_mut(), "SELECT count(*) FROM kept WHERE n % 3 = 1", PlanMode::None).await;
        if r.error.is_some() || r.cancelled || r.sets.len() != 1 {
            wrong.push(format!("{i} {sql}: {:?}", r.error.map(|e| e.message)));
        }
    }
    assert!(wrong.is_empty(), "{} of 60: {wrong:#?}", wrong.len());
}

/// The first connection on a computer, which downloads the extensions, works as the later ones do.
#[tokio::test(flavor = "multi_thread")]
async fn first_connection() {
    let Some(root) = root() else { return };
    let (_server, port) = serve(&root, false);
    let new = root.join("first");
    let _ = std::fs::remove_dir_all(&new);
    let lib = cobalt_duckdb::lib_path(&new);
    std::fs::create_dir_all(lib.parent().unwrap()).unwrap();
    std::fs::copy(cobalt_duckdb::lib_path(&root), &lib).unwrap();
    connect(&new, port, TOKEN, ConnectionRole::Query).await.unwrap();
}
