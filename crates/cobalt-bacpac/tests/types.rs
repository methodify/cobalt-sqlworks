//! Every type, as Microsoft's `bcp -n` writes it: `fixtures/types.sql` makes the tables.
//!
//! `bcp` on Linux gives `varchar` as UTF-8; what a bacpac has is not known yet.

use arrow::util::display::{ArrayFormatter, FormatOptions};
use cobalt_bacpac::{DataColumn, PartReader, Table};
use cobalt_schema::{Column, DataType, Length, Name, Schema};
use std::sync::Arc;

const TYPES: &str = include_str!("fixtures/types.sql");

/// The columns of a table of the script: `c22 char(3) NOT NULL`.
fn columns(table: &str) -> Vec<Column> {
    let start = TYPES.find(&format!("CREATE TABLE dbo.{table} (")).unwrap();
    let list = TYPES[start..].lines().next().unwrap().split_once('(').unwrap().1.trim_end_matches(");");
    let mut out = Vec::new();
    for part in list.split(", ") {
        let (name, rest) = part.split_once(' ').unwrap();
        let (of, nullable) = match rest.strip_suffix(" NOT NULL") {
            Some(t) => (t, false),
            None => (rest.strip_suffix(" NULL").unwrap_or(rest), rest.ends_with(" NULL")),
        };
        let (of, args) = of.split_once('(').map_or((of, ""), |(a, b)| (a, b.trim_end_matches(')')));
        let n: Vec<u16> = args.split(',').filter_map(|x| x.parse().ok()).collect();
        let text = ["char", "varchar", "nchar", "nvarchar", "binary", "varbinary"].contains(&of);
        let length = if args == "max" { Some(Length::Max) } else { n.first().filter(|_| text).map(|n| Length::Of(*n)) };
        let (precision, scale) = if n.len() == 2 { (Some(n[0] as u8), Some(n[1] as u8)) } else { (None, n.first().map(|n| *n as u8)) };
        out.push(Column { name: name.into(), data_type: DataType::built_in(of, length, precision, scale), nullable, ..Default::default() });
    }
    out
}

fn read(table: &str, bytes: &[u8], projection: Option<&[usize]>) -> Vec<Vec<String>> {
    let columns: Vec<DataColumn> = columns(table).iter().map(|c| DataColumn::new(c, &Schema::default()).unwrap()).collect();
    let fields: Vec<_> = columns.iter().map(|c| arrow::datatypes::Field::new(&c.name, c.sql_type.arrow_type(), true)).collect();
    let t = Table { name: Name::new("dbo", table), columns, schema: Arc::new(arrow::datatypes::Schema::new(fields)), parts: Vec::new() };
    let mut r = PartReader::new(bytes, &t, projection, 100).unwrap();
    let b = r.next_batch().unwrap().unwrap();
    assert!(r.next_batch().unwrap().is_none());
    let options = FormatOptions::new().with_null("NULL");
    // Arrow shows a time with an offset only where it knows time zones
    let plain = |c: &arrow::array::ArrayRef| match c.data_type() {
        arrow::datatypes::DataType::Timestamp(u, Some(_)) => arrow::compute::cast(c, &arrow::datatypes::DataType::Timestamp(*u, None)).unwrap(),
        _ => c.clone(),
    };
    let shown: Vec<_> = b.columns().iter().map(plain).collect();
    let f: Vec<_> = shown.iter().map(|c| ArrayFormatter::try_new(c, &options).unwrap()).collect();
    (0..b.num_rows()).map(|r| f.iter().map(|f| f.value(r).to_string()).collect()).collect()
}

const VALUES: [&str; 46] = [
    "true", "200", "-2", "-3", "-4", "-1.25", "12345678901234567890.5000000000", "-1.5000", "2.5000", "1.5", "1.5", "2026-12-23", "01:02:03", "01:02:03.004", "01:02:03.000000500", "2026-12-23T01:02:03.003",
    "2026-12-23T01:02:00", "2026-12-23T01:02:03", "2026-12-23T01:02:03.004", "2026-12-23T01:02:03", "2026-12-22T23:02:03", "2026-12-22T23:02:03", "ab ", "abé", "max", "a ", "ab", "max", "text", "nt", "010200", "0102", "010203",
    "0102", "00112233-4455-6677-8899-AABBCCDDEEFF", "<a>1</a>", "5", "hi", "hi", "0x6A:017D000000000000000000000000000000", "0x2A:C05315AB08844A0B", "e6100000010c000000000000f03f0000000000000040",
    "00000000010c000000000000f03f0000000000000040", "5b40", "sys", "",
];

#[test]
fn every_type() {
    for (table, bytes) in [("n0", &include_bytes!("fixtures/not_null.bcp")[..]), ("n1", &include_bytes!("fixtures/null.bcp")[..])] {
        let rows = read(table, bytes, None);
        for (i, (got, want)) in rows[0].iter().zip(VALUES).enumerate().take(45) {
            assert_eq!(got, want, "{table} c{i}");
        }
        // some columns, in an order of their own
        let some = read(table, bytes, Some(&[34, 3]));
        assert_eq!(some[0], [VALUES[34], VALUES[3]]);
    }
}

#[test]
fn nulls() {
    let rows = read("n1", include_bytes!("fixtures/null.bcp"), None);
    assert_eq!(rows.len(), 2);
    assert!(rows[1][..45].iter().all(|v| v == "NULL"), "{:?}", rows[1]);
}
