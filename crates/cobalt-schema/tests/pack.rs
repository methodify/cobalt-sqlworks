//! A package Cobalt writes reads back as the schema it was made from.

use cobalt_schema::catalog::{build, Answers};
use cobalt_schema::pack::{model_xml, write_package, About, Platform};
use cobalt_schema::*;
use std::io::{Cursor, Read};

fn fixture(name: &str) -> String {
    format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))
}

fn live(name: &str) -> Schema {
    let path = fixture(name);
    let mut json = String::new();
    if name.ends_with(".zip") {
        zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap().by_name("catalog.json").unwrap().read_to_string(&mut json).unwrap();
    } else {
        json = std::fs::read_to_string(&path).unwrap();
    }
    build(&serde_json::from_str::<Answers>(&json).unwrap()).unwrap().schema
}

fn about() -> About {
    About { name: "R&D".into(), platform: Platform::SqlServer(16), at: "2026-12-23T10:15:00+01:00".into(), product_version: "1.2.3".into() }
}

#[test]
fn a_package_reads_back_the_same() {
    for name in ["WideWorldImporters-Full.zip", "WideWorldImportersDW-Full.zip"] {
        let schema = live(name);
        let mut file = Cursor::new(Vec::new());
        let left_out = write_package(&schema, &about(), &mut file).unwrap();
        assert!(left_out.is_empty(), "{name}: {left_out:?}");
        let back = dac::read_package(file).unwrap();
        assert_eq!(back.schema.differences(&schema), Vec::<String>::new(), "{name}");
        assert!(back.unread.is_empty(), "{name}: {:?}", back.unread);
        if let Ok(folder) = std::env::var("COBALT_SCHEMA_XML") {
            std::fs::write(format!("{folder}/{name}.xml"), model_xml(&schema, Platform::SqlServer(13)).0).unwrap();
        }
    }
}

/// The less common parts too, but for what it says it left out.
#[test]
fn what_is_left_out_is_said() {
    let mut schema = live("features.json");
    let mut file = Cursor::new(Vec::new());
    let left_out = write_package(&schema, &about(), &mut file).unwrap();
    let left_out: Vec<_> = left_out.iter().map(|(k, n)| (k.as_str(), *n)).collect();
    assert_eq!(left_out, [("permission with the grant option", 1)]);
    schema.permissions.retain(|p| p.state != PermissionState::GrantWithGrantOption);
    let back = dac::read_package(file).unwrap();
    assert_eq!(back.schema.differences(&schema), Vec::<String>::new());
    assert!(back.unread.is_empty(), "{:?}", back.unread);
}

#[test]
fn the_files_around_the_model() {
    let mut file = Cursor::new(Vec::new());
    write_package(&Schema::default(), &about(), &mut file).unwrap();
    let mut zip = zip::ZipArchive::new(file).unwrap();
    let mut text = |n: &str| {
        let mut s = String::new();
        zip.by_name(n).unwrap().read_to_string(&mut s).unwrap();
        s
    };
    assert!(text("DacMetadata.xml").contains("<Name>R&amp;D</Name>"));
    assert!(text("[Content_Types].xml").contains("text/xml"));
    let model = text("model.xml");
    assert!(model.starts_with("<?xml") && model.contains("Sql160DatabaseSchemaProvider"));
    use sha2::{Digest, Sha256};
    let sum: String = Sha256::digest(model.as_bytes()).iter().map(|b| format!("{b:02X}")).collect();
    assert!(text("Origin.xml").contains(&format!("<Checksum Uri=\"/model.xml\">{sum}</Checksum>")));
}
