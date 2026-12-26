//! Rows between a TDS session and SQL Server's native bulk-copy format, which is what a bacpac has.
//!
//! Neither way goes through Arrow, which has no 100 ns, no offset of a time, and no type of a
//! `sql_variant`. `crates/cobalt-bacpac/src/layout.rs` says how a row is laid out in the file.
//!
//! Out: the server gives text as the bytes of its UTF-16, which is how the file has it, so nothing
//! here decodes a code page. In: the values go to the server in the types that [`Column::declared`]
//! names, in an `INSERT BULK` whose rows are encoded here.

use super::catalog::br;
use cobalt_bacpac::{put, DataColumn, Layout, Table};
use cobalt_core::SqlType;
use tiberius::ColumnData;

type Fail = std::borrow::Cow<'static, str>;

/// Does the type hold text? `Some(true)`: more of it than a row has room for.
fn text(t: &SqlType) -> Option<bool> {
    use SqlType as S;
    match t {
        S::Char { len } | S::VarChar { len } | S::NChar { len } | S::NVarChar { len } => Some(len.is_none_or(|n| n > 4000)),
        S::Text | S::NText | S::Xml | S::Json | S::Vector { .. } => Some(true),
        _ => None,
    }
}

fn table_name(t: &Table) -> String {
    format!("{}.{}", br(&t.name.schema), br(&t.name.name))
}

// ------------------------------------------------------------------------------------ out

/// The query that gives the rows of `t` as [`row_out`] takes them.
pub(super) fn select(t: &Table) -> String {
    let columns: Vec<String> = t
        .columns
        .iter()
        .map(|c| {
            let name = br(&c.name);
            match (&c.sql_type, text(&c.sql_type)) {
                (SqlType::NChar { .. } | SqlType::NVarChar { len: Some(_) }, _) => format!("CONVERT(varbinary(8000), {name})"),
                (_, Some(false)) => format!("CONVERT(varbinary(8000), CONVERT(nvarchar(4000), {name}))"),
                (_, Some(true)) => format!("CONVERT(varbinary(max), CONVERT(nvarchar(max), {name}))"),
                (SqlType::Geography | SqlType::Geometry | SqlType::HierarchyId, _) => format!("CONVERT(varbinary(max), {name})"),
                _ => name,
            }
        })
        .collect();
    format!("SELECT {} FROM {}", columns.join(", "), table_name(t))
}

/// 100 ns since midnight, whatever the scale.
fn ticks(t: tiberius::time::Time) -> u64 {
    t.increments() * 10u64.pow(7 - t.scale().min(7) as u32)
}

/// Adds a row to the bytes of a part. Gives the column that can't be, and why.
pub(super) fn row_out(columns: &[DataColumn], row: impl IntoIterator<Item = ColumnData<'static>>, to: &mut Vec<u8>) -> Result<(), (usize, Fail)> {
    for (i, (c, v)) in columns.iter().zip(row).enumerate() {
        value_out(c, v, to).map_err(|e| (i, e))?;
    }
    Ok(())
}

fn value_out(c: &DataColumn, v: ColumnData<'static>, to: &mut Vec<u8>) -> Result<(), Fail> {
    use ColumnData as D;
    let mut buf = [0u8; 19];
    macro_rules! number {
        ($v:expr) => {
            put(c, $v.map(|n| n.to_le_bytes()).as_ref().map(|b| &b[..]), to)
        };
    }
    let done = match v {
        D::Bit(v) => put(c, v.map(|b| [b as u8]).as_ref().map(|b| &b[..]), to),
        D::U8(v) => number!(v),
        D::I16(v) => number!(v),
        D::I32(v) => number!(v),
        D::I64(v) => number!(v),
        D::F32(v) => number!(v),
        D::F64(v) => number!(v),
        D::Numeric(None) => put(c, None, to),
        D::Numeric(Some(n)) => match &c.sql_type {
            SqlType::Decimal { precision, scale } | SqlType::Numeric { precision, scale } => {
                if n.scale() != *scale {
                    return Err("a decimal of another scale".into());
                }
                (buf[0], buf[1], buf[2]) = (*precision, *scale, (n.value() >= 0) as u8);
                buf[3..].copy_from_slice(&n.value().unsigned_abs().to_le_bytes());
                put(c, Some(&buf), to)
            }
            SqlType::SmallMoney => put(c, Some(&(n.value() as i32).to_le_bytes()), to),
            _ => {
                let n = n.value() as i64;
                buf[..4].copy_from_slice(&((n >> 32) as i32).to_le_bytes());
                buf[4..8].copy_from_slice(&(n as u32).to_le_bytes());
                put(c, Some(&buf[..8]), to)
            }
        },
        D::DateTime(v) => {
            if let Some(d) = v {
                buf[..4].copy_from_slice(&d.days().to_le_bytes());
                buf[4..8].copy_from_slice(&d.seconds_fragments().to_le_bytes());
            }
            put(c, v.map(|_| &buf[..8]), to)
        }
        D::SmallDateTime(v) => {
            if let Some(d) = v {
                buf[..2].copy_from_slice(&d.days().to_le_bytes());
                buf[2..4].copy_from_slice(&d.seconds_fragments().to_le_bytes());
            }
            put(c, v.map(|_| &buf[..4]), to)
        }
        D::Date(v) => put(c, v.map(|d| d.days().to_le_bytes()).as_ref().map(|b| &b[..3]), to),
        D::Time(v) => put(c, v.map(|t| ticks(t).to_le_bytes()).as_ref().map(|b| &b[..5]), to),
        D::DateTime2(v) => {
            if let Some(d) = v {
                moment(d, &mut buf);
            }
            put(c, v.map(|_| &buf[..8]), to)
        }
        D::DateTimeOffset(v) => {
            if let Some(d) = v {
                moment(d.datetime2(), &mut buf);
                buf[8..10].copy_from_slice(&d.offset().to_le_bytes());
            }
            put(c, v.map(|_| &buf[..10]), to)
        }
        D::Guid(v) => put(c, v.map(|g| g.to_bytes_le()).as_ref().map(|b| &b[..]), to),
        D::Binary(Some(b)) if c.sql_type == SqlType::SqlVariant => put(c, Some(&variant_out(&b).ok_or("a variant that can't be")?), to),
        // one with a character of two bytes has fewer characters than its length, and the file has
        // no place to say so
        D::Binary(Some(b)) if matches!(c.layout, Layout::Fixed(n) if b.len() < n) => {
            let Layout::Fixed(n) = c.layout else { unreachable!() };
            let mut b = b.into_owned();
            while b.len() + 1 < n {
                b.extend([b' ', 0]);
            }
            put(c, Some(&b), to)
        }
        D::Binary(v) => put(c, v.as_deref(), to),
        // a NULL variant has no type
        D::String(None) => put(c, None, to),
        _ => Err("a value of another type"),
    };
    done.map_err(Fail::from)
}

fn moment(d: tiberius::time::DateTime2, to: &mut [u8; 19]) {
    to[..5].copy_from_slice(&ticks(d.time()).to_le_bytes()[..5]);
    to[5..8].copy_from_slice(&d.date().days().to_le_bytes()[..3]);
}

const DECIMAL: [u8; 2] = [0x6a, 0x6c];
/// The bytes after the time of a `time`, `datetime2`, and `datetimeoffset` in a variant.
fn after_time(kind: u8) -> Option<usize> {
    [0x29, 0x2a, 0x2b].iter().position(|k| *k == kind).map(|i| [0, 3, 5][i])
}

/// How many bytes a time of this scale has.
fn time_bytes(scale: u8) -> usize {
    match scale {
        0..=2 => 3,
        3..=4 => 4,
        _ => 5,
    }
}

fn little(b: &[u8]) -> u64 {
    b.iter().rev().fold(0, |n, x| n << 8 | *x as u64)
}

/// The file has its numbers with 16 bytes and its times in 100 ns, and gives text and bytes the
/// length they have, not the one they could.
fn variant_out(b: &[u8]) -> Option<Vec<u8>> {
    let (kind, more) = (*b.first()?, *b.get(1)? as usize);
    let (mut head, v) = (b.get(..2 + more)?.to_vec(), b.get(2 + more..)?);
    if DECIMAL.contains(&kind) {
        head.extend_from_slice(v);
        head.resize(2 + more + 17, 0);
        return Some(head);
    }
    if let Some(rest) = after_time(kind) {
        let scale = (*b.get(2)?).min(7);
        let (time, rest) = v.split_at_checked(v.len().checked_sub(rest)?)?;
        head.extend_from_slice(&(little(time) * 10u64.pow(7 - scale as u32)).to_le_bytes()[..5]);
        head.extend_from_slice(rest);
        return Some(head);
    }
    // a length is the last of what is said about these types
    if matches!(kind, 0xa5 | 0xa7 | 0xad | 0xaf | 0xe7 | 0xef) {
        let at = head.len().checked_sub(2)?;
        head[at..].copy_from_slice(&(v.len() as u16).to_le_bytes());
    }
    head.extend_from_slice(v);
    Some(head)
}

fn variant_in(b: &[u8], to: &mut Vec<u8>) -> Option<()> {
    let (kind, more) = (*b.first()?, *b.get(1)? as usize);
    let (head, v) = (b.get(..2 + more)?, b.get(2 + more..)?);
    let start = to.len();
    to.extend([0; 4]);
    to.extend_from_slice(head);
    match after_time(kind) {
        Some(_) => {
            let scale = (*b.get(2)?).min(7);
            to.extend_from_slice(&(little(v.get(..5)?) / 10u64.pow(7 - scale as u32)).to_le_bytes()[..time_bytes(scale)]);
            to.extend_from_slice(&v[5..]);
        }
        None => to.extend_from_slice(v),
    }
    let n = (to.len() - start - 4) as u32;
    to[start..start + 4].copy_from_slice(&n.to_le_bytes());
    Some(())
}

// ------------------------------------------------------------------------------------- in

/// How a value goes to the server.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Way {
    /// The bytes of the file, of a column that takes no NULL.
    Fixed,
    /// A length of one byte, zero for NULL, then the bytes of the file.
    Short,
    /// Fewer bytes than the file has, by the precision.
    Decimal(usize),
    /// A time of a scale, and so many bytes after it.
    Time(u8),
    /// A length of two bytes.
    Medium,
    /// The same, without the spaces that fill it up: a character can take more bytes here than there.
    Padded,
    /// In pieces.
    Long,
    Variant,
}

struct Column {
    name: String,
    /// As `INSERT BULK` has it.
    declared: String,
    /// The same as TDS has it.
    info: Vec<u8>,
    nullable: bool,
    way: Way,
    /// Where it is in the rows of the file.
    at: usize,
}

/// The bytes that name a collation. It means nothing for UTF-16, but has to be one that exists.
const COLLATION: [u8; 5] = [0x09, 0x04, 0xd0, 0x00, 0x34];

fn column(at: usize, c: &DataColumn) -> Option<Column> {
    use SqlType as S;
    // the server wants to hear of a column that takes no NULL as such, where the type has a way to say it
    let number = |id: u8, n: u8, fixed: u8| if c.nullable { (vec![id, n], Way::Short) } else { (vec![fixed], Way::Fixed) };
    let sized = |id: u8, n: u16, way| ([&[id][..], &n.to_le_bytes()].concat(), way);
    let characters = |n: Option<u32>, way| match n.filter(|n| *n <= 4000) {
        Some(n) => (format!("nvarchar({n})"), ([&[0xe7][..], &(n as u16 * 2).to_le_bytes(), &COLLATION].concat(), way)),
        None => ("nvarchar(max)".into(), ([&[0xe7, 0xff, 0xff][..], &COLLATION].concat(), Way::Long)),
    };
    let long_bytes = || ("varbinary(max)".to_string(), (vec![0xa5, 0xff, 0xff], Way::Long));
    let (declared, (info, way)) = match &c.sql_type {
        // the server gives these their values
        S::Timestamp => return None,
        S::Bit => ("bit".into(), number(0x68, 1, 0x32)),
        S::TinyInt => ("tinyint".into(), number(0x26, 1, 0x30)),
        S::SmallInt => ("smallint".into(), number(0x26, 2, 0x34)),
        S::Int => ("int".into(), number(0x26, 4, 0x38)),
        S::BigInt => ("bigint".into(), number(0x26, 8, 0x7f)),
        S::Real => ("real".into(), number(0x6d, 4, 0x3b)),
        S::Float => ("float".into(), number(0x6d, 8, 0x3e)),
        S::SmallMoney => ("smallmoney".into(), number(0x6e, 4, 0x7a)),
        S::Money => ("money".into(), number(0x6e, 8, 0x3c)),
        S::SmallDateTime => ("smalldatetime".into(), number(0x6f, 4, 0x3a)),
        S::DateTime => ("datetime".into(), number(0x6f, 8, 0x3d)),
        S::UniqueIdentifier => ("uniqueidentifier".into(), (vec![0x24, 16], Way::Short)),
        S::Date => ("date".into(), (vec![0x28], Way::Short)),
        S::Time { scale } => (format!("time({scale})"), (vec![0x29, *scale], Way::Time(*scale))),
        S::DateTime2 { scale } => (format!("datetime2({scale})"), (vec![0x2a, *scale], Way::Time(*scale))),
        S::DateTimeOffset { scale } => (format!("datetimeoffset({scale})"), (vec![0x2b, *scale], Way::Time(*scale))),
        S::Decimal { precision, scale } | S::Numeric { precision, scale } => {
            let n = match precision {
                0..=9 => 4,
                10..=19 => 8,
                20..=28 => 12,
                _ => 16,
            };
            let name = if matches!(c.sql_type, S::Decimal { .. }) { ("decimal", 0x6a) } else { ("numeric", 0x6c) };
            (format!("{}({precision}, {scale})", name.0), (vec![name.1, n as u8 + 1, *precision, *scale], Way::Decimal(n)))
        }
        S::Char { len } | S::NChar { len } => characters(*len, Way::Padded),
        S::VarChar { len } | S::NVarChar { len } => characters(*len, Way::Medium),
        S::Text | S::NText | S::Xml | S::Json | S::Vector { .. } => characters(None, Way::Long),
        S::Binary { len: Some(n) } => (format!("binary({n})"), sized(0xad, *n as u16, Way::Medium)),
        S::VarBinary { len: Some(n) } => (format!("varbinary({n})"), sized(0xa5, *n as u16, Way::Medium)),
        S::Binary { .. } | S::VarBinary { .. } | S::Image | S::Geography | S::Geometry | S::HierarchyId => long_bytes(),
        S::SqlVariant => ("sql_variant".into(), ([&[0x62][..], &8009u32.to_le_bytes()].concat(), Way::Variant)),
        S::Other { .. } => return None,
    };
    Some(Column { name: c.name.clone(), declared, info, nullable: c.nullable, way, at })
}

/// Turns the rows of a table in a bacpac into what a bulk load sends.
pub(super) struct Load {
    columns: Vec<Column>,
}

impl Load {
    pub fn new(t: &Table) -> Load {
        Load { columns: t.columns.iter().enumerate().filter_map(|(i, c)| column(i, c)).collect() }
    }

    /// None for a table of only a `rowversion`.
    pub fn is_empty(&self) -> bool {
        self.columns.is_empty()
    }

    /// `TABLOCK` where the table is only for this. NULL stays NULL whatever the column's default.
    pub fn statement(&self, t: &Table, lock: bool) -> String {
        let columns: Vec<String> = self.columns.iter().map(|c| format!("{} {}", br(&c.name), c.declared)).collect();
        format!("INSERT BULK {} ({}) WITH (KEEP_NULLS{})", table_name(t), columns.join(", "), if lock { ", TABLOCK" } else { "" })
    }

    /// The COLMETADATA token, which comes before the rows.
    pub fn head(&self) -> Vec<u8> {
        let mut to = vec![0x81];
        to.extend((self.columns.len() as u16).to_le_bytes());
        for c in &self.columns {
            to.extend([0; 4]);
            // whether it takes NULL, and that it can be written
            to.extend([0x08 | c.nullable as u8, 0x00]);
            to.extend_from_slice(&c.info);
            let name: Vec<u16> = c.name.encode_utf16().collect();
            to.push(name.len() as u8);
            to.extend(name.iter().flat_map(|u| u.to_le_bytes()));
        }
        to
    }

    /// Adds a ROW token. `at`: where each value of the file's row is in `bytes`.
    pub fn row(&self, bytes: &[u8], at: &[Option<(usize, usize)>], to: &mut Vec<u8>) -> Result<(), (usize, Fail)> {
        to.push(0xd1);
        for c in &self.columns {
            let v = at[c.at].map(|(a, b)| &bytes[a..b]);
            value_in(c.way, v, to).ok_or((c.at, "a value that can't be".into()))?;
        }
        Ok(())
    }
}

fn value_in(way: Way, v: Option<&[u8]>, to: &mut Vec<u8>) -> Option<()> {
    let Some(v) = v else {
        match way {
            Way::Fixed => return None,
            Way::Short | Way::Decimal(_) | Way::Time(_) => to.push(0),
            Way::Medium | Way::Padded => to.extend([0xff; 2]),
            Way::Long => to.extend([0xff; 8]),
            Way::Variant => to.extend([0; 4]),
        }
        return Some(());
    };
    match way {
        Way::Fixed => to.extend_from_slice(v),
        Way::Short => {
            to.push(v.len() as u8);
            to.extend_from_slice(v);
        }
        Way::Decimal(n) => {
            // its precision and scale are the column's
            let digits = v.get(3..19)?;
            if digits[n..].iter().any(|b| *b != 0) {
                return None;
            }
            to.push(n as u8 + 1);
            to.push(v[2]);
            to.extend_from_slice(&digits[..n]);
        }
        Way::Time(scale) => {
            let (time, rest) = v.split_at_checked(5)?;
            let n = time_bytes(scale);
            to.push((n + rest.len()) as u8);
            to.extend_from_slice(&(little(time) / 10u64.pow(7 - scale.min(7) as u32)).to_le_bytes()[..n]);
            to.extend_from_slice(rest);
        }
        Way::Medium => {
            to.extend((v.len() as u16).to_le_bytes());
            to.extend_from_slice(v);
        }
        Way::Padded => {
            let spaces = v.chunks_exact(2).rev().take_while(|c| **c == [b' ', 0]).count();
            return value_in(Way::Medium, Some(&v[..v.len() - spaces * 2]), to);
        }
        Way::Long => {
            // a bulk load takes only the length that says nobody knows it
            to.extend(0xffff_ffff_ffff_fffe_u64.to_le_bytes());
            // a piece of no bytes is the end
            if !v.is_empty() {
                to.extend((v.len() as u32).to_le_bytes());
                to.extend_from_slice(v);
            }
            to.extend([0; 4]);
        }
        Way::Variant => variant_in(v, to)?,
    }
    Some(())
}
