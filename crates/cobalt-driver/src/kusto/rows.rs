//! The frames of a Kusto response, and their rows as Arrow.

use arrow::array::{ArrayRef, BooleanBuilder, Float64Builder, Int32Builder, Int64Builder, LargeStringBuilder, StringBuilder, TimestampMicrosecondBuilder};
use arrow::datatypes::{Field, Schema};
use arrow::record_batch::RecordBatch;
use cobalt_core::{ColumnInfo, SqlType};
use serde::Deserialize;
use serde_json::value::RawValue;
use std::borrow::Cow;
use std::sync::Arc;

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Column {
    pub column_name: String,
    /// Kusto's type. Some commands leave it out and give only the .NET one.
    pub column_type: Option<String>,
    pub data_type: Option<String>,
}

/// One element of a v2 response.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Frame<'a> {
    #[serde(borrow)]
    pub frame_type: Cow<'a, str>,
    #[serde(borrow, default)]
    pub table_kind: Option<Cow<'a, str>>,
    #[serde(default)]
    pub columns: Vec<Column>,
    /// Arrays, or an object with the error that ended the query.
    #[serde(borrow, default)]
    pub rows: Vec<&'a RawValue>,
    #[serde(default)]
    pub cancelled: bool,
    #[serde(default)]
    pub one_api_errors: Vec<serde_json::Value>,
}

/// The answer to a management command.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct V1<'a> {
    #[serde(borrow, default)]
    pub tables: Vec<V1Table<'a>>,
    #[serde(default)]
    exceptions: Vec<serde_json::Value>,
}

impl V1<'_> {
    /// Which tables are results. A command piped into a query comes with others (the state of the
    /// query, how to draw it) and a table of contents as the last one.
    pub fn results(&self) -> Vec<usize> {
        let all = || (0..self.tables.len()).collect();
        let Some(toc) = self.tables.last().filter(|t| self.tables.len() > 2 && ["Ordinal", "Kind", "PrettyName"].iter().all(|n| t.columns.iter().any(|c| c.column_name == *n))) else { return all() };
        let rows = toc.texts(&["Ordinal", "Kind"]);
        rows.iter().filter(|r| r[1] == "QueryResult").filter_map(|r| r[0].parse().ok()).filter(|i| *i < self.tables.len()).collect()
    }

    /// The error of a command that failed after it began to answer.
    pub fn failure(&self) -> Option<String> {
        let text = |v: &serde_json::Value| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string());
        self.exceptions.first().map(text).or_else(|| {
            let row = self.results().into_iter().flat_map(|i| &self.tables[i].rows).find(|r| r.get().starts_with('{'))?;
            let v: serde_json::Value = serde_json::from_str(row.get()).ok()?;
            Some(v["Exceptions"].get(0).map(text).unwrap_or_else(|| v.to_string()))
        })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct V1Table<'a> {
    #[serde(default)]
    pub columns: Vec<Column>,
    #[serde(borrow, default)]
    pub rows: Vec<&'a RawValue>,
}

impl V1Table<'_> {
    /// Rows as text, the columns in the order of `names` (empty when the answer lacks one).
    pub fn texts(&self, names: &[&str]) -> Vec<Vec<String>> {
        let at: Vec<Option<usize>> = names.iter().map(|n| self.columns.iter().position(|c| c.column_name == *n)).collect();
        self.rows
            .iter()
            .filter_map(|r| cells(r))
            .map(|r| at.iter().map(|i| i.and_then(|i| r.get(i)).and_then(|v| text(v)).map(Cow::into_owned).unwrap_or_default()).collect())
            .collect()
    }
}

/// The JSON values of a line of a response, which is one array over many lines: `[{…}`, `,{…}`, `]`.
pub fn values(line: &str) -> std::result::Result<Vec<&RawValue>, serde_json::Error> {
    let mut out = Vec::new();
    let mut rest = line;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '[' | ',' | ']' | '\u{feff}'));
        if rest.is_empty() {
            return Ok(out);
        }
        let mut one = serde_json::Deserializer::from_str(rest).into_iter::<&RawValue>();
        match one.next() {
            Some(v) => out.push(v?),
            None => return Ok(out),
        }
        rest = &rest[one.byte_offset()..];
    }
}

/// The cells of a row; `None` when it is an error in place of a row.
pub fn cells(row: &RawValue) -> Option<Vec<&RawValue>> {
    serde_json::from_str(row.get()).ok()
}

/// The grid's type for a Kusto type, or for the .NET type some commands give instead.
pub fn sql_type(c: &Column) -> SqlType {
    sql_type_named(c.column_type.as_deref().or(c.data_type.as_deref()).unwrap_or("string"))
}

pub fn sql_type_named(name: &str) -> SqlType {
    match name.trim_start_matches("System.").to_ascii_lowercase().as_str() {
        "bool" | "boolean" | "sbyte" => SqlType::Bit,
        "int" | "int32" => SqlType::Int,
        "long" | "int64" => SqlType::BigInt,
        "real" | "double" => SqlType::Float,
        "datetime" | "date" => SqlType::DateTime2 { scale: 7 },
        "guid" | "uuid" | "uniqueid" => SqlType::UniqueIdentifier,
        "dynamic" | "object" => SqlType::Json,
        // text keeps every digit: both have more than the grid's own types hold
        "decimal" | "sqldecimal" | "data.sqltypes.sqldecimal" => SqlType::Other { name: "decimal".into() },
        "timespan" | "time" => SqlType::Other { name: "timespan".into() },
        _ => SqlType::NVarChar { len: None },
    }
}

pub fn column_infos(columns: &[Column]) -> Vec<ColumnInfo> {
    columns.iter().enumerate().map(|(i, c)| ColumnInfo::new(&c.column_name, sql_type(c), true, i)).collect()
}

/// A value as text: a string without its quotes, anything else as it was sent. `None` = null.
pub fn text(v: &RawValue) -> Option<Cow<'_, str>> {
    let raw = v.get();
    match raw.as_bytes().first() {
        Some(b'n') => None,
        Some(b'"') => Some(serde_json::from_str::<String>(raw).map(Cow::Owned).unwrap_or(Cow::Borrowed(raw))),
        _ => Some(Cow::Borrowed(raw)),
    }
}

fn timestamp(s: &str) -> Option<i64> {
    let s = s.strip_suffix('Z').unwrap_or(s);
    chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%.f").ok().map(|t| t.and_utc().timestamp_micros())
}

enum Builder {
    Bool(BooleanBuilder),
    Int(Int32Builder),
    Long(Int64Builder),
    Real(Float64Builder),
    Time(TimestampMicrosecondBuilder),
    Text(StringBuilder),
    Long8(LargeStringBuilder),
}

/// Rows collected until there are enough for a batch.
pub struct Batches {
    schema: Arc<Schema>,
    builders: Vec<Builder>,
    /// Values per column that weren't what the column's type says.
    pub misfits: Vec<u64>,
    pub rows: usize,
}

impl Batches {
    pub fn new(columns: &[ColumnInfo]) -> Self {
        let schema = Arc::new(Schema::new(columns.iter().map(|c| Field::new(&c.name, c.sql_type.arrow_type(), true)).collect::<Vec<_>>()));
        let builders = columns
            .iter()
            .map(|c| match c.sql_type {
                SqlType::Bit => Builder::Bool(Default::default()),
                SqlType::Int => Builder::Int(Default::default()),
                SqlType::BigInt => Builder::Long(Default::default()),
                SqlType::Float => Builder::Real(Default::default()),
                SqlType::DateTime2 { .. } => Builder::Time(Default::default()),
                SqlType::UniqueIdentifier => Builder::Text(Default::default()),
                _ => Builder::Long8(Default::default()),
            })
            .collect();
        Self { schema, builders, misfits: vec![0; columns.len()], rows: 0 }
    }

    pub fn push(&mut self, row: &[&RawValue]) {
        for (i, b) in self.builders.iter_mut().enumerate() {
            let v = row.get(i).and_then(|v| text(v));
            let v = v.as_deref();
            let had = v.is_some();
            let fits = match b {
                Builder::Bool(b) => {
                    // commands send 0 and 1
                    let p = v.and_then(|v| match v {
                        "true" | "True" | "1" => Some(true),
                        "false" | "False" | "0" => Some(false),
                        _ => None,
                    });
                    b.append_option(p);
                    p.is_some()
                }
                Builder::Int(b) => {
                    let p = v.and_then(|v| v.parse().ok());
                    b.append_option(p);
                    p.is_some()
                }
                Builder::Long(b) => {
                    let p = v.and_then(|v| v.parse().ok());
                    b.append_option(p);
                    p.is_some()
                }
                Builder::Real(b) => {
                    let p = v.and_then(|v| v.parse().ok());
                    b.append_option(p);
                    p.is_some()
                }
                Builder::Time(b) => {
                    let p = v.and_then(timestamp);
                    b.append_option(p);
                    p.is_some()
                }
                Builder::Text(b) => {
                    b.append_option(v);
                    true
                }
                Builder::Long8(b) => {
                    b.append_option(v);
                    true
                }
            };
            if had && !fits {
                self.misfits[i] += 1;
            }
        }
        self.rows += 1;
    }

    pub fn take(&mut self) -> Option<RecordBatch> {
        if self.rows == 0 {
            return None;
        }
        let options = arrow::record_batch::RecordBatchOptions::new().with_row_count(Some(self.rows));
        self.rows = 0;
        let arrays: Vec<ArrayRef> = self
            .builders
            .iter_mut()
            .map(|b| -> ArrayRef {
                match b {
                    Builder::Bool(b) => Arc::new(b.finish()),
                    Builder::Int(b) => Arc::new(b.finish()),
                    Builder::Long(b) => Arc::new(b.finish()),
                    Builder::Real(b) => Arc::new(b.finish()),
                    Builder::Time(b) => Arc::new(b.finish()),
                    Builder::Text(b) => Arc::new(b.finish()),
                    Builder::Long8(b) => Arc::new(b.finish()),
                }
            })
            .collect();
        RecordBatch::try_new_with_options(Arc::clone(&self.schema), arrays, &options).inspect_err(|e| tracing::error!(error = %e, "kusto batch")).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arrow::array::AsArray;
    use arrow::datatypes::{Float64Type, Int64Type, TimestampMicrosecondType};

    #[test]
    fn values_of_every_type() {
        let columns: Vec<Column> = serde_json::from_str(
            r#"[{"ColumnName":"b","ColumnType":"bool"},{"ColumnName":"l","ColumnType":"long"},{"ColumnName":"r","ColumnType":"real"},{"ColumnName":"t","ColumnType":"datetime"},
                {"ColumnName":"s","ColumnType":"string"},{"ColumnName":"d","ColumnType":"dynamic"},{"ColumnName":"n","ColumnType":"decimal"},{"ColumnName":"x","DataType":"SByte"}]"#,
        )
        .unwrap();
        let cols = column_infos(&columns);
        assert_eq!(cols[7].sql_type, SqlType::Bit);
        let mut b = Batches::new(&cols);
        let row: Box<RawValue> = serde_json::from_str(r#"[true,9007199254740993,"NaN","2026-12-24T12:34:56.1234567Z","a\"b\n",{"z":1.10,"a":[1, 2]},"1.2300",1]"#).unwrap();
        b.push(&cells(&row).unwrap());
        let row: Box<RawValue> = serde_json::from_str(r#"[null,"x",1.5,"0001-01-01T00:00:00Z","","text",null,0]"#).unwrap();
        b.push(&cells(&row).unwrap());
        assert_eq!(b.misfits, [0, 1, 0, 0, 0, 0, 0, 0]);
        let r = b.take().unwrap();
        assert!(b.take().is_none());
        assert_eq!(r.column(1).as_primitive::<Int64Type>().value(0), 9007199254740993);
        assert!(r.column(2).as_primitive::<Float64Type>().value(0).is_nan());
        assert_eq!(r.column(3).as_primitive::<TimestampMicrosecondType>().value(0), 1_798_115_696_123_456);
        assert_eq!(r.column(4).as_string::<i64>().value(0), "a\"b\n");
        // the server's own text: the order of the keys and the digits stay
        assert_eq!(r.column(5).as_string::<i64>().value(0), r#"{"z":1.10,"a":[1, 2]}"#);
        assert_eq!(r.column(5).as_string::<i64>().value(1), "text");
        assert_eq!(r.column(6).as_string::<i64>().value(0), "1.2300");
        assert!(r.column(0).is_null(1) && !r.column(7).as_boolean().value(1));
    }

    #[test]
    fn a_command_piped_into_a_query() {
        let v: V1 = serde_json::from_str(
            r#"{"Tables":[{"Columns":[{"ColumnName":"Value"}],"Rows":[["{}"]]},{"Columns":[{"ColumnName":"TableName"}],"Rows":[["a"],["b"]]},{"Columns":[{"ColumnName":"Severity"}],"Rows":[]},
                {"Columns":[{"ColumnName":"Ordinal"},{"ColumnName":"Kind"},{"ColumnName":"Name"},{"ColumnName":"PrettyName"}],"Rows":[[0,"QueryProperties","",""],[1,"QueryResult","",""],[2,"QueryStatus","",""]]}]}"#,
        )
        .unwrap();
        assert_eq!((v.results(), v.failure()), (vec![1], None));
        let v: V1 = serde_json::from_str(r#"{"Tables":[{"Columns":[{"ColumnName":"a"}],"Rows":[[1],{"Exceptions":["too much"]}]}],"Exceptions":["too much"]}"#).unwrap();
        assert_eq!((v.results(), v.failure().as_deref()), (vec![0], Some("too much")));
    }

    #[test]
    fn frames_on_lines_or_not() {
        let n = |s: &str| values(s).unwrap().len();
        assert_eq!((n("[{\"a\":1}"), n(",{\"a\":[1]}"), n("]"), n("[{\"a\":1},{\"b\":\"]\"}]"), n("")), (1, 1, 0, 2, 0));
        assert!(values(",{\"a\":").is_err());
    }
}
