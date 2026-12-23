//! How native bulk-copy format holds each SQL type, with text as UTF-16 (`bcp -N`), which is what
//! a bacpac has. Learned from what Microsoft's `bcp` writes for a table with every type, and checked
//! on bacpacs that Microsoft made.

use crate::{Error, Result};
use cobalt_core::SqlType;
use cobalt_schema::{Column, DataType, Length, Schema};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// So many bytes, with nothing before them: a column of a fixed size that takes no NULL.
    Fixed(usize),
    /// A length of so many bytes, then the value. All ones is NULL.
    Prefixed(usize),
    /// `sql_variant`: a length of four bytes, and NULL is zero.
    Variant,
    /// Not in the data.
    Missing,
}

/// The lengths a value can have: a check that rows are read the right way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Lengths {
    pub min: usize,
    pub max: usize,
    /// UTF-16 has an even number of bytes.
    pub even: bool,
}

#[derive(Debug, Clone)]
pub struct DataColumn {
    pub name: String,
    pub sql_type: SqlType,
    pub nullable: bool,
    pub layout: Layout,
    pub(crate) lengths: Lengths,
}

impl DataColumn {
    pub fn new(c: &Column, schema: &Schema) -> Result<DataColumn> {
        let mut t = &c.data_type;
        if let Some(s) = &t.schema {
            let alias = schema.alias_types.iter().find(|a| a.name.schema == *s && a.name.name == t.name);
            t = &alias.ok_or_else(|| Error::Type { column: c.name.clone(), of: format!("{s}.{}", t.name), built_in: false })?.base;
        }
        let sql_type = sql_type(t);
        let layout = layout(&sql_type, c.nullable).ok_or_else(|| Error::Type { column: c.name.clone(), of: sql_type.to_string(), built_in: true })?;
        let lengths = lengths(&sql_type);
        Ok(DataColumn { name: c.name.clone(), sql_type, nullable: c.nullable, layout, lengths })
    }
}

/// The SQL type of a column, by the type its alias stands for.
pub fn column_type(c: &Column, schema: &Schema) -> SqlType {
    let t = &c.data_type;
    let alias = t.schema.as_ref().and_then(|s| schema.alias_types.iter().find(|a| a.name.schema == *s && a.name.name == t.name));
    sql_type(alias.map_or(t, |a| &a.base))
}

fn sql_type(t: &DataType) -> SqlType {
    if t.name == "sysname" {
        return SqlType::NVarChar { len: Some(128) };
    }
    let wide = matches!(t.name.as_str(), "nchar" | "nvarchar");
    let bytes = match t.length {
        Some(Length::Max) => -1,
        Some(Length::Of(n)) => n as i32 * if wide { 2 } else { 1 },
        None => 0,
    };
    // `float(24)` is `real`
    if t.name == "float" && t.precision.is_some_and(|p| p <= 24) {
        return SqlType::Real;
    }
    SqlType::from_catalog(&t.name, bytes, t.precision.unwrap_or(0), t.scale.unwrap_or(0))
}

pub(crate) fn layout(t: &SqlType, nullable: bool) -> Option<Layout> {
    use SqlType as S;
    let fixed = |n| Some(if nullable { Layout::Prefixed(1) } else { Layout::Fixed(n) });
    match t {
        // these have a length even where NULL can't be
        S::Bit | S::Decimal { .. } | S::Numeric { .. } | S::UniqueIdentifier => Some(Layout::Prefixed(1)),
        S::TinyInt => fixed(1),
        S::SmallInt => fixed(2),
        S::Int | S::SmallMoney | S::Real | S::SmallDateTime => fixed(4),
        S::BigInt | S::Money | S::Float | S::DateTime | S::DateTime2 { .. } => fixed(8),
        S::Date => fixed(3),
        S::Time { .. } => fixed(5),
        S::DateTimeOffset { .. } => fixed(10),
        S::Char { len: Some(n) } if !nullable => Some(Layout::Fixed(*n as usize * 2)),
        S::Char { .. } | S::VarChar { len: Some(_) } | S::NChar { .. } | S::NVarChar { len: Some(_) } | S::Binary { .. } | S::VarBinary { len: Some(_) } | S::Timestamp => Some(Layout::Prefixed(2)),
        S::Text | S::NText | S::Image => Some(Layout::Prefixed(4)),
        S::VarChar { len: None } | S::NVarChar { len: None } | S::VarBinary { len: None } | S::Xml | S::Geography | S::Geometry | S::HierarchyId => Some(Layout::Prefixed(8)),
        S::SqlVariant => Some(Layout::Variant),
        S::Json | S::Vector { .. } | S::Other { .. } => None,
    }
}

fn lengths(t: &SqlType) -> Lengths {
    use SqlType as S;
    let (min, max, even) = match t {
        S::Bit | S::TinyInt => (1, 1, false),
        S::SmallInt => (2, 2, false),
        S::Date => (3, 3, false),
        S::Int | S::SmallMoney | S::Real | S::SmallDateTime => (4, 4, false),
        S::Time { .. } => (5, 5, false),
        S::BigInt | S::Money | S::Float | S::DateTime | S::DateTime2 { .. } | S::Timestamp => (8, 8, false),
        S::DateTimeOffset { .. } => (10, 10, false),
        S::UniqueIdentifier => (16, 16, false),
        S::Decimal { .. } | S::Numeric { .. } => (19, 19, false),
        S::Char { len: Some(n) } | S::VarChar { len: Some(n) } | S::NChar { len: Some(n) } | S::NVarChar { len: Some(n) } => (0, *n as usize * 2, true),
        S::Binary { len: Some(n) } | S::VarBinary { len: Some(n) } => (0, *n as usize, false),
        S::Char { .. } | S::VarChar { .. } | S::NChar { .. } | S::NVarChar { .. } | S::Text | S::NText | S::Xml => (0, i32::MAX as usize, true),
        _ => (0, i32::MAX as usize, false),
    };
    Lengths { min, max, even }
}
