//! How native bulk-copy format holds each SQL type. Learned from the format files that Microsoft's
//! `bcp` writes for a table with every type, and checked on bacpacs that Microsoft made.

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
}

#[derive(Debug, Clone)]
pub struct DataColumn {
    pub name: String,
    pub sql_type: SqlType,
    pub layout: Layout,
}

impl DataColumn {
    pub fn new(c: &Column, schema: &Schema) -> Result<DataColumn> {
        let mut t = &c.data_type;
        if let Some(s) = &t.schema {
            let alias = schema.alias_types.iter().find(|a| a.name.schema == *s && a.name.name == t.name);
            t = &alias.ok_or_else(|| Error::Other(format!("column {} has a type of its own, {s}.{}, that Cobalt can't read", c.name, t.name)))?.base;
        }
        let sql_type = sql_type(t);
        let layout = layout(&sql_type, c.nullable).ok_or_else(|| Error::Other(format!("column {}: Cobalt can't read {sql_type}", c.name)))?;
        Ok(DataColumn { name: c.name.clone(), sql_type, layout })
    }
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
        S::Char { len: Some(n) } if !nullable => Some(Layout::Fixed(*n as usize)),
        S::Char { .. } | S::VarChar { len: Some(_) } | S::NChar { .. } | S::NVarChar { len: Some(_) } | S::Binary { .. } | S::VarBinary { len: Some(_) } | S::Timestamp => Some(Layout::Prefixed(2)),
        S::Text | S::NText | S::Image => Some(Layout::Prefixed(4)),
        S::VarChar { len: None } | S::NVarChar { len: None } | S::VarBinary { len: None } | S::Xml | S::Geography | S::Geometry | S::HierarchyId => Some(Layout::Prefixed(8)),
        S::SqlVariant => Some(Layout::Variant),
        S::Json | S::Vector { .. } | S::Other { .. } => None,
    }
}
