//! Writes a dacpac: the model as the `model.xml` Microsoft's tools read, and the three small files
//! that go with it. [`crate::dac`] reads the same shapes back.
//!
//! What has no place in the file, or no shape anybody has seen a file with, is left out and counted.

use crate::dac::XML_USAGES;
use crate::refs::{self, Known, Parts};
use crate::{model::*, Error, Result, State};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Seek, Write};

const NAMESPACE: &str = "http://schemas.microsoft.com/sqlserver/dac/Serialization/2012/02";

/// The kind of server the schema is of: DacFx has a schema provider for each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    /// SQL Server or Azure SQL Managed Instance, by its major version: 16 is 2022.
    SqlServer(u32),
    AzureSql,
    FabricSql,
}

impl Platform {
    fn provider(self) -> String {
        let name = match self {
            Platform::SqlServer(v) => format!("Sql{}", v.clamp(13, 17) * 10),
            Platform::AzureSql => "SqlAzureV12".into(),
            Platform::FabricSql => "SqlDbFabric".into(),
        };
        format!("Microsoft.Data.Tools.Schema.Sql.{name}DatabaseSchemaProvider")
    }

    /// The version of the file's format. The newest formats are only for the platforms that need them.
    fn format(self) -> &'static str {
        match self {
            Platform::FabricSql => "3.5",
            _ => "2.9",
        }
    }
}

/// What a package says about itself.
#[derive(Debug, Clone)]
pub struct About {
    /// The database's name.
    pub name: String,
    pub platform: Platform,
    /// When the schema was read, as `2026-12-23T10:15:00+01:00`.
    pub at: String,
    /// The version of Cobalt.
    pub product_version: String,
}

/// What a bacpac's files say about the rows in it.
#[derive(Debug, Clone, Default)]
pub struct Exported {
    pub state: State,
    pub rows: u64,
    /// The files with rows, by their paths in the package, and the table each is of.
    pub parts: Vec<(String, Name)>,
}

/// Write `schema` as a dacpac. Gives what was left out, with how many of each.
pub fn write_package(schema: &Schema, about: &About, to: impl Write + Seek) -> Result<BTreeMap<String, usize>> {
    let mut zip = zip::ZipWriter::new(to);
    let left_out = write_files(&mut zip, schema, about, None)?;
    zip.finish().map_err(|e| Error::Package(e.to_string()))?;
    Ok(left_out)
}

/// The files of a dacpac, or with `exported` those that a bacpac has beside its rows.
pub fn write_files<W: Write + Seek>(zip: &mut zip::ZipWriter<W>, schema: &Schema, about: &About, exported: Option<&Exported>) -> Result<BTreeMap<String, usize>> {
    let none = State::default();
    let (model, left_out) = model_of(schema, exported.map_or(&none, |e| &e.state), about.platform);
    let sum: String = Sha256::digest(model.as_bytes()).iter().map(|b| format!("{b:02X}")).collect();
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut file = |name: &str, text: &str| -> Result<()> {
        zip.start_file(name, options).map_err(|e| Error::Package(e.to_string()))?;
        zip.write_all(text.as_bytes())?;
        Ok(())
    };
    let head = "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n";
    file("model.xml", &model)?;
    file("DacMetadata.xml", &format!("{head}<DacType xmlns=\"{NAMESPACE}\">\r\n  <Name>{}</Name>\r\n  <Version>1.0.0.0</Version>\r\n</DacType>", escape(&about.name)))?;
    let (at, version) = (escape(&about.at), escape(&about.product_version));
    file(
        "Origin.xml",
        &format!(
            "{head}<DacOrigin xmlns=\"{NAMESPACE}\">\r\n  <PackageProperties>\r\n    <Version>3.1.0.0</Version>\r\n    <ContainsExportedData>{}</ContainsExportedData>\r\n    <StreamVersions>\r\n      \
             <Version StreamName=\"Data\">2.0.0.0</Version>\r\n      <Version StreamName=\"DeploymentContributors\">1.0.0.0</Version>\r\n    </StreamVersions>\r\n  </PackageProperties>\r\n  \
             <Operation>\r\n    <Identity>{}</Identity>\r\n    <Start>{at}</Start>\r\n    <End>{at}</End>\r\n    <ProductName>Cobalt SQL Works</ProductName>\r\n    <ProductVersion>{version}</ProductVersion>\r\n    \
             <ProductSchema>{NAMESPACE}</ProductSchema>\r\n  </Operation>\r\n{}  <Checksums>\r\n    <Checksum Uri=\"/model.xml\">{sum}</Checksum>\r\n  </Checksums>\r\n  \
             <ModelSchemaVersion>{}</ModelSchemaVersion>\r\n</DacOrigin>",
            exported.is_some(),
            uuid::Uuid::new_v4(),
            exported.map_or(String::new(), |e| format!("  <ExportStatistics>\r\n    <TableRowCountTotalTag>{}</TableRowCountTotalTag>\r\n  </ExportStatistics>\r\n", e.rows)),
            about.platform.format(),
        ),
    )?;
    let mut more = "";
    if let Some(e) = exported {
        more = "<Default Extension=\"BCP\" ContentType=\"application/octet-stream\" /><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\" />";
        let mut rels = format!("{head}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">");
        for (n, (path, table)) in e.parts.iter().enumerate() {
            for (key, name) in [("table", &table.name), ("schema", &table.schema)] {
                rels += &format!("<Relationship Type=\"{key}={}\" Target=\"/{}\" Id=\"{}{n}\" />", escape(name), escape(path), &key[..1]);
            }
        }
        file("_rels/.rels", &(rels + "</Relationships>"))?;
    }
    file("[Content_Types].xml", &format!("{head}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"xml\" ContentType=\"text/xml\" />{more}</Types>"))?;
    Ok(left_out)
}

/// A name as part of a URI: `ETL%20Cutoff`.
pub fn uri(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out += &format!("%{b:02X}");
        }
    }
    out
}

/// The `model.xml` of `schema`, and what is not in it.
pub fn model_xml(schema: &Schema, platform: Platform) -> (String, BTreeMap<String, usize>) {
    model_of(schema, &State::default(), platform)
}

fn model_of(schema: &Schema, state: &State, platform: Platform) -> (String, BTreeMap<String, usize>) {
    let mut w = Writer { schema, state, known: Known::of(schema), next: 2, out: Vec::new(), left_out: BTreeMap::new() };
    w.everything();
    let Writer { mut out, left_out, .. } = w;
    out.sort_by(|a, b| a.kind.cmp(b.kind));
    let sensitive = if schema.options.collation.to_ascii_uppercase().contains("_CI") { "False" } else { "True" };
    let mut xml = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<DataSchemaModel FileFormatVersion=\"1.2\" SchemaVersion=\"{}\" DspName=\"{}\" CollationLcid=\"1033\" CollationCaseSensitive=\"{sensitive}\" xmlns=\"{NAMESPACE}\">\r\n\t<Model>\r\n",
        platform.format(),
        platform.provider(),
    );
    for e in &out {
        e.write("Element", 2, &mut xml);
    }
    xml.push_str("\t</Model>\r\n</DataSchemaModel>");
    (xml, left_out)
}

// ------------------------------------------------------------------------------ the XML

struct Element {
    kind: &'static str,
    name: Option<String>,
    disambiguator: Option<u32>,
    properties: Vec<(&'static str, Value)>,
    /// By name, which is the order files have them in.
    relationships: BTreeMap<&'static str, Vec<Entry>>,
    annotations: Vec<Element>,
    attached: Vec<u32>,
}

enum Value {
    Plain(String),
    Script(String),
    /// A module's body, with how it was compiled.
    Body { text: String, quoted_identifiers: bool, ansi_nulls: bool },
}

enum Entry {
    Element(Element),
    Reference { name: String, built_in: bool },
    /// The database, which has no name.
    Database,
}

fn new(kind: &'static str, name: Option<String>) -> Element {
    Element { kind, name, disambiguator: None, properties: Vec::new(), relationships: BTreeMap::new(), annotations: Vec::new(), attached: Vec::new() }
}

impl Element {
    fn value(&mut self, name: &'static str, value: impl ToString) {
        self.properties.push((name, Value::Plain(value.to_string())));
    }

    fn some(&mut self, name: &'static str, value: Option<impl ToString>) {
        if let Some(v) = value {
            self.value(name, v);
        }
    }

    /// A property whose default is false.
    fn flag(&mut self, name: &'static str, on: bool) {
        if on {
            self.value(name, "True");
        }
    }

    fn script(&mut self, name: &'static str, text: impl Into<String>) {
        self.properties.push((name, Value::Script(text.into())));
    }

    fn entry(&mut self, relationship: &'static str, e: Entry) {
        self.relationships.entry(relationship).or_default().push(e);
    }

    fn child(&mut self, relationship: &'static str, e: Element) {
        self.entry(relationship, Entry::Element(e));
    }

    fn to(&mut self, relationship: &'static str, name: impl Into<String>) {
        self.entry(relationship, Entry::Reference { name: name.into(), built_in: false });
    }

    fn built_in(&mut self, relationship: &'static str, name: impl Into<String>) {
        self.entry(relationship, Entry::Reference { name: name.into(), built_in: true });
    }

    fn in_schema(&mut self, schema: &str) {
        self.principal("Schema", schema);
    }

    /// A schema, a user, or a role: every database has some of them already.
    fn principal(&mut self, relationship: &'static str, name: &str) {
        let own = !(["dbo", "guest", "sys", "INFORMATION_SCHEMA", "public"].contains(&name) || name.starts_with("db_"));
        self.entry(relationship, Entry::Reference { name: brackets(&[name]), built_in: !own });
    }

    fn place(&mut self, place: &Option<Place>, of: &Name) {
        match place {
            Some(Place::Filegroup(g)) => self.to("Filegroup", brackets(&[g])),
            Some(Place::Partitioned { scheme, column }) => {
                self.to("PartitionColumn", brackets(&[&of.schema, &of.name, column]));
                self.to("PartitionScheme", brackets(&[scheme]));
            }
            None => {}
        }
    }

    fn compression(&mut self, all: &[Compression]) {
        for c in all {
            let mut o = new("SqlDataCompressionOption", None);
            let level = match c.level {
                CompressionLevel::Row => 1,
                CompressionLevel::Page => 2,
                CompressionLevel::ColumnstoreArchive => 4,
            };
            o.value("CompressionLevel", level);
            o.value("PartitionNumber", c.partition);
            self.child("DataCompressionOptions", o);
        }
    }

    fn write(&self, tag: &str, depth: usize, out: &mut String) {
        let tabs = "\t".repeat(depth);
        *out += &format!("{tabs}<{tag} Type=\"{}\"", self.kind);
        if let Some(n) = &self.name {
            *out += &format!(" Name=\"{}\"", escape(n));
        }
        if let Some(d) = self.disambiguator {
            *out += &format!(" Disambiguator=\"{d}\"");
        }
        if self.properties.is_empty() && self.relationships.is_empty() && self.annotations.is_empty() && self.attached.is_empty() {
            *out += " />\r\n";
            return;
        }
        *out += ">\r\n";
        for (name, value) in &self.properties {
            let (attributes, text) = match value {
                Value::Plain(v) => {
                    *out += &format!("{tabs}\t<Property Name=\"{name}\" Value=\"{}\" />\r\n", escape(v));
                    continue;
                }
                Value::Script(s) => (String::new(), s),
                Value::Body { text, quoted_identifiers, ansi_nulls } => (format!(" QuotedIdentifiers=\"{}\" AnsiNulls=\"{}\"", truth(*quoted_identifiers), truth(*ansi_nulls)), text),
            };
            *out += &format!("{tabs}\t<Property Name=\"{name}\">\r\n{tabs}\t\t<Value{attributes}><![CDATA[{}]]></Value>\r\n{tabs}\t</Property>\r\n", crlf(&legal(text)).replace("]]>", "]]]]><![CDATA[>"));
        }
        for (name, entries) in &self.relationships {
            *out += &format!("{tabs}\t<Relationship Name=\"{name}\">\r\n");
            for e in entries {
                *out += &format!("{tabs}\t\t<Entry>\r\n");
                match e {
                    Entry::Element(e) => e.write("Element", depth + 3, out),
                    Entry::Reference { name, built_in } => *out += &format!("{tabs}\t\t\t<References{} Name=\"{}\" />\r\n", if *built_in { " ExternalSource=\"BuiltIns\"" } else { "" }, escape(name)),
                    Entry::Database => *out += &format!("{tabs}\t\t\t<References Disambiguator=\"1\" />\r\n"),
                }
                *out += &format!("{tabs}\t\t</Entry>\r\n");
            }
            *out += &format!("{tabs}\t</Relationship>\r\n");
        }
        for a in &self.annotations {
            a.write("Annotation", depth + 1, out);
        }
        for d in &self.attached {
            *out += &format!("{tabs}\t<AttachedAnnotation Disambiguator=\"{d}\" />\r\n");
        }
        *out += &format!("{tabs}</{tag}>\r\n");
    }
}

/// What the server said while the file was made.
fn online(name: &str, value: &str) -> Element {
    let mut a = new("OnlinePropertyAnnotation", Some(name.into()));
    a.value("Value", value);
    a
}

fn truth(b: bool) -> &'static str {
    if b {
        "True"
    } else {
        "False"
    }
}

/// The model has `\n`; the scripts these files are made from nearly always have `\r\n`.
fn crlf(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\n', "\r\n")
}

/// XML has no way to write most control characters.
fn legal(s: &str) -> String {
    s.chars().filter(|c| matches!(c, '\t' | '\n' | '\r') || *c >= ' ' && !matches!(c, '\u{fffe}' | '\u{ffff}')).collect()
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in legal(s).chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\r' => out.push_str("&#xD;"),
            '\n' => out.push_str("&#xA;"),
            '\t' => out.push_str("&#x9;"),
            c => out.push(c),
        }
    }
    out
}

/// `[a].[b]`
fn brackets(parts: &[&str]) -> String {
    parts.iter().map(|p| format!("[{}]", p.replace(']', "]]"))).collect::<Vec<_>>().join(".")
}

fn quoted(s: &str) -> String {
    format!("N'{}'", s.replace('\'', "''"))
}

// ---------------------------------------------------------------------------- the model

struct Writer<'a> {
    schema: &'a Schema,
    state: &'a State,
    known: Known<'a>,
    /// The last number given to an annotation; the database's options have 1.
    next: u32,
    out: Vec<Element>,
    left_out: BTreeMap<String, usize>,
}

impl<'a> Writer<'a> {
    fn leave(&mut self, what: &str) {
        *self.left_out.entry(what.to_string()).or_default() += 1;
    }

    fn everything(&mut self) {
        let s = self.schema;
        self.options(&s.options);
        for g in &s.filegroups {
            let mut e = new("SqlFilegroup", Some(brackets(&[&g.name])));
            e.flag("ContainsMemoryOptimizedData", g.memory_optimized);
            self.out.push(e);
        }
        for f in &s.partition_functions {
            let mut e = new("SqlPartitionFunction", Some(brackets(&[&f.name])));
            if f.right {
                e.value("Range", 2);
            }
            for b in &f.boundaries {
                let mut v = new("SqlPartitionValue", None);
                v.script("ExpressionScript", if number(&f.parameter) { b.clone() } else { format!("'{}'", b.replace('\'', "''")) });
                e.child("BoundaryValues", v);
            }
            e.child("ParameterType", self.type_specifier(&f.parameter));
            self.out.push(e);
        }
        for p in &s.partition_schemes {
            let mut e = new("SqlPartitionScheme", Some(brackets(&[&p.name])));
            for g in &p.filegroups {
                let mut f = new("SqlFilegroupSpecifier", None);
                f.entry("Filegroup", Entry::Reference { name: brackets(&[g]), built_in: g == "PRIMARY" });
                e.child("Filegroups", f);
            }
            e.to("PartitionFunction", brackets(&[&p.function]));
            self.out.push(e);
        }
        for (kind, list) in [("SqlSchema", &s.schemas), ("SqlRole", &s.roles)] {
            for o in list {
                let mut e = new(kind, Some(brackets(&[&o.name])));
                e.principal("Authorizer", &o.owner);
                self.out.push(e);
            }
        }
        for t in &s.alias_types {
            let mut e = new("SqlUserDefinedDataType", Some(t.name.to_string()));
            facets(&mut e, &t.base);
            if !t.nullable {
                e.value("IsNullable", "False");
            }
            e.in_schema(&t.name.schema);
            e.built_in("Type", built_in_type(&t.base.name));
            self.out.push(e);
        }
        for x in &s.xml_schemas {
            let mut e = new("SqlXmlSchemaCollection", Some(x.name.to_string()));
            e.script("SchemaExpression", quoted(&x.xsd));
            e.in_schema(&x.name.schema);
            self.out.push(e);
        }
        for q in &s.sequences {
            self.sequence(q);
        }
        for t in &s.table_types {
            self.table_type(t);
        }
        for t in &s.tables {
            self.table(t);
        }
        for i in &s.view_indexes {
            self.index(&i.view, &i.index);
        }
        for m in &s.modules {
            self.module(m);
        }
        for y in &s.synonyms {
            let mut e = new("SqlSynonym", Some(y.name.to_string()));
            e.script("ForObjectScript", y.target.clone());
            if let [a, b] = crate::name_parts(&y.target).as_slice() {
                if let Some(n) = self.known.get(a, b) {
                    e.to("ForObject", n.to_string());
                }
            }
            e.in_schema(&y.name.schema);
            self.out.push(e);
        }
        self.principals();
        for p in &s.properties {
            self.property(p);
        }
        for o in &s.others {
            self.leave(&o.kind);
        }
    }

    fn options(&mut self, o: &Options) {
        let mut e = new("SqlDatabaseOptions", None);
        e.disambiguator = Some(1);
        e.value("Collation", &o.collation);
        // what Microsoft's tools write for a database with every other option as it comes
        for (k, v) in [("IsAnsiPaddingOn", "False"), ("IsQuotedIdentifierOn", "False"), ("IsCursorDefaultScopeGlobal", "True"), ("IsTornPageProtectionOn", "False")] {
            e.value(k, v);
        }
        e.value("IsFullTextEnabled", "True");
        e.value("CompatibilityMode", o.compatibility);
        e.flag("IsAllowSnapshotIsolation", o.snapshot_isolation);
        e.flag("IsReadCommittedSnapshot", o.read_committed_snapshot);
        e.flag("IsAutoUpdateStatisticsAsyncOn", o.auto_update_statistics_async);
        e.flag("IsMemoryOptimizedElevatedToSnapshot", o.memory_to_snapshot);
        e.built_in("DefaultFilegroup", "[PRIMARY]");
        self.out.push(e);
    }

    fn type_specifier(&self, t: &DataType) -> Element {
        let kind = match (&t.schema, t.name.as_str()) {
            (None, "xml") => "SqlXmlTypeSpecifier",
            (None, "vector") => "SqlVectorTypeSpecifier",
            _ => "SqlTypeSpecifier",
        };
        let mut e = new(kind, None);
        facets(&mut e, t);
        match self.own_type(t) {
            Some(n) => e.to("Type", n.to_string()),
            None => e.built_in("Type", built_in_type(&t.name)),
        }
        if t.xml_document {
            e.value("XmlStyle", 2);
        }
        if let Some(x) = &t.xml_schemas {
            e.to("XmlSchemaCollection", x.to_string());
        }
        e
    }

    /// The name of a type of the database. A parameter's text can leave the schema out.
    fn own_type(&self, t: &DataType) -> Option<Name> {
        match &t.schema {
            Some(s) => Some(self.known.get(s, &t.name).cloned().unwrap_or_else(|| Name::new(s, &t.name))),
            None if self.schema.alias_types.iter().map(|a| &a.name).chain(self.schema.table_types.iter().map(|a| &a.name)).any(|n| n.name.eq_ignore_ascii_case(&t.name)) => self.known.get("dbo", &t.name).cloned(),
            None => None,
        }
    }

    fn sequence(&mut self, q: &Sequence) {
        let mut e = new("SqlSequence", Some(q.name.to_string()));
        e.value("Increment", &q.increment);
        e.value("StartValue", &q.start);
        e.some("MinValue", q.min.as_ref());
        e.some("MaxValue", q.max.as_ref());
        // SqlPackage takes a sequence without these for one that has no limits
        e.some("HasNoMinValue", q.min.as_ref().map(|_| "False"));
        e.some("HasNoMaxValue", q.max.as_ref().map(|_| "False"));
        e.flag("IsCycling", q.cycle);
        match q.cache {
            Cache::Default => {}
            Cache::None => e.value("IsCached", "False"),
            Cache::Of(n) => e.value("CacheSize", n),
        }
        e.in_schema(&q.name.schema);
        e.child("TypeSpecifier", self.type_specifier(&q.data_type));
        if let Some(s) = self.state.sequences.get(&q.name) {
            e.annotations.push(online("[CurrentValue]", &s.current));
            e.annotations.extend(s.last_used.as_ref().map(|v| online("[LastUsedValue]", v)));
        }
        self.out.push(e);
    }

    /// The columns of `table` that `text` names, and the database's objects.
    fn depends(&self, table: &Name, columns: &[Column], text: &str) -> Vec<String> {
        let words = refs::words(text);
        let own = columns.iter().filter(|c| words.contains(&c.name.to_lowercase())).map(|c| brackets(&[&table.schema, &table.name, &c.name]));
        own.chain(self.known.named_in(text, &table.schema).iter().filter(|n| *n != table).map(|n| n.to_string())).collect()
    }

    fn column(&self, of: &Name, all: &[Column], c: &Column, table_type: bool) -> Element {
        let name = Some(brackets(&[&of.schema, &of.name, &c.name]));
        let mut e = match (&c.computed, table_type) {
            (Some(k), _) => {
                let mut e = new(if table_type { "SqlTableTypeComputedColumn" } else { "SqlComputedColumn" }, name);
                e.script("ExpressionScript", format!("({})", k.expression));
                e.flag("IsPersisted", k.persisted);
                if k.persisted {
                    e.value("IsPersistedNullable", truth(!k.not_null));
                }
                for d in self.depends(of, all, &k.expression) {
                    e.to("ExpressionDependencies", d);
                }
                e
            }
            (None, true) => new("SqlTableTypeSimpleColumn", name),
            (None, false) => new("SqlSimpleColumn", name),
        };
        if c.computed.is_none() {
            // each kind of column says only what is not its default
            if c.nullable == table_type {
                e.value("IsNullable", truth(c.nullable));
            }
            e.child("TypeSpecifier", self.type_specifier(&c.data_type));
        }
        if let Some(i) = &c.identity {
            e.value("IsIdentity", "True");
            if i.seed != "1" {
                e.value("IdentitySeed", &i.seed);
            }
            if i.increment != "1" {
                e.value("IdentityIncrement", &i.increment);
            }
            e.flag("IdentityIsNotForReplication", i.not_for_replication);
            if let Some(v) = self.state.identities.get(of).filter(|_| !table_type) {
                e.annotations.push(online("[LastValue]", v));
            }
        }
        e.some("Collation", c.collation.as_ref());
        e.flag("IsRowGuidColumn", c.row_guid);
        e.flag("IsSparse", c.sparse);
        e.flag("IsFileStream", c.filestream);
        e.flag("IsHidden", c.hidden);
        e.some("GeneratedAlwaysType", c.generated.map(|g| if g == Generated::RowStart { 1 } else { 2 }));
        e.some("MaskingFunction", c.masked.as_ref());
        e
    }

    fn table(&mut self, t: &'a Table) {
        let mut e = new("SqlTable", Some(t.name.to_string()));
        e.flag("IsAnsiNullsOn", t.ansi_nulls);
        if let Some(d) = t.memory {
            e.value("IsMemoryOptimized", "True");
            if d == Durability::SchemaOnly {
                e.value("Durability", 1);
            }
        }
        let mut columns: Vec<Element> = t.columns.iter().map(|c| self.column(&t.name, &t.columns, c, false)).collect();
        let memory = t.memory.is_some();
        for (kind, i) in t.primary_key.iter().map(|k| ("SqlPrimaryKeyConstraint", k)).chain(t.uniques.iter().map(|k| ("SqlUniqueConstraint", k))) {
            let mut k = new(kind, i.name.as_ref().map(|n| brackets(&[&t.name.schema, n])));
            let clustered = i.kind == IndexKind::Clustered;
            if clustered != (kind == "SqlPrimaryKeyConstraint") {
                k.value("IsClustered", truth(clustered));
            }
            self.index_parts(&mut k, &t.name, i, "SqlIndexedColumnSpecification");
            k.to("DefiningTable", t.name.to_string());
            let at = i.columns.first().filter(|_| i.columns.len() == 1).map(|c| c.name.as_str());
            if i.name.is_none() || memory {
                self.inline(&mut k, &mut e, &mut columns, &t.columns, at.filter(|_| i.name.is_none()));
            }
            self.out.push(k);
        }
        for c in &t.checks {
            let mut k = new("SqlCheckConstraint", c.name.as_ref().map(|n| brackets(&[&t.name.schema, n])));
            k.script("CheckExpressionScript", c.expression.clone());
            k.flag("IsNotForReplication", c.not_for_replication);
            k.flag("IsDisabled", c.disabled);
            for d in self.depends(&t.name, &t.columns, &c.expression) {
                k.to("CheckExpressionDependencies", d);
            }
            k.to("DefiningTable", t.name.to_string());
            not_trusted(&mut k, c.not_trusted);
            if c.name.is_none() {
                self.inline(&mut k, &mut e, &mut columns, &t.columns, None);
            }
            self.out.push(k);
        }
        for f in &t.foreign_keys {
            let mut k = new("SqlForeignKeyConstraint", f.name.as_ref().map(|n| brackets(&[&t.name.schema, n])));
            if f.on_delete != Action::None {
                k.value("OnDeleteAction", f.on_delete.code());
            }
            if f.on_update != Action::None {
                k.value("OnUpdateAction", f.on_update.code());
            }
            k.flag("IsNotForReplication", f.not_for_replication);
            k.flag("IsDisabled", f.disabled);
            for c in &f.columns {
                k.to("Columns", brackets(&[&t.name.schema, &t.name.name, c]));
            }
            k.to("DefiningTable", t.name.to_string());
            for c in &f.to_columns {
                k.to("ForeignColumns", brackets(&[&f.to.schema, &f.to.name, c]));
            }
            k.to("ForeignTable", f.to.to_string());
            not_trusted(&mut k, f.not_trusted);
            let at = f.columns.first().filter(|_| f.columns.len() == 1).map(|c| c.as_str());
            if f.name.is_none() {
                self.inline(&mut k, &mut e, &mut columns, &t.columns, at);
            }
            self.out.push(k);
        }
        for c in &t.columns {
            let Some(d) = &c.default else { continue };
            let mut k = new("SqlDefaultConstraint", d.name.as_ref().map(|n| brackets(&[&t.name.schema, n])));
            k.script("DefaultExpressionScript", format!("({})", d.expression));
            k.to("DefiningTable", t.name.to_string());
            for d in self.known.named_in(&d.expression, &t.name.schema) {
                k.to("ExpressionDependencies", d.to_string());
            }
            k.to("ForColumn", brackets(&[&t.name.schema, &t.name.name, &c.name]));
            if d.name.is_none() {
                self.inline(&mut k, &mut e, &mut columns, &t.columns, Some(&c.name));
            }
            self.out.push(k);
        }
        for i in &t.indexes {
            self.index(&t.name, i);
            if memory {
                // declared with the table, as they have to be
                self.next += 1;
                let mut a = new("SqlInlineIndexAnnotation", i.name.as_ref().map(|n| brackets(&[&t.name.schema, &t.name.name, n])));
                a.disambiguator = Some(self.next);
                e.annotations.push(a);
                if let Some(x) = self.out.last_mut() {
                    x.attached.push(self.next);
                }
            }
        }
        for x in &t.xml_indexes {
            let mut k = new("SqlXmlIndex", Some(brackets(&[&t.name.schema, &t.name.name, &x.name])));
            k.to("Column", brackets(&[&t.name.schema, &t.name.name, &x.column]));
            k.to("IndexedObject", t.name.to_string());
            match &x.secondary {
                None => k.value("IsPrimary", "True"),
                Some((primary, usage)) => {
                    k.some("PrimaryXmlIndexUsage", XML_USAGES.iter().position(|u| u == usage).map(|i| i + 1));
                    k.to("UsingPrimaryXmlIndex", brackets(&[&t.name.schema, &t.name.name, primary]));
                }
            }
            self.out.push(k);
        }
        for c in columns {
            e.child("Columns", c);
        }
        e.in_schema(&t.name.schema);
        e.place(&crate::sql::home(t).cloned(), &t.name);
        e.compression(&t.compression);
        if let Some(g) = &t.text_filegroup {
            e.to("FilegroupForTextImage", brackets(&[g]));
        }
        if let Some(h) = &t.history {
            // kept for ever; without it SqlPackage turns versioning off and on again
            e.value("RetentionUnit", -1);
            e.to("TemporalSystemVersioningHistoryTable", h.to_string());
        }
        self.out.push(e);
    }

    /// Tie a constraint to where the table's own statement declares it: its column, or the table. One
    /// without a name has to be there, and so does every one of a memory-optimized table.
    fn inline(&mut self, constraint: &mut Element, table: &mut Element, elements: &mut [Element], columns: &[Column], column: Option<&str>) {
        self.next += 1;
        let mut a = new("SqlInlineConstraintAnnotation", None);
        a.disambiguator = Some(self.next);
        constraint.annotations.push(a);
        match column.and_then(|c| columns.iter().position(|x| x.name == c)) {
            Some(i) => elements[i].attached.push(self.next),
            None => table.attached.push(self.next),
        }
    }

    /// What an index and a key have in common.
    fn index_parts(&self, e: &mut Element, on: &Name, i: &Index, column: &'static str) {
        if let IndexKind::Hash(n) = i.kind {
            e.value("BucketCount", n);
        }
        e.some("FillFactor", i.fill_factor);
        e.flag("IsPadded", i.pad);
        e.flag("DoIgnoreDuplicateKey", i.ignore_duplicates);
        for (k, off) in [("DoRecomputeStatistics", i.no_recompute), ("DoAllowRowLocks", i.no_row_locks), ("DoAllowPageLocks", i.no_page_locks)] {
            if off {
                e.value(k, "False");
            }
        }
        e.flag("IsDisabled", i.disabled);
        let of = |c: &str| brackets(&[&on.schema, &on.name, c]);
        let mut specify = |name: &str, descending: bool| {
            let mut s = new(column, None);
            if descending {
                s.value("IsAscending", "False");
            }
            s.to("Column", of(name));
            e.child("ColumnSpecifications", s);
        };
        if i.kind == IndexKind::ClusteredColumnstore {
            // the file names every column
            self.schema.table(&on.schema, &on.name).into_iter().flat_map(|t| &t.columns).for_each(|c| specify(&c.name, false));
        }
        i.columns.iter().for_each(|c| specify(&c.name, c.descending));
        for c in &i.included {
            e.to("IncludedColumns", of(c));
        }
        let home = match self.schema.table(&on.schema, &on.name) {
            Some(t) => crate::sql::home(t),
            None => crate::sql::view_home(self.schema, on),
        };
        match (&i.place, home) {
            // an index that names no filegroup is where its table is
            (None, Some(_)) => e.built_in("Filegroup", brackets(&[crate::sql::PRIMARY])),
            _ => e.place(&i.place, on),
        }
        e.compression(&i.compression);
    }

    fn index(&mut self, on: &Name, i: &Index) {
        let columnstore = matches!(i.kind, IndexKind::Columnstore | IndexKind::ClusteredColumnstore);
        let name = i.name.as_ref().map(|n| brackets(&[&on.schema, &on.name, n]));
        let mut e = new(if columnstore { "SqlColumnStoreIndex" } else { "SqlIndex" }, name);
        e.flag("IsClustered", matches!(i.kind, IndexKind::Clustered | IndexKind::ClusteredColumnstore));
        e.flag("IsUnique", i.unique);
        if let Some(f) = &i.filter {
            e.script("FilterPredicate", format!("({f})"));
            for d in self.schema.table(&on.schema, &on.name).map(|t| self.depends(on, &t.columns, f)).unwrap_or_default() {
                e.to("BodyDependencies", d);
            }
        }
        self.index_parts(&mut e, on, i, "SqlIndexedColumnSpecification");
        e.to("IndexedObject", on.to_string());
        self.out.push(e);
    }

    fn table_type(&mut self, t: &TableType) {
        let mut e = new("SqlTableType", Some(t.name.to_string()));
        e.flag("IsMemoryOptimized", t.memory_optimized);
        for c in &t.columns {
            e.child("Columns", self.column(&t.name, &t.columns, c, true));
        }
        for (i, is_primary) in t.primary_key.iter().map(|k| (k, true)).chain(t.uniques.iter().map(|k| (k, false))) {
            let mut k = new(if is_primary { "SqlTableTypePrimaryKeyConstraint" } else { "SqlTableTypeUniqueConstraint" }, None);
            let clustered = i.kind == IndexKind::Clustered;
            // always written when clustered, or SqlPackage makes the type again
            if clustered || (is_primary && !t.memory_optimized) {
                k.value("IsClustered", truth(clustered));
            }
            self.index_parts(&mut k, &t.name, i, "SqlTableTypeIndexedColumnSpecification");
            e.child("Constraints", k);
        }
        for c in &t.checks {
            let mut k = new("SqlTableTypeCheckConstraint", None);
            k.script("CheckExpressionScript", c.expression.clone());
            for d in self.depends(&t.name, &t.columns, &c.expression) {
                k.to("CheckExpressionDependencies", d);
            }
            e.child("Constraints", k);
        }
        for c in &t.columns {
            if let Some(d) = &c.default {
                let mut k = new("SqlTableTypeDefaultConstraint", None);
                k.script("DefaultExpressionScript", format!("({})", d.expression));
                k.to("ForColumn", brackets(&[&t.name.schema, &t.name.name, &c.name]));
                e.child("Constraints", k);
            }
        }
        for i in &t.indexes {
            let mut k = new("SqlTableTypeIndex", i.name.as_ref().map(|n| brackets(&[&t.name.schema, &t.name.name, n])));
            k.flag("IsClustered", i.kind == IndexKind::Clustered);
            k.flag("IsUnique", i.unique);
            self.index_parts(&mut k, &t.name, i, "SqlTableTypeIndexedColumnSpecification");
            // without this, SqlPackage makes the type without the index
            self.next += 1;
            let mut a = new("SqlInlineIndexAnnotation", k.name.clone());
            a.disambiguator = Some(self.next);
            k.annotations.push(a);
            e.attached.push(self.next);
            e.child("Indexes", k);
        }
        e.in_schema(&t.name.schema);
        self.out.push(e);
    }

    fn module(&mut self, m: &'a Module) {
        let Some(p) = refs::parts(m) else {
            self.leave("module whose text could not be read");
            return;
        };
        let kind = match m.kind {
            ModuleKind::View => "SqlView",
            ModuleKind::Procedure => "SqlProcedure",
            ModuleKind::ScalarFunction => "SqlScalarFunction",
            ModuleKind::InlineFunction => "SqlInlineTableValuedFunction",
            ModuleKind::TableFunction => "SqlMultiStatementTableValuedFunction",
            ModuleKind::Trigger => "SqlDmlTrigger",
            ModuleKind::DatabaseTrigger => "SqlDatabaseDdlTrigger",
        };
        let function = matches!(m.kind, ModuleKind::ScalarFunction | ModuleKind::InlineFunction | ModuleKind::TableFunction);
        let view = m.kind == ModuleKind::View;
        let name = if m.kind == ModuleKind::DatabaseTrigger { brackets(&[&m.name.name]) } else { m.name.to_string() };
        let mut e = new(kind, Some(name.clone()));
        if m.kind == ModuleKind::DatabaseTrigger {
            for event in &p.events {
                let Some((_, n)) = EVENTS.iter().find(|(e, _)| e == event) else {
                    // a group of events; no file has shown how it is written
                    self.leave("trigger on the database for a group of events");
                    return;
                };
                let mut t = new("SqlTriggerEventTypeSpecifier", None);
                t.value("EventType", n);
                e.child("EventType", t);
            }
        }
        let body = Value::Body { text: m.definition[p.header..p.footer].to_string(), quoted_identifiers: m.quoted_identifier, ansi_nulls: m.ansi_nulls };
        let note = note(&m.definition, &p);
        if function {
            let mut inside = new("SqlScriptFunctionImplementation", None);
            inside.properties.push(("BodyScript", body));
            inside.annotations.push(note);
            e.child("FunctionBody", inside);
        } else {
            e.properties.push((if view { "QueryScript" } else { "BodyScript" }, body));
            e.annotations.push(note);
        }
        e.flag("IsNativeCompiled", p.native);
        e.flag("IsSchemaBound", p.schema_bound);
        e.flag("IsAnsiNullsOn", m.ansi_nulls);
        if !m.quoted_identifier {
            e.value("IsQuotedIdentifierOn", "False");
        }
        match p.runs_as.as_deref() {
            None => {}
            Some(w) if w.eq_ignore_ascii_case("CALLER") => {}
            Some(w) => {
                e.value("IsCaller", "False");
                if w.eq_ignore_ascii_case("OWNER") {
                    e.value("IsOwner", "True");
                } else if !w.eq_ignore_ascii_case("SELF") {
                    e.principal("User", w);
                }
            }
        }
        for c in &m.columns {
            e.child("Columns", new("SqlComputedColumn", Some(format!("{name}.{}", brackets(&[c])))));
        }
        for x in &p.parameters {
            let mut k = new("SqlSubroutineParameter", Some(format!("{name}.{}", brackets(&[&x.name]))));
            if let Some(d) = &x.default {
                k.script("DefaultExpressionScript", d.clone());
            }
            k.flag("IsOutput", x.output);
            k.flag("IsReadOnly", x.read_only);
            k.child("Type", self.type_specifier(&x.data_type));
            e.child("Parameters", k);
        }
        if let Some(r) = &p.returns {
            e.child("Type", self.type_specifier(r));
        }
        if let Some((variable, columns)) = &p.table {
            e.value("ReturnTableVariable", variable);
            for c in columns {
                e.child("Columns", self.column(&m.name, columns, c, false));
            }
        }
        if matches!(m.kind, ModuleKind::Trigger | ModuleKind::DatabaseTrigger) {
            for (k, event) in [("IsInsertTrigger", "INSERT"), ("IsUpdateTrigger", "UPDATE"), ("IsDeleteTrigger", "DELETE")] {
                e.flag(k, p.events.iter().any(|x| x == event));
            }
            e.value("SqlTriggerType", match m.kind {
                ModuleKind::DatabaseTrigger => 1,
                _ if p.instead_of => 3,
                _ => 2,
            });
            e.flag("IsDisabled", m.disabled);
        }
        if let Some(on) = &m.parent {
            e.to("Parent", on.to_string());
        } else if m.kind != ModuleKind::DatabaseTrigger {
            e.in_schema(&m.name.schema);
        }
        for d in self.module_depends(m, &p) {
            e.to(if view { "QueryDependencies" } else { "BodyDependencies" }, d);
        }
        self.out.push(e);
    }

    /// The objects a module names, the columns of theirs it can mean, and its parameters.
    fn module_depends(&self, m: &Module, p: &Parts) -> Vec<String> {
        let named = self.known.named_in(&m.definition, &m.name.schema);
        let words = refs::words(&m.definition);
        let mut out = Vec::new();
        for n in named.iter().filter(|n| **n != m.name) {
            out.push(n.to_string());
            for c in self.schema.table(&n.schema, &n.name).into_iter().flat_map(|t| &t.columns) {
                if words.contains(&c.name.to_lowercase()) {
                    out.push(brackets(&[&n.schema, &n.name, &c.name]));
                }
            }
        }
        let body = &m.definition[p.header..];
        out.extend(p.parameters.iter().filter(|x| body.contains(&x.name)).map(|x| format!("{}.{}", m.name, brackets(&[&x.name]))));
        out
    }

    fn principals(&mut self) {
        let s = self.schema;
        let mut logins = BTreeSet::new();
        for u in &s.users {
            let mut e = new("SqlUser", Some(brackets(&[&u.name])));
            if let Some(l) = &u.login {
                e.script("LoginIdentifierScript", brackets(&[l]));
                e.to("Login", brackets(&[l]));
                logins.insert(l);
            }
            if u.sign_in != SignIn::None {
                e.value("AuthenticationType", u.sign_in.code());
            } else if u.login.is_none() {
                e.value("IsWithoutLogin", "True");
            }
            if let Some(d) = &u.default_schema {
                e.principal("DefaultSchema", d);
            }
            self.out.push(e);
        }
        for l in logins {
            // on the server, but what a user refers to has to be in the file
            let mut e = new("SqlLogin", Some(brackets(&[l])));
            e.annotations.push(new("GloballyScoped", None));
            self.out.push(e);
        }
        for m in &s.members {
            let mut e = new("SqlRoleMembership", None);
            e.principal("Member", &m.member);
            e.principal("Role", &m.role);
            self.out.push(e);
        }
        for p in &s.permissions {
            self.permission(p);
        }
    }

    fn permission(&mut self, p: &Permission) {
        let Some((word, code)) = PERMISSIONS.iter().find(|(w, _)| crate::text::spaced(w) == p.permission) else {
            return self.leave("permission without a known number");
        };
        let state = match p.state {
            PermissionState::Grant | PermissionState::GrantWithGrantOption => "Grant",
            PermissionState::Deny => "Deny",
        };
        let path: Vec<&str> = p.on.path.iter().map(|s| s.as_str()).collect();
        if !path.is_empty() && !self.exists(&p.on) {
            return self.leave("permission on something the file does not have");
        }
        let mut name = vec![format!("{state}.{word}.{}", p.on.kind), p.to.clone(), "dbo".into()];
        name.extend(p.on.path.iter().cloned());
        let mut e = new("SqlPermissionStatement", Some(brackets(&name.iter().map(|s| s.as_str()).collect::<Vec<_>>())));
        if p.state == PermissionState::Deny {
            // without it SqlPackage grants, whatever the name says
            e.value("PermissionAction", 1);
        }
        e.flag("IsWithGrantOption", p.state == PermissionState::GrantWithGrantOption);
        e.value("Permission", code);
        e.principal("Grantee", &p.to);
        match path.as_slice() {
            [] => e.entry("SecuredObject", Entry::Database),
            [schema] => e.principal("SecuredObject", schema),
            _ => e.to("SecuredObject", brackets(&path)),
        }
        self.out.push(e);
    }

    fn property(&mut self, p: &Property) {
        let kind = match p.on.kind.as_str() {
            "Table" => "SqlTableBase",
            "Index" => "SqlIndexBase",
            "Database" => "SqlDatabaseOptions",
            "Parameter" => "SqlSubroutineParameter",
            "Trigger" => "SqlDmlTrigger",
            "Type" => "SqlType",
            "Column" => "SqlColumn",
            "View" => "SqlView",
            "Procedure" => "SqlProcedure",
            "Function" => "SqlFunction",
            "Constraint" => "SqlConstraint",
            "Schema" => "SqlSchema",
            "Filegroup" => "SqlFilegroup",
            "XmlSchemaCollection" => "SqlXmlSchemaCollection",
            "Synonym" => "SqlSynonym",
            "Sequence" => "SqlSequence",
            "PartitionScheme" => "SqlPartitionScheme",
            "PartitionFunction" => "SqlPartitionFunction",
            _ => return self.leave("extended property on a kind of object no file has shown"),
        };
        if !self.exists(&p.on) {
            return self.leave("extended property on something the file does not have");
        }
        if let ("Index", [schema, table, name]) = (p.on.kind.as_str(), p.on.path.as_slice()) {
            // the model has the key and not its index, and one reference to what is not there makes the file unreadable
            if self.schema.table(schema, table).is_some_and(|t| t.primary_key.iter().chain(&t.uniques).any(|k| k.name.as_ref() == Some(name))) {
                return self.leave("extended property on the index of a key");
            }
        }
        let path: Vec<&str> = p.on.path.iter().map(|s| s.as_str()).collect();
        let name = brackets(&[&[kind][..], &path, &[&p.name]].concat());
        let mut e = new("SqlExtendedProperty", Some(name));
        e.script("Value", quoted(&p.value));
        match path.as_slice() {
            [] => e.entry("Host", Entry::Database),
            [one] if kind == "SqlSchema" => e.principal("Host", one),
            _ => e.to("Host", brackets(&path)),
        }
        self.out.push(e);
    }

    /// A reference to what is not there would make the whole file unreadable.
    fn exists(&self, on: &Host) -> bool {
        crate::publish::exists(self.schema, on)
    }
}

/// How a module's text was cut up.
fn note(definition: &str, p: &Parts) -> Element {
    let long = |s: &str| crlf(s).encode_utf16().count();
    let mut a = new("SysCommentsObjectAnnotation", None);
    let before = long(&definition[..p.create]);
    if before > 0 {
        a.value("CreateOffset", before);
    }
    a.value("Length", long(definition));
    a.value("StartLine", 1);
    a.value("StartColumn", 1);
    a.value("HeaderContents", crlf(&definition[..p.header]));
    if p.footer < definition.len() {
        a.value("FooterContents", crlf(&definition[p.footer..]));
    }
    a
}

fn not_trusted(e: &mut Element, not: bool) {
    if not {
        e.annotations.push(new("IsNotTrustedPropertyAnnotation", None));
    }
}

fn number(t: &DataType) -> bool {
    ["int", "bigint", "smallint", "tinyint", "decimal", "numeric", "float", "real", "money", "smallmoney", "bit"].contains(&t.name.as_str())
}

/// What a type takes in its parentheses.
fn facets(e: &mut Element, t: &DataType) {
    match t.length {
        Some(Length::Max) => e.value("IsMax", "True"),
        Some(Length::Of(n)) => e.value(if t.name == "vector" && t.schema.is_none() { "Dimension" } else { "Length" }, n),
        None => {}
    }
    e.some("Precision", t.precision);
    e.some("Scale", t.scale.filter(|s| *s != 0));
}

fn built_in_type(name: &str) -> String {
    match name {
        "sysname" | "geography" | "geometry" | "hierarchyid" => brackets(&["sys", name]),
        _ => brackets(&[name]),
    }
}

/// `sys.trigger_event_types`: the events a trigger on a database is usually for.
const EVENTS: &[(&str, u32)] = &[
    ("CREATE_TABLE", 21), ("ALTER_TABLE", 22), ("DROP_TABLE", 23), ("CREATE_INDEX", 24), ("ALTER_INDEX", 25), ("DROP_INDEX", 26), ("CREATE_STATISTICS", 27), ("UPDATE_STATISTICS", 28),
    ("DROP_STATISTICS", 29), ("CREATE_SYNONYM", 34), ("DROP_SYNONYM", 36), ("CREATE_VIEW", 41), ("ALTER_VIEW", 42), ("DROP_VIEW", 43), ("CREATE_PROCEDURE", 51), ("ALTER_PROCEDURE", 52),
    ("DROP_PROCEDURE", 53), ("CREATE_FUNCTION", 61), ("ALTER_FUNCTION", 62), ("DROP_FUNCTION", 63), ("CREATE_TRIGGER", 71), ("ALTER_TRIGGER", 72), ("DROP_TRIGGER", 73), ("CREATE_TYPE", 91),
    ("DROP_TYPE", 93), ("CREATE_ASSEMBLY", 101), ("ALTER_ASSEMBLY", 102), ("DROP_ASSEMBLY", 103), ("CREATE_USER", 131), ("ALTER_USER", 132), ("DROP_USER", 133), ("CREATE_ROLE", 134),
    ("ALTER_ROLE", 135), ("DROP_ROLE", 136), ("CREATE_SCHEMA", 141), ("ALTER_SCHEMA", 142), ("DROP_SCHEMA", 143), ("GRANT_DATABASE", 170), ("DENY_DATABASE", 171), ("REVOKE_DATABASE", 172),
    ("CREATE_XML_INDEX", 206), ("ADD_ROLE_MEMBER", 207), ("DROP_ROLE_MEMBER", 208), ("ALTER_EXTENDED_PROPERTY", 211), ("CREATE_EXTENDED_PROPERTY", 222), ("DROP_EXTENDED_PROPERTY", 233),
    ("RENAME", 241), ("CREATE_SPATIAL_INDEX", 274), ("CREATE_SEQUENCE", 303), ("ALTER_SEQUENCE", 304), ("DROP_SEQUENCE", 305), ("CREATE_SECURITY_POLICY", 312), ("ALTER_SECURITY_POLICY", 313),
    ("DROP_SECURITY_POLICY", 314),
];

/// DacFx's `PermissionType`, less what is only for a server.
const PERMISSIONS: &[(&str, u32)] = &[
    ("Insert", 1), ("Select", 2), ("Update", 3), ("Delete", 4), ("References", 5), ("CreateDefault", 7), ("CreateFunction", 8), ("CreateProcedure", 9), ("CreateRule", 10), ("CreateTable", 11),
    ("CreateView", 12), ("BackupDatabase", 13), ("BackupLog", 14), ("Alter", 1001), ("AlterAnyApplicationRole", 1002), ("AlterAnyAssembly", 1003), ("AlterAnyAsymmetricKey", 1004),
    ("AlterAnyCertificate", 1005), ("AlterAnyContract", 1007), ("AlterAnyDatabaseDdlTrigger", 1010), ("AlterAnyDatabaseEventNotification", 1011), ("AlterAnyDataspace", 1012),
    ("AlterAnyFulltextCatalog", 1015), ("AlterAnyMessageType", 1018), ("AlterAnyRemoteServiceBinding", 1019), ("AlterAnyRole", 1020), ("AlterAnyRoute", 1021), ("AlterAnySchema", 1022),
    ("AlterAnyService", 1023), ("AlterAnySymmetricKey", 1024), ("AlterAnyUser", 1025), ("Authenticate", 1030), ("Checkpoint", 1034), ("Connect", 1035), ("ConnectReplication", 1036), ("Control", 1038),
    ("CreateAggregate", 1040), ("CreateAssembly", 1042), ("CreateAsymmetricKey", 1043), ("CreateCertificate", 1044), ("CreateContract", 1045), ("CreateDatabaseDdlEventNotification", 1047),
    ("CreateFulltextCatalog", 1051), ("CreateMessageType", 1053), ("CreateQueue", 1055), ("CreateRemoteServiceBinding", 1056), ("CreateRole", 1057), ("CreateRoute", 1058), ("CreateSchema", 1060),
    ("CreateService", 1061), ("CreateSymmetricKey", 1062), ("CreateSynonym", 1063), ("CreateType", 1066), ("CreateXmlSchemaCollection", 1068), ("Execute", 1070), ("Impersonate", 1072),
    ("Receive", 1074), ("Send", 1077), ("Showplan", 1078), ("SubscribeQueryNotifications", 1080), ("TakeOwnership", 1081), ("ViewChangeTracking", 1086), ("ViewDatabaseState", 1087),
    ("ViewDefinition", 1088), ("AlterAnyDatabaseAudit", 1091), ("CreateSequence", 1093), ("AlterAnyDatabaseEventSession", 1098), ("AlterAnySecurityPolicy", 1102), ("AlterAnyColumnEncryptionKey", 1103),
    ("AlterAnyColumnMasterKey", 1104), ("Unmask", 1105), ("AlterAnyMask", 1106), ("ViewAnyColumnMasterKeyDefinition", 1107), ("ViewAnyColumnEncryptionKeyDefinition", 1108),
    ("AlterAnyExternalDataSource", 1109), ("AlterAnyExternalFileFormat", 1110), ("AlterAnyDatabaseScopedConfiguration", 1111), ("AlterAnySensitivityClassification", 1112),
    ("ViewAnySensitivityClassification", 1113), ("KillDatabaseConnection", 1114), ("ExecuteAnyExternalScript", 1115), ("AdministerDatabaseBulkOperations", 1116), ("AlterAnyExternalLanguage", 1118),
    ("AlterAnyExternalLibrary", 1119), ("CreateUser", 1122), ("ViewDatabaseSecurityState", 1123), ("ViewDatabasePerformanceState", 1124), ("ViewSecurityDefinition", 1125),
    ("ViewCryptographicallySecuredDefinition", 1126), ("ViewLedgerContent", 1129), ("ViewPerformanceDefinition", 1162),
];
