use crate::SqlType;
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObjectKind {
    Database,
    Schema,
    Table,
    View,
    Procedure,
    ScalarFunction,
    TableFunction,
    AggregateFunction,
    Synonym,
    Sequence,
    TableType,
    Column,
    Parameter,
    Index,
    Key,
    Constraint,
    Trigger,
}

impl ObjectKind {
    pub fn label(&self) -> &'static str {
        match self {
            ObjectKind::Database => "Database",
            ObjectKind::Schema => "Schema",
            ObjectKind::Table => "Table",
            ObjectKind::View => "View",
            ObjectKind::Procedure => "Stored Procedure",
            ObjectKind::ScalarFunction => "Scalar-valued Function",
            ObjectKind::TableFunction => "Table-valued Function",
            ObjectKind::AggregateFunction => "Aggregate Function",
            ObjectKind::Synonym => "Synonym",
            ObjectKind::Sequence => "Sequence",
            ObjectKind::TableType => "User-defined Table Type",
            ObjectKind::Column => "Column",
            ObjectKind::Parameter => "Parameter",
            ObjectKind::Index => "Index",
            ObjectKind::Key => "Key",
            ObjectKind::Constraint => "Constraint",
            ObjectKind::Trigger => "Trigger",
        }
    }
    /// `sys.objects.type` codes that map to this kind.
    pub fn from_sys_type(code: &str) -> Option<Self> {
        Some(match code.trim() {
            "U" => ObjectKind::Table,
            "V" => ObjectKind::View,
            "P" | "PC" | "X" => ObjectKind::Procedure,
            "FN" | "FS" => ObjectKind::ScalarFunction,
            "IF" | "TF" | "FT" => ObjectKind::TableFunction,
            "AF" => ObjectKind::AggregateFunction,
            "SN" => ObjectKind::Synonym,
            "SO" => ObjectKind::Sequence,
            "TT" => ObjectKind::TableType,
            "TR" | "TA" => ObjectKind::Trigger,
            _ => return None,
        })
    }
}

/// A plan that a database's Query Store has, with what it measured while it has kept it.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredPlan {
    pub plan_id: i64,
    pub query_id: i64,
    pub query: String,
    /// The showplan. Query Store can have none for a plan it doesn't keep any more.
    pub xml: Option<String>,
    pub runs: i64,
    pub avg_ms: f64,
    pub avg_cpu_ms: f64,
    pub avg_reads: f64,
}

/// A fully qualified schema object.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ObjectRef {
    pub database: String,
    pub schema: String,
    pub name: String,
    pub kind: ObjectKind,
    pub object_id: Option<i32>,
}

impl ObjectRef {
    pub fn bracketed(&self) -> String {
        if self.schema.is_empty() {
            // a file database: objects have no schema
            return format!("[{}]", bracket(&self.name));
        }
        format!("[{}].[{}]", bracket(&self.schema), bracket(&self.name))
    }
    pub fn qualified(&self) -> String {
        if self.schema.is_empty() {
            return self.name.clone();
        }
        format!("{}.{}", self.schema, self.name)
    }
}

impl fmt::Display for ObjectRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.schema.is_empty() {
            return write!(f, "{}", self.name);
        }
        write!(f, "{}.{}", self.schema, self.name)
    }
}

/// Escape `]` inside a bracketed identifier.
pub fn bracket(ident: &str) -> String {
    ident.replace(']', "]]")
}

/// Quote an identifier only if it needs it.
pub fn quote_ident(ident: &str) -> String {
    let simple = !ident.is_empty()
        && ident.chars().next().map(|c| c.is_ascii_alphabetic() || c == '_').unwrap_or(false)
        && ident.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$' || c == '#');
    if simple { ident.to_string() } else { format!("[{}]", bracket(ident)) }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnInfo {
    pub name: String,
    pub sql_type: SqlType,
    pub nullable: bool,
    /// 0-based position in the result set / table.
    pub ordinal: usize,
    #[serde(default)]
    pub is_identity: bool,
    #[serde(default)]
    pub is_computed: bool,
    #[serde(default)]
    pub in_primary_key: bool,
    #[serde(default)]
    pub default_definition: Option<String>,
    #[serde(default)]
    pub collation: Option<String>,
}

impl ColumnInfo {
    pub fn new(name: impl Into<String>, sql_type: SqlType, nullable: bool, ordinal: usize) -> Self {
        Self {
            name: name.into(),
            sql_type,
            nullable,
            ordinal,
            is_identity: false,
            is_computed: false,
            in_primary_key: false,
            default_definition: None,
            collation: None,
        }
    }
    pub fn type_label(&self) -> String {
        format!("{}{}", self.sql_type, if self.nullable { ", null" } else { ", not null" })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParameterInfo {
    pub name: String,
    pub sql_type: SqlType,
    pub is_output: bool,
    pub has_default: bool,
    pub ordinal: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexInfo {
    pub name: String,
    pub is_unique: bool,
    pub is_clustered: bool,
    pub is_primary_key: bool,
    pub is_unique_constraint: bool,
    pub index_type: String,
    pub key_columns: Vec<(String, bool)>, // (name, descending)
    pub included_columns: Vec<String>,
    pub filter: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyInfo {
    pub name: String,
    pub kind: KeyKind,
    pub columns: Vec<String>,
    /// For foreign keys: referenced table and columns.
    pub references: Option<(ObjectRef, Vec<String>)>,
    pub definition: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyKind {
    PrimaryKey,
    Unique,
    ForeignKey,
    Check,
    Default,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DatabaseInfo {
    pub name: String,
    pub is_system: bool,
    pub state: String,
    pub is_read_only: bool,
}

/// A snapshot of one database's objects for completion and the tree. Cached per connection.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DatabaseCatalog {
    pub database: String,
    pub schemas: Vec<String>,
    pub objects: Vec<ObjectRef>,
    /// object_id → columns, filled lazily.
    #[serde(default)]
    pub columns: std::collections::HashMap<i32, Vec<ColumnInfo>>,
    pub refreshed_at: Option<chrono::DateTime<chrono::Utc>>,
    /// Every foreign key in the database (completion writes JOIN conditions from them).
    #[serde(default)]
    pub foreign_keys: Vec<CatalogForeignKey>,
    /// [`CATALOG_FORMAT`] when the app received it; a cached catalog of an older format is
    /// reloaded rather than used as fresh (it lacks what newer loads carry).
    #[serde(default)]
    pub format: u32,
}

/// The current catalog format: 1 added `foreign_keys`.
pub const CATALOG_FORMAT: u32 = 1;

/// A foreign key: `schema.table (columns)` references `ref_schema.ref_table (ref_columns)`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogForeignKey {
    pub name: String,
    pub schema: String,
    pub table: String,
    pub columns: Vec<String>,
    pub ref_schema: String,
    pub ref_table: String,
    pub ref_columns: Vec<String>,
}

/// Where the name behind a foreign-key value is: `name_column` of the row of `object` whose
/// `id_column` is the value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NameLookup {
    pub object: ObjectRef,
    pub id_column: String,
    pub name_column: String,
}

/// A column's value as text, with the name of the row it refers to when there is one.
pub type NamedValue = (String, Option<String>);

impl CatalogForeignKey {
    /// Foreign keys from a table's `list_keys` (engines that list them per table).
    pub fn from_keys(table: &ObjectRef, keys: &[KeyInfo]) -> Vec<Self> {
        keys.iter()
            .filter(|k| k.kind == KeyKind::ForeignKey)
            .filter_map(|k| {
                let (r, cols) = k.references.as_ref()?;
                Some(Self { name: k.name.clone(), schema: table.schema.clone(), table: table.name.clone(), columns: k.columns.clone(), ref_schema: r.schema.clone(), ref_table: r.name.clone(), ref_columns: cols.clone() })
            })
            .filter(|f| !f.columns.is_empty() && f.columns.len() == f.ref_columns.len())
            .collect()
    }
}

impl DatabaseCatalog {
    pub fn find(&self, schema: Option<&str>, name: &str) -> Option<&ObjectRef> {
        let name_l = name.to_ascii_lowercase();
        let schema_l = schema.map(|s| s.to_ascii_lowercase());
        self.objects.iter().find(|o| {
            o.name.to_ascii_lowercase() == name_l
                && match &schema_l {
                    Some(s) => &o.schema.to_ascii_lowercase() == s,
                    None => true,
                }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quoting() {
        assert_eq!(quote_ident("orders"), "orders");
        assert_eq!(quote_ident("Order Details"), "[Order Details]");
        assert_eq!(quote_ident("a]b"), "[a]]b]");
        assert_eq!(quote_ident("1st"), "[1st]");
    }
}

/// Row count and reserved size of a table (from the partition stats), for the Describe hover.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableStats {
    pub rows: u64,
    pub reserved_bytes: u64,
}
