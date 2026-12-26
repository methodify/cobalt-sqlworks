//! Extracts databases of the Docker SQL Server as dacpacs, and publishes those to databases it makes
//! and drops itself (`cobalt_publish_…`).
//!
//! `COBALT_TEST_MSSQL=1`. `round_trips_of_the_samples` also needs `COBALT_TEST_SCHEMA=1`, for the
//! sample databases of `docs/design/schema_model.md`. With `COBALT_SQLPACKAGE` set to the path of
//! Microsoft's `sqlpackage.exe`, the `sqlpackage_…` tests compare the two tools' packages.
//!
//! `COBALT_TEST_AZURE_SQL` (an Azure SQL server's address), `COBALT_TEST_AZURE_USER`, and
//! `COBALT_TEST_AZURE_PASSWORD` run the tests there instead. Each database they make is an S0, which
//! costs money while it is there. The ones for filegroups and for the samples are for SQL Server.

use cobalt_core::*;
use cobalt_driver::mssql::MssqlDriver;
use cobalt_driver::{Connection, Driver, StreamItem};
use cobalt_schema::pack::{write_package, About, Platform};
use cobalt_schema::publish::{plan, Action, Choices, Plan, Risk};
use cobalt_schema::{dac, Reading, Schema};
use futures_util::StreamExt;

const ALL: Choices = Choices { drops: true, sign_ins: true, options: true };

fn on(name: &str) -> bool {
    let on = std::env::var(name).is_ok_and(|v| v == "1");
    if !on {
        eprintln!("skipped (set {name}=1)");
    }
    on
}

/// The Azure SQL server to test on, with its user and password.
fn azure() -> Option<(String, String, String)> {
    let v = |n: &str| std::env::var(n).ok().filter(|v| !v.is_empty());
    Some((v("COBALT_TEST_AZURE_SQL")?, v("COBALT_TEST_AZURE_USER")?, v("COBALT_TEST_AZURE_PASSWORD")?))
}

fn platform() -> Platform {
    if azure().is_some() { Platform::AzureSql } else { Platform::SqlServer(16) }
}

/// The server's address, with a user and password.
fn server() -> (String, String, String) {
    azure().unwrap_or_else(|| ("localhost,1433".into(), "sa".into(), std::env::var("COBALT_TEST_MSSQL_PASSWORD").unwrap_or_else(|_| "Cobalt!Dev2026pw".into())))
}

async fn connect(database: &str) -> Box<dyn Connection> {
    let local = azure().is_none();
    let (server, user, password) = server();
    let mut p = ConnectionProfile::new(server, AuthMethod::SqlLogin { user: user.clone(), password: None });
    p.database = Some(database.into());
    p.options.trust_server_certificate = local;
    let creds = ResolvedCredentials::SqlLogin { user, password: Secret::new(password) };
    for _ in 0..12 {
        match MssqlDriver::new().connect(&p, &creds, ConnectionRole::Query).await {
            // Azure SQL can take a while to open a database it has just made
            Err(e) if !local && e.to_string().contains("Cannot open database") => tokio::time::sleep(std::time::Duration::from_secs(5)).await,
            r => return r.expect("connect"),
        }
    }
    panic!("{database} doesn't open");
}

/// Every batch of a script, one after the other, as a query tab runs them. The errors, with the
/// batch each came from, and what was printed.
async fn run(c: &mut Box<dyn Connection>, script: &str) -> (Vec<String>, Vec<String>) {
    let (mut errors, mut printed) = (Vec::new(), Vec::new());
    for b in cobalt_sql::split_batches(script) {
        let mut stream = c.execute(&b.sql, &ExecOptions::default()).await.unwrap();
        while let Some(item) = stream.next().await {
            if let StreamItem::Message(m) = item {
                if m.is_error {
                    errors.push(format!("{} ({}) in\n{}", m.message, m.number, b.sql));
                } else {
                    printed.push(m.message);
                }
            }
        }
    }
    (errors, printed)
}

async fn drop_database(name: &str) {
    let mut c = connect("master").await;
    // Azure SQL has no SINGLE_USER, and drops a database that has connections
    let drop = if azure().is_some() { format!("DROP DATABASE IF EXISTS [{name}];") } else { format!("IF DB_ID(N'{name}') IS NOT NULL BEGIN ALTER DATABASE [{name}] SET SINGLE_USER WITH ROLLBACK IMMEDIATE; DROP DATABASE [{name}]; END") };
    let (errors, _) = run(&mut c, &drop).await;
    assert!(errors.is_empty(), "{errors:#?}");
}

async fn new_database(name: &str, script: &str) {
    drop_database(name).await;
    let mut c = connect("master").await;
    let (errors, _) = run(&mut c, &format!("CREATE DATABASE [{name}]{};", if azure().is_some() { " (SERVICE_OBJECTIVE = 'S0')" } else { "" })).await;
    assert!(errors.is_empty(), "{errors:#?}");
    let (errors, _) = run(&mut connect(name).await, script).await;
    assert!(errors.is_empty(), "{errors:#?}");
}

async fn read(name: &str) -> Reading {
    connect(name).await.read_schema(name).await.unwrap()
}

/// Through a file, as a dacpac goes.
fn through_a_package(s: &Schema) -> Schema {
    let about = About { name: "test".into(), platform: platform(), at: "2026-12-23T10:15:00Z".into(), product_version: "0.0.0.0".into() };
    let mut file = std::io::Cursor::new(Vec::new());
    println!("left out: {:?}", write_package(s, &about, &mut file).unwrap());
    dac::read_package(file).unwrap().schema
}

async fn publish(source: &Schema, to: &str, choices: Choices) -> Plan {
    let target = read(to).await.schema;
    let p = plan(source, &target, platform(), choices);
    assert_eq!(p.blocked, None);
    let script = p.script(&[]);
    // a query tab would ask for the values of its parameters
    assert_eq!(cobalt_sql::params::find(&script, cobalt_sql::Dialect::TSql), []);
    if let Ok(folder) = std::env::var("COBALT_PUBLISH_SCRIPTS") {
        std::fs::write(format!("{folder}/{to}.sql"), &script).unwrap();
    }
    let (errors, printed) = run(&mut connect(to).await, &script).await;
    assert!(errors.is_empty(), "{to}: {}", errors[0].chars().take(3000).collect::<String>());
    assert!(printed.iter().any(|m| m == "Published."), "{printed:?}");
    p
}

/// Extract `from`, publish it to an empty database, and compare; then publish again, which has
/// nothing to do.
async fn round_trip(from: &str) {
    let original = read(from).await.schema;
    let mut wanted = through_a_package(&original);
    let to = format!("cobalt_publish_{from}");
    new_database(&to, "").await;
    // a new database has the server's collation
    let collation = format!("ALTER DATABASE [{to}] COLLATE {};", original.options.collation);
    let (errors, _) = run(&mut connect("master").await, &collation).await;
    assert!(errors.is_empty(), "{errors:#?}");
    let first = publish(&wanted, &to, ALL).await;
    println!("{from}: {} steps, notes {:#?}", first.all().count(), first.notes);
    let made = read(&to).await.schema;
    wanted.others.clear();
    let mut made_without = made.clone();
    made_without.others.clear();
    // a new table has no rows to distrust (the server never trusts NOT FOR REPLICATION)
    for t in &mut wanted.tables {
        t.checks.iter_mut().filter(|c| !c.disabled && !c.not_for_replication).for_each(|c| c.not_trusted = false);
        t.foreign_keys.iter_mut().filter(|c| !c.disabled && !c.not_for_replication).for_each(|c| c.not_trusted = false);
    }
    let differences = wanted.differences(&made_without);
    assert!(differences.is_empty(), "{from}: {differences:#?}");
    let again = plan(&wanted, &made, platform(), ALL);
    assert!(again.is_empty(), "{from}: {:#?}", again.all().collect::<Vec<_>>());
    drop_database(&to).await;
}

macro_rules! samples {
    ($($test:ident: $name:literal;)*) => {
        $(#[tokio::test(flavor = "multi_thread")]
        async fn $test() {
            if on("COBALT_TEST_MSSQL") && on("COBALT_TEST_SCHEMA") {
                round_trip($name).await;
            }
        })*
    };
}

samples! {
    round_trip_of_features: "cobalt_features";
    round_trip_of_wide_world_importers: "cobalt_wwi";
    round_trip_of_the_warehouse: "cobalt_wwidw";
    round_trip_of_adventure_works: "cobalt_awlt";
}

async fn sqlpackage(arguments: Vec<String>) -> String {
    let tool = std::env::var("COBALT_SQLPACKAGE").unwrap();
    let mut c = std::process::Command::new(tool);
    c.args(arguments).env("DACFX_TELEMETRY_OPTOUT", "1");
    let out = tokio::task::spawn_blocking(move || c.output()).await.unwrap().unwrap();
    let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "{said}");
    said
}

/// Microsoft's tool opens our package and finds what is expected to differ from the database it came
/// from; and we read its package as the same schema.
async fn agrees(database: &str, expected: &[&str]) {
    if !on("COBALT_TEST_MSSQL") || !on("COBALT_TEST_SCHEMA") {
        return;
    }
    if std::env::var("COBALT_SQLPACKAGE").is_err() {
        eprintln!("skipped (set COBALT_SQLPACKAGE)");
        return;
    }
    let (address, user, password) = server();
    let folder = tempfile::tempdir().unwrap();
    let path = |n: &str| folder.path().join(n).display().to_string();
    let server = |side: &str| {
        vec![
            format!("/{side}ServerName:{address}"),
            format!("/{side}DatabaseName:{database}"),
            format!("/{side}User:{user}"),
            format!("/{side}Password:{password}"),
            format!("/{side}TrustServerCertificate:{}", azure().is_none()),
        ]
    };
    let live = read(database).await.schema;
    let about = About { name: database.into(), platform: platform(), at: "2026-12-23T10:15:00Z".into(), product_version: "0.0.0.0".into() };
    write_package(&live, &about, std::fs::File::create(path("ours.dacpac")).unwrap()).unwrap();
    let mut report = vec!["/Action:DeployReport".into(), format!("/SourceFile:{}", path("ours.dacpac")), format!("/OutputPath:{}", path("report.xml"))];
    report.extend(server("Target"));
    let mut extract = vec!["/Action:Extract".into(), format!("/TargetFile:{}", path("theirs.dacpac")), "/p:VerifyExtraction=False".into(), "/p:IgnorePermissions=False".into()];
    extract.extend(server("Source"));
    if azure().is_some() {
        // a small database there is too slow for both at once
        for a in [&mut report, &mut extract] {
            a.push("/p:CommandTimeout=300".into());
        }
        sqlpackage(report).await;
        sqlpackage(extract).await;
    } else {
        tokio::join!(sqlpackage(report), sqlpackage(extract));
    }
    let report = std::fs::read_to_string(path("report.xml")).unwrap();
    let found: Vec<&str> = report.split("<Item Value=\"").skip(1).filter_map(|s| s.split('"').next()).collect();
    let theirs = dac::read_package(std::fs::File::open(path("theirs.dacpac")).unwrap()).unwrap();
    // the model has no place for it, and says so when it reads the catalog too
    assert!(theirs.unread.keys().all(|k| k == "SqlTable.LockEscalation"), "{database}: {:?}", theirs.unread);
    let differences = theirs.schema.differences(&live);
    let places: Vec<_> = differences.iter().filter(|d| d.contains("place") || d.contains("filegroup")).collect();
    assert!(places.is_empty(), "{database}: {places:#?}");
    assert!(found == expected, "{database}: {report}\n{differences:#?}");
    println!("{database}: theirs and the catalog {differences:#?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn sqlpackage_features() {
    // what the extraction says it leaves out: statistics, lock escalation, and the type of a property's value
    agrees("cobalt_features", &["[s].[Parent].[Stat_ratio]", "[s].[Heap]", "[s].[Old].[@a].[About]"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn sqlpackage_wide_world_importers() {
    agrees("cobalt_wwi", &[]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn sqlpackage_the_warehouse() {
    agrees("cobalt_wwidw", &[]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn sqlpackage_adventure_works() {
    // Azure's own copy of the sample has no description on the filegroup
    agrees("cobalt_awlt", if azure().is_some() { &[] } else { &["[PRIMARY].[MS_Description]"] }).await;
}

/// The default filegroup is not `PRIMARY`: what each tool leaves out of its file, the other reads as
/// it was meant.
#[tokio::test(flavor = "multi_thread")]
async fn sqlpackage_another_default_filegroup() {
    if !on("COBALT_TEST_MSSQL") || azure().is_some() {
        return;
    }
    let name = "cobalt_publish_filegroups";
    new_database(name, include_str!("../../cobalt-schema/tests/fixtures/filegroups.sql")).await;
    agrees(name, &[]).await;
    round_trip(name).await;
    drop_database(name).await;
}

/// The server puts what names no filegroup on the default one, so the script names `PRIMARY` too.
#[tokio::test(flavor = "multi_thread")]
async fn primary_when_the_default_is_another() {
    if !on("COBALT_TEST_MSSQL") || azure().is_some() {
        return;
    }
    let (from, to) = ("cobalt_publish_primary_from", "cobalt_publish_primary_to");
    let source = "
        create type dbo.long_text from varchar(max);
        go
        create table dbo.small_heap (a int);
        create table dbo.large_heap (a int, t nvarchar(max));
        create table dbo.alias_heap (a int, t dbo.long_text);
        create table dbo.keyed (a int not null constraint pk primary key, b int constraint u unique, x xml);
        create table dbo.nonclustered_key (a int not null constraint pk_n primary key nonclustered, b int);
        create table dbo.columnstore (a int, index c clustered columnstore);
        create table dbo.there (a int not null, b int);
        create clustered index i_there on dbo.there (a);
        create index i_new on dbo.there (b);
        create index i_b on dbo.keyed (b);
        go
        create view dbo.v with schemabinding as select a, b from dbo.keyed;
        go
        create unique clustered index iv on dbo.v (a);
        create index iv2 on dbo.v (b);";
    new_database(from, source).await;
    // only the filegroup, and one table that is there already
    let (filegroup, _) = include_str!("../../cobalt-schema/tests/fixtures/filegroups.sql").split_once("create type").unwrap();
    new_database(to, &format!("{filegroup}\ncreate table dbo.there (a int not null, b int) on [PRIMARY];\ncreate clustered index i_there on dbo.there (a) on [PRIMARY];")).await;
    let wanted = through_a_package(&read(from).await.schema);
    publish(&wanted, to, ALL).await;
    let made = read(to).await.schema;
    let mut differences = wanted.differences(&made);
    differences.retain(|d| !d.starts_with("filegroups[DATA]"));
    assert!(differences.is_empty(), "{differences:#?}");
    let again = plan(&wanted, &made, platform(), ALL);
    assert!(again.is_empty() && again.notes.is_empty(), "{:#?} {:#?}", again.all().collect::<Vec<_>>(), again.notes);
    drop_database(from).await;
    drop_database(to).await;
}

const OLD: &str = include_str!("publish/old.sql");
const NEW: &str = include_str!("publish/new.sql");

/// The first column of a query, as text.
async fn values(database: &str, sql: &str) -> Vec<String> {
    let mut c = connect(database).await;
    let (errors, printed) = run(&mut c, &format!("DECLARE @s nvarchar(max); SELECT @s = STRING_AGG(CONVERT(nvarchar(max), x.v), N'|') WITHIN GROUP (ORDER BY x.v) FROM ({sql}) x (v); PRINT @s;")).await;
    assert!(errors.is_empty(), "{errors:#?}");
    printed.join("").split('|').map(str::to_string).collect()
}

/// A database with rows becomes another one, and the rows stay.
#[tokio::test(flavor = "multi_thread")]
async fn a_database_with_rows_changes() {
    if !on("COBALT_TEST_MSSQL") {
        return;
    }
    let (a, b) = ("cobalt_publish_change_old", "cobalt_publish_change_new");
    new_database(a, OLD).await;
    new_database(b, NEW).await;
    let wanted = through_a_package(&read(b).await.schema);
    let p = publish(&wanted, a, ALL).await;
    println!("{:#?}", p.notes);
    let risk = |kind: &str, object: &str| p.all().filter(|s| s.kind == kind && s.object.contains(object)).map(|s| s.risk).max();
    assert_eq!(risk("table", "[gone].[Things]"), Some(Risk::LosesData));
    assert_eq!(risk("column", "[old_column]"), Some(Risk::LosesData));
    assert_eq!(risk("procedure", "[gone].[Old]"), Some(Risk::Drops));
    assert_eq!(risk("index", "[IX_code]"), Some(Risk::Depends));
    assert_eq!(risk("table", "[extra].[Lines]"), Some(Risk::Safe));
    assert_eq!(risk("procedure", "[sales].[Same]"), None);
    let made = read(a).await.schema;
    let differences = wanted.differences(&made);
    assert!(differences.is_empty(), "{differences:#?}");
    let again = plan(&wanted, &made, platform(), ALL);
    assert!(again.is_empty(), "{:#?}", again.all().collect::<Vec<_>>());
    assert_eq!(values(a, "SELECT CONCAT(id, name, code, points, level, note, twice, since) FROM sales.Customer").await, ["1AdaA101first202026-01-01", "2BéaB202402026-01-01"]);
    assert_eq!(values(a, "SELECT CONCAT(customer, ':', total) FROM sales.Totals").await, ["1:30.75", "2:5.00"]);
    drop_database(a).await;
    drop_database(b).await;
}

/// With everything off, what only the database has stays, and the plan says so.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_dropped_unasked() {
    if !on("COBALT_TEST_MSSQL") {
        return;
    }
    let (a, b) = ("cobalt_publish_keep_old", "cobalt_publish_keep_new");
    new_database(a, OLD).await;
    new_database(b, NEW).await;
    let wanted = through_a_package(&read(b).await.schema);
    let p = publish(&wanted, a, Choices::default()).await;
    println!("{:#?}\n{:#?}", p.kept, p.notes);
    assert!(p.all().all(|s| s.action != Action::Drop && s.risk < Risk::Drops), "{:#?}", p.all().filter(|s| s.action == Action::Drop).collect::<Vec<_>>());
    for k in ["table [gone].[Things]", "column [sales].[Customer].[old_column]", "schema [gone]", "module [gone].[Old]", "index [sales].[Customer].[IX_old]"] {
        assert!(p.kept.iter().any(|x| x == k), "{k}: {:#?}", p.kept);
    }
    assert!(p.notes.iter().any(|n| n.contains("**Users and permissions**")));
    assert_eq!(values(a, "SELECT CONCAT(old_column, name) FROM sales.Customer").await, ["5Ada", "5Béa"]);
    // what the reader could do, the reader still can
    assert_eq!(values(a, "SELECT CONCAT(permission_name, OBJECT_NAME(major_id)) FROM sys.database_permissions WHERE grantee_principal_id = USER_ID('reader')").await, ["EXECUTETakeIds", "SELECTNamed"]);
    let again = plan(&wanted, &read(a).await.schema, platform(), Choices::default());
    assert!(again.is_empty(), "{:#?}", again.all().collect::<Vec<_>>());
    drop_database(a).await;
    drop_database(b).await;
}

/// A step that fails undoes the ones before it.
#[tokio::test(flavor = "multi_thread")]
async fn a_failure_undoes_everything() {
    if !on("COBALT_TEST_MSSQL") {
        return;
    }
    let (a, b) = ("cobalt_publish_fail_old", "cobalt_publish_fail_new");
    new_database(a, OLD).await;
    new_database(b, NEW).await;
    // two customers with one code: the unique index of the package can't be made
    let (errors, _) = run(&mut connect(a).await, "UPDATE sales.Customer SET code = N'A';").await;
    assert!(errors.is_empty(), "{errors:#?}");
    let before = read(a).await.schema;
    let p = plan(&through_a_package(&read(b).await.schema), &before, platform(), ALL);
    let (errors, printed) = run(&mut connect(a).await, &p.script(&[])).await;
    assert_eq!(errors.len(), 1, "{errors:#?}");
    assert!(errors[0].contains("(1505)"), "{}", errors[0]);
    assert!(printed.iter().any(|m| m.starts_with("Stopped at an error.")) && !printed.iter().any(|m| m == "Published."), "{printed:#?}");
    assert_eq!(before.differences(&read(a).await.schema), Vec::<String>::new());
    drop_database(a).await;
    drop_database(b).await;
}
