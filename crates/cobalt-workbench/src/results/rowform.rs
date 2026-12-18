//! The row form's links as SQL (the form itself is in each front end).

use crate::state::TableLinks;
use cobalt_core::SqlType;

/// Which link a button follows.
#[derive(Clone, Debug, PartialEq)]
pub enum LinkKind {
    /// The row this row's foreign key points at.
    Referenced(usize),
    /// Rows of another table pointing at this row.
    Related(usize),
}

/// The outgoing key that column `name` belongs to, by index.
pub fn key_of_column(links: &TableLinks, name: &str) -> Option<usize> {
    links.outgoing.iter().position(|k| k.columns.iter().any(|c| c.eq_ignore_ascii_case(name)))
}

/// The SQL that opens a link: the referenced row, or the related rows, with `values` (column
/// name → display text, None for NULL) taken from this row.
pub fn link_sql(links: &TableLinks, link: &LinkKind, value: &dyn Fn(&str) -> Option<Option<String>>, columns: &[cobalt_core::ColumnInfo], flavor: crate::results::filters::SqlFlavor, engine_tds: bool) -> Result<(cobalt_core::ObjectRef, String), String> {
    let (key, target_is_ref) = match link {
        LinkKind::Referenced(i) => (links.outgoing.get(*i).ok_or("no such key")?, true),
        LinkKind::Related(i) => (links.incoming.get(*i).ok_or("no such key")?, false),
    };
    let (target, other_cols) = key.references.as_ref().ok_or("the key names no table")?;
    // referenced: WHERE <ref col> = <this row's fk col>; related: WHERE <child col> = <this row's pk col>
    let pairs: Vec<(&String, &String)> = if target_is_ref { other_cols.iter().zip(key.columns.iter()).collect() } else { key.columns.iter().zip(other_cols.iter()).collect() };
    let mut conds = Vec::new();
    for (target_col, here_col) in pairs {
        let v = value(here_col).ok_or_else(|| format!("the result has no column {here_col}"))?;
        let ty = columns.iter().find(|c| c.name.eq_ignore_ascii_case(here_col)).map(|c| c.sql_type.clone()).unwrap_or(SqlType::NVarChar { len: None });
        conds.push(match v {
            None => format!("{} IS NULL", flavor.name(target_col)),
            Some(v) => format!("{} = {}", flavor.name(target_col), flavor.literal(&ty, &v)),
        });
    }
    let table = if target.schema.is_empty() { flavor.name(&target.name) } else { format!("{}.{}", flavor.name(&target.schema), flavor.name(&target.name)) };
    let sql = if engine_tds { format!("SELECT TOP (1000) *\nFROM {table}\nWHERE {}", conds.join("\n  AND ")) } else { format!("SELECT *\nFROM {table}\nWHERE {}\nLIMIT 1000", conds.join("\n  AND ")) };
    Ok((target.clone(), sql))
}
