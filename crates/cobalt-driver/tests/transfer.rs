//! Exports databases to bacpacs and imports them again, by Cobalt and by Microsoft's `sqlpackage`,
//! into databases it makes and drops itself (`cobalt_bacpac_…`).
//!
//! The variables are those of `tests/publish.rs`: `COBALT_TEST_MSSQL=1`, `COBALT_TEST_SCHEMA=1` for
//! the sample databases, `COBALT_SQLPACKAGE` for Microsoft's tool, and `COBALT_TEST_AZURE_…` for a
//! server of Azure SQL instead of Docker's.
//!
//! Rows are compared as the bytes that the file has for them, so nothing about a value is lost
//! without a test that says so.

mod common;

use cobalt_bacpac::Bacpac;
use cobalt_core::SqlType;
use cobalt_driver::bacpac::{Exported, Imported};
use cobalt_schema::Name;
use common::*;
use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const TYPES: &str = include_str!("bacpac/types.sql");
/// What only a server of 2025 or Azure SQL has.
const NEW_TYPES: &str = include_str!("bacpac/new_types.sql");

/// The rows of each table: how many, and a sum over them that doesn't depend on their order. A
/// `rowversion` is left out, because the server gives every row a new one.
type Rows = BTreeMap<Name, (u64, u64)>;

fn rows(b: &Bacpac) -> Rows {
    let of = |t: &cobalt_bacpac::Table| {
        let (mut n, mut sum) = (0u64, 0u64);
        for part in &t.parts {
            let mut at = Vec::new();
            let mut r = b.read(t, part, None, 1).unwrap();
            while let Some(bytes) = r.next_row(&mut at).unwrap_or_else(|e| panic!("{} {}: {e}", t.name, part.name)) {
                let mut h = DefaultHasher::new();
                for (c, v) in t.columns.iter().zip(&at).filter(|(c, _)| c.sql_type != SqlType::Timestamp) {
                    let v = v.map(|(a, b)| &bytes[a..b]);
                    let numbers = v.filter(|_| matches!(c.sql_type, SqlType::Vector { .. })).map(numbers);
                    let v = numbers.as_deref().or(v);
                    (v.is_some(), v.unwrap_or_default(), &c.name).hash(&mut h);
                }
                n += 1;
                sum = sum.wrapping_add(h.finish());
            }
        }
        (n, sum)
    };
    std::thread::scope(|s| {
        let all: Vec<_> = b.tables.iter().map(|t| (t.name.clone(), s.spawn(move || of(t)))).collect();
        all.into_iter().map(|(n, h)| (n, h.join().unwrap())).collect()
    })
}

/// The numbers of a vector: SqlPackage writes `[1,2]` and the server `[1.0000000e+000,2.0000000e+000]`.
fn numbers(text: &[u8]) -> Vec<u8> {
    let text = String::from_utf16(&text.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()).unwrap();
    text.trim_matches(['[', ']']).split(',').flat_map(|n| n.trim().parse::<f32>().unwrap().to_le_bytes()).collect()
}

fn same(what: &str, a: &Rows, b: &Rows) {
    let wrong: Vec<_> = a.iter().filter(|(n, x)| b.get(n) != Some(x)).map(|(n, x)| format!("{n}: {x:?} {:?}", b.get(n))).collect();
    assert!(wrong.is_empty() && a.len() == b.len(), "{what}: {wrong:#?}");
}

async fn export(database: &str, to: &Path) -> Exported {
    let mut c = connect(database).await;
    let started = std::time::Instant::now();
    let x = c.export_bacpac(to, "0.0.0", &mut |_| {}).await.unwrap_or_else(|e| panic!("{database}: {e}"));
    println!("exported {database} in {:.1?}: {x:?}", started.elapsed());
    x
}

async fn import(from: &Path, database: &str) -> Imported {
    let b = Arc::new(Bacpac::open(from).unwrap());
    let collation = b.reading.schema.options.collation.clone();
    make(database, &collation).await;
    let started = std::time::Instant::now();
    let x = connect(database).await.import_bacpac(b, &mut |_| {}).await.unwrap_or_else(|e| panic!("{database}: {e}"));
    println!("imported {database} in {:.1?}: {x:#?}", started.elapsed());
    x
}

async fn make(database: &str, collation: &str) {
    drop_database(database).await;
    let tier = if azure().is_some() { " (SERVICE_OBJECTIVE = 'S0')" } else { "" };
    let (errors, _) = run(&mut connect("master").await, &format!("CREATE DATABASE [{database}] COLLATE {collation}{tier};")).await;
    assert!(errors.is_empty(), "{errors:#?}");
}

async fn tool(action: &str, side: &str, database: &str, file: &Path) {
    let (address, user, password) = server();
    let other = if side == "Source" { "Target" } else { "Source" };
    let mut a = vec![
        format!("/Action:{action}"),
        format!("/{other}File:{}", file.display()),
        format!("/{side}ServerName:{address}"),
        format!("/{side}DatabaseName:{database}"),
        format!("/{side}User:{user}"),
        format!("/{side}Password:{password}"),
        format!("/{side}TrustServerCertificate:{}", azure().is_none()),
        "/p:CommandTimeout=300".into(),
    ];
    if azure().is_some() && action == "Import" {
        a.push("/p:DatabaseServiceObjective=S0".into());
    }
    let started = std::time::Instant::now();
    sqlpackage(a).await;
    println!("sqlpackage: {action} {database} in {:.1?}", started.elapsed());
}

fn have_tool() -> bool {
    let have = std::env::var("COBALT_SQLPACKAGE").is_ok();
    if !have {
        eprintln!("skipped (set COBALT_SQLPACKAGE)");
    }
    have
}

/// A database for the test, and a folder for its files.
struct Test {
    folder: tempfile::TempDir,
    database: String,
}

impl Test {
    fn new(database: &str) -> Test {
        Test { folder: tempfile::tempdir().unwrap(), database: database.into() }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.folder.path().join(format!("{name}.bacpac"))
    }

    fn copy(&self, by: &str) -> String {
        format!("cobalt_bacpac_{}_{by}", self.database.trim_start_matches("cobalt_"))
    }
}

/// Cobalt's file into Cobalt: the same schema, rows, and numbers to come.
async fn there_and_back(t: &Test, expected: &[&str]) {
    let (file, again, copy) = (t.file("ours"), t.file("ours_again"), t.copy("ours"));
    export(&t.database, &file).await;
    let done = import(&file, &copy).await;
    let failed: Vec<&str> = done.failed.iter().map(|f| f.what.as_str()).collect();
    assert_eq!(failed, expected, "{:#?}", done.failed);
    export(&copy, &again).await;
    let (a, b) = (Bacpac::open(&file).unwrap(), Bacpac::open(&again).unwrap());
    if expected.is_empty() {
        let differences = a.reading.schema.differences(&b.reading.schema);
        assert!(differences.is_empty(), "{differences:#?}");
    }
    assert_eq!(a.reading.state, b.reading.state);
    same("there and back", &rows(&a), &rows(&b));
    drop_database(&copy).await;
}

/// Microsoft's tool writes the same rows, imports ours, and Cobalt imports its file.
async fn with_the_tool(t: &Test, expected: &[&str]) {
    if !have_tool() {
        return;
    }
    let (ours, theirs) = (t.file("ours"), t.file("theirs"));
    let (by_them, by_us) = (t.copy("by_them"), t.copy("by_us"));
    export(&t.database, &ours).await;
    tool("Export", "Source", &t.database, &theirs).await;
    let wanted = rows(&Bacpac::open(&ours).unwrap());
    let b = Bacpac::open(&theirs).unwrap();
    same("the file of sqlpackage", &wanted, &rows(&b));
    let a = Bacpac::open(&ours).unwrap();
    // sqlpackage writes 0 for a table that has had no rows, and nothing for a last value of 1
    let numbers = |r: &cobalt_schema::Reading| {
        let mut s = r.state.clone();
        s.identities.retain(|_, v| v != "0" && v != "1");
        s
    };
    assert_eq!(numbers(&a.reading), numbers(&b.reading));

    drop_database(&by_them).await;
    tool("Import", "Target", &by_them, &ours).await;
    let file = t.file("by_them");
    export(&by_them, &file).await;
    // sqlpackage gives the values of a sql_variant other types when it imports them, from its own
    // files too: a `date` comes out as `datetime`. The number of rows is all that stays the same.
    let (mut wanted_there, mut there) = (wanted.clone(), rows(&Bacpac::open(&file).unwrap()));
    for t in a.tables.iter().filter(|t| t.columns.iter().any(|c| c.sql_type == SqlType::SqlVariant)) {
        for r in [&mut wanted_there, &mut there] {
            r.get_mut(&t.name).unwrap().1 = 0;
        }
    }
    same("our file, imported by sqlpackage", &wanted_there, &there);
    drop_database(&by_them).await;

    let done = import(&theirs, &by_us).await;
    let failed: Vec<&str> = done.failed.iter().map(|f| f.what.as_str()).collect();
    assert_eq!(failed, expected, "{:#?}", done.failed);
    let file = t.file("by_us");
    export(&by_us, &file).await;
    same("the file of sqlpackage, imported by us", &wanted, &rows(&Bacpac::open(&file).unwrap()));
    drop_database(&by_us).await;
}

async fn types(name: &str) -> Test {
    make(name, "Latin1_General_100_CS_AS").await;
    for script in [Some(TYPES), azure().is_some().then_some(NEW_TYPES)].into_iter().flatten() {
        let (errors, _) = run(&mut connect(name).await, script).await;
        assert!(errors.is_empty(), "{errors:#?}");
    }
    Test::new(name)
}

#[tokio::test(flavor = "multi_thread")]
async fn every_type() {
    if on("COBALT_TEST_MSSQL") {
        let t = types("cobalt_bacpac_types").await;
        there_and_back(&t, &[]).await;
        drop_database(&t.database).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn every_type_with_sqlpackage() {
    if on("COBALT_TEST_MSSQL") {
        let t = types("cobalt_bacpac_types2").await;
        with_the_tool(&t, &[]).await;
        drop_database(&t.database).await;
    }
}

/// A cancel leaves no file, and a session that goes on. Half an import leaves rows, so the next one
/// is refused.
#[tokio::test(flavor = "multi_thread")]
async fn cancelled() {
    if !on("COBALT_TEST_MSSQL") {
        return;
    }
    let t = Test::new("cobalt_bacpac_cancel");
    make(&t.database, "Latin1_General_100_CI_AS").await;
    let script = "CREATE TABLE dbo.big (id int NOT NULL IDENTITY PRIMARY KEY, a char(400) NOT NULL);
GO
INSERT dbo.big (a) SELECT TOP (200000) CONVERT(varchar(40), NEWID()) FROM sys.all_columns a CROSS JOIN sys.all_columns b;";
    let (errors, _) = run(&mut connect(&t.database).await, script).await;
    assert!(errors.is_empty(), "{errors:#?}");
    let file = t.file("big");

    let mut c = connect(&t.database).await;
    let cancel = c.cancel_handle();
    let r = c.export_bacpac(&file, "0.0.0", &mut |p| if p.rows > 20_000 { cancel.cancel() }).await;
    assert!(matches!(r, Err(cobalt_driver::DriverError::Cancelled)), "{r:?}");
    assert_eq!(std::fs::read_dir(t.folder.path()).unwrap().count(), 0);
    let x = c.export_bacpac(&file, "0.0.0", &mut |_| {}).await.unwrap();
    assert_eq!(x.rows, 200_000);

    let copy = t.copy("copy");
    make(&copy, "Latin1_General_100_CI_AS").await;
    let mut c = connect(&copy).await;
    let cancel = c.cancel_handle();
    let b = Arc::new(Bacpac::open(&file).unwrap());
    let r = c.import_bacpac(b.clone(), &mut |p| if p.rows > 20_000 { cancel.cancel() }).await;
    assert!(matches!(r, Err(cobalt_driver::DriverError::Cancelled)), "{r:?}");
    let r = c.import_bacpac(b, &mut |_| {}).await.unwrap_err();
    assert!(r.to_string().contains("isn't empty"), "{r}");
    drop((cancel, c));
    drop_database(&copy).await;
    drop_database(&t.database).await;
}

macro_rules! samples {
    ($($name:literal: $ours:ident, $tool:ident;)*) => {
        $(#[tokio::test(flavor = "multi_thread")]
        async fn $ours() {
            if on("COBALT_TEST_MSSQL") && on("COBALT_TEST_SCHEMA") {
                there_and_back(&Test::new($name), &[]).await;
            }
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn $tool() {
            if on("COBALT_TEST_MSSQL") && on("COBALT_TEST_SCHEMA") {
                with_the_tool(&Test::new($name), &[]).await;
            }
        })*
    };
}

samples! {
    "cobalt_wwi": wide_world_importers, wide_world_importers_with_sqlpackage;
    "cobalt_wwidw": the_warehouse, the_warehouse_with_sqlpackage;
    "cobalt_awlt": adventure_works, adventure_works_with_sqlpackage;
}
