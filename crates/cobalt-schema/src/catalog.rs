//! Reads the catalog views of a live database: SQL Server 2016 or later, Azure SQL Database, and
//! SQL database in Fabric.
//!
//! [`queries`] gives the queries, to run in the database itself. Each one's rows are one JSON array
//! (`FOR JSON PATH`), which the server sends in pieces: join them, and hand all of them to
//! [`build`].

use crate::text::{expression, lines, script};
use crate::{model::*, Error, Reading, Result};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap};

/// The oldest version with `FOR JSON` and the columns the queries read (SQL Server 2016).
pub const OLDEST_VERSION: u32 = 13;

/// Tables, and the hidden tables behind table types.
const OWNERS: &str = "(SELECT object_id FROM sys.tables WHERE is_ms_shipped = 0 UNION ALL SELECT type_table_object_id FROM sys.table_types WHERE is_user_defined = 1)";
/// Objects that belong to the user: what `is_ms_shipped` says, less the diagram support objects.
const OURS: &str = "o.is_ms_shipped = 0 AND NOT EXISTS (SELECT 1 FROM sys.extended_properties d WHERE d.class = 1 AND d.major_id = o.object_id AND d.minor_id = 0 AND d.name = N'microsoft_database_tools_support')";

/// Every query, by the name [`build`] knows its rows by.
pub fn queries() -> Vec<(&'static str, String)> {
    let q = |name: &'static str, sql: String| (name, format!("{sql} FOR JSON PATH"));
    vec![
        q(
            "database",
            "SELECT collation_name AS collation, compatibility_level AS compatibility, CAST(CASE WHEN snapshot_isolation_state IN (1, 3) THEN 1 ELSE 0 END AS bit) AS snapshot, \
             is_read_committed_snapshot_on AS rcsi, is_memory_optimized_elevate_to_snapshot_on AS elevate, is_auto_update_stats_async_on AS stats_async \
             FROM sys.databases WHERE database_id = DB_ID()"
                .into(),
        ),
        q("filegroups", "SELECT name, type FROM sys.filegroups WHERE name <> N'PRIMARY'".into()),
        q(
            "partition_functions",
            "SELECT f.function_id AS id, f.name, f.boundary_value_on_right AS [right], t.name AS type, p.max_length AS length, p.precision, p.scale \
             FROM sys.partition_functions f JOIN sys.partition_parameters p ON p.function_id = f.function_id AND p.parameter_id = 1 JOIN sys.types t ON t.user_type_id = p.system_type_id"
                .into(),
        ),
        q(
            "boundaries",
            // as DacFx writes them: dates by style 101, with the time
            "SELECT v.function_id AS id, CASE WHEN SQL_VARIANT_PROPERTY(v.value, 'BaseType') IN ('date', 'datetime', 'smalldatetime', 'datetime2') \
             THEN CONVERT(nvarchar(10), CAST(v.value AS datetime2), 101) + N' ' + CONVERT(nvarchar(16), CAST(CAST(v.value AS datetime2) AS time(0)), 108) ELSE CAST(v.value AS nvarchar(4000)) END AS value \
             FROM sys.partition_range_values v WHERE v.parameter_id = 1 ORDER BY v.function_id, v.boundary_id"
                .into(),
        ),
        q(
            "partition_schemes",
            "SELECT s.name, f.name AS [function], g.name AS filegroup FROM sys.partition_schemes s JOIN sys.partition_functions f ON f.function_id = s.function_id \
             JOIN sys.destination_data_spaces d ON d.partition_scheme_id = s.data_space_id JOIN sys.filegroups g ON g.data_space_id = d.data_space_id \
             ORDER BY s.name, d.destination_id"
                .into(),
        ),
        q(
            "schemas",
            "SELECT s.name, p.name AS owner FROM sys.schemas s JOIN sys.database_principals p ON p.principal_id = s.principal_id \
             WHERE s.schema_id > 4 AND s.schema_id < 16384"
                .into(),
        ),
        q(
            "alias_types",
            "SELECT s.name AS [schema], t.name, b.name AS type, t.max_length AS length, t.precision, t.scale, t.is_nullable AS nullable \
             FROM sys.types t JOIN sys.schemas s ON s.schema_id = t.schema_id JOIN sys.types b ON b.user_type_id = t.system_type_id \
             WHERE t.is_user_defined = 1 AND t.is_table_type = 0 AND t.is_assembly_type = 0"
                .into(),
        ),
        q(
            "table_types",
            "SELECT t.type_table_object_id AS id, s.name AS [schema], t.name, t.is_memory_optimized AS memory FROM sys.table_types t JOIN sys.schemas s ON s.schema_id = t.schema_id WHERE t.is_user_defined = 1".into(),
        ),
        q(
            "tables",
            format!(
                "SELECT o.object_id AS id, s.name AS [schema], o.name, o.uses_ansi_nulls AS ansi_nulls, o.is_memory_optimized AS memory, o.durability, hs.name AS history_schema, h.name AS history_table, \
                 lob.name AS lob, d.name AS place, d.type AS place_type, pc.name AS place_column \
                 FROM sys.tables o JOIN sys.schemas s ON s.schema_id = o.schema_id LEFT JOIN sys.tables h ON h.object_id = o.history_table_id LEFT JOIN sys.schemas hs ON hs.schema_id = h.schema_id \
                 LEFT JOIN sys.filegroups lob ON lob.data_space_id = o.lob_data_space_id AND o.lob_data_space_id > 0 \
                 LEFT JOIN sys.indexes i ON i.object_id = o.object_id AND i.index_id = 0 LEFT JOIN sys.data_spaces d ON d.data_space_id = i.data_space_id \
                 LEFT JOIN sys.index_columns ic ON ic.object_id = o.object_id AND ic.index_id = 0 AND ic.partition_ordinal = 1 LEFT JOIN sys.columns pc ON pc.object_id = o.object_id AND pc.column_id = ic.column_id \
                 WHERE {OURS}"
            ),
        ),
        q(
            "columns",
            format!(
                "SELECT c.object_id AS id, c.name, ts.name AS type_schema, t.name AS type, t.is_user_defined AS own_type, c.max_length AS length, c.precision, c.scale, c.is_nullable AS nullable, c.collation_name AS collation, \
                 c.is_rowguidcol AS row_guid, c.is_sparse AS sparse, c.is_filestream AS filestream, c.is_hidden AS hidden, c.generated_always_type AS generated, c.is_masked AS masked, m.masking_function AS mask, \
                 cc.definition AS computed, cc.is_persisted AS persisted, CAST(i.seed_value AS nvarchar(40)) AS seed, CAST(i.increment_value AS nvarchar(40)) AS increment, i.is_not_for_replication AS nfr, \
                 xs.name AS xml_schema, x.name AS xml_name, c.is_xml_document AS xml_document \
                 FROM sys.columns c JOIN sys.types t ON t.user_type_id = c.user_type_id JOIN sys.schemas ts ON ts.schema_id = t.schema_id \
                 LEFT JOIN sys.computed_columns cc ON cc.object_id = c.object_id AND cc.column_id = c.column_id LEFT JOIN sys.identity_columns i ON i.object_id = c.object_id AND i.column_id = c.column_id \
                 LEFT JOIN sys.masked_columns m ON m.object_id = c.object_id AND m.column_id = c.column_id AND m.is_masked = 1 \
                 LEFT JOIN sys.xml_schema_collections x ON x.xml_collection_id = c.xml_collection_id AND c.xml_collection_id > 1 LEFT JOIN sys.schemas xs ON xs.schema_id = x.schema_id \
                 WHERE c.object_id IN {OWNERS} ORDER BY c.object_id, c.column_id"
            ),
        ),
        q(
            "defaults",
            format!("SELECT d.parent_object_id AS id, c.name AS [column], d.name, d.is_system_named AS unnamed, d.definition FROM sys.default_constraints d JOIN sys.columns c ON c.object_id = d.parent_object_id AND c.column_id = d.parent_column_id WHERE d.parent_object_id IN {OWNERS}"),
        ),
        q(
            "checks",
            format!("SELECT parent_object_id AS id, name, is_system_named AS unnamed, definition, is_not_for_replication AS nfr, is_disabled AS disabled, is_not_trusted AS untrusted FROM sys.check_constraints WHERE parent_object_id IN {OWNERS}"),
        ),
        q(
            "foreign_keys",
            "SELECT f.object_id AS id, f.parent_object_id AS [table], f.name, f.is_system_named AS unnamed, s.name AS to_schema, r.name AS to_table, f.delete_referential_action AS on_delete, f.update_referential_action AS on_update, \
             f.is_not_for_replication AS nfr, f.is_disabled AS disabled, f.is_not_trusted AS untrusted \
             FROM sys.foreign_keys f JOIN sys.objects r ON r.object_id = f.referenced_object_id JOIN sys.schemas s ON s.schema_id = r.schema_id WHERE f.is_ms_shipped = 0"
                .into(),
        ),
        q(
            "foreign_key_columns",
            "SELECT k.constraint_object_id AS id, a.name AS [column], b.name AS to_column FROM sys.foreign_key_columns k JOIN sys.columns a ON a.object_id = k.parent_object_id AND a.column_id = k.parent_column_id \
             JOIN sys.columns b ON b.object_id = k.referenced_object_id AND b.column_id = k.referenced_column_id ORDER BY k.constraint_object_id, k.constraint_column_id"
                .into(),
        ),
        q(
            "indexes",
            format!(
                "SELECT i.object_id AS id, i.index_id, vs.name AS view_schema, v.name AS view_name, i.name, i.type, i.is_primary_key AS pk, i.is_unique_constraint AS uq, i.is_unique AS [unique], k.is_system_named AS unnamed, \
                 i.filter_definition AS filter, d.name AS place, d.type AS place_type, i.fill_factor, i.is_padded AS pad, i.ignore_dup_key AS ignore_dup, st.no_recompute, i.allow_row_locks AS row_locks, i.allow_page_locks AS page_locks, \
                 i.is_disabled AS disabled, h.bucket_count AS buckets, x.secondary_type_desc AS xml_kind, xp.name AS xml_primary \
                 FROM sys.indexes i LEFT JOIN sys.views v ON v.object_id = i.object_id LEFT JOIN sys.schemas vs ON vs.schema_id = v.schema_id \
                 LEFT JOIN sys.key_constraints k ON k.parent_object_id = i.object_id AND k.unique_index_id = i.index_id AND (i.is_primary_key = 1 OR i.is_unique_constraint = 1) \
                 LEFT JOIN sys.data_spaces d ON d.data_space_id = i.data_space_id LEFT JOIN sys.stats st ON st.object_id = i.object_id AND st.stats_id = i.index_id \
                 LEFT JOIN sys.hash_indexes h ON h.object_id = i.object_id AND h.index_id = i.index_id LEFT JOIN sys.xml_indexes x ON x.object_id = i.object_id AND x.index_id = i.index_id \
                 LEFT JOIN sys.indexes xp ON xp.object_id = x.object_id AND xp.index_id = x.using_xml_index_id \
                 WHERE i.index_id > 0 AND i.is_hypothetical = 0 AND (i.object_id IN {OWNERS} OR v.is_ms_shipped = 0)"
            ),
        ),
        q(
            "index_columns",
            "SELECT ic.object_id AS id, ic.index_id, c.name, ic.key_ordinal AS [key], ic.is_descending_key AS descending, ic.is_included_column AS included, ic.partition_ordinal AS partition_key \
             FROM sys.index_columns ic JOIN sys.columns c ON c.object_id = ic.object_id AND c.column_id = ic.column_id JOIN sys.objects o ON o.object_id = ic.object_id WHERE o.type IN ('U', 'V', 'TT') AND ic.index_id > 0 \
             ORDER BY ic.object_id, ic.index_id, ic.is_included_column, ic.key_ordinal, ic.index_column_id"
                .into(),
        ),
        q(
            "compression",
            format!("SELECT object_id AS id, index_id, partition_number AS partition, data_compression AS level FROM sys.partitions WHERE data_compression IN (1, 2, 4) AND (object_id IN {OWNERS} OR object_id IN (SELECT object_id FROM sys.views WHERE is_ms_shipped = 0))"),
        ),
        q(
            "sequences",
            "SELECT s.name AS [schema], o.name, t.name AS type, o.precision, o.scale, CAST(o.start_value AS nvarchar(40)) AS start, CAST(o.increment AS nvarchar(40)) AS increment, CAST(o.minimum_value AS nvarchar(40)) AS min, \
             CAST(o.maximum_value AS nvarchar(40)) AS max, o.is_cycling AS cycle, o.is_cached AS cached, o.cache_size FROM sys.sequences o JOIN sys.schemas s ON s.schema_id = o.schema_id JOIN sys.types t ON t.user_type_id = o.system_type_id WHERE o.is_ms_shipped = 0"
                .into(),
        ),
        q("synonyms", "SELECT s.name AS [schema], o.name, o.base_object_name AS target FROM sys.synonyms o JOIN sys.schemas s ON s.schema_id = o.schema_id WHERE o.is_ms_shipped = 0".into()),
        q(
            "xml_schemas",
            "SELECT s.name AS [schema], x.name, CAST(XML_SCHEMA_NAMESPACE(s.name, x.name) AS nvarchar(max)) AS xsd FROM sys.xml_schema_collections x JOIN sys.schemas s ON s.schema_id = x.schema_id WHERE x.xml_collection_id > 1 AND s.name <> N'sys'".into(),
        ),
        q(
            "modules",
            format!(
                "SELECT RTRIM(o.type) AS type, s.name AS [schema], o.name, m.definition, m.uses_ansi_nulls AS ansi_nulls, m.uses_quoted_identifier AS quoted, ps.name AS parent_schema, p.name AS parent, t.is_disabled AS disabled \
                 FROM sys.sql_modules m JOIN sys.objects o ON o.object_id = m.object_id JOIN sys.schemas s ON s.schema_id = o.schema_id LEFT JOIN sys.triggers t ON t.object_id = o.object_id \
                 LEFT JOIN sys.objects p ON p.object_id = o.parent_object_id AND o.type = 'TR' LEFT JOIN sys.schemas ps ON ps.schema_id = p.schema_id WHERE o.type IN ('V', 'P', 'FN', 'IF', 'TF', 'TR') AND {OURS} \
                 UNION ALL SELECT 'DT', N'', t.name, m.definition, m.uses_ansi_nulls, m.uses_quoted_identifier, NULL, NULL, t.is_disabled FROM sys.triggers t JOIN sys.sql_modules m ON m.object_id = t.object_id WHERE t.parent_class = 0 AND t.is_ms_shipped = 0"
            ),
        ),
        q(
            "module_columns",
            format!("SELECT s.name AS [schema], o.name AS module, c.name FROM sys.columns c JOIN sys.objects o ON o.object_id = c.object_id JOIN sys.schemas s ON s.schema_id = o.schema_id WHERE o.type IN ('V', 'IF') AND {OURS} ORDER BY c.object_id, c.column_id"),
        ),
        q(
            "principals",
            "SELECT p.name, p.type, o.name AS owner, p.authentication_type AS sign_in, p.default_schema_name AS default_schema, CASE WHEN p.authentication_type IN (1, 3) THEN SUSER_SNAME(p.sid) END AS login \
             FROM sys.database_principals p LEFT JOIN sys.database_principals o ON o.principal_id = p.owning_principal_id WHERE p.principal_id > 4 AND p.is_fixed_role = 0"
                .into(),
        ),
        q(
            "members",
            "SELECT r.name AS role, m.name AS member FROM sys.database_role_members x JOIN sys.database_principals r ON r.principal_id = x.role_principal_id JOIN sys.database_principals m ON m.principal_id = x.member_principal_id WHERE m.name <> N'dbo'".into(),
        ),
        q(
            "permissions",
            // the server grants the owner CONNECT by itself
            "SELECT p.state, p.permission_name AS permission, p.class_desc AS class, COALESCE(os.name COLLATE DATABASE_DEFAULT, sc.name COLLATE DATABASE_DEFAULT, ts.name COLLATE DATABASE_DEFAULT, rp.name COLLATE DATABASE_DEFAULT, xs.name COLLATE DATABASE_DEFAULT) AS a, COALESCE(o.name COLLATE DATABASE_DEFAULT, t.name COLLATE DATABASE_DEFAULT, x.name COLLATE DATABASE_DEFAULT) AS b, c.name AS c, g.name AS [to] \
             FROM sys.database_permissions p JOIN sys.database_principals g ON g.principal_id = p.grantee_principal_id \
             LEFT JOIN sys.objects o ON p.class = 1 AND o.object_id = p.major_id LEFT JOIN sys.schemas os ON os.schema_id = o.schema_id LEFT JOIN sys.columns c ON p.class = 1 AND p.minor_id > 0 AND c.object_id = p.major_id AND c.column_id = p.minor_id \
             LEFT JOIN sys.schemas sc ON p.class = 3 AND sc.schema_id = p.major_id LEFT JOIN sys.types t ON p.class = 6 AND t.user_type_id = p.major_id LEFT JOIN sys.schemas ts ON ts.schema_id = t.schema_id \
             LEFT JOIN sys.database_principals rp ON p.class = 4 AND rp.principal_id = p.major_id LEFT JOIN sys.xml_schema_collections x ON p.class = 10 AND x.xml_collection_id = p.major_id LEFT JOIN sys.schemas xs ON xs.schema_id = x.schema_id \
             WHERE p.major_id >= 0 AND NOT (p.type = 'CO' AND g.name = N'dbo') AND (o.object_id IS NULL OR o.is_ms_shipped = 0)"
                .into(),
        ),
        q(
            "properties",
            "SELECT p.class, RTRIM(COALESCE(o.type, fg.type)) AS type, p.name, CAST(p.value AS nvarchar(max)) AS value, \
             COALESCE(os.name COLLATE DATABASE_DEFAULT, sc.name COLLATE DATABASE_DEFAULT, ts.name COLLATE DATABASE_DEFAULT, xs.name COLLATE DATABASE_DEFAULT, tts.name COLLATE DATABASE_DEFAULT, pr.name COLLATE DATABASE_DEFAULT, fg.name COLLATE DATABASE_DEFAULT, pf.name COLLATE DATABASE_DEFAULT, df.name COLLATE DATABASE_DEFAULT) AS a, COALESCE(o.name COLLATE DATABASE_DEFAULT, t.name COLLATE DATABASE_DEFAULT, x.name COLLATE DATABASE_DEFAULT, tt.name COLLATE DATABASE_DEFAULT) AS b, COALESCE(c.name COLLATE DATABASE_DEFAULT, i.name COLLATE DATABASE_DEFAULT, a.name COLLATE DATABASE_DEFAULT, tc.name COLLATE DATABASE_DEFAULT) AS c \
             FROM sys.extended_properties p LEFT JOIN sys.objects o ON p.class IN (1, 2, 7) AND o.object_id = p.major_id LEFT JOIN sys.schemas os ON os.schema_id = o.schema_id \
             LEFT JOIN sys.columns c ON p.class = 1 AND p.minor_id > 0 AND c.object_id = p.major_id AND c.column_id = p.minor_id LEFT JOIN sys.parameters a ON p.class = 2 AND a.object_id = p.major_id AND a.parameter_id = p.minor_id \
             LEFT JOIN sys.indexes i ON p.class = 7 AND i.object_id = p.major_id AND i.index_id = p.minor_id LEFT JOIN sys.schemas sc ON p.class = 3 AND sc.schema_id = p.major_id \
             LEFT JOIN sys.database_principals pr ON p.class = 4 AND pr.principal_id = p.major_id LEFT JOIN sys.types t ON p.class = 6 AND t.user_type_id = p.major_id LEFT JOIN sys.schemas ts ON ts.schema_id = t.schema_id \
             LEFT JOIN sys.table_types tt ON p.class = 8 AND tt.user_type_id = p.major_id LEFT JOIN sys.schemas tts ON tts.schema_id = tt.schema_id LEFT JOIN sys.columns tc ON tc.object_id = tt.type_table_object_id AND tc.column_id = p.minor_id \
             LEFT JOIN sys.xml_schema_collections x ON p.class = 10 AND x.xml_collection_id = p.major_id LEFT JOIN sys.schemas xs ON xs.schema_id = x.schema_id LEFT JOIN sys.data_spaces fg ON p.class = 20 AND fg.data_space_id = p.major_id \
             LEFT JOIN sys.partition_functions pf ON p.class = 21 AND pf.function_id = p.major_id LEFT JOIN sys.database_files df ON p.class = 22 AND df.file_id = p.major_id \
             WHERE p.name <> N'microsoft_database_tools_support' AND (o.object_id IS NULL OR o.is_ms_shipped = 0)"
                .into(),
        ),
        q("others", others()),
        q("unread", unread()),
    ]
}

/// Objects the model knows by name only, under DacFx's names for their kinds.
fn others() -> String {
    let object = |kind: &str, types: &str| {
        format!("SELECT N'{kind}' AS kind, QUOTENAME(s.name) + N'.' + QUOTENAME(o.name) AS name FROM sys.objects o JOIN sys.schemas s ON s.schema_id = o.schema_id WHERE o.is_ms_shipped = 0 AND o.type IN ({types})")
    };
    let plain = |kind: &str, view: &str, and: &str| format!("SELECT N'{kind}' AS kind, QUOTENAME(name) AS name FROM {view} WHERE {and}");
    [
        object("SqlProcedure", "'PC'"),
        object("SqlScalarFunction", "'FS'"),
        object("SqlMultiStatementTableValuedFunction", "'FT'"),
        object("SqlAggregate", "'AF'"),
        object("SqlDmlTrigger", "'TA'"),
        object("SqlSecurityPolicy", "'SP'"),
        object("SqlQueue", "'SQ'"),
        object("SqlExternalTable", "'ET'"),
        "SELECT N'SqlUserDefinedType' AS kind, QUOTENAME(s.name) + N'.' + QUOTENAME(t.name) AS name FROM sys.types t JOIN sys.schemas s ON s.schema_id = t.schema_id WHERE t.is_assembly_type = 1 AND t.is_user_defined = 1".into(),
        plain("SqlAssembly", "sys.assemblies", "is_user_defined = 1"),
        plain("SqlCertificate", "sys.certificates", "1 = 1"),
        plain("SqlSymmetricKey", "sys.symmetric_keys", "symmetric_key_id > 101"),
        plain("SqlAsymmetricKey", "sys.asymmetric_keys", "1 = 1"),
        plain("SqlColumnMasterKey", "sys.column_master_keys", "1 = 1"),
        plain("SqlColumnEncryptionKey", "sys.column_encryption_keys", "1 = 1"),
        plain("SqlFullTextCatalog", "sys.fulltext_catalogs", "1 = 1"),
        plain("SqlExternalDataSource", "sys.external_data_sources", "1 = 1"),
        plain("SqlExternalFileFormat", "sys.external_file_formats", "1 = 1"),
    ]
    .join(" UNION ALL ")
}

/// Settings the model has no place for, by what they are.
fn unread() -> String {
    let count = |what: &str, from: &str| format!("SELECT N'{what}' AS what, COUNT(*) AS n FROM {from} HAVING COUNT(*) > 0");
    [
        count("encrypted module", "sys.sql_modules m JOIN sys.objects o ON o.object_id = m.object_id WHERE m.definition IS NULL AND o.is_ms_shipped = 0"),
        count("lock escalation", "sys.tables WHERE lock_escalation <> 0 AND is_ms_shipped = 0"),
        count("text in row", "sys.tables WHERE text_in_row_limit > 0 AND is_ms_shipped = 0"),
        count("large value types out of row", "sys.tables WHERE large_value_types_out_of_row = 1 AND is_ms_shipped = 0"),
        count("change data capture", "sys.tables WHERE is_tracked_by_cdc = 1"),
        count("change tracking", "sys.change_tracking_tables"),
        count("FileTable", "sys.tables WHERE is_filetable = 1"),
        count("encrypted column", "sys.columns WHERE encryption_type IS NOT NULL"),
        count("column set", "sys.columns WHERE is_column_set = 1"),
        count("statistics", "sys.stats s JOIN sys.objects o ON o.object_id = s.object_id WHERE s.user_created = 1 AND o.is_ms_shipped = 0"),
        count("full-text index", "sys.fulltext_indexes"),
        count("spatial index", "sys.indexes i JOIN sys.tables o ON o.object_id = i.object_id WHERE i.type = 4"),
        count("plan guide", "sys.plan_guides"),
        count("numbered procedure", "sys.numbered_procedures"),
        // SQL Server 2016 has no such column: the name then means the one outside
        "SELECT N'retention period of a history table' AS what, x.n FROM (SELECT -1 AS history_retention_period) old \
         CROSS APPLY (SELECT (SELECT COUNT(*) FROM sys.tables WHERE temporal_type = 2 AND history_retention_period > 0) AS n) x WHERE x.n > 0"
            .into(),
    ]
    .join(" UNION ALL ")
}

/// The answers, by query name: each one JSON array, or empty when there were no rows.
pub type Answers = BTreeMap<String, String>;

fn rows<T: DeserializeOwned>(answers: &Answers, query: &'static str) -> Result<Vec<T>> {
    match answers.get(query).map(|s| s.trim()) {
        Some("") => Ok(Vec::new()),
        Some(json) => serde_json::from_str(json).map_err(|e| Error::Catalog { query, detail: e.to_string() }),
        None => Err(Error::Catalog { query, detail: "no answer".into() }),
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct DatabaseRow {
    collation: String,
    compatibility: u32,
    snapshot: bool,
    rcsi: bool,
    elevate: bool,
    stats_async: bool,
}

#[derive(Deserialize)]
struct FilegroupRow {
    name: String,
    r#type: String,
}

/// A type as the catalog has it: the length in bytes, `-1` for `max`.
#[derive(Deserialize, Default)]
#[serde(default)]
struct TypeColumns {
    r#type: String,
    length: i32,
    precision: u8,
    scale: u8,
}

impl TypeColumns {
    fn read(&self) -> DataType {
        let wide = matches!(self.r#type.as_str(), "nchar" | "nvarchar");
        let length = if self.length < 0 { Length::Max } else { Length::Of((self.length / if wide { 2 } else { 1 }) as u16) };
        // eight bytes, then four for each number
        let length = if self.r#type == "vector" { Length::Of((self.length - 8).max(0) as u16 / 4) } else { length };
        DataType::built_in(&self.r#type, Some(length), Some(self.precision), Some(self.scale))
    }
}

#[derive(Deserialize)]
struct FunctionRow {
    id: i64,
    name: String,
    right: bool,
    #[serde(flatten)]
    of: TypeColumns,
}

#[derive(Deserialize)]
struct BoundaryRow {
    id: i64,
    #[serde(default)]
    value: String,
}

#[derive(Deserialize)]
struct SchemeRow {
    name: String,
    function: String,
    filegroup: String,
}

#[derive(Deserialize)]
struct AliasRow {
    schema: String,
    name: String,
    nullable: bool,
    #[serde(flatten)]
    of: TypeColumns,
}

#[derive(Deserialize)]
struct TableTypeRow {
    id: i64,
    schema: String,
    name: String,
    memory: bool,
}

#[derive(Deserialize)]
struct TableRow {
    id: i64,
    schema: String,
    name: String,
    ansi_nulls: bool,
    #[serde(default)]
    memory: bool,
    #[serde(default)]
    durability: u8,
    history_schema: Option<String>,
    history_table: Option<String>,
    lob: Option<String>,
    #[serde(flatten)]
    at: PlaceColumns,
    place_column: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct PlaceColumns {
    place: Option<String>,
    place_type: Option<String>,
}

impl PlaceColumns {
    fn read(&self, column: Option<String>) -> Option<Place> {
        match (self.place.clone()?, self.place_type.as_deref().map(str::trim), column) {
            (scheme, Some("PS"), Some(column)) => Some(Place::Partitioned { scheme, column }),
            (g, Some("FG"), _) if g != "PRIMARY" => Some(Place::Filegroup(g)),
            _ => None,
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ColumnRow {
    id: i64,
    name: String,
    type_schema: String,
    own_type: bool,
    #[serde(flatten)]
    of: TypeColumns,
    nullable: bool,
    collation: Option<String>,
    row_guid: bool,
    sparse: bool,
    filestream: bool,
    hidden: bool,
    generated: u8,
    mask: Option<String>,
    computed: Option<String>,
    persisted: bool,
    seed: Option<String>,
    increment: Option<String>,
    nfr: bool,
    xml_schema: Option<String>,
    xml_name: Option<String>,
    xml_document: bool,
}

#[derive(Deserialize)]
struct DefaultRow {
    id: i64,
    column: String,
    name: String,
    unnamed: bool,
    definition: String,
}

#[derive(Deserialize)]
struct CheckRow {
    id: i64,
    name: String,
    unnamed: bool,
    definition: String,
    nfr: bool,
    disabled: bool,
    untrusted: bool,
}

#[derive(Deserialize)]
struct ForeignKeyRow {
    id: i64,
    table: i64,
    name: String,
    unnamed: bool,
    to_schema: String,
    to_table: String,
    on_delete: u8,
    on_update: u8,
    nfr: bool,
    disabled: bool,
    untrusted: bool,
}

#[derive(Deserialize)]
struct ForeignKeyColumnRow {
    id: i64,
    column: String,
    to_column: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct IndexRow {
    id: i64,
    index_id: i64,
    view_schema: Option<String>,
    view_name: Option<String>,
    name: String,
    r#type: u8,
    pk: bool,
    uq: bool,
    unique: bool,
    unnamed: bool,
    filter: Option<String>,
    #[serde(flatten)]
    at: PlaceColumns,
    fill_factor: u8,
    pad: bool,
    ignore_dup: bool,
    no_recompute: bool,
    row_locks: bool,
    page_locks: bool,
    disabled: bool,
    buckets: Option<u64>,
    xml_kind: Option<String>,
    xml_primary: Option<String>,
}

#[derive(Deserialize)]
struct IndexColumnRow {
    id: i64,
    index_id: i64,
    name: String,
    key: u16,
    descending: bool,
    included: bool,
    partition_key: u16,
}

#[derive(Deserialize)]
struct CompressionRow {
    id: i64,
    index_id: i64,
    partition: u32,
    level: u8,
}

#[derive(Deserialize)]
struct SequenceRow {
    schema: String,
    name: String,
    r#type: String,
    precision: u8,
    #[serde(default)]
    scale: u8,
    start: String,
    increment: String,
    min: String,
    max: String,
    cycle: bool,
    cached: bool,
    cache_size: Option<u32>,
}

#[derive(Deserialize)]
struct SynonymRow {
    schema: String,
    name: String,
    target: String,
}

#[derive(Deserialize)]
struct XmlSchemasRow {
    schema: String,
    name: String,
    #[serde(default)]
    xsd: String,
}

#[derive(Deserialize)]
struct ModuleRow {
    r#type: String,
    schema: String,
    name: String,
    definition: Option<String>,
    #[serde(default)]
    ansi_nulls: bool,
    #[serde(default)]
    quoted: bool,
    parent_schema: Option<String>,
    parent: Option<String>,
    #[serde(default)]
    disabled: bool,
}

#[derive(Deserialize)]
struct ModuleColumnRow {
    schema: String,
    module: String,
    name: String,
}

#[derive(Deserialize)]
struct PrincipalRow {
    name: String,
    r#type: String,
    owner: Option<String>,
    #[serde(default)]
    sign_in: u8,
    default_schema: Option<String>,
    login: Option<String>,
}

#[derive(Deserialize)]
struct PermissionRow {
    state: String,
    permission: String,
    class: String,
    a: Option<String>,
    b: Option<String>,
    c: Option<String>,
    to: String,
}

#[derive(Deserialize)]
struct PropertyRow {
    class: u8,
    r#type: Option<String>,
    name: String,
    #[serde(default)]
    value: String,
    a: Option<String>,
    b: Option<String>,
    c: Option<String>,
}

#[derive(Deserialize)]
struct UnreadRow {
    what: String,
    n: usize,
}

/// The model from the answers to [`queries`].
pub fn build(answers: &Answers) -> Result<Reading> {
    let mut out = Reading::default();
    let s = &mut out.schema;

    let d: DatabaseRow = rows(answers, "database")?.pop().unwrap_or_default();
    s.options = Options {
        collation: d.collation,
        compatibility: d.compatibility,
        snapshot_isolation: d.snapshot,
        read_committed_snapshot: d.rcsi,
        memory_to_snapshot: d.elevate,
        auto_update_statistics_async: d.stats_async,
    };
    s.filegroups = rows::<FilegroupRow>(answers, "filegroups")?.into_iter().map(|g| Filegroup { name: g.name, memory_optimized: g.r#type.trim() == "FX" }).collect();

    let mut boundaries: HashMap<i64, Vec<String>> = HashMap::new();
    for b in rows::<BoundaryRow>(answers, "boundaries")? {
        boundaries.entry(b.id).or_default().push(b.value);
    }
    for f in rows::<FunctionRow>(answers, "partition_functions")? {
        s.partition_functions.push(PartitionFunction { name: f.name, parameter: f.of.read(), right: f.right, boundaries: boundaries.remove(&f.id).unwrap_or_default() });
    }
    for r in rows::<SchemeRow>(answers, "partition_schemes")? {
        match s.partition_schemes.last_mut().filter(|p| p.name == r.name) {
            Some(p) => p.filegroups.push(r.filegroup),
            None => s.partition_schemes.push(PartitionScheme { name: r.name, function: r.function, filegroups: vec![r.filegroup] }),
        }
    }
    s.schemas = rows(answers, "schemas")?;
    s.alias_types = rows::<AliasRow>(answers, "alias_types")?.into_iter().map(|t| AliasType { base: t.of.read(), name: Name::new(t.schema, t.name), nullable: t.nullable }).collect();
    s.xml_schemas = rows::<XmlSchemasRow>(answers, "xml_schemas")?.into_iter().map(|x| XmlSchemas { name: Name::new(x.schema, x.name), xsd: lines(&x.xsd) }).collect();
    s.synonyms = rows::<SynonymRow>(answers, "synonyms")?.into_iter().map(|x| Synonym { name: Name::new(x.schema, x.name), target: x.target }).collect();
    s.sequences = rows::<SequenceRow>(answers, "sequences")?.into_iter().map(sequence).collect();

    // tables, and table types, each with an id their parts refer to
    let (mut tables, mut types) = (HashMap::new(), HashMap::new());
    for t in rows::<TableTypeRow>(answers, "table_types")? {
        types.insert(t.id, s.table_types.len());
        s.table_types.push(TableType { name: Name::new(t.schema, t.name), memory_optimized: t.memory, ..Default::default() });
    }
    for t in rows::<TableRow>(answers, "tables")? {
        tables.insert(t.id, s.tables.len());
        s.tables.push(Table {
            name: Name::new(t.schema, t.name),
            ansi_nulls: t.ansi_nulls,
            place: t.at.read(t.place_column),
            text_filegroup: t.lob.filter(|f| f != "PRIMARY"),
            history: t.history_schema.zip(t.history_table).map(|(s, n)| Name::new(s, n)),
            memory: t.memory.then_some(if t.durability == 1 { Durability::SchemaOnly } else { Durability::SchemaAndData }),
            ..Default::default()
        });
    }
    let mut odd = Vec::new();
    for c in rows::<ColumnRow>(answers, "columns")? {
        let id = c.id;
        if c.generated > 2 {
            odd.push("generated column");
        }
        let c = column(c, &s.options.collation);
        if let Some(i) = tables.get(&id) {
            s.tables[*i].columns.push(c);
        } else if let Some(i) = types.get(&id) {
            s.table_types[*i].columns.push(c);
        }
    }
    for d in rows::<DefaultRow>(answers, "defaults")? {
        let columns = match (tables.get(&d.id), types.get(&d.id)) {
            (Some(i), _) => &mut s.tables[*i].columns,
            (_, Some(i)) => &mut s.table_types[*i].columns,
            _ => continue,
        };
        if let Some(c) = columns.iter_mut().find(|c| c.name == d.column) {
            let unnamed = d.unnamed || types.contains_key(&d.id);
            c.default = Some(DefaultConstraint { name: (!unnamed).then_some(d.name), expression: expression(&d.definition) });
        }
    }
    for c in rows::<CheckRow>(answers, "checks")? {
        let unnamed = c.unnamed || types.contains_key(&c.id);
        let check = Check { name: (!unnamed).then_some(c.name), expression: expression(&c.definition), not_for_replication: c.nfr, disabled: c.disabled, not_trusted: c.untrusted };
        if let Some(i) = tables.get(&c.id) {
            s.tables[*i].checks.push(check);
        } else if let Some(i) = types.get(&c.id) {
            s.table_types[*i].checks.push(check);
        }
    }

    let mut key_columns: HashMap<i64, (Vec<String>, Vec<String>)> = HashMap::new();
    for k in rows::<ForeignKeyColumnRow>(answers, "foreign_key_columns")? {
        let (from, to) = key_columns.entry(k.id).or_default();
        from.push(k.column);
        to.push(k.to_column);
    }
    for k in rows::<ForeignKeyRow>(answers, "foreign_keys")? {
        let Some(i) = tables.get(&k.table) else { continue };
        let (columns, to_columns) = key_columns.remove(&k.id).unwrap_or_default();
        s.tables[*i].foreign_keys.push(ForeignKey {
            name: (!k.unnamed).then_some(k.name),
            columns,
            to: Name::new(k.to_schema, k.to_table),
            to_columns,
            on_delete: Action::from_code(k.on_delete),
            on_update: Action::from_code(k.on_update),
            not_for_replication: k.nfr,
            disabled: k.disabled,
            not_trusted: k.untrusted,
        });
    }

    let mut index_columns: HashMap<(i64, i64), Vec<IndexColumnRow>> = HashMap::new();
    for c in rows::<IndexColumnRow>(answers, "index_columns")? {
        index_columns.entry((c.id, c.index_id)).or_default().push(c);
    }
    let mut compression: HashMap<(i64, i64), Vec<Compression>> = HashMap::new();
    for c in rows::<CompressionRow>(answers, "compression")? {
        let level = match c.level {
            1 => CompressionLevel::Row,
            2 => CompressionLevel::Page,
            _ => CompressionLevel::ColumnstoreArchive,
        };
        compression.entry((c.id, c.index_id)).or_default().push(Compression { partition: c.partition, level });
    }
    for (id, i) in &tables {
        s.tables[*i].compression = compression.remove(&(*id, 0)).unwrap_or_default();
    }
    for r in rows::<IndexRow>(answers, "indexes")? {
        let columns = index_columns.remove(&(r.id, r.index_id)).unwrap_or_default();
        let of_type = types.get(&r.id).copied();
        if r.r#type == 3 {
            if let Some(i) = tables.get(&r.id) {
                let column = columns.into_iter().next().map(|c| c.name).unwrap_or_default();
                s.tables[*i].xml_indexes.push(XmlIndex { name: r.name, column, secondary: r.xml_primary.zip(r.xml_kind) });
            }
            continue;
        }
        if r.r#type == 4 {
            // counted among the unread
            continue;
        }
        let (id, index_id, pk, uq) = (r.id, r.index_id, r.pk, r.uq);
        let view = r.view_schema.clone().zip(r.view_name.clone());
        let mut index = index(r, columns, compression.remove(&(id, index_id)).unwrap_or_default());
        if let Some(i) = of_type {
            let t = &mut s.table_types[i];
            if pk || uq {
                index.name = None;
            }
            match (pk, uq) {
                (true, _) => t.primary_key = Some(index),
                (_, true) => t.uniques.push(index),
                _ => t.indexes.push(index),
            }
        } else if let Some(i) = tables.get(&id) {
            let t = &mut s.tables[*i];
            match (pk, uq) {
                (true, _) => t.primary_key = Some(index),
                (_, true) => t.uniques.push(index),
                _ => t.indexes.push(index),
            }
        } else if let Some((schema, name)) = view {
            s.view_indexes.push(ViewIndex { view: Name::new(schema, name), index });
        }
    }

    let mut columns: HashMap<Name, Vec<String>> = HashMap::new();
    for c in rows::<ModuleColumnRow>(answers, "module_columns")? {
        columns.entry(Name::new(c.schema, c.module)).or_default().push(c.name);
    }
    for m in rows::<ModuleRow>(answers, "modules")? {
        // an encrypted one is counted among the unread
        let Some(definition) = m.definition else { continue };
        let kind = match m.r#type.as_str() {
            "V" => ModuleKind::View,
            "P" => ModuleKind::Procedure,
            "FN" => ModuleKind::ScalarFunction,
            "IF" => ModuleKind::InlineFunction,
            "TF" => ModuleKind::TableFunction,
            "TR" => ModuleKind::Trigger,
            _ => ModuleKind::DatabaseTrigger,
        };
        let parent = m.parent_schema.zip(m.parent).map(|(s, n)| Name::new(s, n));
        let name = Name::new(m.schema, m.name);
        let columns = columns.remove(&name).unwrap_or_default();
        s.modules.push(Module { kind, name, columns, definition: script(&definition), ansi_nulls: m.ansi_nulls, quoted_identifier: m.quoted, parent, disabled: m.disabled });
    }
    for p in rows::<PrincipalRow>(answers, "principals")? {
        match p.r#type.trim() {
            "R" => s.roles.push(Owned { name: p.name, owner: p.owner.unwrap_or_else(|| "dbo".into()) }),
            "A" => s.others.push(Other { kind: "SqlApplicationRole".into(), name: format!("[{}]", p.name.replace(']', "]]")) }),
            _ => s.users.push(User { name: p.name, sign_in: SignIn::from_code(p.sign_in), login: p.login, default_schema: p.default_schema.filter(|d| d != "dbo") }),
        }
    }
    s.members = rows(answers, "members")?;
    for p in rows::<PermissionRow>(answers, "permissions")? {
        let state = match p.state.trim() {
            "D" => PermissionState::Deny,
            "W" => PermissionState::GrantWithGrantOption,
            _ => PermissionState::Grant,
        };
        let kind = match p.class.as_str() {
            "DATABASE" => "Database",
            "OBJECT_OR_COLUMN" => "Object",
            "SCHEMA" => "Schema",
            "TYPE" => "Type",
            "DATABASE_PRINCIPAL" => "Principal",
            "XML_SCHEMA_COLLECTION" => "XmlSchemaCollection",
            _ => {
                odd.push("permission on another kind of object");
                continue;
            }
        };
        s.permissions.push(Permission { state, permission: p.permission, on: Host { kind: kind.into(), path: [p.a, p.b, p.c].into_iter().flatten().collect() }, to: p.to });
    }
    for p in rows::<PropertyRow>(answers, "properties")? {
        let path: Vec<String> = [p.a, p.b, p.c].into_iter().flatten().collect();
        if path.is_empty() && p.class != 0 {
            odd.push("extended property of something that is gone");
            continue;
        }
        let kind = match (p.class, p.r#type.as_deref()) {
            (0, _) => "Database",
            (1, Some("U" | "V")) if path.len() == 3 => "Column",
            (1, Some("U")) => "Table",
            (1, Some("V")) => "View",
            (1, Some("P" | "PC")) => "Procedure",
            (1, Some("FN" | "IF" | "TF" | "FS" | "FT")) => "Function",
            (1, Some("TR" | "TA")) => "Trigger",
            (1, Some("C" | "D" | "F" | "PK" | "UQ")) => "Constraint",
            (1, Some("SN")) => "Synonym",
            (1, Some("SO")) => "Sequence",
            (2, _) => "Parameter",
            (3, _) => "Schema",
            (4, _) => "Principal",
            (6, _) => "Type",
            (7, _) => "Index",
            (8, _) => "TableTypeColumn",
            (10, _) => "XmlSchemaCollection",
            (20, Some("PS")) => "PartitionScheme",
            (20, _) => "Filegroup",
            (21, _) => "PartitionFunction",
            (22, _) => "File",
            _ => {
                odd.push("extended property on another kind of object");
                continue;
            }
        };
        s.properties.push(Property { on: Host { kind: kind.into(), path }, name: p.name, value: lines(&p.value) });
    }
    s.others.extend(rows::<Other>(answers, "others")?);
    s.settle();
    for u in rows::<UnreadRow>(answers, "unread")? {
        out.unread.insert(u.what, u.n);
    }
    for o in odd {
        out.miss(o);
    }
    Ok(out)
}

fn column(c: ColumnRow, database_collation: &str) -> Column {
    let own = c.own_type || (c.type_schema != "sys");
    let data_type = match (&c.computed, own) {
        (Some(_), _) => DataType::default(),
        (_, true) => DataType { schema: Some(c.type_schema), name: c.of.r#type, ..Default::default() },
        _ => DataType { xml_schemas: c.xml_schema.zip(c.xml_name).map(|(s, n)| Name::new(s, n)), xml_document: c.xml_document, ..c.of.read() },
    };
    Column {
        name: c.name,
        nullable: c.nullable || c.computed.is_some(),
        identity: c.seed.zip(c.increment).map(|(seed, increment)| Identity { seed, increment, not_for_replication: c.nfr }),
        collation: c.collation.filter(|x| c.computed.is_none() && !own && x != database_collation),
        computed: c.computed.map(|e| Computed { expression: expression(&e), persisted: c.persisted, not_null: c.persisted && !c.nullable }),
        default: None,
        row_guid: c.row_guid,
        sparse: c.sparse,
        filestream: c.filestream,
        hidden: c.hidden,
        generated: match c.generated {
            1 => Some(Generated::RowStart),
            2 => Some(Generated::RowEnd),
            _ => None,
        },
        masked: c.mask,
        data_type,
    }
}

fn index(r: IndexRow, columns: Vec<IndexColumnRow>, compression: Vec<Compression>) -> Index {
    let kind = match (r.r#type, r.buckets) {
        (7, n) => IndexKind::Hash(n.unwrap_or(0)),
        (1, _) => IndexKind::Clustered,
        (5, _) => IndexKind::ClusteredColumnstore,
        (6, _) => IndexKind::Columnstore,
        _ => IndexKind::Nonclustered,
    };
    let partition = columns.iter().find(|c| c.partition_key == 1).map(|c| c.name.clone());
    let columnstore = matches!(kind, IndexKind::Columnstore | IndexKind::ClusteredColumnstore);
    let (mut keys, mut included) = (Vec::new(), Vec::new());
    for c in columns {
        match (columnstore, c.included) {
            (true, _) if kind == IndexKind::ClusteredColumnstore => {}
            (true, true) => keys.push(IndexColumn { name: c.name, descending: false }),
            (false, true) => included.push(c.name),
            // a partitioning column the server added is in the list without being a key
            (false, false) if c.key > 0 => keys.push(IndexColumn { name: c.name, descending: c.descending }),
            _ => {}
        }
    }
    Index {
        name: (!r.unnamed).then_some(r.name),
        kind,
        unique: r.unique,
        columns: keys,
        included,
        filter: r.filter.map(|f| expression(&f)),
        place: r.at.read(partition),
        compression,
        fill_factor: Some(r.fill_factor).filter(|n| *n != 0 && *n != 100),
        pad: r.pad,
        ignore_duplicates: r.ignore_dup,
        no_recompute: r.no_recompute,
        no_row_locks: !r.row_locks,
        no_page_locks: !r.page_locks,
        disabled: r.disabled,
    }
}

fn sequence(r: SequenceRow) -> Sequence {
    let (low, high) = match r.r#type.as_str() {
        "tinyint" => ("0".to_string(), "255".to_string()),
        "smallint" => (i16::MIN.to_string(), i16::MAX.to_string()),
        "int" => (i32::MIN.to_string(), i32::MAX.to_string()),
        "bigint" => (i64::MIN.to_string(), i64::MAX.to_string()),
        _ => (format!("-{}", "9".repeat(r.precision as usize)), "9".repeat(r.precision as usize)),
    };
    Sequence {
        name: Name::new(r.schema, r.name),
        data_type: DataType::built_in(&r.r#type, None, Some(r.precision), Some(r.scale)),
        start: r.start,
        increment: r.increment,
        min: Some(r.min).filter(|m| *m != low),
        max: Some(r.max).filter(|m| *m != high),
        cycle: r.cycle,
        cache: match (r.cached, r.cache_size) {
            (false, _) => Cache::None,
            (true, Some(n)) => Cache::Of(n),
            _ => Cache::Default,
        },
    }
}
