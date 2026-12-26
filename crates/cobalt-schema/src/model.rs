//! The model. Every list is in a fixed order (by name, or as the database orders it where that
//! means something), so two readings of one database compare with `==`.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A name in a schema.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Name {
    pub schema: String,
    pub name: String,
}

impl Name {
    pub fn new(schema: impl Into<String>, name: impl Into<String>) -> Self {
        Name { schema: schema.into(), name: name.into() }
    }
}

impl std::fmt::Display for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{}].[{}]", self.schema.replace(']', "]]"), self.name.replace(']', "]]"))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Schema {
    pub options: Options,
    /// Other than `PRIMARY`.
    pub filegroups: Vec<Filegroup>,
    pub partition_functions: Vec<PartitionFunction>,
    pub partition_schemes: Vec<PartitionScheme>,
    /// Other than the ones every database has (`dbo`, `guest`, `sys`, `INFORMATION_SCHEMA`).
    pub schemas: Vec<Owned>,
    pub alias_types: Vec<AliasType>,
    pub table_types: Vec<TableType>,
    pub xml_schemas: Vec<XmlSchemas>,
    pub sequences: Vec<Sequence>,
    pub tables: Vec<Table>,
    pub modules: Vec<Module>,
    /// Indexes on views, with the view's name.
    pub view_indexes: Vec<ViewIndex>,
    pub synonyms: Vec<Synonym>,
    pub roles: Vec<Owned>,
    pub users: Vec<User>,
    pub members: Vec<Member>,
    pub permissions: Vec<Permission>,
    /// Extended properties.
    pub properties: Vec<Property>,
    /// Objects the model knows only the name of.
    pub others: Vec<Other>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub collation: String,
    pub compatibility: u32,
    pub snapshot_isolation: bool,
    pub read_committed_snapshot: bool,
    /// `MEMORY_OPTIMIZED_ELEVATE_TO_SNAPSHOT`
    pub memory_to_snapshot: bool,
    pub auto_update_statistics_async: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Filegroup {
    pub name: String,
    pub memory_optimized: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PartitionFunction {
    pub name: String,
    pub parameter: DataType,
    /// `RANGE RIGHT`
    pub right: bool,
    pub boundaries: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PartitionScheme {
    pub name: String,
    pub function: String,
    pub filegroups: Vec<String>,
}

/// A schema or a role.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Owned {
    pub name: String,
    pub owner: String,
}

/// A type as a column or a parameter has it, with what the server would fill in written out: `char`
/// is `char(1)`, `datetime2` is `datetime2(7)`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DataType {
    /// For a type of the database; `None` for the server's own.
    pub schema: Option<String>,
    pub name: String,
    pub length: Option<Length>,
    pub precision: Option<u8>,
    pub scale: Option<u8>,
    /// The XML schema collection of an `xml` column.
    pub xml_schemas: Option<Name>,
    /// `xml(DOCUMENT …)`
    pub xml_document: bool,
}

/// In characters for the character types, in bytes for the binary ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Length {
    Max,
    Of(u16),
}

/// The alias type that `t` names, in a list ordered by name. A database can have thousands, and
/// this is asked for every column.
fn alias<'a>(aliases: &'a [AliasType], t: &DataType) -> Option<&'a AliasType> {
    let s = t.schema.as_deref()?;
    aliases.binary_search_by(|a| (a.name.schema.as_str(), a.name.name.as_str()).cmp(&(s, t.name.as_str()))).ok().map(|i| &aliases[i])
}

impl Schema {
    /// The alias type that a column's type names.
    pub fn alias(&self, t: &DataType) -> Option<&AliasType> {
        alias(&self.alias_types, t)
    }
}

/// Some of a table's columns have large values, by their own type or by the one it stands for.
pub(crate) fn has_large(columns: &[Column], aliases: &[AliasType]) -> bool {
    let base = |t: &DataType| alias(aliases, t).map(|a| &a.base);
    columns.iter().any(|c| c.computed.is_none() && base(&c.data_type).unwrap_or(&c.data_type).is_large())
}

impl DataType {
    /// Its values can be kept apart from the row, in the table's filegroup for large values.
    pub(crate) fn is_large(&self) -> bool {
        self.length == Some(Length::Max) || ["text", "ntext", "image", "xml", "geography", "geometry"].contains(&self.name.as_str())
    }

    /// One of the server's own types, with only what the type takes, and the server's defaults for
    /// what was left out.
    pub fn built_in(name: &str, length: Option<Length>, precision: Option<u8>, scale: Option<u8>) -> DataType {
        let name = match name.to_ascii_lowercase() {
            n if n == "rowversion" => "timestamp".to_string(),
            n => n,
        };
        let mut t = DataType { ..Default::default() };
        match name.as_str() {
            "char" | "varchar" | "nchar" | "nvarchar" | "binary" | "varbinary" => t.length = Some(length.unwrap_or(Length::Of(1))),
            // how many numbers it has
            "vector" => t.length = length,
            "decimal" | "numeric" => (t.precision, t.scale) = (Some(precision.unwrap_or(18)), Some(scale.unwrap_or(0))),
            "time" | "datetime2" | "datetimeoffset" => t.scale = Some(scale.unwrap_or(7)),
            "float" => t.precision = Some(precision.unwrap_or(53)),
            _ => {}
        }
        t.name = name;
        t
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AliasType {
    pub name: Name,
    pub base: DataType,
    pub nullable: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TableType {
    pub name: Name,
    pub memory_optimized: bool,
    pub columns: Vec<Column>,
    pub primary_key: Option<Index>,
    pub uniques: Vec<Index>,
    pub checks: Vec<Check>,
    pub indexes: Vec<Index>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct XmlSchemas {
    pub name: Name,
    pub xsd: String,
}

/// Numbers are text: a sequence can be a `decimal(38)`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sequence {
    pub name: Name,
    pub data_type: DataType,
    pub start: String,
    pub increment: String,
    /// `None` when it is the type's own limit.
    pub min: Option<String>,
    pub max: Option<String>,
    pub cycle: bool,
    pub cache: Cache,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cache {
    /// `CACHE` without a number, or nothing said.
    #[default]
    Default,
    None,
    Of(u32),
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Table {
    pub name: Name,
    pub ansi_nulls: bool,
    pub columns: Vec<Column>,
    pub primary_key: Option<Index>,
    /// Unique constraints.
    pub uniques: Vec<Index>,
    pub checks: Vec<Check>,
    pub foreign_keys: Vec<ForeignKey>,
    pub indexes: Vec<Index>,
    pub xml_indexes: Vec<XmlIndex>,
    pub place: Option<Place>,
    /// The filegroup for large values, where it is not `PRIMARY`.
    pub text_filegroup: Option<String>,
    /// Of a heap; a clustered index has its own.
    pub compression: Vec<Compression>,
    /// The history table of a system-versioned table.
    pub history: Option<Name>,
    pub memory: Option<Durability>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Durability {
    SchemaAndData,
    SchemaOnly,
}

/// Where the rows are, when that is not `PRIMARY`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Place {
    Filegroup(String),
    Partitioned { scheme: String, column: String },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Column {
    pub name: String,
    /// Empty for a computed column.
    pub data_type: DataType,
    pub nullable: bool,
    pub identity: Option<Identity>,
    pub computed: Option<Computed>,
    pub default: Option<DefaultConstraint>,
    /// Where it is not the database's.
    pub collation: Option<String>,
    pub row_guid: bool,
    pub sparse: bool,
    pub filestream: bool,
    pub hidden: bool,
    pub generated: Option<Generated>,
    /// The masking function: `default()`.
    pub masked: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub seed: String,
    pub increment: String,
    pub not_for_replication: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Computed {
    pub expression: String,
    pub persisted: bool,
    /// `PERSISTED NOT NULL`
    pub not_null: bool,
}

/// A default constraint. A constraint has no name in the model when the server made it up.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DefaultConstraint {
    pub name: Option<String>,
    pub expression: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Generated {
    RowStart,
    RowEnd,
}

/// An index, a primary key, or a unique constraint.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Index {
    /// `None` for a key the server named.
    pub name: Option<String>,
    pub kind: IndexKind,
    pub unique: bool,
    /// None for a clustered columnstore: it has every column.
    pub columns: Vec<IndexColumn>,
    pub included: Vec<String>,
    pub filter: Option<String>,
    pub place: Option<Place>,
    pub compression: Vec<Compression>,
    pub fill_factor: Option<u8>,
    pub pad: bool,
    pub ignore_duplicates: bool,
    pub no_recompute: bool,
    pub no_row_locks: bool,
    pub no_page_locks: bool,
    pub disabled: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum IndexKind {
    #[default]
    Nonclustered,
    Clustered,
    Columnstore,
    ClusteredColumnstore,
    /// With its bucket count.
    Hash(u64),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexColumn {
    pub name: String,
    pub descending: bool,
}

/// How one partition is compressed, where it is.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Compression {
    pub partition: u32,
    pub level: CompressionLevel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum CompressionLevel {
    Row,
    Page,
    ColumnstoreArchive,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct XmlIndex {
    pub name: String,
    pub column: String,
    /// The primary index a secondary one is built on, and what for: `PATH`, `VALUE`, `PROPERTY`.
    pub secondary: Option<(String, String)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(default)]
pub struct Check {
    pub name: Option<String>,
    pub expression: String,
    pub not_for_replication: bool,
    pub disabled: bool,
    pub not_trusted: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(default)]
pub struct ForeignKey {
    pub name: Option<String>,
    pub columns: Vec<String>,
    pub to: Name,
    pub to_columns: Vec<String>,
    pub on_delete: Action,
    pub on_update: Action,
    pub not_for_replication: bool,
    pub disabled: bool,
    pub not_trusted: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Action {
    #[default]
    None,
    Cascade,
    SetNull,
    SetDefault,
}

impl Action {
    /// The number DacFx and `sys.foreign_keys` both use.
    pub(crate) fn code(self) -> u8 {
        self as u8
    }

    pub(crate) fn from_code(n: u8) -> Action {
        [Action::None, Action::Cascade, Action::SetNull, Action::SetDefault].get(n as usize).copied().unwrap_or_default()
    }
}

/// A view, a procedure, a function, or a trigger: its text says everything about it.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(default)]
pub struct Module {
    pub kind: ModuleKind,
    /// The schema is empty for a trigger on the database.
    pub name: Name,
    pub definition: String,
    pub ansi_nulls: bool,
    pub quoted_identifier: bool,
    /// What a trigger is on; `None` when that is the database.
    pub parent: Option<Name>,
    pub disabled: bool,
    /// The names of the columns of a view or an inline function, which the text need not say.
    pub columns: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ModuleKind {
    #[default]
    View,
    Procedure,
    ScalarFunction,
    InlineFunction,
    TableFunction,
    Trigger,
    DatabaseTrigger,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ViewIndex {
    pub view: Name,
    pub index: Index,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Synonym {
    pub name: Name,
    /// As written: `[server].[database].[schema].[name]`, with as many parts as it was given.
    pub target: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(default)]
pub struct User {
    pub name: String,
    pub sign_in: SignIn,
    pub login: Option<String>,
    /// Where it is not `dbo`.
    pub default_schema: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum SignIn {
    /// `WITHOUT LOGIN`, or for a certificate or a key.
    #[default]
    None,
    Login,
    /// A password in the database.
    Database,
    Windows,
    /// Microsoft Entra.
    External,
}

impl SignIn {
    /// The number DacFx and `sys.database_principals` both use.
    pub(crate) fn code(self) -> u8 {
        self as u8
    }

    pub(crate) fn from_code(n: u8) -> SignIn {
        [SignIn::None, SignIn::Login, SignIn::Database, SignIn::Windows, SignIn::External].get(n as usize).copied().unwrap_or_default()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Member {
    pub role: String,
    pub member: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(default)]
pub struct Permission {
    pub state: PermissionState,
    /// `VIEW DEFINITION`
    pub permission: String,
    pub on: Host,
    pub to: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum PermissionState {
    #[default]
    Grant,
    GrantWithGrantOption,
    Deny,
}

/// What a permission or an extended property is on: `Column` and `dbo`, `Orders`, `id`.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Host {
    pub kind: String,
    /// Empty for the database.
    pub path: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Property {
    pub on: Host,
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Other {
    /// DacFx's name for the kind: `SqlAssembly`.
    pub kind: String,
    pub name: String,
}

impl Schema {
    /// What a reader does last: leave out what only one of the two sources says, or says in its own
    /// way, and put every list whose order means nothing in the model's order.
    pub(crate) fn settle(&mut self) {
        for t in &mut self.tables {
            t.settle();
        }
        for t in &mut self.table_types {
            let memory = t.memory_optimized;
            t.primary_key.iter_mut().chain(&mut t.uniques).chain(&mut t.indexes).for_each(|i| i.settle(memory));
        }
        self.sort();
    }

    fn sort(&mut self) {
        self.filegroups.sort();
        self.partition_functions.sort_by(|a, b| a.name.cmp(&b.name));
        self.partition_schemes.sort_by(|a, b| a.name.cmp(&b.name));
        self.schemas.sort();
        self.alias_types.sort_by(|a, b| a.name.cmp(&b.name));
        self.table_types.sort_by(|a, b| a.name.cmp(&b.name));
        self.xml_schemas.sort();
        self.sequences.sort_by(|a, b| a.name.cmp(&b.name));
        self.tables.sort_by(|a, b| a.name.cmp(&b.name));
        self.modules.sort();
        self.view_indexes.sort_by(|a, b| (&a.view, &a.index.name).cmp(&(&b.view, &b.index.name)));
        self.synonyms.sort();
        self.roles.sort();
        self.users.sort();
        self.members.sort();
        self.permissions.sort();
        self.properties.sort();
        self.others.sort();
        let by_name = |v: &mut Vec<Index>| v.sort_by(|a, b| (&a.name, names(&a.columns)).cmp(&(&b.name, names(&b.columns))));
        for t in &mut self.tables {
            by_name(&mut t.uniques);
            by_name(&mut t.indexes);
            t.checks.sort();
            t.foreign_keys.sort();
            t.xml_indexes.sort();
        }
        for t in &mut self.table_types {
            by_name(&mut t.uniques);
            by_name(&mut t.indexes);
            t.checks.sort();
        }
    }

    pub fn table(&self, schema: &str, name: &str) -> Option<&Table> {
        self.tables.iter().find(|t| t.name.schema == schema && t.name.name == name)
    }

    /// Where `self` and `other` differ, one line each: `tables[[dbo].[t]].columns[id].nullable:
    /// true, false`.
    pub fn differences(&self, other: &Schema) -> Vec<String> {
        let value = |s: &Schema| serde_json::to_value(s).unwrap_or_default();
        let mut out = Vec::new();
        compare("", &value(self), &value(other), &mut out);
        out
    }
}

impl Table {
    /// The rows are where the clustered index is, and compressed as it is: a file names either the
    /// table's place, the index's, or both.
    pub(crate) fn settle(&mut self) {
        if let Some(i) = self.primary_key.iter_mut().chain(&mut self.uniques).chain(&mut self.indexes).find(|i| i.is_clustered()) {
            let place = self.place.take();
            if i.place.is_none() {
                i.place = place;
            }
            i.compression.append(&mut self.compression);
            i.compression.sort();
            i.compression.dedup();
        }
        let memory = self.memory.is_some();
        self.primary_key.iter_mut().chain(&mut self.uniques).chain(&mut self.indexes).for_each(|i| i.settle(memory));
    }
}

impl Index {
    /// It has the rows themselves.
    pub(crate) fn is_clustered(&self) -> bool {
        matches!(self.kind, IndexKind::Clustered | IndexKind::ClusteredColumnstore)
    }

    /// Row and page locks are of rowstore pages: elsewhere the setting means nothing.
    fn settle(&mut self, memory: bool) {
        if memory || matches!(self.kind, IndexKind::Columnstore | IndexKind::ClusteredColumnstore) {
            (self.no_row_locks, self.no_page_locks) = (false, false);
        }
    }
}

fn names(columns: &[IndexColumn]) -> Vec<&str> {
    columns.iter().map(|c| c.name.as_str()).collect()
}

/// What an item of a list goes by, so that one item missing does not make all after it differ.
fn key(v: &Value) -> Option<String> {
    let part = |k: &str| v.get(k).filter(|x| !x.is_null()).map(|x| match x {
        Value::String(s) => s.clone(),
        Value::Object(o) if o.contains_key("schema") => format!("[{}].[{}]", o["schema"].as_str().unwrap_or(""), o["name"].as_str().unwrap_or("")),
        x => x.to_string(),
    });
    let parts: Vec<String> = ["kind", "state", "permission", "on", "to", "role", "member", "view", "name"].iter().filter_map(|k| part(k)).collect();
    (!parts.is_empty()).then(|| parts.join(" "))
}

fn compare(path: &str, a: &Value, b: &Value, out: &mut Vec<String>) {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) if x.keys().eq(y.keys()) => {
            for (k, v) in x {
                compare(&if path.is_empty() { k.clone() } else { format!("{path}.{k}") }, v, &y[k], out);
            }
        }
        (Value::Array(x), Value::Array(y)) if x.iter().chain(y).all(|v| key(v).is_some()) => {
            let missing = out.len();
            let mut left: Vec<&Value> = y.iter().collect();
            for v in x {
                let k = key(v);
                match left.iter().position(|w| key(w) == k) {
                    Some(i) => compare(&format!("{path}[{}]", k.unwrap_or_default()), v, left.remove(i), out),
                    None => out.push(format!("{path}[{}]: only in the first", k.unwrap_or_default())),
                }
            }
            out.extend(left.into_iter().map(|w| format!("{path}[{}]: only in the second", key(w).unwrap_or_default())));
            if out.len() == missing && !x.iter().map(key).eq(y.iter().map(key)) {
                out.push(format!("{path}: in another order"));
            }
        }
        _ if a != b => out.push(format!("{path}: {a}, {b}")),
        _ => {}
    }
}
