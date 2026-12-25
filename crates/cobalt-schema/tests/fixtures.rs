//! One database read both ways gives one model; see `fixtures/README.md`.

use cobalt_schema::catalog::{build, Answers};
use cobalt_schema::*;
use std::fs::File;
use std::io::Read;

fn fixture(name: &str) -> String {
    format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))
}

/// The package's reading, and the catalog's.
fn both(name: &str) -> (Reading, Reading) {
    let path = fixture(name);
    let mut json = String::new();
    zip::ZipArchive::new(File::open(&path).unwrap()).unwrap().by_name("catalog.json").unwrap().read_to_string(&mut json).unwrap();
    let answers: Answers = serde_json::from_str(&json).unwrap();
    (dac::read_package(File::open(&path).unwrap()).unwrap(), build(&answers).unwrap())
}

#[test]
fn a_database_reads_the_same_both_ways() {
    for (name, tables, modules, properties) in [("WideWorldImporters-Full.zip", 48, 46, 400), ("WideWorldImportersDW-Full.zip", 29, 25, 235)] {
        let (file, live) = both(name);
        assert_eq!(file.schema.differences(&live.schema), Vec::<String>::new(), "{name}");
        assert_eq!(file.schema, live.schema, "{name}");
        assert!(file.unread.is_empty() && live.unread.is_empty(), "{name}: {:?} {:?}", file.unread, live.unread);
        // and it is all there
        let s = &file.schema;
        assert_eq!((s.tables.len(), s.modules.len(), s.properties.len()), (tables, modules, properties), "{name}");
        assert!(s.tables.iter().all(|t| !t.columns.is_empty() && t.columns.iter().all(|c| c.computed.is_some() || !c.data_type.name.is_empty())), "{name}");
        assert!(s.modules.iter().all(|m| m.definition.to_uppercase().contains("CREATE")), "{name}");
    }
}

/// SqlPackage leaves out the default filegroup of a table, and the place of an index that is where its
/// table is.
#[test]
fn a_default_filegroup_other_than_primary() {
    let (file, live) = both("filegroups.zip");
    assert_eq!(file.schema.differences(&live.schema), Vec::<String>::new());
    let data = Some(Place::Filegroup("DATA".into()));
    let table = |n: &str| file.schema.table("dbo", n).unwrap();
    assert_eq!((&table("heap_default").place, table("heap_default").text_filegroup.as_deref()), (&data, Some("DATA")));
    assert_eq!((&table("heap_primary").place, &table("heap_primary").text_filegroup), (&None, &None));
    assert_eq!((&table("heap_small").place, &table("heap_small").text_filegroup), (&data, &None));
    let index = |t: &str, i: &str| table(t).indexes.iter().find(|x| x.name.as_deref() == Some(i)).unwrap().place.clone();
    assert_eq!((index("pk_default", "i_same"), index("pk_default", "i_primary")), (data.clone(), None));
    assert_eq!((index("pk_primary", "i_same"), index("pk_primary", "i_data")), (None, data));
}

/// A project's package can leave out the place of an index on a table that names its own.
#[test]
fn an_index_without_a_place_is_with_its_table() {
    let (_, live) = both("filegroups.zip");
    let (xml, _) = pack::model_xml(&live.schema, pack::Platform::SqlServer(16));
    let place = "<Relationship Name=\"Filegroup\">";
    let start = xml.find("Name=\"[dbo].[pk_default].[i_same]\"").unwrap();
    let from = start + xml[start..].find(place).unwrap();
    let to = from + xml[from..].find("</Relationship>").unwrap() + "</Relationship>".len();
    assert!(!xml[start..from].contains("</Element>\n\t\t<Element") && xml[from..to].contains("[DATA]"), "{}", &xml[start..to]);
    let without = format!("{}{}", &xml[..from], &xml[to..]);
    let read = dac::read_model(without.as_bytes()).unwrap();
    assert_eq!(read.schema.differences(&live.schema), Vec::<String>::new());
}

#[test]
fn a_difference_is_found_and_named() {
    let (file, live) = both("WideWorldImporters-Full.zip");
    let mut other = live.schema.clone();
    let t = other.tables.iter_mut().find(|t| t.name.name == "Cities").unwrap();
    t.columns[1].nullable = true;
    t.columns.swap(4, 5);
    t.foreign_keys.pop();
    other.roles.remove(0);
    let found = file.schema.differences(&other);
    assert_eq!(found.len(), 3, "{found:#?}");
    assert!(found.iter().any(|d| d == "roles[External Sales]: only in the first"));
    assert!(found.iter().any(|d| d == "tables[[Application].[Cities]].columns[CityName].nullable: false, true"));

    // the order of columns is part of a table
    let mut other = live.schema.clone();
    other.tables[0].columns.swap(0, 1);
    let found = file.schema.differences(&other);
    assert!(found.len() == 1 && found[0].ends_with("columns: in another order"), "{found:#?}");
}

fn features() -> Reading {
    build(&serde_json::from_str(&std::fs::read_to_string(fixture("features.json")).unwrap()).unwrap()).unwrap()
}

/// What `features.sql` says, in the model.
#[test]
fn the_catalog_says_the_less_common_things() {
    let r = features();
    let s = &r.schema;
    let unread: Vec<_> = r.unread.iter().map(|(k, n)| (k.as_str(), *n)).collect();
    assert_eq!(unread, [("encrypted module", 1), ("lock escalation", 1), ("statistics", 1)]);
    assert!(s.options.read_committed_snapshot);

    let t = s.table("s", "Parent").unwrap();
    let c = |n: &str| t.columns.iter().find(|c| c.name == n).unwrap();
    assert_eq!(c("id").identity, Some(Identity { seed: "10".into(), increment: "5".into(), not_for_replication: true }));
    assert_eq!((c("code").data_type.schema.as_deref(), c("code").nullable), (Some("s"), false));
    assert_eq!(c("guid").default, Some(DefaultConstraint { name: None, expression: "newsequentialid()".into() }));
    assert!(c("guid").row_guid && c("rare").sparse && c("note").data_type.xml_document);
    assert_eq!(c("name").collation.as_deref(), Some("Latin1_General_BIN2"));
    assert_eq!(c("name").data_type.length, Some(Length::Of(40)), "in characters");
    assert_eq!(c("total").computed, Some(Computed { expression: "[id]*(2)".into(), persisted: true, not_null: true }));
    assert_eq!((c("amount").data_type.name.as_str(), c("stamp").data_type.name.as_str()), ("real", "timestamp"));
    assert_eq!(c("secret").masked.as_deref(), Some(r#"partial(1, "x", 1)"#));
    let key = t.primary_key.as_ref().unwrap();
    assert_eq!((key.name.as_ref(), key.kind), (None, IndexKind::Clustered), "the server made its name up");
    assert_eq!((t.uniques[0].fill_factor, t.uniques[0].pad), (Some(80), true));
    let i = |n: &str| t.indexes.iter().find(|i| i.name.as_deref() == Some(n)).unwrap();
    assert!(i("IX_Parent_rare").columns[0].descending && i("IX_Parent_off").disabled);
    assert_eq!(i("IX_Parent_rare").included, ["amount", "ratio"]);
    assert_eq!(i("IX_Parent_rare").filter.as_deref(), Some("[rare] IS NOT NULL"));
    let code = i("IX_Parent_code");
    assert!(code.unique && code.ignore_duplicates && code.no_recompute && code.no_page_locks && !code.no_row_locks);
    assert_eq!(code.place, Some(Place::Filegroup("Slow".into())));
    assert_eq!(t.xml_indexes[1].secondary, Some(("PX_Parent_note".into(), "PATH".into())));
    assert_eq!(t.checks[0], Check { expression: "[id]>(0)".into(), ..Default::default() });

    let child = s.table("s", "Child").unwrap();
    let years = Some(Place::Partitioned { scheme: "Years".into(), column: "at".into() });
    assert_eq!((&child.place, &child.indexes[0].place), (&years, &years));
    assert_eq!(child.foreign_keys[1].on_delete, Action::Cascade);
    assert!(child.foreign_keys[0].disabled && child.foreign_keys[0].not_trusted && child.foreign_keys[0].not_for_replication);
    let heap = s.table("s", "Heap").unwrap();
    assert_eq!((heap.compression.len(), heap.text_filegroup.as_deref()), (1, Some("Slow")));
    let versioned = s.table("s", "Versioned").unwrap();
    assert_eq!(versioned.history, Some(Name::new("s", "VersionedHistory")));
    assert!(versioned.columns[2].hidden && versioned.columns[2].generated == Some(Generated::RowStart));
    assert_eq!(versioned.primary_key.as_ref().unwrap().compression[0].level, CompressionLevel::Page);

    assert_eq!(s.partition_functions[0].boundaries, ["01/01/2024 00:00:00", "01/01/2025 06:30:00"]);
    let ids = s.sequences.iter().find(|q| q.name.name == "Ids").unwrap();
    assert_eq!((ids.min.as_deref(), ids.max.as_deref(), ids.cycle, ids.cache), (Some("0"), Some("1000"), true, Cache::Of(50)));
    let plain = s.sequences.iter().find(|q| q.name.name == "Plain").unwrap();
    assert_eq!((&plain.min, &plain.max, plain.cache), (&None, &None, Cache::None));
    let lines = &s.table_types[0];
    assert_eq!((lines.primary_key.is_some(), lines.uniques.len(), lines.checks.len(), lines.indexes.len()), (true, 1, 1, 1));
    assert!(lines.columns[2].default.is_some());

    let m = |n: &str| s.modules.iter().find(|m| m.name.name == n).unwrap();
    assert!(!m("Old").quoted_identifier && !m("Old").ansi_nulls && m("Totals").quoted_identifier);
    assert!(m("Parent_delete").disabled && m("Names_insert").parent == Some(Name::new("s", "Names")));
    assert_eq!((m("NoDrops").kind, &m("NoDrops").parent), (ModuleKind::DatabaseTrigger, &None));
    assert_eq!((s.view_indexes[0].view.name.as_str(), s.view_indexes[0].index.unique), ("Totals", true));
    assert_eq!(s.synonyms[0].target, "[other_server].[db].[dbo].[t]");
    assert_eq!((s.users[0].sign_in, s.users[0].default_schema.as_deref()), (SignIn::None, Some("s")));
    assert_eq!(s.members.len(), 2);
    let on = |k: &str, p: &[&str]| Host { kind: k.into(), path: p.iter().map(|s| s.to_string()).collect() };
    assert!(s.permissions.contains(&Permission { state: PermissionState::Deny, permission: "DELETE".into(), on: on("Object", &["s", "Parent"]), to: "Readers".into() }));
    assert!(s.permissions.contains(&Permission { state: PermissionState::Grant, permission: "UPDATE".into(), on: on("Object", &["s", "Parent", "name"]), to: "Readers".into() }));
    assert!(s.properties.contains(&Property { on: on("Parameter", &["s", "Old", "@a"]), name: "About".into(), value: "42".into() }));
    assert!(s.properties.contains(&Property { on: on("Table", &["s", "Parent"]), name: "About".into(), value: "It's the parent".into() }));
}

/// The shapes of a file compiled from a SQL project, which the samples do not have.
#[test]
fn a_compiled_project() {
    let r = dac::read_model(std::io::BufReader::new(File::open(fixture("project.xml")).unwrap())).unwrap();
    let s = &r.schema;
    assert_eq!(s.options.compatibility, 160);
    let t = s.table("dbo", "Orders").unwrap();
    assert_eq!(t.primary_key.as_ref().map(|k| (k.name.clone(), k.kind)), Some((None, IndexKind::Clustered)));
    assert_eq!(t.columns[0].identity.as_ref().map(|i| i.seed.as_str()), Some("1000"));
    assert_eq!(t.columns[1].data_type, DataType { schema: Some("dbo".into()), name: "Code".into(), ..Default::default() });
    assert_eq!(t.columns[1].default, Some(DefaultConstraint { name: None, expression: "'x'".into() }));
    assert_eq!(t.columns[2].data_type.xml_schemas, Some(Name::new("dbo", "Notes")));
    assert_eq!(t.xml_indexes, [XmlIndex { name: "PX".into(), column: "note".into(), secondary: None }]);
    assert_eq!((t.foreign_keys[0].on_delete, t.foreign_keys[0].on_update), (Action::Cascade, Action::None));
    assert_eq!(t.indexes[0].filter.as_deref(), Some("[code] IS NOT NULL"));
    assert!(t.indexes[0].unique && t.indexes[0].columns[0].descending);
    assert_eq!(s.alias_types[0], AliasType { name: Name::new("dbo", "Code"), base: DataType::built_in("nvarchar", Some(Length::Of(15)), None, None), nullable: false });
    let m = &s.modules[0];
    assert_eq!((m.kind, m.parent.clone()), (ModuleKind::Trigger, Some(Name::new("dbo", "Orders"))));
    assert_eq!(m.definition, "CREATE TRIGGER dbo.T ON dbo.Orders FOR INSERT AS\nRETURN;");
    assert!(m.quoted_identifier, "as the header says");
    assert_eq!(s.users[0], User { name: "app".into(), sign_in: SignIn::Login, login: Some("app".into()), default_schema: None });
    assert_eq!(s.members[0], Member { role: "db_owner".into(), member: "app".into() });
    assert_eq!(s.permissions[0].permission, "EXECUTE");
    assert_eq!(s.synonyms[0].target, "[$(Other)].[dbo].[t]");
    assert_eq!(s.others, [Other { kind: "SqlAssembly".into(), name: "[clr]".into() }]);
    // a login's password is neither kept nor counted by value; what is not known is said
    let unread: Vec<_> = r.unread.iter().map(|(k, n)| (k.as_str(), *n)).collect();
    assert_eq!(unread, [("SqlIndex.SomethingNew", 1), ("SqlLogin", 1)]);
    assert!(!format!("{r:?}").contains("hunter2"));
}

#[test]
fn what_is_not_a_package_says_so() {
    let e = dac::read_package(std::io::Cursor::new(b"not a zip".to_vec())).unwrap_err().to_string();
    assert!(e.starts_with("this file is not a dacpac or a bacpac"), "{e}");
    let model = |s: &str| dac::read_model(s.as_bytes()).unwrap_err().to_string();
    assert_eq!(model("<a/>"), "model.xml could not be read: it has no DataSchemaModel");
    assert!(model(r#"<DataSchemaModel DspName="x"><Model><Element Type="SqlTable">"#).contains("ends in the middle"));
    let deep = format!(r#"<DataSchemaModel DspName="x"><Model>{}"#, r#"<Element Type="a"><Relationship Name="b"><Entry>"#.repeat(5000));
    assert!(model(&deep).contains("nested too deeply"));
}
