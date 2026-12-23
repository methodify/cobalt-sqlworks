//! Reads one database both ways: the package Microsoft's tools made of it, and its catalog.
//! Needs the Docker SQL Server with the sample databases; see `docs/design/schema_model.md`.
//!
//! `COBALT_TEST_SCHEMA=1`, and `COBALT_SCHEMA_ANSWERS=<folder>` to save the catalog's answers as
//! the fixtures of `cobalt-schema`.

use arrow::array::{Array, AsArray};
use cobalt_core::*;
use cobalt_driver::mssql::MssqlDriver;
use cobalt_driver::{Connection, Driver, StreamItem};
use futures_util::StreamExt;

async fn connect(database: &str) -> Box<dyn Connection> {
    let password = std::env::var("COBALT_TEST_MSSQL_PASSWORD").unwrap_or_else(|_| "Cobalt!Dev2026pw".into());
    let mut p = ConnectionProfile::new("localhost,1433", AuthMethod::SqlLogin { user: "sa".into(), password: None });
    p.database = Some(database.into());
    p.options.trust_server_certificate = true;
    let creds = ResolvedCredentials::SqlLogin { user: "sa".into(), password: Secret::new(password) };
    MssqlDriver::new().connect(&p, &creds, ConnectionRole::Query).await.expect("connect")
}

/// The first column of every row, joined.
async fn text(c: &mut Box<dyn Connection>, sql: &str) -> String {
    let mut out = String::new();
    let mut stream = c.execute(sql, &ExecOptions::default()).await.unwrap();
    while let Some(item) = stream.next().await {
        if let StreamItem::Rows(b) = item {
            let a = arrow::compute::cast(b.column(0), &arrow::datatypes::DataType::Utf8).unwrap();
            let a = a.as_string::<i32>();
            (0..a.len()).filter(|i| a.is_valid(*i)).for_each(|i| out.push_str(a.value(i)));
        }
    }
    out
}

#[tokio::test(flavor = "multi_thread")]
async fn both_ways() {
    if !std::env::var("COBALT_TEST_SCHEMA").is_ok_and(|v| v == "1") {
        eprintln!("skipped (set COBALT_TEST_SCHEMA=1)");
        return;
    }
    let mut different = 0;
    for (database, package) in [("cobalt_wwi", "WideWorldImporters-Full"), ("cobalt_wwidw", "WideWorldImportersDW-Full")] {
        // from another database, to go through USE
        let mut c = connect("master").await;
        let live = c.read_schema(database).await.unwrap();
        assert_eq!(c.current_database(), "master");
        if let Ok(folder) = std::env::var("COBALT_SCHEMA_ANSWERS") {
            let mut c = connect(database).await;
            let mut answers = cobalt_schema::catalog::Answers::new();
            for (name, sql) in cobalt_schema::catalog::queries() {
                answers.insert(name.into(), text(&mut c, &sql).await);
            }
            assert_eq!(cobalt_schema::catalog::build(&answers).unwrap(), live);
            std::fs::write(format!("{folder}/{package}.json"), serde_json::to_string(&answers).unwrap()).unwrap();
        }
        let path = format!("{}/../../target/dac-samples/{package}.bacpac", env!("CARGO_MANIFEST_DIR"));
        let file = cobalt_schema::dac::read_package(std::fs::File::open(&path).expect(&path)).unwrap();
        println!("{package}: {} tables; unread in the file {:?}, in the catalog {:?}", file.schema.tables.len(), file.unread, live.unread);
        for d in file.schema.differences(&live.schema) {
            different += 1;
            println!("  {}", d.chars().take(400).collect::<String>());
        }
    }
    assert_eq!(different, 0);
}

/// Any other pair: `COBALT_SCHEMA_PAIR=<database>=<model.xml>`. Prints how they differ.
#[tokio::test(flavor = "multi_thread")]
async fn a_pair_of_your_own() {
    let Ok(pair) = std::env::var("COBALT_SCHEMA_PAIR") else { return };
    let (database, path) = pair.split_once('=').expect("<database>=<model.xml>");
    let live = connect(database).await.read_schema(database).await.unwrap();
    let file = cobalt_schema::dac::read_model(std::io::BufReader::new(std::fs::File::open(path).unwrap())).unwrap();
    println!("unread in the file {:?}, in the catalog {:?}", file.unread, live.unread);
    for d in file.schema.differences(&live.schema) {
        println!("  {d}");
    }
}

/// Saves the catalog's answers for the database `COBALT_SCHEMA_SAVE=<database>=<file>`.
#[tokio::test(flavor = "multi_thread")]
async fn save_answers() {
    let Ok(pair) = std::env::var("COBALT_SCHEMA_SAVE") else { return };
    let (database, path) = pair.split_once('=').expect("<database>=<file>");
    let mut c = connect(database).await;
    let live = c.read_schema(database).await.unwrap();
    let mut answers = cobalt_schema::catalog::Answers::new();
    for (name, sql) in cobalt_schema::catalog::queries() {
        answers.insert(name.into(), text(&mut c, &sql).await);
    }
    assert_eq!(cobalt_schema::catalog::build(&answers).unwrap(), live);
    std::fs::write(path, serde_json::to_string(&answers).unwrap()).unwrap();
    println!("{:#?}", live.unread);
    println!("{}", serde_json::to_string(&live.schema).unwrap());
}
