//! Plans that need no server. `crates/cobalt-driver/tests/publish.rs` runs plans on one.

use cobalt_schema::catalog::{build, Answers};
use cobalt_schema::pack::Platform;
use cobalt_schema::publish::{plan, Action, Choices, Risk};
use cobalt_schema::*;

const SERVER: Platform = Platform::SqlServer(16);
const ALL: Choices = Choices { drops: true, sign_ins: true, options: true };

fn features() -> Schema {
    let json = std::fs::read_to_string(format!("{}/tests/fixtures/features.json", env!("CARGO_MANIFEST_DIR"))).unwrap();
    build(&serde_json::from_str::<Answers>(&json).unwrap()).unwrap().schema
}

fn empty(like: &Schema) -> Schema {
    Schema { options: like.options.clone(), ..Default::default() }
}

#[test]
fn nothing_to_do() {
    let s = features();
    for choices in [ALL, Choices::default()] {
        let p = plan(&s, &s, SERVER, choices);
        assert!(p.is_empty(), "{:#?}", p.all().collect::<Vec<_>>());
        assert_eq!(p.kept, Vec::<String>::new());
    }
}

/// An empty package empties the database only when drops are asked for.
#[test]
fn drops_are_asked_for() {
    let s = features();
    let p = plan(&empty(&s), &s, SERVER, Choices { drops: false, ..ALL });
    assert!(p.is_empty(), "{:#?}", p.all().collect::<Vec<_>>());
    for t in &s.tables {
        assert!(p.kept.contains(&format!("table {}", t.name)), "{}", t.name);
    }
    let p = plan(&empty(&s), &s, SERVER, ALL);
    assert_eq!(p.kept, Vec::<String>::new());
    let lost: Vec<_> = p.all().filter(|x| x.risk == Risk::LosesData).collect();
    assert_eq!(lost.len(), s.tables.len());
    assert!(lost.iter().all(|x| x.action == Action::Drop && x.kind == "table"));
}

#[test]
fn names_that_differ_in_case() {
    let mut a = features();
    let mut b = a.clone();
    b.options.collation = "SQL_Latin1_General_CP1_CI_AS".into();
    let old = a.tables[0].name.clone();
    a.tables[0].name.name = old.name.to_uppercase();
    assert!(plan(&a, &b, SERVER, ALL).blocked.is_some_and(|w| w.contains(&old.to_string())));
}

/// Azure SQL and Fabric have one filegroup.
#[test]
fn no_filegroups_in_azure() {
    let s = features();
    let mut other = s.clone();
    other.tables[0].place = Some(Place::Filegroup("Archive".into()));
    other.filegroups.push(Filegroup { name: "Archive".into(), ..other.filegroups.first().cloned().unwrap_or_default() });
    for platform in [Platform::AzureSql, Platform::FabricSql] {
        let p = plan(&other, &empty(&s), platform, ALL);
        assert!(p.notes.iter().any(|n| n.contains("only PRIMARY")), "{:?}", p.notes);
        assert!(!p.script(&[]).contains("[Archive]"));
    }
}

#[test]
fn a_script_says_what_it_is() {
    let s = features();
    let script = plan(&s, &empty(&s), SERVER, ALL).script(&["Made by a test".into()]);
    assert!(script.starts_with("-- Made by a test\n"));
    assert_eq!(script.matches("BEGIN TRANSACTION;").count(), script.matches("\nCOMMIT;").count());
    // a module's batch holds only the module: the server keeps every character of it
    for m in &s.modules {
        assert!(script.contains(&format!("GO\n{}", m.definition.trim_end())), "{}", m.name);
    }
}
