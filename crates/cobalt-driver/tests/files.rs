//! Tests of the file databases through the driver traits. SQLite needs nothing; the DuckDB test needs
//! its library: set `COBALT_TEST_DUCKDB` to the folder Cobalt keeps it in (the app's data folder),
//! otherwise it prints "skipped" and passes.

use cobalt_core::*;
use cobalt_driver::{Connection, Driver};
use futures_util::StreamExt;

/// The names behind a foreign key's values, for completion.
async fn named_values(driver: &dyn Driver, mut profile: ConnectionProfile) {
    profile.options.create_if_missing = true;
    let mut conn: Box<dyn Connection> = driver.connect(&profile, &ResolvedCredentials::None, ConnectionRole::Query).await.expect("connect");
    let sql = "CREATE TABLE customers (id INTEGER PRIMARY KEY, name VARCHAR); \
               INSERT INTO customers VALUES (1, 'Ann'), (2, NULL), (10, 'Cy'); \
               CREATE TABLE orders (id INTEGER PRIMARY KEY, customer_id INTEGER REFERENCES customers (id)); \
               INSERT INTO orders VALUES (1, 10), (2, 2), (3, 1), (4, 10), (5, NULL);";
    let items: Vec<_> = conn.execute(sql, &ExecOptions::default()).await.expect("execute").collect().await;
    assert!(!format!("{items:?}").contains("Err"), "{items:?}");
    let database = conn.current_database().to_string();
    let cat = conn.load_catalog(&database, true).await.unwrap();
    let orders = cat.find(None, "orders").unwrap().clone();
    let fk = cat.foreign_keys.iter().find(|f| f.table == "orders").expect("the foreign key");
    let names = NameLookup { object: cat.find(None, &fk.ref_table).unwrap().clone(), id_column: fk.ref_columns[0].clone(), name_column: "name".into() };
    let got = conn.sample_named_values(&orders, "customer_id", &names, 100, 10_000).await.unwrap();
    assert_eq!(got, vec![("1".into(), Some("Ann".into())), ("2".into(), None), ("10".into(), Some("Cy".into()))]);
}

fn file(name: &str) -> String {
    let p = std::env::temp_dir().join(format!("cobalt-files-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_file(&p);
    p.to_string_lossy().into_owned()
}

/// The connection's own thread closes the file a moment after the connection is dropped.
async fn clean_up(path: &str) {
    for _ in 0..50 {
        let left = [path.to_string(), format!("{path}.wal")].into_iter().filter(|p| std::fs::remove_file(p).is_err() && std::path::Path::new(p).exists()).count();
        if left == 0 {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn sqlite_named_values() {
    let path = file("t.sqlite");
    named_values(&cobalt_driver::sqlite::SqliteDriver, ConnectionProfile::sqlite(path.clone())).await;
    clean_up(&path).await;
}

#[tokio::test]
async fn duckdb_named_values() {
    let Some(root) = std::env::var_os("COBALT_TEST_DUCKDB").map(std::path::PathBuf::from) else {
        eprintln!("skipped (set COBALT_TEST_DUCKDB to run with the DuckDB library)");
        return;
    };
    let path = file("t.duckdb");
    named_values(&cobalt_driver::duckdb::DuckDbDriver { root }, ConnectionProfile::duckdb(path.clone())).await;
    clean_up(&path).await;
}
