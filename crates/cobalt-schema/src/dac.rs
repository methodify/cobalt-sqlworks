//! Reads the `model.xml` of a dacpac or a bacpac: DacFx's serialised model, a flat list of
//! elements with properties, and relationships to other elements by name.
//!
//! The format has no public description. What is here was learned from files Microsoft's tools
//! wrote; a property or a relationship nobody has met yet ends up in [`Reading::unread`].

use crate::sql::PRIMARY;
use crate::text::{expression, literal, name_parts, script, spaced};
use crate::{model::*, Error, Reading, Result};
use quick_xml::events::{BytesStart, Event};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Read, Seek};

/// Read the schema in a `.dacpac` or a `.bacpac`.
pub fn read_package(file: impl Read + Seek) -> Result<Reading> {
    let mut zip = zip::ZipArchive::new(file).map_err(|e| Error::Package(e.to_string()))?;
    let model = zip.by_name("model.xml").map_err(|_| Error::Package("it has no model.xml".into()))?;
    read_model(BufReader::new(model))
}

/// Read a `model.xml`. One element at a time is in memory.
pub fn read_model(xml: impl BufRead) -> Result<Reading> {
    let mut r = quick_xml::Reader::from_reader(xml);
    let (mut b, mut buf) = (Builder::default(), Vec::new());
    let mut in_model = false;
    loop {
        match r.read_event_into(&mut buf).map_err(bad)? {
            Event::Start(e) if e.local_name().as_ref() == "DataSchemaModel" => {
                b.level = level(&attribute(&e, "DspName")?.unwrap_or_default());
                in_model = true;
            }
            Event::Start(e) if e.local_name().as_ref() == "Element" => {
                let e = element(&mut r, &e, 0)?;
                b.add(e);
            }
            Event::Empty(e) if e.local_name().as_ref() == "Element" => b.add(Element::new(&e)?),
            // the header of a file compiled from a project
            Event::Empty(e) if e.local_name().as_ref() == "Metadata" && attribute(&e, "Name")?.as_deref() == Some("QuotedIdentifier") => {
                b.quoted_identifiers = attribute(&e, "Value")?.is_some_and(|v| v.eq_ignore_ascii_case("true"));
            }
            Event::Eof if in_model => break,
            Event::Eof => return Err(Error::Xml("it has no DataSchemaModel".into())),
            _ => {}
        }
        buf.clear();
    }
    Ok(b.finish())
}

/// The compatibility level a schema provider stands for: `…Sql130DatabaseSchemaProvider`. Azure's
/// has no number.
fn level(provider: &str) -> u32 {
    let name = provider.rsplit('.').next().unwrap_or_default();
    let digits: String = name.trim_start_matches("Sql").chars().take_while(char::is_ascii_digit).collect();
    digits.parse().unwrap_or(0)
}

fn bad(e: impl std::fmt::Display) -> Error {
    Error::Xml(e.to_string())
}

fn attribute(e: &BytesStart<'_>, name: &str) -> Result<Option<String>> {
    match e.try_get_attribute(name).map_err(bad)? {
        Some(a) => Ok(Some(unescape(&&a.value)?)),
        None => Ok(None),
    }
}

fn unescape(s: &str) -> Result<String> {
    Ok(quick_xml::escape::unescape(s).map_err(bad)?.into_owned())
}

// ------------------------------------------------------------------------------ the XML

#[derive(Debug, Default)]
struct Element {
    kind: String,
    name: Option<String>,
    properties: BTreeMap<String, Script>,
    relationships: BTreeMap<String, Vec<Entry>>,
    annotations: Vec<Element>,
}

/// A property's value; a script says how it was compiled.
#[derive(Debug, Default)]
struct Script {
    text: String,
    quoted_identifiers: Option<bool>,
}

#[derive(Debug)]
enum Entry {
    Element(Element),
    /// The name; empty for a reference to something without one.
    Reference(String),
}

impl Element {
    fn new(e: &BytesStart<'_>) -> Result<Element> {
        Ok(Element { kind: attribute(e, "Type")?.unwrap_or_default(), name: attribute(e, "Name")?, ..Default::default() })
    }

    fn text(&mut self, name: &str) -> Option<String> {
        self.properties.remove(name).map(|s| s.text)
    }

    fn flag(&mut self, name: &str) -> Option<bool> {
        self.text(name).map(|v| v.eq_ignore_ascii_case("true"))
    }

    fn number<T: std::str::FromStr>(&mut self, name: &str) -> Option<T> {
        self.text(name).and_then(|v| v.parse().ok())
    }

    fn elements(&mut self, name: &str) -> Vec<Element> {
        self.relationships.remove(name).unwrap_or_default().into_iter().filter_map(|e| if let Entry::Element(e) = e { Some(e) } else { None }).collect()
    }

    fn element(&mut self, name: &str) -> Option<Element> {
        self.elements(name).into_iter().next()
    }

    fn references(&mut self, name: &str) -> Vec<String> {
        self.relationships.remove(name).unwrap_or_default().into_iter().filter_map(|e| if let Entry::Reference(r) = e { Some(r) } else { None }).collect()
    }

    /// Forget a property that says what is the case without it.
    fn unless(&mut self, name: &str, usual: &str) -> &mut Element {
        if self.properties.get(name).is_some_and(|v| v.text.eq_ignore_ascii_case(usual)) {
            self.properties.remove(name);
        }
        self
    }

    fn reference(&mut self, name: &str) -> Option<String> {
        self.references(name).into_iter().next()
    }

    /// The last part of what it refers to: a column's own name, a filegroup.
    fn last(&mut self, name: &str) -> Option<String> {
        self.reference(name).map(|r| last(&r))
    }

    fn lasts(&mut self, name: &str) -> Vec<String> {
        self.references(name).iter().map(|r| last(r)).collect()
    }

    /// What the server said when the file was made: `[LastValue]`.
    fn online(&self, name: &str) -> Option<String> {
        let a = self.annotations.iter().find(|a| a.kind == "OnlinePropertyAnnotation" && a.name.as_deref() == Some(name))?;
        a.properties.get("Value").map(|v| v.text.clone())
    }

    fn annotation(&mut self, kind: &str) -> Option<Element> {
        let i = self.annotations.iter().position(|a| a.kind == kind)?;
        Some(self.annotations.remove(i))
    }

    fn own_name(&self) -> Name {
        self.name.as_deref().map(two).unwrap_or_default()
    }

    /// The last part of its own name.
    fn own_last(&self) -> Option<String> {
        self.name.as_deref().map(last)
    }

    /// Where the file says its rows are, `PRIMARY` too; `places` settles the rest.
    fn place(&mut self) -> Option<Place> {
        let (scheme, column) = (self.last("PartitionScheme"), self.last("PartitionColumn"));
        let filegroup = self.last("Filegroup");
        match (scheme, column) {
            (Some(scheme), Some(column)) => Some(Place::Partitioned { scheme, column }),
            _ => filegroup.map(Place::Filegroup),
        }
    }
}

fn last(name: &str) -> String {
    name_parts(name).pop().unwrap_or_default()
}

fn two(name: &str) -> Name {
    let mut p = name_parts(name).into_iter();
    match (p.next(), p.next()) {
        (Some(s), Some(n)) => Name::new(s, n),
        (Some(n), None) => Name::new("", n),
        _ => Name::default(),
    }
}

/// `[schema].[table]` of `[schema].[table].[column]`.
fn owner_and_last(name: &str) -> (Name, String) {
    (two(name), last(name))
}

/// Real files go six deep.
const DEEPEST: u32 = 32;

/// The rest of an element whose start tag is `start`.
fn element<R: BufRead>(r: &mut quick_xml::Reader<R>, start: &BytesStart<'_>, depth: u32) -> Result<Element> {
    if depth > DEEPEST {
        return Err(Error::Xml("its elements are nested too deeply".into()));
    }
    let mut e = Element::new(start)?;
    let mut buf = Vec::new();
    loop {
        match r.read_event_into(&mut buf).map_err(bad)? {
            Event::Empty(c) => match c.local_name().as_ref() {
                "Property" => {
                    let name = attribute(&c, "Name")?.unwrap_or_default();
                    e.properties.insert(name, Script { text: attribute(&c, "Value")?.unwrap_or_default(), quoted_identifiers: None });
                }
                "Relationship" => {
                    e.relationships.insert(attribute(&c, "Name")?.unwrap_or_default(), Vec::new());
                }
                "Annotation" => e.annotations.push(Element::new(&c)?),
                _ => {}
            },
            Event::Start(c) => match c.local_name().as_ref() {
                "Property" => {
                    let name = attribute(&c, "Name")?.unwrap_or_default();
                    let value = property(r)?;
                    e.properties.insert(name, value);
                }
                "Relationship" => {
                    let name = attribute(&c, "Name")?.unwrap_or_default();
                    let entries = relationship(r, depth)?;
                    e.relationships.insert(name, entries);
                }
                "Annotation" => e.annotations.push(element(r, &c, depth + 1)?),
                _ => {
                    let end = c.name().as_ref().to_string();
                    r.read_to_end_into(quick_xml::name::QName(&end), &mut Vec::new()).map_err(bad)?;
                }
            },
            Event::End(_) => return Ok(e),
            Event::Eof => return Err(Error::Xml("it ends in the middle".into())),
            _ => {}
        }
        buf.clear();
    }
}

/// `<Value><![CDATA[…]]></Value></Property>`
fn property<R: BufRead>(r: &mut quick_xml::Reader<R>) -> Result<Script> {
    let (mut s, mut buf) = (Script::default(), Vec::new());
    let mut inside = false;
    loop {
        match r.read_event_into(&mut buf).map_err(bad)? {
            Event::Start(c) | Event::Empty(c) if c.local_name().as_ref() == "Value" => {
                s.quoted_identifiers = attribute(&c, "QuotedIdentifiers")?.map(|v| v.eq_ignore_ascii_case("true"));
                inside = true;
            }
            Event::CData(t) if inside => s.text.push_str(&&t),
            Event::Text(t) if inside => s.text.push_str(&&t),
            Event::GeneralRef(g) if inside => s.text.push_str(&unescape(&format!("&{};", &*g))?),
            Event::End(c) if c.local_name().as_ref() == "Value" => inside = false,
            Event::End(c) if c.local_name().as_ref() == "Property" => return Ok(s),
            Event::Eof => return Err(Error::Xml("it ends in the middle".into())),
            _ => {}
        }
        buf.clear();
    }
}

fn relationship<R: BufRead>(r: &mut quick_xml::Reader<R>, depth: u32) -> Result<Vec<Entry>> {
    let (mut out, mut buf) = (Vec::new(), Vec::new());
    loop {
        match r.read_event_into(&mut buf).map_err(bad)? {
            Event::Start(c) if c.local_name().as_ref() == "Element" => out.push(Entry::Element(element(r, &c, depth + 1)?)),
            Event::Empty(c) if c.local_name().as_ref() == "Element" => out.push(Entry::Element(Element::new(&c)?)),
            Event::Start(c) | Event::Empty(c) if c.local_name().as_ref() == "References" => out.push(Entry::Reference(attribute(&c, "Name")?.unwrap_or_default())),
            Event::End(c) if c.local_name().as_ref() == "Relationship" => return Ok(out),
            Event::Eof => return Err(Error::Xml("it ends in the middle".into())),
            _ => {}
        }
        buf.clear();
    }
}

// ---------------------------------------------------------------------------- the model

/// What follows from the rest of the element, or from the text of a module.
const DERIVED: &[&str] = &[
    "Schema", "BodyDependencies", "QueryDependencies", "ExpressionDependencies", "CheckExpressionDependencies", "DynamicObjects", "IsAnsiNullsOn", "IsQuotedIdentifierOn", "IsAutoGeneratedHistoryTable", "Online",
];
/// What a module's text already says.
const IN_TEXT: &[&str] =
    &["Columns", "Parameters", "Type", "IsCaller", "IsOwner", "IsSchemaBound", "IsNativeCompiled", "ReturnTableVariable", "DoReturnNullForNullInput", "SqlTriggerType", "IsInsertTrigger", "IsUpdateTrigger", "IsDeleteTrigger", "User", "EventType"];
/// How DacFx wrote or found the object, not what it is.
const NOTES: &[&str] = &["SqlInlineConstraintAnnotation", "SqlInlineIndexAnnotation", "OnlinePropertyAnnotation", "SysCommentsObjectAnnotation", "ResolvableAnnotation", "PersistedResolvableAnnotation"];

/// What a secondary XML index is for, in the order of DacFx's numbers, from 1.
pub(crate) const XML_USAGES: [&str; 3] = ["PATH", "PROPERTY", "VALUE"];

#[derive(Default)]
struct Builder {
    out: Reading,
    level: u32,
    /// What a module that says nothing was compiled with.
    quoted_identifiers: bool,
    /// Constraints and indexes come before or after their table; they join it at the end.
    keys: Vec<(Name, Index)>,
    uniques: Vec<(Name, Index)>,
    checks: Vec<(Name, Check)>,
    foreign: Vec<(Name, ForeignKey)>,
    defaults: Vec<(Name, String, DefaultConstraint)>,
    indexes: Vec<(Name, Index)>,
    xml_indexes: Vec<(Name, XmlIndex)>,
    default_filegroup: Option<String>,
}

impl Builder {
    /// Count what of `e` was not read.
    fn rest(&mut self, e: Element, known: &[&str]) {
        for k in e.properties.keys().chain(e.relationships.keys()) {
            if !DERIVED.contains(&k.as_str()) && !known.contains(&k.as_str()) {
                self.out.miss(format!("{}.{k}", e.kind));
            }
        }
        for a in &e.annotations {
            if !NOTES.contains(&a.kind.as_str()) {
                self.out.miss(format!("{}.{}", e.kind, a.kind));
            }
        }
    }

    fn add(&mut self, mut e: Element) {
        let kind = e.kind.clone();
        match kind.as_str() {
            "SqlDatabaseOptions" => self.options(e),
            "SqlFilegroup" => {
                let g = Filegroup { name: e.own_last().unwrap_or_default(), memory_optimized: e.flag("ContainsMemoryOptimizedData") == Some(true) };
                self.out.schema.filegroups.push(g);
                self.rest(e, &[]);
            }
            "SqlPartitionFunction" => {
                let parameter = e.element("ParameterType").map(|t| self.data_type(t)).unwrap_or_default();
                let boundaries = e.elements("BoundaryValues").into_iter().filter_map(|mut v| v.text("ExpressionScript")).map(|v| literal(&expression(&v))).collect();
                let f = PartitionFunction { name: e.own_last().unwrap_or_default(), parameter, right: e.number("Range") == Some(2u8), boundaries };
                self.out.schema.partition_functions.push(f);
                self.rest(e, &[]);
            }
            "SqlPartitionScheme" => {
                let filegroups = e.elements("Filegroups").into_iter().filter_map(|mut f| f.last("Filegroup")).collect();
                let s = PartitionScheme { name: e.own_last().unwrap_or_default(), function: e.last("PartitionFunction").unwrap_or_default(), filegroups };
                self.out.schema.partition_schemes.push(s);
                self.rest(e, &[]);
            }
            "SqlSchema" | "SqlRole" => {
                let o = Owned { name: e.own_last().unwrap_or_default(), owner: e.last("Authorizer").unwrap_or_else(|| "dbo".into()) };
                if kind == "SqlSchema" { &mut self.out.schema.schemas } else { &mut self.out.schema.roles }.push(o);
                self.rest(e, &[]);
            }
            "SqlUserDefinedDataType" => {
                let base = self.data_type_of(&mut e);
                let t = AliasType { name: e.own_name(), base, nullable: e.flag("IsNullable").unwrap_or(true) };
                self.out.schema.alias_types.push(t);
                self.rest(e, &[]);
            }
            "SqlTableType" => self.table_type(e),
            "SqlXmlSchemaCollection" => {
                let xsd = e.text("SchemaExpression").map(|s| literal(&s)).unwrap_or_default();
                self.out.schema.xml_schemas.push(XmlSchemas { name: e.own_name(), xsd });
                self.rest(e, &[]);
            }
            "SqlSequence" => {
                self.sequence_state(&e);
                self.sequence(e)
            }
            "SqlTable" => self.table(e),
            "SqlPrimaryKeyConstraint" | "SqlUniqueConstraint" => {
                let on = e.reference("DefiningTable").map(|t| two(&t)).unwrap_or_default();
                let primary = kind == "SqlPrimaryKeyConstraint";
                let index = self.index(&mut e, primary);
                if primary { &mut self.keys } else { &mut self.uniques }.push((on, Index { unique: true, ..index }));
                self.rest(e, &[]);
            }
            "SqlIndex" | "SqlColumnStoreIndex" => {
                let on = e.reference("IndexedObject").map(|t| two(&t)).unwrap_or_default();
                let index = self.index(&mut e, false);
                self.indexes.push((on, index));
                self.rest(e, &[]);
            }
            "SqlXmlIndex" => {
                let on = e.reference("IndexedObject").map(|t| two(&t)).unwrap_or_default();
                let usage = e.number::<usize>("PrimaryXmlIndexUsage").and_then(|n| XML_USAGES.get(n.wrapping_sub(1)));
                let secondary = e.last("UsingPrimaryXmlIndex").zip(usage.map(|u| u.to_string()));
                let i = XmlIndex { name: e.own_last().unwrap_or_default(), column: e.last("Column").unwrap_or_default(), secondary };
                self.xml_indexes.push((on, i));
                self.rest(e, &["IsPrimary"]);
            }
            "SqlCheckConstraint" => {
                let on = e.reference("DefiningTable").map(|t| two(&t)).unwrap_or_default();
                let check = Check {
                    name: e.own_last(),
                    expression: e.text("CheckExpressionScript").map(|s| expression(&s)).unwrap_or_default(),
                    not_for_replication: e.flag("IsNotForReplication").unwrap_or(false),
                    disabled: e.flag("IsDisabled").unwrap_or(false),
                    not_trusted: e.annotation("IsNotTrustedPropertyAnnotation").is_some(),
                };
                self.checks.push((on, check));
                self.rest(e, &[]);
            }
            "SqlForeignKeyConstraint" => {
                let on = e.reference("DefiningTable").map(|t| two(&t)).unwrap_or_default();
                let key = ForeignKey {
                    name: e.own_last(),
                    columns: e.lasts("Columns"),
                    to: e.reference("ForeignTable").map(|t| two(&t)).unwrap_or_default(),
                    to_columns: e.lasts("ForeignColumns"),
                    on_delete: Action::from_code(e.number("OnDeleteAction").unwrap_or(0)),
                    on_update: Action::from_code(e.number("OnUpdateAction").unwrap_or(0)),
                    not_for_replication: e.flag("IsNotForReplication").unwrap_or(false),
                    disabled: e.flag("IsDisabled").unwrap_or(false),
                    not_trusted: e.annotation("IsNotTrustedPropertyAnnotation").is_some(),
                };
                self.foreign.push((on, key));
                self.rest(e, &[]);
            }
            "SqlDefaultConstraint" => {
                let (_, column) = e.reference("ForColumn").map(|c| owner_and_last(&c)).unwrap_or_default();
                let on = e.reference("DefiningTable").map(|t| two(&t)).unwrap_or_default();
                let d = DefaultConstraint { name: e.own_last(), expression: e.text("DefaultExpressionScript").map(|s| expression(&s)).unwrap_or_default() };
                self.defaults.push((on, column, d));
                self.rest(e, &[]);
            }
            "SqlView" => self.module(e, ModuleKind::View),
            "SqlProcedure" => self.module(e, ModuleKind::Procedure),
            "SqlScalarFunction" => self.module(e, ModuleKind::ScalarFunction),
            "SqlInlineTableValuedFunction" => self.module(e, ModuleKind::InlineFunction),
            "SqlMultiStatementTableValuedFunction" => self.module(e, ModuleKind::TableFunction),
            "SqlDmlTrigger" => self.module(e, ModuleKind::Trigger),
            "SqlDatabaseDdlTrigger" => self.module(e, ModuleKind::DatabaseTrigger),
            "SqlSynonym" => {
                let s = Synonym { name: e.own_name(), target: e.text("ForObjectScript").unwrap_or_default().trim().to_string() };
                self.out.schema.synonyms.push(s);
                self.rest(e, &["ForObject"]);
            }
            "SqlUser" => {
                let u = User {
                    name: e.own_last().unwrap_or_default(),
                    sign_in: SignIn::from_code(e.number("AuthenticationType").unwrap_or(0)),
                    login: e.last("Login"),
                    default_schema: e.last("DefaultSchema").filter(|s| s != "dbo"),
                };
                self.out.schema.users.push(u);
                self.rest(e, &["LoginIdentifierScript", "IsWithoutLogin"]);
            }
            "SqlRoleMembership" => {
                let m = Member { role: e.last("Role").unwrap_or_default(), member: e.last("Member").unwrap_or_default() };
                self.out.schema.members.push(m);
                self.rest(e, &[]);
            }
            "SqlPermissionStatement" => self.permission(e),
            "SqlExtendedProperty" => self.property(e),
            // on the server, not in the database
            "SqlLogin" => self.out.miss("SqlLogin"),
            _ => self.out.schema.others.push(Other { kind, name: e.name.unwrap_or_default() }),
        }
    }

    fn options(&mut self, mut e: Element) {
        self.default_filegroup = e.last("DefaultFilegroup");
        let on = |e: &mut Element, k| e.flag(k).unwrap_or(false);
        self.out.schema.options = Options {
            collation: e.text("Collation").unwrap_or_default(),
            compatibility: e.number("CompatibilityMode").unwrap_or(self.level),
            snapshot_isolation: on(&mut e, "IsAllowSnapshotIsolation"),
            read_committed_snapshot: on(&mut e, "IsReadCommittedSnapshot"),
            memory_to_snapshot: on(&mut e, "IsMemoryOptimizedElevatedToSnapshot"),
            auto_update_statistics_async: on(&mut e, "IsAutoUpdateStatisticsAsyncOn"),
        };
        // the other options (recovery, Query Store, the ANSI settings) are left out on purpose:
        // they are how a server runs the database, not its schema
    }

    /// A type specifier's type.
    fn data_type(&mut self, mut e: Element) -> DataType {
        let t = self.data_type_of(&mut e);
        self.rest(e, &[]);
        t
    }

    /// The type that `e` has in its own properties: a type specifier, or an alias type.
    fn data_type_of(&mut self, e: &mut Element) -> DataType {
        let length = match (e.flag("IsMax"), e.number::<u16>("Length")) {
            (Some(true), _) => Some(Length::Max),
            (_, n) => n.or_else(|| e.number("Dimension")).map(Length::Of),
        };
        let (precision, scale) = (e.number("Precision"), e.number("Scale"));
        let name = e.reference("Type").unwrap_or_default();
        let parts = name_parts(&name);
        // a file leaves out a scale of 0 and writes the usual 7, the other way round from T-SQL
        let scale = scale.or(parts.last().is_some_and(|t| ["time", "datetime2", "datetimeoffset"].contains(&t.to_ascii_lowercase().as_str())).then_some(0));
        let xml_schemas = e.reference("XmlSchemaCollection").map(|n| two(&n));
        let xml_document = e.number("XmlStyle") == Some(2u8);
        match parts.as_slice() {
            [schema, name] if schema != "sys" => DataType { schema: Some(schema.clone()), name: name.clone(), ..Default::default() },
            _ => DataType { xml_schemas, xml_document, ..DataType::built_in(parts.last().map_or("", |s| s), length, precision, scale) },
        }
    }

    fn sequence_state(&mut self, e: &Element) {
        if let Some(current) = e.online("[CurrentValue]") {
            self.out.state.sequences.insert(e.own_name(), crate::SequenceState { current, last_used: e.online("[LastUsedValue]") });
        }
    }

    fn column(&mut self, mut e: Element, table_type: bool) -> Column {
        let mut c = Column { name: e.own_last().unwrap_or_default(), nullable: true, ..Default::default() };
        if let Some(expr) = e.text("ExpressionScript") {
            let (persisted, nullable) = (e.flag("IsPersisted").unwrap_or(false), e.flag("IsPersistedNullable"));
            // a computed column has no nullability of its own unless it was declared
            c.computed = Some(Computed { expression: expression(&expr), persisted, not_null: persisted && nullable == Some(false) });
        } else {
            // DacFx writes the one that is not its default, and a table type's is the other way round
            c.nullable = e.flag("IsNullable").unwrap_or(!table_type);
            c.data_type = e.element("TypeSpecifier").map(|t| self.data_type(t)).unwrap_or_default();
        }
        if e.flag("IsIdentity") == Some(true) {
            if let Some((v, on)) = e.online("[LastValue]").zip(e.name.as_deref()) {
                self.out.state.identities.insert(owner_and_last(on).0, v);
            }
            c.identity = Some(Identity {
                seed: e.text("IdentitySeed").unwrap_or_else(|| "1".into()),
                increment: e.text("IdentityIncrement").unwrap_or_else(|| "1".into()),
                not_for_replication: e.flag("IdentityIsNotForReplication").unwrap_or(false),
            });
        }
        c.collation = e.text("Collation");
        c.row_guid = e.flag("IsRowGuidColumn").unwrap_or(false);
        c.sparse = e.flag("IsSparse").unwrap_or(false);
        c.filestream = e.flag("IsFileStream").unwrap_or(false);
        c.hidden = e.flag("IsHidden").unwrap_or(false);
        c.generated = match e.number("GeneratedAlwaysType") {
            Some(1u8) => Some(Generated::RowStart),
            Some(2) => Some(Generated::RowEnd),
            Some(_) => {
                self.out.miss("SqlSimpleColumn.GeneratedAlwaysType");
                None
            }
            None => None,
        };
        c.masked = e.text("MaskingFunction");
        self.rest(e, &[]);
        c
    }

    fn compression(&mut self, e: &mut Element) -> Vec<Compression> {
        let mut out = Vec::new();
        for mut o in e.elements("DataCompressionOptions") {
            let level = match o.number("CompressionLevel") {
                Some(1u8) => Some(CompressionLevel::Row),
                Some(2) => Some(CompressionLevel::Page),
                Some(4) => Some(CompressionLevel::ColumnstoreArchive),
                _ => None,
            };
            let partition = o.number("PartitionNumber").unwrap_or(1);
            out.extend(level.map(|level| Compression { partition, level }));
            self.rest(o, &[]);
        }
        out.sort();
        out
    }

    /// An index or a key; `clustered` is what it is when the file does not say.
    fn index(&mut self, e: &mut Element, clustered: bool) -> Index {
        let clustered = e.flag("IsClustered").unwrap_or(clustered);
        let buckets = e.number("BucketCount");
        let columnstore = e.kind == "SqlColumnStoreIndex";
        let kind = match (columnstore, clustered, buckets) {
            (_, _, Some(n)) => IndexKind::Hash(n),
            (true, true, _) => IndexKind::ClusteredColumnstore,
            (true, false, _) => IndexKind::Columnstore,
            (false, true, _) => IndexKind::Clustered,
            (false, false, _) => IndexKind::Nonclustered,
        };
        let mut columns = Vec::new();
        for mut c in e.elements("ColumnSpecifications") {
            columns.push(IndexColumn { name: c.last("Column").unwrap_or_default(), descending: c.flag("IsAscending") == Some(false) });
            self.rest(c, &[]);
        }
        if kind == IndexKind::ClusteredColumnstore {
            columns.clear();
        }
        Index {
            name: e.own_last(),
            kind,
            unique: e.flag("IsUnique").unwrap_or(false),
            columns,
            included: e.lasts("IncludedColumns"),
            filter: e.text("FilterPredicate").map(|s| expression(&s)),
            place: e.place(),
            compression: self.compression(e),
            fill_factor: e.number("FillFactor").filter(|n| *n != 0 && *n != 100),
            pad: e.flag("IsPadded").unwrap_or(false),
            ignore_duplicates: e.flag("DoIgnoreDuplicateKey").unwrap_or(false),
            no_recompute: e.flag("DoRecomputeStatistics") == Some(false),
            no_row_locks: e.flag("DoAllowRowLocks") == Some(false),
            no_page_locks: e.flag("DoAllowPageLocks") == Some(false),
            disabled: e.flag("IsDisabled").unwrap_or(false),
        }
    }

    fn table(&mut self, mut e: Element) {
        let columns = e.elements("Columns").into_iter().map(|c| self.column(c, false)).collect();
        let memory = (e.flag("IsMemoryOptimized") == Some(true)).then(|| if e.number("Durability") == Some(1u8) { Durability::SchemaOnly } else { Durability::SchemaAndData });
        let t = Table {
            name: e.own_name(),
            ansi_nulls: e.flag("IsAnsiNullsOn").unwrap_or(false),
            columns,
            place: e.place(),
            text_filegroup: e.last("FilegroupForTextImage"),
            compression: self.compression(&mut e),
            // -1 is for ever; a period of its own is not read yet
            history: e.unless("RetentionUnit", "-1").reference("TemporalSystemVersioningHistoryTable").map(|t| two(&t)),
            memory,
            ..Default::default()
        };
        self.out.schema.tables.push(t);
        self.rest(e, &[]);
    }

    fn table_type(&mut self, mut e: Element) {
        let mut t = TableType { name: e.own_name(), memory_optimized: e.flag("IsMemoryOptimized") == Some(true), ..Default::default() };
        t.columns = e.elements("Columns").into_iter().map(|c| self.column(c, true)).collect();
        for mut c in e.elements("Constraints") {
            match c.kind.as_str() {
                "SqlTableTypePrimaryKeyConstraint" | "SqlTableTypeUniqueConstraint" => {
                    let primary = c.kind == "SqlTableTypePrimaryKeyConstraint";
                    let i = self.index(&mut c, primary && !t.memory_optimized);
                    let i = Index { unique: true, name: None, ..i };
                    if primary {
                        t.primary_key = Some(i);
                    } else {
                        t.uniques.push(i);
                    }
                }
                "SqlTableTypeCheckConstraint" => {
                    let expression = c.text("CheckExpressionScript").map(|s| expression(&s)).unwrap_or_default();
                    t.checks.push(Check { expression, ..Default::default() });
                }
                "SqlTableTypeDefaultConstraint" => {
                    let d = DefaultConstraint { name: None, expression: c.text("DefaultExpressionScript").map(|s| expression(&s)).unwrap_or_default() };
                    let column = c.last("ForColumn").unwrap_or_default();
                    match t.columns.iter_mut().find(|x| x.name == column) {
                        Some(x) => x.default = Some(d),
                        None => self.out.miss("SqlTableTypeDefaultConstraint.ForColumn"),
                    }
                }
                _ => self.out.miss(c.kind.clone()),
            }
            self.rest(c, &[]);
        }
        for mut i in e.elements("Indexes") {
            let index = self.index(&mut i, false);
            t.indexes.push(index);
            self.rest(i, &[]);
        }
        self.out.schema.table_types.push(t);
        self.rest(e, &[]);
    }

    fn sequence(&mut self, mut e: Element) {
        let data_type = e.element("TypeSpecifier").map(|t| self.data_type(t)).unwrap_or_else(|| DataType::built_in("bigint", None, None, None));
        let s = Sequence {
            name: e.own_name(),
            start: e.text("StartValue").unwrap_or_default(),
            increment: e.text("Increment").unwrap_or_else(|| "1".into()),
            min: e.text("MinValue"),
            max: e.text("MaxValue"),
            cycle: e.flag("IsCycling").unwrap_or(false),
            cache: match (e.flag("IsCached"), e.number("CacheSize")) {
                (Some(false), _) => Cache::None,
                (_, Some(n)) => Cache::Of(n),
                _ => Cache::Default,
            },
            data_type,
        };
        self.out.schema.sequences.push(s);
        self.rest(e, &["HasNoMinValue", "HasNoMaxValue"]);
    }

    fn module(&mut self, mut e: Element, kind: ModuleKind) {
        let ansi_nulls = e.flag("IsAnsiNullsOn").unwrap_or(false);
        let quoted = e.flag("IsQuotedIdentifierOn");
        let columns = match kind {
            ModuleKind::View | ModuleKind::InlineFunction => e.elements("Columns").iter().filter_map(Element::own_last).collect(),
            _ => Vec::new(),
        };
        let mut name = e.own_name();
        let parent = e.reference("Parent").map(|p| two(&p));
        if kind == ModuleKind::DatabaseTrigger {
            name = Name::new("", e.own_last().unwrap_or_default());
        }
        // a function keeps its text one level down
        let mut inside = e.element("FunctionBody");
        let from = inside.as_mut().unwrap_or(&mut e);
        let body = from.properties.remove("BodyScript").or_else(|| from.properties.remove("QueryScript"));
        let note = from.annotation("SysCommentsObjectAnnotation");
        if let Some(i) = inside {
            if i.kind == "SqlScriptFunctionImplementation" {
                self.rest(i, &[]);
            }
        }
        let (Some(body), Some(mut note)) = (body, note) else {
            // written in .NET, or without its first lines: known by name only
            self.out.schema.others.push(Other { kind: e.kind.clone(), name: e.name.unwrap_or_default() });
            return;
        };
        let text = [note.text("HeaderContents").unwrap_or_default(), body.text, note.text("FooterContents").unwrap_or_default()].concat();
        let m = Module { kind, name, definition: script(&text), ansi_nulls, quoted_identifier: body.quoted_identifiers.or(quoted).unwrap_or(self.quoted_identifiers), parent, columns, disabled: e.flag("IsDisabled").unwrap_or(false) };
        self.out.schema.modules.push(m);
        self.rest(e, IN_TEXT);
    }

    fn permission(&mut self, mut e: Element) {
        // `[Grant.ViewDefinition.Object].[…]`
        let name = e.name.as_deref().map(name_parts).and_then(|p| p.into_iter().next()).unwrap_or_default();
        let parts: Vec<&str> = name.split('.').collect();
        let [state, permission, class] = parts.as_slice() else {
            self.out.miss("SqlPermissionStatement");
            return;
        };
        let state = match *state {
            "Grant" if e.flag("IsWithGrantOption") == Some(true) => PermissionState::GrantWithGrantOption,
            "Grant" => PermissionState::Grant,
            "Deny" => PermissionState::Deny,
            _ => PermissionState::GrantWithGrantOption,
        };
        let path = e.reference("SecuredObject").filter(|r| !r.is_empty()).map(|r| name_parts(&r)).unwrap_or_default();
        let p = Permission { state, permission: spaced(permission), on: Host { kind: class.to_string(), path }, to: e.last("Grantee").unwrap_or_default() };
        self.out.schema.permissions.push(p);
        self.rest(e, &["Permission", "PermissionAction", "Grantor"]);
    }

    fn property(&mut self, mut e: Element) {
        // `[SqlColumn].[schema].[table].[column].[property]`
        let mut parts = e.name.as_deref().map(name_parts).unwrap_or_default();
        let name = parts.pop().unwrap_or_default();
        let mut path = parts.into_iter();
        let kind = host_kind(&path.next().unwrap_or_default());
        let value = e.text("Value").map(|v| literal(&v)).unwrap_or_default();
        self.out.schema.properties.push(Property { on: Host { kind, path: path.collect() }, name, value });
        self.rest(e, &["Host"]);
    }

    fn finish(mut self) -> Reading {
        let mut tables: HashMap<Name, usize> = HashMap::new();
        for (i, t) in self.out.schema.tables.iter().enumerate() {
            tables.insert(t.name.clone(), i);
        }
        let mut lost = Vec::new();
        let list = &mut self.out.schema.tables;
        macro_rules! join {
            ($from:expr, $what:literal, |$t:ident, $x:ident| $put:expr) => {
                for (on, $x) in $from {
                    match tables.get(&on).map(|i| &mut list[*i]) {
                        Some($t) => $put,
                        None => lost.push(concat!($what, " without its table")),
                    }
                }
            };
        }
        join!(self.keys, "primary key", |t, k| t.primary_key = Some(k));
        join!(self.uniques, "unique constraint", |t, k| t.uniques.push(k));
        join!(self.checks, "check", |t, c| t.checks.push(c));
        join!(self.foreign, "foreign key", |t, k| t.foreign_keys.push(k));
        join!(self.xml_indexes, "XML index", |t, i| t.xml_indexes.push(i));
        for (on, column, d) in self.defaults {
            match tables.get(&on).and_then(|i| list[*i].columns.iter_mut().find(|c| c.name == column)) {
                Some(c) => c.default = Some(d),
                None => lost.push("default without its column"),
            }
        }
        for (on, index) in self.indexes {
            match tables.get(&on) {
                Some(i) => list[*i].indexes.push(index),
                None => self.out.schema.view_indexes.push(ViewIndex { view: on, index }),
            }
        }
        for w in lost {
            self.out.miss(w);
        }
        places(&mut self.out.schema, self.default_filegroup);
        self.out.schema.settle();
        self.out
    }
}

/// What a file means where it names no filegroup: a table and its large values are on the
/// database's default one, and an index is where its table is. In the model, `None` is `PRIMARY`.
fn places(schema: &mut Schema, default: Option<String>) {
    let default = default.unwrap_or_else(|| PRIMARY.into());
    schema.alias_types.sort_by(|a, b| a.name.cmp(&b.name));
    for t in schema.tables.iter_mut().filter(|t| t.memory.is_none()) {
        // the clustered index takes the table's place before anything is filled in
        t.settle();
        let mut indexes: Vec<&mut Index> = t.primary_key.iter_mut().chain(&mut t.uniques).chain(&mut t.indexes).collect();
        let home = if indexes.iter().any(|i| i.is_clustered()) { None } else { Some(t.place.get_or_insert_with(|| Place::Filegroup(default.clone())).clone()) };
        fill(&mut indexes, home, &default);
        if t.text_filegroup.is_none() && has_large(&t.columns, &schema.alias_types) {
            t.text_filegroup = Some(default.clone());
        }
    }
    let mut views: HashMap<Name, Vec<&mut Index>> = HashMap::new();
    for i in &mut schema.view_indexes {
        views.entry(i.view.clone()).or_default().push(&mut i.index);
    }
    views.values_mut().for_each(|i| fill(i, None, &default));

    let unsaid = |p: &mut Option<Place>| {
        if matches!(p, Some(Place::Filegroup(g)) if g == PRIMARY) {
            *p = None;
        }
    };
    for t in &mut schema.tables {
        unsaid(&mut t.place);
        t.text_filegroup.take_if(|g| g == PRIMARY);
        t.primary_key.iter_mut().chain(&mut t.uniques).chain(&mut t.indexes).for_each(|i| unsaid(&mut i.place));
    }
    for t in &mut schema.table_types {
        t.primary_key.iter_mut().chain(&mut t.uniques).chain(&mut t.indexes).for_each(|i| unsaid(&mut i.place));
    }
    schema.view_indexes.iter_mut().for_each(|i| unsaid(&mut i.index.place));
}

/// Give the indexes of one table or view the place they leave out. `home` is a heap's.
fn fill(indexes: &mut [&mut Index], home: Option<Place>, default: &str) {
    let clustered = indexes.iter_mut().find(|i| i.is_clustered());
    let home = home.or_else(|| clustered.and_then(|i| i.place.clone())).unwrap_or_else(|| Place::Filegroup(default.into()));
    for i in indexes.iter_mut().filter(|i| i.place.is_none()) {
        i.place = Some(home.clone());
    }
}

/// DacFx's kind of a property's host, without its `Sql`: `Column`, `Table`.
fn host_kind(k: &str) -> String {
    match k.trim_start_matches("Sql") {
        "TableBase" => "Table",
        "IndexBase" => "Index",
        "DatabaseOptions" => "Database",
        "SubroutineParameter" => "Parameter",
        "DmlTrigger" => "Trigger",
        "UserDefinedDataType" => "Type",
        k => k,
    }
    .to_string()
}
