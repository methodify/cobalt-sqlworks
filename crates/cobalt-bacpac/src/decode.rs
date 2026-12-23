//! Rows of native bulk-copy format into Arrow. A column that isn't wanted is stepped over.

use crate::layout::{DataColumn, Layout};
use crate::{Error, Result, Table};
use arrow::array::*;
use arrow::datatypes::SchemaRef;
use cobalt_core::SqlType;
use std::io::Read;
use std::sync::Arc;

const DAYS_0001_TO_1970: i64 = 719_162;
const DAYS_1900_TO_1970: i64 = 25_567;
/// A row that is longer makes the buffer grow.
const BUFFER: usize = 1 << 18;

pub struct PartReader<R> {
    from: R,
    buf: Vec<u8>,
    start: usize,
    end: usize,
    /// Bytes of the part before `start`.
    before: u64,
    done: bool,
    columns: Vec<DataColumn>,
    wanted: Vec<Option<usize>>,
    schema: SchemaRef,
    rows: usize,
}

/// Why a row can't be read yet, or at all.
enum Stop {
    /// It goes on past the buffer.
    More,
    Bad(usize, &'static str),
}

impl<R: Read> PartReader<R> {
    pub fn new(from: R, table: &Table, projection: Option<&[usize]>, rows: usize) -> Result<PartReader<R>> {
        let n = table.columns.len();
        let wanted = match projection {
            Some(p) => (0..n).map(|c| p.iter().position(|x| *x == c)).collect(),
            None => (0..n).map(Some).collect(),
        };
        let schema = match projection {
            Some(p) => Arc::new(table.schema.project(p)?),
            None => table.schema.clone(),
        };
        Ok(PartReader { from, buf: vec![0; BUFFER], start: 0, end: 0, before: 0, done: false, columns: table.columns.clone(), wanted, schema, rows: rows.max(1) })
    }

    pub fn schema(&self) -> &SchemaRef {
        &self.schema
    }

    fn fill(&mut self) -> Result<()> {
        self.buf.copy_within(self.start..self.end, 0);
        self.before += self.start as u64;
        self.end -= self.start;
        self.start = 0;
        if self.end == self.buf.len() {
            self.buf.resize(self.buf.len() * 2, 0);
        }
        while self.end < self.buf.len() {
            match self.from.read(&mut self.buf[self.end..])? {
                0 => {
                    self.done = true;
                    break;
                }
                n => self.end += n,
            }
        }
        Ok(())
    }

    /// The next batch, or `None` after the last row. The batch of a projection of no columns still
    /// has its number of rows.
    pub fn next_batch(&mut self) -> Result<Option<RecordBatch>> {
        let mut out: Vec<Builder> = self.schema.fields().iter().zip(self.projected()).map(|(_, t)| Builder::new(&t, self.rows)).collect();
        // where each value of a row is; a row goes in when all of it is there
        let mut at: Vec<Option<(usize, usize)>> = vec![None; self.columns.len()];
        let mut n = 0;
        while n < self.rows {
            if self.start == self.end {
                if self.done {
                    break;
                }
                self.fill()?;
                continue;
            }
            match row(&self.columns, &self.buf[..self.end], self.start, &mut at) {
                Ok(next) => {
                    for (c, w) in self.wanted.iter().enumerate() {
                        if let Some(w) = w {
                            let ok = out[*w].push(at[c].map(|(a, b)| &self.buf[a..b]));
                            ok.map_err(|what| Error::Row { column: self.columns[c].name.clone(), what, at: self.before + self.start as u64 })?;
                        }
                    }
                    self.start = next;
                    n += 1;
                }
                Err(Stop::More) if !self.done => self.fill()?,
                Err(Stop::More) => return Err(Error::Row { column: self.columns[0].name.clone(), what: "the last row is cut off", at: self.before + self.start as u64 }),
                Err(Stop::Bad(c, what)) => return Err(Error::Row { column: self.columns[c].name.clone(), what, at: self.before + self.start as u64 }),
            }
        }
        if n == 0 {
            return Ok(None);
        }
        let arrays = out.into_iter().map(Builder::finish).collect();
        Ok(Some(RecordBatch::try_new_with_options(self.schema.clone(), arrays, &RecordBatchOptions::new().with_row_count(Some(n)))?))
    }

    fn projected(&self) -> Vec<SqlType> {
        let mut v: Vec<(usize, SqlType)> = self.wanted.iter().zip(&self.columns).filter_map(|(w, c)| w.map(|w| (w, c.sql_type.clone()))).collect();
        v.sort_by_key(|x| x.0);
        v.into_iter().map(|x| x.1).collect()
    }
}

/// Finds the values of one row. Gives where the next row starts.
fn row(columns: &[DataColumn], buf: &[u8], start: usize, at: &mut [Option<(usize, usize)>]) -> Result<usize, Stop> {
    let mut p = start;
    for (i, c) in columns.iter().enumerate() {
        let len = match c.layout {
            Layout::Fixed(n) => n,
            Layout::Prefixed(k) => {
                let b = buf.get(p..p + k).ok_or(Stop::More)?;
                p += k;
                let n = match k {
                    1 if b[0] == 0xff => None,
                    1 => Some(b[0] as u64),
                    2 => Some(u16::from_le_bytes([b[0], b[1]])).filter(|n| *n != u16::MAX).map(u64::from),
                    4 => Some(u32::from_le_bytes(b.try_into().unwrap())).filter(|n| *n != u32::MAX).map(u64::from),
                    _ => Some(u64::from_le_bytes(b.try_into().unwrap())).filter(|n| *n != u64::MAX),
                };
                let Some(n) = n else {
                    at[i] = None;
                    continue;
                };
                // no value of SQL Server's is longer: the row was misread before this
                if n > i32::MAX as u64 {
                    return Err(Stop::Bad(i, "a length that can't be"));
                }
                n as usize
            }
            Layout::Variant => {
                let b = buf.get(p..p + 4).ok_or(Stop::More)?;
                p += 4;
                match u32::from_le_bytes(b.try_into().unwrap()) {
                    0 => {
                        at[i] = None;
                        continue;
                    }
                    n if n > 8100 => return Err(Stop::Bad(i, "a length that can't be")),
                    n => match buf.get(p).ok_or(Stop::More)? {
                        // `bcp` gives the length for the value's own scale, and writes it at scale 7
                        0x29 => 3 + 5,
                        0x2a => 3 + 8,
                        0x2b => 3 + 10,
                        _ => n as usize,
                    },
                }
            }
        };
        if p + len > buf.len() {
            return Err(Stop::More);
        }
        at[i] = Some((p, p + len));
        p += len;
    }
    Ok(p)
}

enum Builder {
    Bool(BooleanBuilder),
    U8(UInt8Builder),
    I16(Int16Builder),
    I32(Int32Builder),
    I64(Int64Builder),
    F32(Float32Builder),
    F64(Float64Builder),
    Decimal(Decimal128Builder, u8),
    Money(Decimal128Builder),
    Date(Date32Builder),
    Time(Time64NanosecondBuilder),
    DateTime(TimestampMillisecondBuilder),
    DateTime2(TimestampMicrosecondBuilder),
    Offset(TimestampMicrosecondBuilder),
    Wide(StringBuilder, String),
    WideLarge(LargeStringBuilder, String),
    Text(StringBuilder),
    TextLarge(LargeStringBuilder),
    Bytes(BinaryBuilder),
    BytesLarge(LargeBinaryBuilder),
    Guid(StringBuilder),
    Variant(StringBuilder),
}

fn array<const N: usize>(b: &[u8]) -> Result<[u8; N], &'static str> {
    b.try_into().map_err(|_| "a value of the wrong size")
}

/// Ticks of 100 ns, which is how every scale is held, then days since 0001-01-01.
fn ticks(b: &[u8]) -> i64 {
    b[..5].iter().rev().fold(0, |n, x| n << 8 | *x as i64)
}

fn days(b: &[u8]) -> i64 {
    b[..3].iter().rev().fold(0, |n, x| n << 8 | *x as i64) - DAYS_0001_TO_1970
}

fn wide(b: &[u8], to: &mut String) {
    to.clear();
    // most text is ASCII: this loop is the one that counts
    if b.chunks_exact(2).all(|c| c[1] == 0 && c[0] < 0x80) {
        to.extend(b.chunks_exact(2).map(|c| c[0] as char));
    } else {
        to.extend(char::decode_utf16(b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]]))).map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER)));
    }
}

/// Text that isn't UTF-16. No bacpac at hand has any, so its code page is assumed.
fn narrow(b: &[u8]) -> std::borrow::Cow<'_, str> {
    match std::str::from_utf8(b) {
        Ok(s) => s.into(),
        Err(_) => b.iter().map(|x| *x as char).collect::<String>().into(),
    }
}

fn decimal(b: &[u8]) -> Result<(u8, i128), &'static str> {
    let b: [u8; 19] = array(b)?;
    let n = u128::from_le_bytes(b[3..].try_into().unwrap()) as i128;
    Ok((b[1], if b[2] == 1 { n } else { -n }))
}

fn guid(b: &[u8]) -> Result<String, &'static str> {
    let b: [u8; 16] = array(b)?;
    let h = |r: std::ops::Range<usize>| b[r].iter().map(|x| format!("{x:02X}")).collect::<String>();
    let r = |r: std::ops::Range<usize>| b[r].iter().rev().map(|x| format!("{x:02X}")).collect::<String>();
    Ok(format!("{}-{}-{}-{}-{}", r(0..4), r(4..6), r(6..8), h(8..10), h(10..16)))
}

impl Builder {
    fn new(t: &SqlType, rows: usize) -> Builder {
        use SqlType as S;
        match t {
            S::Bit => Builder::Bool(BooleanBuilder::with_capacity(rows)),
            S::TinyInt => Builder::U8(UInt8Builder::with_capacity(rows)),
            S::SmallInt => Builder::I16(Int16Builder::with_capacity(rows)),
            S::Int => Builder::I32(Int32Builder::with_capacity(rows)),
            S::BigInt => Builder::I64(Int64Builder::with_capacity(rows)),
            S::Real => Builder::F32(Float32Builder::with_capacity(rows)),
            S::Float => Builder::F64(Float64Builder::with_capacity(rows)),
            S::Decimal { scale, .. } | S::Numeric { scale, .. } => Builder::Decimal(Decimal128Builder::with_capacity(rows).with_data_type(t.arrow_type()), *scale),
            S::Money | S::SmallMoney => Builder::Money(Decimal128Builder::with_capacity(rows).with_data_type(t.arrow_type())),
            S::Date => Builder::Date(Date32Builder::with_capacity(rows)),
            S::Time { .. } => Builder::Time(Time64NanosecondBuilder::with_capacity(rows)),
            S::DateTime | S::SmallDateTime => Builder::DateTime(TimestampMillisecondBuilder::with_capacity(rows)),
            S::DateTime2 { .. } => Builder::DateTime2(TimestampMicrosecondBuilder::with_capacity(rows)),
            S::DateTimeOffset { .. } => Builder::Offset(TimestampMicrosecondBuilder::with_capacity(rows).with_data_type(t.arrow_type())),
            S::NChar { .. } | S::NVarChar { len: Some(_) } => Builder::Wide(StringBuilder::new(), String::new()),
            S::NVarChar { len: None } | S::NText | S::Xml => Builder::WideLarge(LargeStringBuilder::new(), String::new()),
            S::Char { .. } | S::VarChar { len: Some(_) } => Builder::Text(StringBuilder::new()),
            S::VarChar { len: None } | S::Text => Builder::TextLarge(LargeStringBuilder::new()),
            S::UniqueIdentifier => Builder::Guid(StringBuilder::new()),
            S::SqlVariant => Builder::Variant(StringBuilder::new()),
            S::Binary { .. } | S::VarBinary { len: Some(_) } | S::Timestamp => Builder::Bytes(BinaryBuilder::new()),
            _ => Builder::BytesLarge(LargeBinaryBuilder::new()),
        }
    }

    fn push(&mut self, v: Option<&[u8]>) -> Result<(), &'static str> {
        macro_rules! put {
            ($b:expr, |$x:ident| $e:expr) => {
                match v {
                    Some($x) => $b.append_value($e),
                    None => $b.append_null(),
                }
            };
        }
        match self {
            Builder::Bool(b) => put!(b, |x| array::<1>(x)?[0] != 0),
            Builder::U8(b) => put!(b, |x| array::<1>(x)?[0]),
            Builder::I16(b) => put!(b, |x| i16::from_le_bytes(array(x)?)),
            Builder::I32(b) => put!(b, |x| i32::from_le_bytes(array(x)?)),
            Builder::I64(b) => put!(b, |x| i64::from_le_bytes(array(x)?)),
            Builder::F32(b) => put!(b, |x| f32::from_le_bytes(array(x)?)),
            Builder::F64(b) => put!(b, |x| f64::from_le_bytes(array(x)?)),
            Builder::Decimal(b, scale) => put!(b, |x| {
                let (s, n) = decimal(x)?;
                if s != *scale {
                    return Err("a decimal of another scale");
                }
                n
            }),
            Builder::Money(b) => put!(b, |x| match x.len() {
                4 => i32::from_le_bytes(array(x)?) as i128,
                // the high half comes first
                _ => {
                    let x: [u8; 8] = array(x)?;
                    ((i32::from_le_bytes(x[..4].try_into().unwrap()) as i64) << 32 | u32::from_le_bytes(x[4..].try_into().unwrap()) as i64) as i128
                }
            }),
            Builder::Date(b) => put!(b, |x| days(&array::<3>(x)?) as i32),
            Builder::Time(b) => put!(b, |x| ticks(&array::<5>(x)?) * 100),
            Builder::DateTime(b) => put!(b, |x| if x.len() == 4 {
                let (d, m) = (u16::from_le_bytes([x[0], x[1]]) as i64, u16::from_le_bytes([x[2], x[3]]) as i64);
                (d - DAYS_1900_TO_1970) * 86_400_000 + m * 60_000
            } else {
                let x: [u8; 8] = array(x)?;
                let (d, t) = (i32::from_le_bytes(x[..4].try_into().unwrap()) as i64, u32::from_le_bytes(x[4..].try_into().unwrap()) as i64);
                (d - DAYS_1900_TO_1970) * 86_400_000 + (t * 10 + 1) / 3
            }),
            // the offset is minutes, and the time before it is UTC
            Builder::DateTime2(b) => put!(b, |x| {
                let x: [u8; 8] = array(x)?;
                days(&x[5..]) * 86_400_000_000 + ticks(&x) / 10
            }),
            Builder::Offset(b) => put!(b, |x| {
                let x: [u8; 10] = array(x)?;
                days(&x[5..]) * 86_400_000_000 + ticks(&x) / 10
            }),
            Builder::Wide(b, s) => put!(b, |x| {
                wide(x, s);
                s.as_str()
            }),
            Builder::WideLarge(b, s) => put!(b, |x| {
                wide(x, s);
                s.as_str()
            }),
            Builder::Text(b) => put!(b, |x| narrow(x)),
            Builder::TextLarge(b) => put!(b, |x| narrow(x)),
            Builder::Bytes(b) => put!(b, |x| x),
            Builder::BytesLarge(b) => put!(b, |x| x),
            Builder::Guid(b) => put!(b, |x| guid(x)?),
            Builder::Variant(b) => put!(b, |x| variant(x)?),
        }
        Ok(())
    }

    fn finish(self) -> ArrayRef {
        match self {
            Builder::Bool(mut b) => Arc::new(b.finish()),
            Builder::U8(mut b) => Arc::new(b.finish()),
            Builder::I16(mut b) => Arc::new(b.finish()),
            Builder::I32(mut b) => Arc::new(b.finish()),
            Builder::I64(mut b) => Arc::new(b.finish()),
            Builder::F32(mut b) => Arc::new(b.finish()),
            Builder::F64(mut b) => Arc::new(b.finish()),
            Builder::Decimal(mut b, ..) | Builder::Money(mut b) => Arc::new(b.finish()),
            Builder::Date(mut b) => Arc::new(b.finish()),
            Builder::Time(mut b) => Arc::new(b.finish()),
            Builder::DateTime(mut b) => Arc::new(b.finish()),
            Builder::DateTime2(mut b) | Builder::Offset(mut b) => Arc::new(b.finish()),
            Builder::Wide(mut b, _) | Builder::Text(mut b) | Builder::Guid(mut b) | Builder::Variant(mut b) => Arc::new(b.finish()),
            Builder::WideLarge(mut b, _) | Builder::TextLarge(mut b) => Arc::new(b.finish()),
            Builder::Bytes(mut b) => Arc::new(b.finish()),
            Builder::BytesLarge(mut b) => Arc::new(b.finish()),
        }
    }
}

/// The type's TDS number, how many bytes say more about it, those bytes, then the value.
fn variant(b: &[u8]) -> Result<String, &'static str> {
    let bad = "a variant that can't be";
    let (kind, more) = (*b.first().ok_or(bad)?, *b.get(1).ok_or(bad)? as usize);
    let v = b.get(2 + more..).ok_or(bad)?;
    Ok(match kind {
        0x30 | 0x32 => array::<1>(v)?[0].to_string(),
        0x34 => i16::from_le_bytes(array(v)?).to_string(),
        0x38 => i32::from_le_bytes(array(v)?).to_string(),
        0x7f => i64::from_le_bytes(array(v)?).to_string(),
        0x3e => f64::from_le_bytes(array(v)?).to_string(),
        0x3b => f32::from_le_bytes(array(v)?).to_string(),
        0x24 => guid(v)?,
        0xe7 | 0xef => {
            let mut s = String::new();
            wide(v, &mut s);
            s
        }
        0xa7 | 0xaf => narrow(v).into_owned(),
        // the rest are left as their bytes: enough for a spike, not for a feature
        _ => format!("0x{kind:02X}:{}", v.iter().map(|x| format!("{x:02X}")).collect::<String>()),
    })
}
