//! Writes a made-up bacpac, for tests and to see how a large one does:
//!
//! `cargo run --release -p cobalt-bacpac --example make -- <file.bacpac> <orders>`

use cobalt_schema::pack::{write_package, About, Platform};
use cobalt_schema::*;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

const PART: u64 = 200_000;
pub const CUSTOMERS: u64 = 1000;

fn column(name: &str, data_type: DataType, nullable: bool) -> Column {
    Column { name: name.into(), data_type, nullable, ..Default::default() }
}

fn of(name: &str) -> DataType {
    DataType::built_in(name, None, None, None)
}

fn text(name: &str, n: u16) -> DataType {
    DataType::built_in(name, Some(Length::Of(n)), None, None)
}

fn key(name: &str, column: &str) -> Option<Index> {
    Some(Index { name: Some(name.into()), kind: IndexKind::Clustered, columns: vec![IndexColumn { name: column.into(), descending: false }], ..Default::default() })
}

/// Customers, orders of theirs, a table without rows, one with a type that can't be read, a view, a
/// procedure, and a sequence.
pub fn schema() -> Schema {
    let customers = Table {
        name: Name::new("Sales", "Customers"),
        ansi_nulls: true,
        columns: vec![
            column("CustomerID", of("int"), false),
            column("CustomerName", text("nvarchar", 50), false),
            Column { computed: Some(Computed { expression: "(upper([CustomerName]))".into(), persisted: false, not_null: false }), ..column("SearchName", DataType::default(), true) },
            column("City", text("varchar", 30), true),
        ],
        primary_key: key("PK_Customers", "CustomerID"),
        ..Default::default()
    };
    let orders = Table {
        name: Name::new("Sales", "Orders"),
        ansi_nulls: true,
        columns: vec![column("OrderID", of("int"), false), column("CustomerID", of("int"), false), column("Placed", of("date"), false), column("Amount", of("money"), true), column("Note", text("nvarchar", 200), true)],
        primary_key: key("PK_Orders", "OrderID"),
        foreign_keys: vec![ForeignKey { name: Some("FK_Orders_Customers".into()), columns: vec!["CustomerID".into()], to: Name::new("Sales", "Customers"), to_columns: vec!["CustomerID".into()], ..Default::default() }],
        ..Default::default()
    };
    let empty = Table { name: Name::new("dbo", "Nothing here"), ansi_nulls: true, columns: vec![column("Id", of("int"), false)], ..Default::default() };
    let odd = Table { name: Name::new("dbo", "Odd"), ansi_nulls: true, columns: vec![column("Secret", of("quaternion"), true)], ..Default::default() };
    let module = |kind, schema: &str, name: &str, definition: &str| Module { kind, name: Name::new(schema, name), definition: definition.into(), ansi_nulls: true, quoted_identifier: true, ..Default::default() };
    Schema {
        options: Options { collation: "SQL_Latin1_General_CP1_CI_AS".into(), compatibility: 160, ..Default::default() },
        schemas: vec![Owned { name: "Sales".into(), owner: "dbo".into() }],
        tables: vec![customers, orders, empty, odd],
        modules: vec![
            Module { columns: vec!["OrderID".into()], ..module(ModuleKind::View, "Sales", "BigOrders", "CREATE VIEW Sales.BigOrders AS SELECT OrderID FROM Sales.Orders WHERE Amount > 100") },
            module(ModuleKind::Procedure, "dbo", "DoNothing", "CREATE PROCEDURE dbo.DoNothing AS RETURN 0"),
        ],
        sequences: vec![Sequence { name: Name::new("dbo", "Numbers"), data_type: of("bigint"), start: "1".into(), increment: "1".into(), ..Default::default() }],
        ..Default::default()
    }
}

fn put(out: &mut Vec<u8>, text: &str) {
    let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    out.extend((bytes.len() as u16).to_le_bytes());
    out.extend(bytes);
}

fn customer(out: &mut Vec<u8>, i: u64) {
    out.extend((i as i32).to_le_bytes());
    put(out, &format!("Customer {i}"));
    match i % 3 {
        0 => out.extend([0xff, 0xff]),
        1 => put(out, "Zürich"),
        _ => put(out, "Oslo"),
    }
}

/// Order `i` is worth `i` hundredths; every tenth has no amount.
fn order(out: &mut Vec<u8>, i: u64) {
    out.extend((i as i32).to_le_bytes());
    out.extend((((i.wrapping_mul(7919)) % CUSTOMERS) as i32).to_le_bytes());
    // 738,000 days after 0001-01-01 is in 2021
    out.extend(&(738_000 + (i % 1000) as u32).to_le_bytes()[..3]);
    if i % 10 == 0 {
        out.push(0xff);
    } else {
        let n = i as i64 * 100;
        out.push(8);
        out.extend(((n >> 32) as i32).to_le_bytes());
        out.extend((n as u32).to_le_bytes());
    }
    put(out, &format!("Note {} of order {i}", i.wrapping_mul(2_654_435_761) % 1_000_003));
}

pub fn make(path: &Path, orders: u64) {
    let about = About { name: "Made".into(), platform: Platform::SqlServer(16), at: "2026-12-23T00:00:00+00:00".into(), product_version: "0".into() };
    write_package(&schema(), &about, File::create(path).unwrap()).unwrap();
    let file = File::options().read(true).write(true).open(path).unwrap();
    let mut zip = zip::ZipWriter::new_append(file).unwrap();
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).compression_level(Some(1));
    let mut table = |name: &str, rows: u64, row: fn(&mut Vec<u8>, u64)| {
        for part in 0..rows.div_ceil(PART) {
            zip.start_file(format!("Data/{name}/TableData-{part:03}-00000.BCP"), options).unwrap();
            let mut out = BufWriter::with_capacity(1 << 20, &mut zip);
            let mut bytes = Vec::new();
            for i in part * PART..rows.min((part + 1) * PART) {
                bytes.clear();
                row(&mut bytes, i);
                out.write_all(&bytes).unwrap();
            }
            out.flush().unwrap();
        }
    };
    table("Sales.Customers", CUSTOMERS, customer);
    table("Sales.Orders", orders, order);
    zip.finish().unwrap();
}

#[allow(dead_code)]
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let [_, path, orders] = &args[..] else { panic!("make <file.bacpac> <orders>") };
    make(path.as_ref(), orders.parse().unwrap());
}
