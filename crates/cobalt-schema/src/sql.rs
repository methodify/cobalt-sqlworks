//! The T-SQL that makes each part of the model.

use crate::model::*;

pub(crate) fn q(name: &str) -> String {
    format!("[{}]", name.replace(']', "]]"))
}

pub(crate) fn text(s: &str) -> String {
    format!("N'{}'", s.replace('\'', "''"))
}

fn list(names: impl IntoIterator<Item = impl AsRef<str>>) -> String {
    names.into_iter().map(|n| q(n.as_ref())).collect::<Vec<_>>().join(", ")
}

pub(crate) fn data_type(t: &DataType) -> String {
    if let Some(s) = &t.schema {
        return format!("{}.{}", q(s), q(&t.name));
    }
    let of = match (t.length, t.precision, t.scale) {
        (Some(Length::Max), ..) => "(max)".to_string(),
        (Some(Length::Of(n)), ..) => format!("({n})"),
        (_, Some(p), Some(s)) => format!("({p}, {s})"),
        (_, Some(n), _) | (_, _, Some(n)) => format!("({n})"),
        _ => match &t.xml_schemas {
            Some(x) => format!("({}{x})", if t.xml_document { "DOCUMENT " } else { "" }),
            None => String::new(),
        },
    };
    format!("{}{of}", t.name)
}

fn constraint(name: &Option<String>) -> String {
    name.as_ref().map(|n| format!("CONSTRAINT {} ", q(n))).unwrap_or_default()
}

pub(crate) fn default(d: &DefaultConstraint) -> String {
    format!("{}DEFAULT ({})", constraint(&d.name), d.expression)
}

/// A column as `CREATE TABLE` and `ALTER TABLE … ADD` have it.
pub(crate) fn column(c: &Column) -> String {
    if let Some(k) = &c.computed {
        return format!("{} AS ({}){}{}", q(&c.name), k.expression, if k.persisted { " PERSISTED" } else { "" }, if k.not_null { " NOT NULL" } else { "" });
    }
    let mut s = format!("{} {}", q(&c.name), data_type(&c.data_type));
    if c.filestream {
        s += " FILESTREAM";
    }
    if let Some(x) = &c.collation {
        s += &format!(" COLLATE {x}");
    }
    if c.sparse {
        s += " SPARSE";
    }
    if let Some(m) = &c.masked {
        s += &format!(" MASKED WITH (FUNCTION = '{}')", m.replace('\'', "''"));
    }
    if let Some(i) = &c.identity {
        s += &format!(" IDENTITY({}, {}){}", i.seed, i.increment, if i.not_for_replication { " NOT FOR REPLICATION" } else { "" });
    }
    if let Some(g) = c.generated {
        s += if g == Generated::RowStart { " GENERATED ALWAYS AS ROW START" } else { " GENERATED ALWAYS AS ROW END" };
        if c.hidden {
            s += " HIDDEN";
        }
    }
    s += if c.nullable { " NULL" } else { " NOT NULL" };
    if c.row_guid {
        s += " ROWGUIDCOL";
    }
    if let Some(d) = &c.default {
        s += &format!(" {}", default(d));
    }
    s
}

fn place(p: &Place) -> String {
    match p {
        Place::Filegroup(g) => format!(" ON {}", q(g)),
        Place::Partitioned { scheme, column } => format!(" ON {}({})", q(scheme), q(column)),
    }
}

/// The filegroup every database has.
pub(crate) const PRIMARY: &str = "PRIMARY";

/// Where the rows of the table are: a clustered index has them.
pub(crate) fn home(t: &Table) -> Option<&Place> {
    let clustered = t.primary_key.iter().chain(&t.uniques).chain(&t.indexes).find(|i| i.is_clustered());
    clustered.map_or(t.place.as_ref(), |i| i.place.as_ref())
}

/// Where the rows of an indexed view are.
pub(crate) fn view_home<'a>(s: &'a Schema, view: &Name) -> Option<&'a Place> {
    s.view_indexes.iter().filter(|v| v.view == *view && v.index.is_clustered()).find_map(|v| v.index.place.as_ref())
}

/// `ON …` for an index. Without it the index goes where the table is, so `PRIMARY` has to be said
/// when the table is elsewhere.
fn index_place(i: &Index, home: Option<&Place>) -> String {
    match &i.place {
        Some(p) => place(p),
        None if home.is_some() => " ON [PRIMARY]".into(),
        None => String::new(),
    }
}

fn compression(all: &[Compression], partitioned: bool) -> Vec<String> {
    let mut out: Vec<(CompressionLevel, Vec<String>)> = Vec::new();
    for c in all {
        match out.iter_mut().find(|(l, _)| *l == c.level) {
            Some((_, p)) => p.push(c.partition.to_string()),
            None => out.push((c.level, vec![c.partition.to_string()])),
        }
    }
    let word = |l| match l {
        CompressionLevel::Row => "ROW",
        CompressionLevel::Page => "PAGE",
        CompressionLevel::ColumnstoreArchive => "COLUMNSTORE_ARCHIVE",
    };
    out.into_iter().map(|(l, p)| format!("DATA_COMPRESSION = {}{}", word(l), if partitioned { format!(" ON PARTITIONS ({})", p.join(", ")) } else { String::new() })).collect()
}

fn index_options(i: &Index) -> String {
    let mut o = Vec::new();
    if let IndexKind::Hash(n) = i.kind {
        o.push(format!("BUCKET_COUNT = {n}"));
    }
    if i.pad {
        o.push("PAD_INDEX = ON".into());
    }
    if let Some(n) = i.fill_factor {
        o.push(format!("FILLFACTOR = {n}"));
    }
    for (on, option) in [(i.ignore_duplicates, "IGNORE_DUP_KEY = ON"), (i.no_recompute, "STATISTICS_NORECOMPUTE = ON"), (i.no_row_locks, "ALLOW_ROW_LOCKS = OFF"), (i.no_page_locks, "ALLOW_PAGE_LOCKS = OFF")] {
        if on {
            o.push(option.into());
        }
    }
    o.extend(compression(&i.compression, matches!(i.place, Some(Place::Partitioned { .. }))));
    if o.is_empty() {
        String::new()
    } else {
        format!(" WITH ({})", o.join(", "))
    }
}

fn keys(i: &Index) -> String {
    i.columns.iter().map(|c| format!("{}{}", q(&c.name), if c.descending { " DESC" } else { "" })).collect::<Vec<_>>().join(", ")
}

fn clustered(i: &Index) -> &'static str {
    match i.kind {
        IndexKind::Clustered | IndexKind::ClusteredColumnstore => "CLUSTERED",
        IndexKind::Hash(_) => "NONCLUSTERED HASH",
        _ => "NONCLUSTERED",
    }
}

/// A primary key or a unique constraint, for `CREATE TABLE` and for `ALTER TABLE … ADD`.
pub(crate) fn key(i: &Index, primary: bool, home: Option<&Place>) -> String {
    format!("{}{} {} ({}){}{}", constraint(&i.name), if primary { "PRIMARY KEY" } else { "UNIQUE" }, clustered(i), keys(i), index_options(i), index_place(i, home))
}

pub(crate) fn check(c: &Check) -> String {
    format!("{}CHECK{} ({})", constraint(&c.name), if c.not_for_replication { " NOT FOR REPLICATION" } else { "" }, c.expression)
}

pub(crate) fn foreign_key(f: &ForeignKey) -> String {
    let action = |what: &str, a: Action| match a {
        Action::None => String::new(),
        Action::Cascade => format!(" ON {what} CASCADE"),
        Action::SetNull => format!(" ON {what} SET NULL"),
        Action::SetDefault => format!(" ON {what} SET DEFAULT"),
    };
    format!(
        "{}FOREIGN KEY ({}) REFERENCES {} ({}){}{}{}",
        constraint(&f.name),
        list(&f.columns),
        f.to,
        list(&f.to_columns),
        action("DELETE", f.on_delete),
        action("UPDATE", f.on_update),
        if f.not_for_replication { " NOT FOR REPLICATION" } else { "" }
    )
}

/// `CREATE INDEX`; one that is disabled takes a second statement.
pub(crate) fn index(on: &Name, i: &Index, home: Option<&Place>) -> String {
    let name = q(i.name.as_deref().unwrap_or_default());
    let filter = i.filter.as_ref().map(|f| format!(" WHERE ({f})")).unwrap_or_default();
    let end = format!("{filter}{}{};", index_options(i), index_place(i, home));
    match i.kind {
        IndexKind::ClusteredColumnstore => format!("CREATE CLUSTERED COLUMNSTORE INDEX {name} ON {on}{end}"),
        IndexKind::Columnstore => format!("CREATE NONCLUSTERED COLUMNSTORE INDEX {name} ON {on} ({}){end}", keys(i)),
        _ => {
            let include = if i.included.is_empty() { String::new() } else { format!(" INCLUDE ({})", list(&i.included)) };
            format!("CREATE {}{} INDEX {name} ON {on} ({}){include}{end}", if i.unique { "UNIQUE " } else { "" }, clustered(i), keys(i))
        }
    }
}

/// An index declared with its table: the only way for a memory-optimized one, and for a type.
fn inline_index(i: &Index) -> String {
    format!("INDEX {} {}{} ({}){}", q(i.name.as_deref().unwrap_or_default()), if i.unique { "UNIQUE " } else { "" }, clustered(i), keys(i), index_options(i))
}

pub(crate) fn xml_index(on: &Name, x: &XmlIndex) -> String {
    match &x.secondary {
        None => format!("CREATE PRIMARY XML INDEX {} ON {on} ({});", q(&x.name), q(&x.column)),
        Some((primary, usage)) => format!("CREATE XML INDEX {} ON {on} ({}) USING XML INDEX {} FOR {usage};", q(&x.name), q(&x.column), q(primary)),
    }
}

fn large(c: &Column) -> bool {
    c.computed.is_none() && c.data_type.is_large()
}

/// The table with its keys and checks; its indexes and foreign keys come after.
pub(crate) fn table(t: &Table) -> String {
    let home = home(t);
    let mut lines: Vec<String> = t.columns.iter().map(column).collect();
    let period = |g| t.columns.iter().find(|c| c.generated == Some(g)).map(|c| q(&c.name));
    if let Some((from, to)) = period(Generated::RowStart).zip(period(Generated::RowEnd)) {
        lines.push(format!("PERIOD FOR SYSTEM_TIME ({from}, {to})"));
    }
    lines.extend(t.primary_key.iter().map(|k| key(k, true, home)));
    lines.extend(t.uniques.iter().map(|k| key(k, false, home)));
    lines.extend(t.checks.iter().map(check));
    let mut with = Vec::new();
    if let Some(d) = t.memory {
        lines.extend(t.indexes.iter().map(inline_index));
        with.push("MEMORY_OPTIMIZED = ON".to_string());
        with.push(format!("DURABILITY = {}", if d == Durability::SchemaOnly { "SCHEMA_ONLY" } else { "SCHEMA_AND_DATA" }));
    }
    with.extend(compression(&t.compression, matches!(t.place, Some(Place::Partitioned { .. }))));
    if let Some(h) = &t.history {
        with.push(format!("SYSTEM_VERSIONING = ON (HISTORY_TABLE = {h})"));
    }
    let mut s = format!("CREATE TABLE {} (\n    {}\n)", t.name, lines.join(",\n    "));
    // a clustered key says where the rows are itself; for an index still to come, the table does
    if !t.primary_key.iter().chain(&t.uniques).any(|i| i.kind == IndexKind::Clustered) {
        s += &home.map(place).unwrap_or_default();
    }
    match (&t.text_filegroup, home) {
        _ if t.memory.is_some() => {}
        (Some(g), _) => s += &format!(" TEXTIMAGE_ON {}", q(g)),
        (None, Some(Place::Filegroup(_))) if t.columns.iter().any(large) => s += " TEXTIMAGE_ON [PRIMARY]",
        _ => {}
    }
    if !with.is_empty() {
        s += &format!("\nWITH ({})", with.join(", "));
    }
    s + ";"
}

pub(crate) fn table_type(t: &TableType) -> String {
    let mut lines: Vec<String> = t.columns.iter().map(column).collect();
    lines.extend(t.primary_key.iter().map(|k| key(k, true, None)));
    lines.extend(t.uniques.iter().map(|k| key(k, false, None)));
    lines.extend(t.checks.iter().map(check));
    lines.extend(t.indexes.iter().map(inline_index));
    format!("CREATE TYPE {} AS TABLE (\n    {}\n){};", t.name, lines.join(",\n    "), if t.memory_optimized { "\nWITH (MEMORY_OPTIMIZED = ON)" } else { "" })
}

pub(crate) fn alias_type(t: &AliasType) -> String {
    format!("CREATE TYPE {} FROM {}{};", t.name, data_type(&t.base), if t.nullable { " NULL" } else { " NOT NULL" })
}

pub(crate) fn sequence(s: &Sequence) -> String {
    let limit = |word: &str, v: &Option<String>| v.as_ref().map(|v| format!(" {word} {v}")).unwrap_or_default();
    let cache = match s.cache {
        Cache::Default => String::new(),
        Cache::None => " NO CACHE".into(),
        Cache::Of(n) => format!(" CACHE {n}"),
    };
    format!(
        "CREATE SEQUENCE {} AS {} START WITH {} INCREMENT BY {}{}{}{}{cache};",
        s.name,
        data_type(&s.data_type),
        s.start,
        s.increment,
        limit("MINVALUE", &s.min),
        limit("MAXVALUE", &s.max),
        if s.cycle { " CYCLE" } else { "" }
    )
}

pub(crate) fn alter_sequence(s: &Sequence) -> String {
    let limit = |word: &str, v: &Option<String>| v.as_ref().map_or(format!("NO {word}"), |v| format!("{word} {v}"));
    let cache = match s.cache {
        Cache::Default => "CACHE".into(),
        Cache::None => "NO CACHE".into(),
        Cache::Of(n) => format!("CACHE {n}"),
    };
    format!("ALTER SEQUENCE {} INCREMENT BY {} {} {} {} {cache};", s.name, s.increment, limit("MINVALUE", &s.min), limit("MAXVALUE", &s.max), if s.cycle { "CYCLE" } else { "NO CYCLE" })
}

pub(crate) fn partition_function(f: &PartitionFunction) -> String {
    let t = f.parameter.name.as_str();
    let values: Vec<String> = f
        .boundaries
        .iter()
        .map(|b| match t {
            "date" | "datetime" | "smalldatetime" | "datetime2" => format!("'{}'", sortable(b, t == "date")),
            "char" | "varchar" | "nchar" | "nvarchar" => text(b),
            "time" | "datetimeoffset" | "uniqueidentifier" => format!("'{}'", b.replace('\'', "''")),
            _ => b.clone(),
        })
        .collect();
    format!("CREATE PARTITION FUNCTION {} ({}) AS RANGE {} FOR VALUES ({});", q(&f.name), data_type(&f.parameter), if f.right { "RIGHT" } else { "LEFT" }, values.join(", "))
}

/// `01/31/2024 06:30:00`, which some languages read as the first of the month 31, as
/// `2024-01-31T06:30:00`.
fn sortable(s: &str, date_only: bool) -> String {
    let b = s.as_bytes();
    if !(s.is_ascii() && b.len() >= 10 && b[2] == b'/' && b[5] == b'/') {
        return s.replace('\'', "''");
    }
    let date = format!("{}-{}-{}", &s[6..10], &s[..2], &s[3..5]);
    match s[10..].trim() {
        "" => date,
        _ if date_only => date,
        time => format!("{date}T{time}"),
    }
}

pub(crate) fn partition_scheme(p: &PartitionScheme) -> String {
    format!("CREATE PARTITION SCHEME {} AS PARTITION {} TO ({});", q(&p.name), q(&p.function), list(&p.filegroups))
}

/// Filegroups are created with a file, or nothing could go in them. The file goes where the server
/// puts new ones.
pub(crate) fn filegroup(g: &Filegroup) -> String {
    let (contains, extension) = if g.memory_optimized { (" CONTAINS MEMORY_OPTIMIZED_DATA", "") } else { ("", " + N'.ndf'") };
    format!(
        "ALTER DATABASE CURRENT ADD FILEGROUP {}{contains};\nDECLARE @name sysname = LEFT(DB_NAME() + N'_' + {}, 120);\nDECLARE @sql nvarchar(max) = N'ALTER DATABASE CURRENT ADD FILE (NAME = ' + QUOTENAME(@name, '''') + N', FILENAME = N''' + \
         REPLACE(CAST(SERVERPROPERTY('InstanceDefaultDataPath') AS nvarchar(400)) + @name{extension}, N'''', N'''''') + N''') TO FILEGROUP ' + QUOTENAME({});\nEXEC (@sql);",
        q(&g.name),
        text(&g.name),
        text(&g.name)
    )
}

/// `None` for a user with a password in the database: a package does not have it.
pub(crate) fn user(u: &User) -> Option<String> {
    let schema = u.default_schema.as_ref().map(|s| format!("DEFAULT_SCHEMA = {}", q(s)));
    let with = schema.as_ref().map(|s| format!(" WITH {s}")).unwrap_or_default();
    let how = match (u.sign_in, &u.login) {
        (SignIn::None, _) => format!(" WITHOUT LOGIN{with}"),
        (SignIn::Login | SignIn::Windows, Some(l)) => format!(" FOR LOGIN {}{with}", q(l)),
        (SignIn::Login | SignIn::Windows, None) => with,
        (SignIn::External, _) => format!(" FROM EXTERNAL PROVIDER{with}"),
        (SignIn::Database, _) => return None,
    };
    Some(format!("CREATE USER {}{how};", q(&u.name)))
}

/// ` ON SCHEMA::[s]`, or nothing for the database. `None` for what permissions cannot be on.
fn securable(on: &Host, s: &Schema) -> Option<String> {
    let p = &on.path;
    Some(match (on.kind.as_str(), p.as_slice()) {
        ("Database", _) => String::new(),
        ("Object", [a, b]) => format!(" ON OBJECT::{}.{}", q(a), q(b)),
        ("Object", [a, b, c]) => format!(" ON OBJECT::{}.{} ({})", q(a), q(b), q(c)),
        ("Schema", [a]) => format!(" ON SCHEMA::{}", q(a)),
        ("Type", [a, b]) => format!(" ON TYPE::{}.{}", q(a), q(b)),
        ("XmlSchemaCollection", [a, b]) => format!(" ON XML SCHEMA COLLECTION::{}.{}", q(a), q(b)),
        ("Principal", [a]) => format!(" ON {}::{}", if s.roles.iter().any(|r| r.name == *a) { "ROLE" } else { "USER" }, q(a)),
        _ => return None,
    })
}

pub(crate) fn grant(p: &Permission, s: &Schema) -> Option<String> {
    let on = securable(&p.on, s)?;
    Some(match p.state {
        PermissionState::Deny => format!("DENY {}{on} TO {} CASCADE;", p.permission, q(&p.to)),
        PermissionState::Grant => format!("GRANT {}{on} TO {};", p.permission, q(&p.to)),
        PermissionState::GrantWithGrantOption => format!("GRANT {}{on} TO {} WITH GRANT OPTION;", p.permission, q(&p.to)),
    })
}

pub(crate) fn revoke(p: &Permission, s: &Schema) -> Option<String> {
    Some(format!("REVOKE {}{} FROM {} CASCADE;", p.permission, securable(&p.on, s)?, q(&p.to)))
}

/// The arguments that say what an extended property is on. `None` when it cannot be said.
pub(crate) fn property_host(on: &Host, s: &Schema) -> Option<String> {
    let is_view = |a: &str, b: &str| s.modules.iter().any(|m| m.kind == ModuleKind::View && m.name.schema == a && m.name.name == b);
    let table = |a: &str, b: &str| if is_view(a, b) { "VIEW" } else { "TABLE" };
    let mut levels: Vec<(&str, &str)> = Vec::new();
    match (on.kind.as_str(), on.path.iter().map(|p| p.as_str()).collect::<Vec<_>>().as_slice()) {
        ("Database", _) => {}
        ("Schema", [a]) => levels.push(("SCHEMA", a)),
        ("Principal", [a]) => levels.push((if s.roles.iter().any(|r| r.name == *a) { "ROLE" } else { "USER" }, a)),
        ("Filegroup", [a]) => levels.push(("FILEGROUP", a)),
        ("PartitionScheme", [a]) => levels.push(("PARTITION SCHEME", a)),
        ("PartitionFunction", [a]) => levels.push(("PARTITION FUNCTION", a)),
        ("Constraint", [a, name]) => {
            let named = |n: &Option<String>| n.as_deref() == Some(name);
            let t = s.tables.iter().find(|t| {
                t.name.schema == *a
                    && (t.primary_key.iter().chain(&t.uniques).any(|k| named(&k.name)) || t.checks.iter().any(|k| named(&k.name)) || t.foreign_keys.iter().any(|k| named(&k.name)) || t.columns.iter().any(|c| c.default.as_ref().is_some_and(|d| named(&d.name))))
            })?;
            levels.extend([("SCHEMA", *a), ("TABLE", t.name.name.as_str()), ("CONSTRAINT", *name)]);
        }
        ("Trigger", [a, name]) => {
            let parent = s.modules.iter().find(|m| m.kind == ModuleKind::Trigger && m.name.schema == *a && m.name.name == *name)?.parent.as_ref()?;
            levels.extend([("SCHEMA", parent.schema.as_str()), (table(&parent.schema, &parent.name), parent.name.as_str()), ("TRIGGER", *name)]);
        }
        ("Column", [a, b, c]) => levels.extend([("SCHEMA", *a), (table(a, b), *b), ("COLUMN", *c)]),
        ("Index", [a, b, c]) => levels.extend([("SCHEMA", *a), (table(a, b), *b), ("INDEX", *c)]),
        ("TableTypeColumn", [a, b, c]) => levels.extend([("SCHEMA", *a), ("TYPE", *b), ("COLUMN", *c)]),
        ("Parameter", [a, b, c]) => {
            let m = s.modules.iter().find(|m| m.name.schema == *a && m.name.name == *b)?;
            levels.extend([("SCHEMA", *a), (if m.kind == ModuleKind::Procedure { "PROCEDURE" } else { "FUNCTION" }, *b), ("PARAMETER", *c)]);
        }
        (kind, [a, b]) => {
            let level = match kind {
                "Table" => "TABLE",
                "View" => "VIEW",
                "Procedure" => "PROCEDURE",
                "Function" => "FUNCTION",
                "Synonym" => "SYNONYM",
                "Sequence" => "SEQUENCE",
                "Type" => "TYPE",
                "XmlSchemaCollection" => "XML SCHEMA COLLECTION",
                _ => return None,
            };
            levels.extend([("SCHEMA", *a), (level, *b)]);
        }
        _ => return None,
    }
    Some(levels.iter().map(|(t, n)| format!(", {}, {}", text(t), text(n))).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boundaries_do_not_depend_on_the_language() {
        assert_eq!(sortable("01/31/2024 06:30:00", false), "2024-01-31T06:30:00");
        assert_eq!(sortable("01/31/2024 00:00:00", true), "2024-01-31");
        assert_eq!(sortable("2024-01-31", false), "2024-01-31");
    }

    #[test]
    fn types() {
        assert_eq!(data_type(&DataType::built_in("nvarchar", Some(Length::Max), None, None)), "nvarchar(max)");
        assert_eq!(data_type(&DataType::built_in("decimal", None, Some(9), Some(2))), "decimal(9, 2)");
        assert_eq!(data_type(&DataType::built_in("datetime2", None, None, Some(0))), "datetime2(0)");
        assert_eq!(data_type(&DataType { schema: Some("s".into()), name: "a]b".into(), ..Default::default() }), "[s].[a]]b]");
        assert_eq!(data_type(&DataType { xml_schemas: Some(Name::new("s", "x")), xml_document: true, ..DataType::built_in("xml", None, None, None) }), "xml(DOCUMENT [s].[x])");
    }
}
