//! Every type, as Microsoft's `bcp -N` writes it: `fixtures/types.sql` makes the tables.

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
    let t = Table { name: Name::new("dbo", table), columns, schema: Arc::new(arrow::datatypes::Schema::new(fields)), parts: Vec::new(), problem: None };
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
    "0102", "00112233-4455-6677-8899-AABBCCDDEEFF", "<a>1</a>", "5", "hi", "hi", "1.25", "2026-12-23 01:02:03.004", "e6100000010c000000000000f03f0000000000000040",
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

/// `char` and `varchar` of any code page come as UTF-16; `char` is filled up to its length in
/// characters, whatever that is in bytes on the server.
#[test]
fn collations() {
    let rows = read("j", include_bytes!("fixtures/collations.bcp"), None);
    assert_eq!(rows[0], ["日本    ", "日本", "é日    ", "Привет", "日本  ", "7", "NULL"]);
    assert_eq!(rows[1], ["日本人   ", "日", "abcdef", "Да", "NULL", "8", "NULL"]);
}

/// The same rows from a file without its `rowversion` columns, and with a length before `char`.
#[test]
fn other_layouts() {
    let bytes = include_bytes!("fixtures/not_null.bcp");
    // the rowversion is the last column: a length of two bytes, then eight
    let short = &bytes[..bytes.len() - 10];
    let twice = |b: &[u8]| [b, b].concat();
    let rows = read("n0", &twice(short), None);
    assert_eq!((rows.len(), &rows[1][44], &rows[1][45]), (2, &"sys".to_string(), &"NULL".to_string()));
    let char = bytes.windows(6).position(|w| w == b"a\0b\0 \0").unwrap();
    let prefixed = [&bytes[..char], &[6, 0], &bytes[char..]].concat();
    let rows = read("n0", &twice(&prefixed), None);
    assert_eq!((rows.len(), &rows[1][22], &rows[1][23]), (2, &"ab ".to_string(), &"abé".to_string()));
}

#[test]
fn nulls() {
    let rows = read("n1", include_bytes!("fixtures/null.bcp"), None);
    assert_eq!(rows.len(), 2);
    assert!(rows[1][..45].iter().all(|v| v == "NULL"), "{:?}", rows[1]);
}
