//! A test's SQL Server: Docker's, or one of Azure's (`tests/publish.rs` says how to name it).
#![allow(dead_code)]

use cobalt_core::*;
use cobalt_driver::mssql::MssqlDriver;
use cobalt_driver::{Connection, Driver, StreamItem};
use cobalt_schema::pack::Platform;
use cobalt_schema::Reading;
use futures_util::StreamExt;

pub fn on(name: &str) -> bool {
    let on = std::env::var(name).is_ok_and(|v| v == "1");
    if !on {
        eprintln!("skipped (set {name}=1)");
    }
    on
}

/// The Azure SQL server to test on, with its user and password.
pub fn azure() -> Option<(String, String, String)> {
    let v = |n: &str| std::env::var(n).ok().filter(|v| !v.is_empty());
    Some((v("COBALT_TEST_AZURE_SQL")?, v("COBALT_TEST_AZURE_USER")?, v("COBALT_TEST_AZURE_PASSWORD")?))
}

pub fn platform() -> Platform {
    if azure().is_some() { Platform::AzureSql } else { Platform::SqlServer(16) }
}

/// The server's address, with a user and password.
pub fn server() -> (String, String, String) {
    azure().unwrap_or_else(|| ("localhost,1433".into(), "sa".into(), std::env::var("COBALT_TEST_MSSQL_PASSWORD").unwrap_or_else(|_| "Cobalt!Dev2026pw".into())))
}

pub async fn connect(database: &str) -> Box<dyn Connection> {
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
pub async fn run(c: &mut Box<dyn Connection>, script: &str) -> (Vec<String>, Vec<String>) {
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

pub async fn drop_database(name: &str) {
    let mut c = connect("master").await;
    // Azure SQL has no SINGLE_USER, and drops a database that has connections
    let drop = if azure().is_some() { format!("DROP DATABASE IF EXISTS [{name}];") } else { format!("IF DB_ID(N'{name}') IS NOT NULL BEGIN ALTER DATABASE [{name}] SET SINGLE_USER WITH ROLLBACK IMMEDIATE; DROP DATABASE [{name}]; END") };
    let (errors, _) = run(&mut c, &drop).await;
    assert!(errors.is_empty(), "{errors:#?}");
}

pub async fn new_database(name: &str, script: &str) {
    drop_database(name).await;
    let mut c = connect("master").await;
    let (errors, _) = run(&mut c, &format!("CREATE DATABASE [{name}]{};", if azure().is_some() { " (SERVICE_OBJECTIVE = 'S0')" } else { "" })).await;
    assert!(errors.is_empty(), "{errors:#?}");
    let (errors, _) = run(&mut connect(name).await, script).await;
    assert!(errors.is_empty(), "{errors:#?}");
}

pub async fn read(name: &str) -> Reading {
    connect(name).await.read_schema(name).await.unwrap()
}

pub async fn sqlpackage(arguments: Vec<String>) -> String {
    let tool = std::env::var("COBALT_SQLPACKAGE").unwrap();
    let mut c = std::process::Command::new(tool);
    c.args(arguments).env("DACFX_TELEMETRY_OPTOUT", "1");
    let out = tokio::task::spawn_blocking(move || c.output()).await.unwrap().unwrap();
    let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "{said}");
    said
}

pub async fn values(database: &str, sql: &str) -> Vec<String> {
    let mut c = connect(database).await;
    let (errors, printed) = run(&mut c, &format!("DECLARE @s nvarchar(max); SELECT @s = STRING_AGG(CONVERT(nvarchar(max), x.v), N'|') WITHIN GROUP (ORDER BY x.v) FROM ({sql}) x (v); PRINT @s;")).await;
    assert!(errors.is_empty(), "{errors:#?}");
    printed.join("").split('|').map(str::to_string).collect()
}
