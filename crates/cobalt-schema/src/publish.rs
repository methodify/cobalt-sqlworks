//! Plans what makes one database's schema like another's: the steps, in an order the server takes,
//! each with its SQL and what it risks.
//!
//! What only the target has stays, unless drops are asked for. What a step cannot do is said in
//! [`Plan::notes`], never left out in silence. The plan rebuilds no table: a change that would need
//! that (an identity, a filegroup) is a note.

use crate::pack::Platform;
use crate::refs::{as_alter, bare_expression, in_order, plain, words, Known};
use crate::{model::*, sql};
use sql::{q, text};
use std::collections::{BTreeMap, BTreeSet};

/// What to do beyond adding and changing objects.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Choices {
    /// Drop what only the target has.
    pub drops: bool,
    /// Users, roles, role members, and permissions.
    pub sign_ins: bool,
    /// The database's options: its compatibility level and its isolation settings.
    pub options: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Risk {
    Safe,
    /// Whether it works depends on the rows, or on the server.
    Depends,
    /// Something goes, but no rows.
    Drops,
    /// Rows or values can be lost.
    LosesData,
}

impl Risk {
    pub fn label(self) -> &'static str {
        match self {
            Risk::Safe => "Safe",
            Risk::Depends => "Can fail",
            Risk::Drops => "Drops",
            Risk::LosesData => "Loses data",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Create,
    Change,
    /// Dropped and made again, because something it stands on changes.
    Rebuild,
    Drop,
}

impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Action::Create => "Create",
            Action::Change => "Change",
            Action::Rebuild => "Rebuild",
            Action::Drop => "Drop",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub action: Action,
    /// `table`, `index`.
    pub kind: &'static str,
    pub object: String,
    pub risk: Risk,
    /// Why it has that risk, or why it is there at all. Can be empty.
    pub why: String,
    /// Each a batch of its own.
    pub batches: Vec<String>,
    /// `ANSI_NULLS` and `QUOTED_IDENTIFIER` while it runs: a module keeps them.
    pub settings: (bool, bool),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plan {
    /// What cannot be in a transaction: filegroups and the database's options.
    pub before: Vec<Step>,
    pub steps: Vec<Step>,
    /// What only the target has, and keeps because drops are off.
    pub kept: Vec<String>,
    /// What differs and the plan does nothing about.
    pub notes: Vec<String>,
    /// Why there can be no plan at all.
    pub blocked: Option<String>,
    /// Memory-optimized objects cannot be made in one.
    pub transaction: bool,
}

impl Plan {
    pub fn all(&self) -> impl Iterator<Item = &Step> {
        self.before.iter().chain(&self.steps)
    }

    pub fn is_empty(&self) -> bool {
        self.before.is_empty() && self.steps.is_empty()
    }

    pub fn count(&self, risk: Risk) -> usize {
        self.all().filter(|s| s.risk == risk).count()
    }

    /// The whole script, with `GO` between its batches. It stops at the first error wherever it
    /// runs: after each step it looks for one, undoes the transaction, and skips the rest.
    pub fn script(&self, heading: &[String]) -> String {
        let mut out = String::new();
        for l in heading {
            out += &format!("-- {l}\n");
        }
        out += "SET NUMERIC_ROUNDABORT OFF;\nSET ANSI_NULLS, QUOTED_IDENTIFIER, ANSI_PADDING, ANSI_WARNINGS, ARITHABORT, CONCAT_NULL_YIELDS_NULL ON;\nSET XACT_ABORT ON;\nGO\n";
        let mut settings = (true, true);
        let mut add = |out: &mut String, s: &Step, inside: bool| {
            if s.settings != settings {
                settings = s.settings;
                let on = |b| if b { "ON" } else { "OFF" };
                *out += &format!("SET ANSI_NULLS {};\nSET QUOTED_IDENTIFIER {};\nGO\n", on(settings.0), on(settings.1));
            }
            // printed, in a batch of its own: a comment would become part of a module's text
            let risk = if s.risk == Risk::Safe { String::new() } else { format!(" ({})", s.risk.label().to_lowercase()) };
            *out += &format!("\nPRINT {};\nGO\n", text(&format!("{} {} {}{risk}", s.action.label(), s.kind, s.object)));
            for b in &s.batches {
                *out += &format!("{}\nGO\n", b.trim_end());
                *out += if inside {
                    "IF @@ERROR <> 0 OR @@TRANCOUNT = 0 BEGIN IF @@TRANCOUNT > 0 ROLLBACK; PRINT N'Stopped at an error. Every step in the transaction was undone.'; SET NOEXEC ON; END;\nGO\n"
                } else {
                    "IF @@ERROR <> 0 BEGIN PRINT N'Stopped at an error. The steps before it were kept.'; SET NOEXEC ON; END;\nGO\n"
                };
            }
        };
        for s in &self.before {
            add(&mut out, s, false);
        }
        if self.transaction && !self.steps.is_empty() {
            out += "\nBEGIN TRANSACTION;\nGO\n";
        }
        for s in &self.steps {
            add(&mut out, s, self.transaction);
        }
        if self.transaction && !self.steps.is_empty() {
            out += "\nCOMMIT;\nGO\n";
        }
        out += "PRINT N'Published.';\nGO\nSET NOEXEC OFF;\nSET XACT_ABORT OFF;\nSET ANSI_NULLS, QUOTED_IDENTIFIER ON;\nGO\n";
        out
    }
}

/// Is what a permission or a property is on in the model?
pub(crate) fn exists(s: &Schema, on: &Host) -> bool {
    let name = |a: &str, b: &str| Name::new(a, b);
    let p: Vec<&str> = on.path.iter().map(|x| x.as_str()).collect();
    let module = |n: &Name| s.modules.iter().find(|m| m.name == *n);
    let columns = |n: &Name, c: &str| {
        s.tables.iter().filter(|t| t.name == *n).any(|t| t.columns.iter().any(|x| x.name == c))
            || s.table_types.iter().filter(|t| t.name == *n).any(|t| t.columns.iter().any(|x| x.name == c))
            || module(n).is_some_and(|m| m.columns.iter().any(|x| x == c))
    };
    let named = |x: &Option<String>, n: &str| x.as_deref() == Some(n);
    match (on.kind.as_str(), p.as_slice()) {
        ("Database", _) => true,
        ("Schema", [a]) => ["dbo", "guest"].contains(a) || s.schemas.iter().any(|x| x.name == *a),
        ("Principal", [a]) => s.roles.iter().any(|x| x.name == *a) || s.users.iter().any(|x| x.name == *a),
        ("Filegroup", [a]) => s.filegroups.iter().any(|x| x.name == *a),
        ("PartitionScheme", [a]) => s.partition_schemes.iter().any(|x| x.name == *a),
        ("PartitionFunction", [a]) => s.partition_functions.iter().any(|x| x.name == *a),
        ("Column" | "TableTypeColumn" | "Object", [a, b, c]) => columns(&name(a, b), c),
        ("Index", [a, b, c]) => {
            let n = name(a, b);
            s.tables.iter().filter(|t| t.name == n).any(|t| t.primary_key.iter().chain(&t.uniques).chain(&t.indexes).any(|i| named(&i.name, c)) || t.xml_indexes.iter().any(|i| i.name == *c))
                || s.view_indexes.iter().any(|i| i.view == n && named(&i.index.name, c))
        }
        ("Parameter", [a, b, c]) => module(&name(a, b)).and_then(crate::refs::parts).is_some_and(|x| x.parameters.iter().any(|y| y.name == *c)),
        ("Constraint", [_, _]) => sql::property_host(on, s).is_some(),
        ("Type", [a, b]) => {
            let n = name(a, b);
            s.alias_types.iter().any(|t| t.name == n) || s.table_types.iter().any(|t| t.name == n)
        }
        ("XmlSchemaCollection", [a, b]) => s.xml_schemas.iter().any(|x| x.name == name(a, b)),
        ("Sequence", [a, b]) => s.sequences.iter().any(|x| x.name == name(a, b)),
        ("Synonym", [a, b]) => s.synonyms.iter().any(|x| x.name == name(a, b)),
        ("Table", [a, b]) => s.tables.iter().any(|x| x.name == name(a, b)),
        ("View" | "Procedure" | "Function" | "Trigger", [a, b]) => module(&name(a, b)).is_some(),
        ("Object", [a, b]) => {
            let n = name(a, b);
            s.tables.iter().any(|x| x.name == n) || module(&n).is_some() || s.sequences.iter().any(|x| x.name == n) || s.synonyms.iter().any(|x| x.name == n)
        }
        _ => false,
    }
}

/// What makes `target` like `source`. `platform` is the target's.
pub fn plan(source: &Schema, target: &Schema, platform: Platform, choices: Choices) -> Plan {
    let mut out = Plan { transaction: true, ..Default::default() };
    if let Some(why) = case_clash(source, target) {
        out.blocked = Some(why);
        return out;
    }
    let mut desired = desired(source, target, platform, choices, &mut out);
    if target.filegroups.iter().any(|g| !g.memory_optimized) {
        let mut target = target.clone();
        name_primary(&mut desired);
        name_primary(&mut target);
        return Planner::new(&desired, &target, out).run();
    }
    Planner::new(&desired, target, out).run()
}

/// Say `PRIMARY` where the model leaves it out. In a database with other filegroups, one of those can
/// be the default, and that is where the server puts what names none.
fn name_primary(s: &mut Schema) {
    let primary = |p: &mut Option<Place>| {
        p.get_or_insert_with(|| Place::Filegroup(sql::PRIMARY.into()));
    };
    for t in s.tables.iter_mut().filter(|t| t.memory.is_none()) {
        if has_large(&t.columns, &s.alias_types) {
            t.text_filegroup.get_or_insert_with(|| sql::PRIMARY.into());
        }
        let mut indexes: Vec<&mut Index> = t.primary_key.iter_mut().chain(&mut t.uniques).chain(&mut t.indexes).collect();
        if !indexes.iter().any(|i| i.is_clustered()) {
            primary(&mut t.place);
        }
        indexes.iter_mut().for_each(|i| primary(&mut i.place));
    }
    s.view_indexes.iter_mut().for_each(|i| primary(&mut i.index.place));
}

/// Names that differ only in case are one name to most databases, and two here.
fn case_clash(a: &Schema, b: &Schema) -> Option<String> {
    if !b.options.collation.to_ascii_uppercase().contains("_CI") {
        return None;
    }
    let names = |s: &Schema| {
        let objects = s.tables.iter().map(|t| &t.name).chain(s.modules.iter().map(|m| &m.name)).chain(s.table_types.iter().map(|t| &t.name)).chain(s.alias_types.iter().map(|t| &t.name));
        let objects = objects.chain(s.sequences.iter().map(|t| &t.name)).chain(s.synonyms.iter().map(|t| &t.name)).map(|n| n.to_string());
        let columns = s.tables.iter().flat_map(|t| t.columns.iter().map(move |c| format!("{}.{}", t.name, q(&c.name))));
        objects.chain(columns).chain(s.schemas.iter().map(|x| q(&x.name))).map(|n| (n.to_lowercase(), n)).collect::<BTreeMap<_, _>>()
    };
    let theirs = names(b);
    let (x, y) = names(a).into_iter().find_map(|(k, n)| theirs.get(&k).filter(|m| **m != n).map(|m| (n, m.clone())))?;
    Some(format!("The package has {x} and the database has {y}. They differ only in upper and lower case, and Cobalt renames nothing. Rename one of them, and try again."))
}

fn plural(n: usize, one: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {one}s")
    }
}

// ------------------------------------------------------------------------- what is wanted

/// The source, with what the target keeps added to it.
fn desired(source: &Schema, target: &Schema, platform: Platform, choices: Choices, out: &mut Plan) -> Schema {
    let mut d = source.clone();
    if !matches!(platform, Platform::SqlServer(_)) {
        no_filegroups(&mut d, out);
    }
    if !choices.options {
        let options = option_differences(&d.options, &target.options);
        if !options.is_empty() {
            out.notes.push(format!("The database's options differ: {}. Turn on **Database options** to change them.", options.iter().map(|(n, ..)| *n).collect::<Vec<_>>().join(", ")));
        }
        d.options = target.options.clone();
    }
    if !d.options.collation.is_empty() && d.options.collation != target.options.collation {
        out.notes.push(format!("The package's collation is {} and the database's is {}. Cobalt doesn't change a database's collation: columns without one of their own have the database's.", d.options.collation, target.options.collation));
    }
    d.options.collation = target.options.collation.clone();
    if !choices.sign_ins {
        let missing = |a: usize| a;
        let n = missing(d.users.iter().filter(|x| !target.users.contains(x)).count())
            + d.roles.iter().filter(|x| !target.roles.contains(x)).count()
            + d.members.iter().filter(|x| !target.members.contains(x)).count()
            + d.permissions.iter().filter(|x| !target.permissions.contains(x)).count();
        if n > 0 {
            out.notes.push(format!("{} in the package {} not in the database: users, roles, role members, and permissions. Turn on **Users and permissions** to publish them.", plural(n, "entry").replace("entrys", "entries"), if n == 1 { "is" } else { "are" }));
        }
        d.users = target.users.clone();
        d.roles = target.roles.clone();
        d.members = target.members.clone();
        d.permissions = target.permissions.clone();
        for s in &mut d.schemas {
            if s.owner != "dbo" && !d.roles.iter().any(|r| r.name == s.owner) && !d.users.iter().any(|u| u.name == s.owner) {
                s.owner = target.schemas.iter().find(|x| x.name == s.name).map_or("dbo".into(), |x| x.owner.clone());
            }
        }
    }
    for o in source.others.iter().filter(|o| !target.others.contains(o)) {
        out.notes.push(format!("Cobalt doesn't publish {} {}: it knows only the name.", o.kind.trim_start_matches("Sql"), o.name));
    }
    let drops = choices.drops;
    let kept = &mut out.kept;
    macro_rules! keep {
        ($list:ident, $what:literal, |$x:ident| $key:expr) => {
            for y in &target.$list {
                let k = {
                    let $x = y;
                    $key
                };
                if !d.$list.iter().any(|$x| $key == k) && !drops {
                    kept.push(format!("{} {}", $what, k));
                    d.$list.push(y.clone());
                }
            }
        };
    }
    for g in &target.filegroups {
        // one with files in it is never dropped
        if !d.filegroups.iter().any(|x| x.name == g.name) {
            d.filegroups.push(g.clone());
        }
    }
    for t in &target.tables {
        match d.tables.iter_mut().find(|x| x.name == t.name) {
            Some(x) if !drops => keep_parts(x, t, kept),
            _ => {}
        }
    }
    keep!(tables, "table", |x| x.name.to_string());
    keep!(modules, "module", |x| if x.name.schema.is_empty() { q(&x.name.name) } else { x.name.to_string() });
    keep!(schemas, "schema", |x| q(&x.name));
    keep!(partition_functions, "partition function", |x| q(&x.name));
    keep!(partition_schemes, "partition scheme", |x| q(&x.name));
    keep!(alias_types, "type", |x| x.name.to_string());
    keep!(table_types, "type", |x| x.name.to_string());
    keep!(xml_schemas, "XML schema collection", |x| x.name.to_string());
    keep!(sequences, "sequence", |x| x.name.to_string());
    keep!(synonyms, "synonym", |x| x.name.to_string());
    keep!(view_indexes, "index", |x| format!("{}.{}", x.view, q(x.index.name.as_deref().unwrap_or_default())));
    keep!(roles, "role", |x| q(&x.name));
    keep!(users, "user", |x| q(&x.name));
    keep!(members, "role member", |x| format!("{} of {}", q(&x.member), q(&x.role)));
    keep!(permissions, "permission", |x| permission_name(x));
    keep!(properties, "extended property", |x| property_name(x));
    d
}

fn permission_name(p: &Permission) -> String {
    let on = p.on.path.iter().map(|x| q(x)).collect::<Vec<_>>().join(".");
    format!("{}{} to {}", p.permission, if on.is_empty() { String::new() } else { format!(" on {on}") }, q(&p.to))
}

fn property_name(p: &Property) -> String {
    let on = p.on.path.iter().map(|x| q(x)).collect::<Vec<_>>().join(".");
    format!("{} of {}", q(&p.name), if on.is_empty() { "the database".into() } else { on })
}

/// Azure has one filegroup.
fn no_filegroups(d: &mut Schema, out: &mut Plan) {
    let mut any = !d.filegroups.is_empty();
    d.filegroups.clear();
    let mut primary = |p: &mut Option<Place>| {
        if matches!(p, Some(Place::Filegroup(_))) {
            *p = None;
            any = true;
        }
    };
    for t in &mut d.tables {
        primary(&mut t.place);
        t.text_filegroup = None;
        t.primary_key.iter_mut().chain(&mut t.uniques).chain(&mut t.indexes).for_each(|i| primary(&mut i.place));
    }
    d.view_indexes.iter_mut().for_each(|i| primary(&mut i.index.place));
    for s in &mut d.partition_schemes {
        s.filegroups.iter_mut().for_each(|g| *g = "PRIMARY".into());
    }
    if any {
        out.notes.push("The package has filegroups. This platform has only PRIMARY, so everything goes there.".into());
    }
}

/// The parts of a table that only the target has.
fn keep_parts(d: &mut Table, t: &Table, kept: &mut Vec<String>) {
    let of = |n: &str| format!("{}.{}", t.name, q(n));
    for c in &t.columns {
        match d.columns.iter_mut().find(|x| x.name == c.name) {
            None => {
                kept.push(format!("column {}", of(&c.name)));
                d.columns.push(c.clone());
            }
            Some(x) if x.default.is_none() && c.default.is_some() && x.computed.is_none() => {
                kept.push(format!("default of {}", of(&c.name)));
                x.default = c.default.clone();
            }
            _ => {}
        }
    }
    let name = |n: &Option<String>| n.as_deref().map_or(format!("{} (without a name)", t.name), of);
    if d.primary_key.is_none() {
        if let Some(k) = &t.primary_key {
            kept.push(format!("primary key {}", name(&k.name)));
            d.primary_key = Some(k.clone());
        }
    }
    let is_clustered = |i: &Index| matches!(i.kind, IndexKind::Clustered | IndexKind::ClusteredColumnstore);
    let mut clustered = d.primary_key.iter().chain(&d.uniques).chain(&d.indexes).any(is_clustered);
    for (theirs, ours, what) in [(&t.uniques, &mut d.uniques, "unique constraint"), (&t.indexes, &mut d.indexes, "index")] {
        let pairs = pair(ours, theirs, |i| i.name.as_deref(), same_index);
        for (n, i) in theirs.iter().enumerate() {
            // a table has one clustered index: the package's
            if !pairs.contains(&Some(n)) && !(clustered && is_clustered(i)) {
                kept.push(format!("{what} {}", name(&i.name)));
                clustered |= is_clustered(i);
                ours.push(i.clone());
            }
        }
    }
    let pairs = pair(&d.checks, &t.checks, |c| c.name.as_deref(), same_check);
    for (_, c) in t.checks.iter().enumerate().filter(|(n, _)| !pairs.contains(&Some(*n))) {
        kept.push(format!("check {}", name(&c.name)));
        d.checks.push(c.clone());
    }
    let pairs = pair(&d.foreign_keys, &t.foreign_keys, |c| c.name.as_deref(), same_foreign_key);
    for (_, f) in t.foreign_keys.iter().enumerate().filter(|(n, _)| !pairs.contains(&Some(*n))) {
        kept.push(format!("foreign key {}", name(&f.name)));
        d.foreign_keys.push(f.clone());
    }
    for x in &t.xml_indexes {
        if !d.xml_indexes.iter().any(|y| y.name == x.name) {
            kept.push(format!("XML index {}", of(&x.name)));
            d.xml_indexes.push(x.clone());
        }
    }
    if d.history.is_none() && t.history.is_some() {
        kept.push(format!("system versioning of {}", t.name));
        d.history = t.history.clone();
    }
}

// ----------------------------------------------------------------------------- comparing

/// For each of `ours`, which of `theirs` it is: by name, and where one has none, by what it says.
fn pair<T>(ours: &[T], theirs: &[T], name: impl Fn(&T) -> Option<&str>, same: impl Fn(&T, &T) -> bool) -> Vec<Option<usize>> {
    let mut out: Vec<Option<usize>> = ours.iter().map(|a| name(a).and_then(|n| theirs.iter().position(|b| name(b) == Some(n)))).collect();
    for (i, a) in ours.iter().enumerate() {
        if out[i].is_none() {
            out[i] = (0..theirs.len()).find(|j| !out.contains(&Some(*j)) && (name(a).is_none() || name(&theirs[*j]).is_none()) && same(a, &theirs[*j]));
        }
    }
    out
}

/// Everything but the name, the compression, and whether it is disabled: those can change in place.
fn same_index(a: &Index, b: &Index) -> bool {
    let strip = |i: &Index| {
        let mut included = i.included.clone();
        included.sort();
        Index { name: None, compression: Vec::new(), disabled: false, filter: i.filter.as_deref().map(bare_expression), included, ..i.clone() }
    };
    strip(a) == strip(b)
}

fn same_check(a: &Check, b: &Check) -> bool {
    a.not_for_replication == b.not_for_replication && bare_expression(&a.expression) == bare_expression(&b.expression)
}

fn same_foreign_key(a: &ForeignKey, b: &ForeignKey) -> bool {
    let strip = |f: &ForeignKey| ForeignKey { name: None, disabled: false, not_trusted: false, ..f.clone() };
    strip(a) == strip(b)
}

fn same_computed(a: &Computed, b: &Computed) -> bool {
    (a.persisted, a.not_null) == (b.persisted, b.not_null) && bare_expression(&a.expression) == bare_expression(&b.expression)
}

fn same_module(a: &Module, b: &Module) -> bool {
    let words = |m: &Module| plain(&m.definition).trim_end_matches(|c: char| c == ';' || c.is_whitespace()).to_string();
    (a.kind, a.ansi_nulls, a.quoted_identifier, &a.parent) == (b.kind, b.ansi_nulls, b.quoted_identifier, &b.parent) && words(a) == words(b)
}

fn same_type(a: &TableType, b: &TableType) -> bool {
    let strip = |t: &TableType| {
        let mut t = t.clone();
        for c in &mut t.columns {
            c.default = c.default.take().map(|d| DefaultConstraint { name: None, expression: bare_expression(&d.expression) });
        }
        t.checks.iter_mut().for_each(|c| c.expression = bare_expression(&c.expression));
        t
    };
    strip(a) == strip(b)
}

type OptionStep = (&'static str, String, Risk, &'static str);

/// What `ALTER DATABASE` would take, by the option's name.
fn option_differences(d: &Options, t: &Options) -> Vec<OptionStep> {
    let on = |b| if b { "ON" } else { "OFF" };
    let mut out = Vec::new();
    if d.compatibility != t.compatibility && d.compatibility > 0 {
        out.push(("compatibility level", format!("COMPATIBILITY_LEVEL = {}", d.compatibility), Risk::Depends, "Queries can get other plans. A server doesn't take a level newer than itself."));
    }
    if d.snapshot_isolation != t.snapshot_isolation {
        out.push(("snapshot isolation", format!("ALLOW_SNAPSHOT_ISOLATION {}", on(d.snapshot_isolation)), Risk::Depends, "Waits for the transactions that are open."));
    }
    if d.read_committed_snapshot != t.read_committed_snapshot {
        out.push(("read committed snapshot", format!("READ_COMMITTED_SNAPSHOT {} WITH ROLLBACK AFTER 5 SECONDS", on(d.read_committed_snapshot)), Risk::Depends, "Ends every other session in the database after five seconds."));
    }
    if d.memory_to_snapshot != t.memory_to_snapshot {
        out.push(("memory-optimized tables in snapshot isolation", format!("MEMORY_OPTIMIZED_ELEVATE_TO_SNAPSHOT = {}", on(d.memory_to_snapshot)), Risk::Safe, ""));
    }
    if d.auto_update_statistics_async != t.auto_update_statistics_async {
        out.push(("asynchronous statistics updates", format!("AUTO_UPDATE_STATISTICS_ASYNC {}", on(d.auto_update_statistics_async)), Risk::Safe, ""));
    }
    out
}

/// How a column's type changes, as far as it matters to what stands on the column.
#[derive(Clone, Copy, PartialEq)]
enum Width {
    /// A longer text or binary of the same type: most things can stay.
    Longer,
    /// Every value fits, but it is another type.
    Wider,
    Other,
}

fn width(from: &DataType, to: &DataType) -> Width {
    let size = |l: Option<Length>| match l {
        Some(Length::Max) => u32::MAX,
        Some(Length::Of(n)) => n as u32,
        None => 0,
    };
    if from.schema.is_some() || to.schema.is_some() || from.xml_schemas != to.xml_schemas {
        return Width::Other;
    }
    if from.name == to.name {
        let varies = ["varchar", "nvarchar", "varbinary"].contains(&from.name.as_str());
        if from.length.is_some() && size(to.length) >= size(from.length) {
            return if varies && to.length != Some(Length::Max) { Width::Longer } else { Width::Wider };
        }
        let whole = |t: &DataType| t.precision.unwrap_or(0) as i32 - t.scale.unwrap_or(0) as i32;
        if from.length.is_none() && whole(to) >= whole(from) && to.scale >= from.scale {
            return Width::Wider;
        }
        return Width::Other;
    }
    let rank = |n: &str| ["bit", "tinyint", "smallint", "int", "bigint"].iter().position(|x| *x == n);
    match (rank(&from.name), rank(&to.name)) {
        (Some(a), Some(b)) if a < b => Width::Wider,
        _ if (from.name == "varchar" && to.name == "nvarchar" || from.name == "char" && to.name == "nchar") && size(to.length) >= size(from.length) => Width::Wider,
        _ => Width::Other,
    }
}

// ------------------------------------------------------------------------------ planning

/// What of a table of the target goes before the changes; what the wanted table has of it comes
/// back after them.
#[derive(Default)]
struct Removed {
    primary_key: bool,
    uniques: Vec<bool>,
    indexes: Vec<bool>,
    xml_indexes: Vec<bool>,
    checks: Vec<bool>,
    foreign_keys: Vec<bool>,
    defaults: BTreeSet<String>,
}

/// Which of the target's parts each wanted part is.
#[derive(Default)]
struct Pairs {
    uniques: Vec<Option<usize>>,
    indexes: Vec<Option<usize>>,
    checks: Vec<Option<usize>>,
    foreign_keys: Vec<Option<usize>>,
}

struct Planner<'a> {
    d: &'a Schema,
    t: &'a Schema,
    out: Plan,
    /// Columns that change in a way whatever stands on them has to make room for, by table.
    touched: BTreeMap<Name, BTreeSet<String>>,
    /// Columns that only get longer.
    longer: BTreeMap<Name, BTreeSet<String>>,
    /// Computed columns to drop and add again.
    recomputed: BTreeMap<Name, BTreeSet<String>>,
    /// Modules to drop and create again.
    rebuilt: BTreeSet<Name>,
    /// What has been dropped: permissions and extended properties went with it.
    gone: BTreeSet<Vec<String>>,
}

fn table<'a>(s: &'a Schema, n: &Name) -> Option<&'a Table> {
    s.tables.iter().find(|t| t.name == *n)
}

fn module<'a>(s: &'a Schema, n: &Name) -> Option<&'a Module> {
    s.modules.iter().find(|m| m.name == *n)
}

fn module_kind(m: &Module) -> &'static str {
    match m.kind {
        ModuleKind::View => "view",
        ModuleKind::Procedure => "procedure",
        ModuleKind::Trigger => "trigger",
        ModuleKind::DatabaseTrigger => "database trigger",
        _ => "function",
    }
}

fn module_name(m: &Module) -> String {
    if m.kind == ModuleKind::DatabaseTrigger {
        q(&m.name.name)
    } else {
        m.name.to_string()
    }
}

fn schema_bound(m: &Module) -> bool {
    crate::refs::parts(m).is_some_and(|p| p.schema_bound)
}

/// Every expression of a table that can call a function: of its columns, its defaults, its checks.
pub(crate) fn expressions(t: &Table) -> impl Iterator<Item = &str> {
    let columns = t.columns.iter().flat_map(|c| c.computed.iter().map(|k| k.expression.as_str()).chain(c.default.iter().map(|d| d.expression.as_str())));
    columns.chain(t.checks.iter().map(|c| c.expression.as_str()))
}

pub(crate) fn step(action: Action, kind: &'static str, object: impl Into<String>, risk: Risk, why: impl Into<String>, sql: impl Into<String>) -> Step {
    Step { action, kind, object: object.into(), risk, why: why.into(), batches: vec![sql.into()], settings: (true, true) }
}

const LONG: &str = "Takes a while on a large table.";
const AGAIN: &str = "Dropped here, and made again below.";

impl<'a> Planner<'a> {
    fn new(d: &'a Schema, t: &'a Schema, out: Plan) -> Self {
        Planner { d, t, out, touched: BTreeMap::new(), longer: BTreeMap::new(), recomputed: BTreeMap::new(), rebuilt: BTreeSet::new(), gone: BTreeSet::new() }
    }

    fn note(&mut self, s: String) {
        self.out.notes.push(s);
    }

    fn push(&mut self, s: Step) {
        self.out.steps.push(s);
    }

    /// The tables both have, less the history tables, which follow their table by themselves.
    fn both(&self) -> Vec<(&'a Table, &'a Table)> {
        self.d.tables.iter().filter_map(|d| table(self.t, &d.name).map(|t| (d, t))).collect()
    }

    fn follows(&self, n: &Name) -> bool {
        self.t.tables.iter().any(|t| t.history.as_ref() == Some(n) && table(self.d, &t.name).is_some_and(|d| d.history == t.history))
    }

    fn run(mut self) -> Plan {
        self.database();
        self.columns();
        self.modules_in_the_way();
        let (removed, pairs) = self.parts_in_the_way();
        let memory = |s: &Schema, other: &Schema| s.tables.iter().any(|x| x.memory.is_some() && table(other, &x.name).is_none()) || s.table_types.iter().any(|x| x.memory_optimized && !other.table_types.iter().any(|y| same_type(x, y)));
        let native = |s: &Schema, other: &Schema| s.modules.iter().any(|m| crate::refs::parts(m).is_some_and(|p| p.native) && !other.modules.iter().any(|o| o.name == m.name && same_module(o, m)));
        self.out.transaction = !(memory(self.d, self.t) || memory(self.t, self.d) || native(self.d, self.t) || native(self.t, self.d));
        if !self.out.transaction {
            // first, because it matters most
            self.out.notes.insert(0, "The plan makes or drops memory-optimized objects, which the server doesn't take in a transaction. If a step fails, the steps before it stay.".into());
        }

        self.drop_modules();
        self.drop_parts(&removed, &pairs);
        self.drop_tables();
        self.names_and_types();
        self.objects(&removed, &pairs);
        self.foreign_keys(&removed, &pairs);
        self.leftovers();
        self.permissions();
        self.properties();
        self.out
    }

    /// What `ALTER DATABASE` does, which no transaction takes.
    fn database(&mut self) {
        for g in &self.d.filegroups {
            if !self.t.filegroups.iter().any(|x| x.name == g.name) {
                self.out.before.push(step(Action::Create, "filegroup", q(&g.name), Risk::Depends, "Adds a file where the server puts new databases.", sql::filegroup(g)));
            }
        }
        for (name, set, risk, why) in option_differences(&self.d.options, &self.t.options) {
            self.out.before.push(step(Action::Change, "database option", name, risk, why, format!("ALTER DATABASE CURRENT SET {set};")));
        }
    }

    /// Which columns change, and what cannot be changed at all.
    fn columns(&mut self) {
        for (d, t) in self.both() {
            let follows = self.follows(&t.name);
            if d.memory != t.memory || (t.memory.is_some() && (&d.columns, &d.indexes, &d.primary_key) != (&t.columns, &t.indexes, &t.primary_key)) {
                self.note(format!("{} is memory-optimized and differs. Cobalt doesn't change memory-optimized tables.", d.name));
                continue;
            }
            if d.history != t.history {
                self.note(format!("System versioning of {} differs. Cobalt doesn't turn it on or off for a table that exists.", d.name));
            }
            if sql::home(d) != sql::home(t) && d.place != t.place {
                self.note(format!("{} is in another filegroup or partition scheme. Cobalt doesn't move tables.", d.name));
            }
            if d.text_filegroup != t.text_filegroup {
                self.note(format!("The large values of {} are in another filegroup. Cobalt doesn't move them.", d.name));
            }
            let mut end = false;
            for c in &d.columns {
                let Some(old) = t.columns.iter().find(|x| x.name == c.name) else {
                    end = true;
                    continue;
                };
                if end && !follows {
                    end = false;
                    self.note(format!("New columns of {} go at the end, not where the package has them.", d.name));
                }
                let by_hand = |what: &str| format!("Column {} of {} {what}. That takes a new table, which Cobalt doesn't make.", q(&c.name), d.name);
                match (&c.computed, &old.computed) {
                    (Some(a), Some(b)) => {
                        if !same_computed(a, b) {
                            self.recomputed.entry(d.name.clone()).or_default().insert(c.name.clone());
                        }
                        continue;
                    }
                    (None, None) => {}
                    _ => {
                        self.note(by_hand("is computed in only one of the two"));
                        continue;
                    }
                }
                if c.identity != old.identity {
                    self.note(by_hand("has another identity"));
                }
                if c.generated != old.generated || c.filestream != old.filestream {
                    self.note(by_hand("is another kind of column"));
                }
                if follows || !retyped(c, old) {
                    continue;
                }
                if (c.data_type.name == "timestamp") != (old.data_type.name == "timestamp") {
                    self.note(by_hand("changes to or from rowversion"));
                    continue;
                }
                let longer = width(&old.data_type, &c.data_type) == Width::Longer && c.nullable == old.nullable && c.collation == old.collation;
                let map = if longer { &mut self.longer } else { &mut self.touched };
                map.entry(d.name.clone()).or_default().insert(c.name.clone());
            }
            for old in t.columns.iter().filter(|x| !follows && !d.columns.iter().any(|c| c.name == x.name)) {
                self.touched.entry(d.name.clone()).or_default().insert(old.name.clone());
            }
        }
    }

    fn changed(&self, n: &Name) -> BTreeSet<String> {
        [&self.touched, &self.longer, &self.recomputed].iter().filter_map(|m| m.get(n)).flatten().cloned().collect()
    }

    /// Modules that stand on something that changes, and what stands on them, until nothing more.
    fn modules_in_the_way(&mut self) {
        let known = Known::of(self.t);
        let names: BTreeMap<&Name, BTreeSet<Name>> = self.t.modules.iter().map(|m| (&m.name, known.named_in(&m.definition, &m.name.schema))).collect();
        let bound: BTreeSet<&Name> = self.t.modules.iter().filter(|m| schema_bound(m)).map(|m| &m.name).collect();
        let differs = |m: &Module| module(self.d, &m.name).is_none_or(|x| !same_module(x, m));
        // what a schema-bound module would not let go
        let mut moving: BTreeSet<Name> = self.t.modules.iter().filter(|m| differs(m)).map(|m| m.name.clone()).collect();
        let changed_types: BTreeSet<Name> = self.t.table_types.iter().filter(|t| self.d.table_types.iter().find(|x| x.name == t.name).is_none_or(|x| !same_type(x, t))).map(|t| t.name.clone()).collect();
        for t in &self.t.tables {
            if table(self.d, &t.name).is_none() {
                moving.insert(t.name.clone());
            }
        }
        loop {
            let before = (moving.len(), self.rebuilt.len(), self.recomputed.values().map(|v| v.len()).sum::<usize>());
            // computed columns over a column that changes, or with a function that does
            for (d, t) in self.both() {
                let changed: BTreeSet<String> = self.changed(&t.name).iter().map(|c| c.to_lowercase()).collect();
                for c in t.columns.iter().filter(|c| d.columns.iter().any(|x| x.name == c.name && x.computed.is_some())) {
                    let Some(k) = &c.computed else { continue };
                    if words(&k.expression).iter().any(|w| changed.contains(w) && *w != c.name.to_lowercase()) || known.named_in(&k.expression, &t.name.schema).iter().any(|n| moving.contains(n)) {
                        self.recomputed.entry(t.name.clone()).or_default().insert(c.name.clone());
                    }
                }
                if !self.changed(&t.name).is_empty() {
                    moving.insert(t.name.clone());
                }
            }
            for m in &self.t.modules {
                let on = &names[&m.name];
                let stands = bound.contains(&m.name) && on.iter().any(|n| *n != m.name && moving.contains(n));
                let typed = on.iter().any(|n| changed_types.contains(n));
                // ALTER VIEW drops the view's indexes
                let indexed = differs(m) && self.t.view_indexes.iter().any(|i| i.view == m.name);
                let other_kind = module(self.d, &m.name).is_some_and(|x| x.kind != m.kind || x.parent != m.parent);
                let held = differs(m) && self.t.modules.iter().any(|x| bound.contains(&x.name) && x.name != m.name && names[&x.name].contains(&m.name));
                let on_rebuilt = m.parent.as_ref().is_some_and(|p| self.rebuilt.contains(p));
                if module(self.d, &m.name).is_some() && (stands || typed || indexed || other_kind || held || on_rebuilt) {
                    self.rebuilt.insert(m.name.clone());
                    moving.insert(m.name.clone());
                }
            }
            if before == (moving.len(), self.rebuilt.len(), self.recomputed.values().map(|v| v.len()).sum::<usize>()) {
                break;
            }
        }
        for (n, c) in &self.recomputed {
            self.touched.entry(n.clone()).or_default().extend(c.iter().cloned());
        }
    }

    /// Indexes and constraints that differ, or that stand on something that changes.
    fn parts_in_the_way(&self) -> (BTreeMap<Name, Removed>, BTreeMap<Name, Pairs>) {
        let known = Known::of(self.t);
        let moving = |e: &str, schema: &str| known.named_in(e, schema).iter().any(|n| module(self.t, n).is_some_and(|m| self.rebuilt.contains(n) || module(self.d, n).is_none_or(|x| !same_module(x, m))));
        let (mut removed, mut pairs) = (BTreeMap::new(), BTreeMap::new());
        let none = BTreeSet::new();
        for (d, t) in self.both() {
            if t.memory.is_some() || d.memory.is_some() {
                continue;
            }
            let touched = self.touched.get(&t.name).unwrap_or(&none);
            let longer = self.longer.get(&t.name).unwrap_or(&none);
            let p = Pairs {
                uniques: pair(&d.uniques, &t.uniques, |i| i.name.as_deref(), same_index),
                indexes: pair(&d.indexes, &t.indexes, |i| i.name.as_deref(), same_index),
                checks: pair(&d.checks, &t.checks, |c| c.name.as_deref(), same_check),
                foreign_keys: pair(&d.foreign_keys, &t.foreign_keys, |c| c.name.as_deref(), same_foreign_key),
            };
            let uses = |i: &Index, set: &BTreeSet<String>| {
                let filter = i.filter.as_deref().map(words).unwrap_or_default();
                let place = if let Some(Place::Partitioned { column, .. }) = &i.place { Some(column) } else { None };
                let all = i.kind == IndexKind::ClusteredColumnstore && !set.is_empty();
                all || i.columns.iter().map(|c| &c.name).chain(&i.included).chain(place).any(|c| set.contains(c)) || set.iter().any(|c| filter.contains(&c.to_lowercase()))
            };
            let ours = |pairs: &[Option<usize>], n: usize| pairs.iter().position(|x| *x == Some(n));
            let index = |pairs: &[Option<usize>], list: &[Index], n: usize, i: &Index| ours(pairs, n).is_none_or(|x| !same_index(&list[x], i)) || uses(i, touched);
            let key = |k: &Index| d.primary_key.as_ref().is_none_or(|x| !same_index(x, k) || (x.name.is_some() && k.name.is_some() && x.name != k.name)) || uses(k, touched) || uses(k, longer);
            let mut r = Removed {
                primary_key: t.primary_key.as_ref().is_some_and(key),
                uniques: t.uniques.iter().enumerate().map(|(n, i)| index(&p.uniques, &d.uniques, n, i)).collect(),
                indexes: t.indexes.iter().enumerate().map(|(n, i)| index(&p.indexes, &d.indexes, n, i)).collect(),
                checks: t
                    .checks
                    .iter()
                    .enumerate()
                    .map(|(n, c)| {
                        let w = words(&c.expression);
                        ours(&p.checks, n).is_none_or(|x| !same_check(&d.checks[x], c)) || touched.iter().any(|x| w.contains(&x.to_lowercase())) || moving(&c.expression, &t.name.schema)
                    })
                    .collect(),
                foreign_keys: Vec::new(),
                xml_indexes: Vec::new(),
                defaults: BTreeSet::new(),
            };
            for c in &t.columns {
                let Some(old) = &c.default else { continue };
                let new = d.columns.iter().find(|x| x.name == c.name).and_then(|x| x.default.as_ref());
                let differs = new.is_none_or(|x| bare_expression(&x.expression) != bare_expression(&old.expression) || (x.name.is_some() && old.name.is_some() && x.name != old.name));
                if differs || touched.contains(&c.name) || moving(&old.expression, &t.name.schema) {
                    r.defaults.insert(c.name.clone());
                }
            }
            r.xml_indexes = t.xml_indexes.iter().map(|x| r.primary_key || touched.contains(&x.column) || !d.xml_indexes.contains(x)).collect();
            // a secondary index goes with its primary one
            for n in 0..t.xml_indexes.len() {
                if let Some((primary, _)) = &t.xml_indexes[n].secondary {
                    r.xml_indexes[n] |= t.xml_indexes.iter().zip(&r.xml_indexes).any(|(x, gone)| x.name == *primary && *gone);
                }
            }
            removed.insert(t.name.clone(), r);
            pairs.insert(t.name.clone(), p);
        }
        // foreign keys last: they stand on the keys of other tables
        let mut foreign: BTreeMap<Name, Vec<bool>> = BTreeMap::new();
        for t in &self.t.tables {
            let list = t.foreign_keys.iter().enumerate().map(|(n, f)| {
                let Some((d, p)) = table(self.d, &t.name).zip(pairs.get(&t.name)) else { return true };
                let p: &Pairs = p;
                let differs = p.foreign_keys.iter().position(|x| *x == Some(n)).is_none_or(|x| !same_foreign_key(&d.foreign_keys[x], f));
                let changed = self.changed(&t.name);
                let there = self.changed(&f.to);
                let key_goes = table(self.t, &f.to).zip(removed.get(&f.to)).is_some_and(|(to, r)| {
                    let r: &Removed = r;
                    let covers = |i: &Index| i.columns.len() == f.to_columns.len() && i.columns.iter().all(|c| f.to_columns.contains(&c.name));
                    to.primary_key.as_ref().is_some_and(|k| r.primary_key && covers(k)) || to.uniques.iter().zip(&r.uniques).chain(to.indexes.iter().zip(&r.indexes)).any(|(i, gone)| *gone && covers(i))
                });
                differs || f.columns.iter().any(|c| changed.contains(c)) || f.to_columns.iter().any(|c| there.contains(c)) || key_goes || table(self.d, &f.to).is_none()
            });
            foreign.insert(t.name.clone(), list.collect());
        }
        for (n, f) in foreign {
            removed.entry(n).or_insert_with(Removed::default).foreign_keys = f;
        }
        (removed, pairs)
    }

    // -------------------------------------------------------------------- what goes first

    fn drop_modules(&mut self) {
        let known = Known::of(self.t);
        let going: Vec<&Module> = self.t.modules.iter().filter(|m| self.rebuilt.contains(&m.name) || module(self.d, &m.name).is_none()).collect();
        let needs = going.iter().map(|m| (m.name.clone(), known.named_in(&m.definition, &m.name.schema).into_iter().chain(m.parent.clone()).filter(|n| *n != m.name).collect())).collect();
        let names: Vec<Name> = going.iter().map(|m| m.name.clone()).collect();
        for n in in_order(&names, &needs).iter().rev() {
            let Some(m) = module(self.t, n) else { continue };
            self.gone.insert(vec![n.schema.clone(), n.name.clone()]);
            for i in self.t.view_indexes.iter().filter(|i| i.view == *n) {
                self.gone.insert(vec![n.schema.clone(), n.name.clone(), i.index.name.clone().unwrap_or_default()]);
            }
            let with_parent = m.parent.as_ref().is_some_and(|p| module(self.t, p).is_some_and(|x| self.rebuilt.contains(p) || module(self.d, &x.name).is_none()) || (table(self.t, p).is_some() && table(self.d, p).is_none()));
            if with_parent {
                continue;
            }
            let (word, on) = match m.kind {
                ModuleKind::View => ("VIEW", ""),
                ModuleKind::Procedure => ("PROCEDURE", ""),
                ModuleKind::Trigger => ("TRIGGER", ""),
                ModuleKind::DatabaseTrigger => ("TRIGGER", " ON DATABASE"),
                _ => ("FUNCTION", ""),
            };
            let again = self.rebuilt.contains(n);
            let sql = format!("DROP {word} {}{on};", module_name(m));
            self.push(step(if again { Action::Rebuild } else { Action::Drop }, module_kind(m), module_name(m), if again { Risk::Safe } else { Risk::Drops }, if again { AGAIN } else { "Only the database has it." }, sql));
        }
        // indexes of views that stay
        for i in &self.t.view_indexes {
            if self.gone.contains(&vec![i.view.schema.clone(), i.view.name.clone()]) || self.d.view_indexes.iter().any(|x| x.view == i.view && x.index.name == i.index.name && same_index(&x.index, &i.index)) {
                continue;
            }
            let name = i.index.name.clone().unwrap_or_default();
            let again = self.d.view_indexes.iter().any(|x| x.view == i.view && x.index.name == i.index.name);
            self.gone.insert(vec![i.view.schema.clone(), i.view.name.clone(), name.clone()]);
            self.push(step(if again { Action::Rebuild } else { Action::Drop }, "index", format!("{}.{}", i.view, q(&name)), if again { Risk::Safe } else { Risk::Drops }, if again { AGAIN } else { "Only the database has it." }, format!("DROP INDEX {} ON {};", q(&name), i.view)));
        }
    }

    /// A step that takes a part of a table away.
    fn drop_part(&mut self, t: &Name, kind: &'static str, name: &Option<String>, again: bool, sql: String) {
        let object = match name {
            Some(n) => {
                self.gone.insert(vec![t.schema.clone(), t.name.clone(), n.clone()]);
                self.gone.insert(vec![t.schema.clone(), n.clone()]);
                format!("{t}.{}", q(n))
            }
            None => format!("{t} (without a name)"),
        };
        let (action, risk, why) = if again { (Action::Rebuild, Risk::Safe, AGAIN) } else { (Action::Drop, Risk::Drops, "Only the database has it.") };
        self.push(step(action, kind, object, risk, why, sql));
    }

    fn drop_parts(&mut self, removed: &BTreeMap<Name, Removed>, pairs: &BTreeMap<Name, Pairs>) {
        for t in &self.t.tables {
            if t.history.is_some() && table(self.d, &t.name).is_none() {
                self.push(step(Action::Change, "table", t.name.to_string(), Risk::Safe, "A system-versioned table can't be dropped.", format!("ALTER TABLE {} SET (SYSTEM_VERSIONING = OFF);", t.name)));
            }
        }
        let has = |p: Option<&Vec<Option<usize>>>, n: usize| p.is_some_and(|p| p.contains(&Some(n)));
        for t in &self.t.tables {
            let Some(r) = removed.get(&t.name) else { continue };
            for (n, f) in t.foreign_keys.iter().enumerate().filter(|(n, _)| r.foreign_keys[*n]) {
                self.drop_part(&t.name, "foreign key", &f.name, has(pairs.get(&t.name).map(|p| &p.foreign_keys), n), drop_constraint(&t.name, &f.name, &find_foreign_key(&t.name, f)));
            }
        }
        for t in &self.t.tables {
            let (Some(r), Some(p), Some(d)) = (removed.get(&t.name), pairs.get(&t.name), table(self.d, &t.name)) else { continue };
            let secondary = |x: &&XmlIndex| x.secondary.is_none();
            let mut xml: Vec<&XmlIndex> = t.xml_indexes.iter().zip(&r.xml_indexes).filter(|(_, gone)| **gone).map(|(x, _)| x).collect();
            xml.sort_by_key(secondary);
            for x in xml {
                self.drop_part(&t.name, "XML index", &Some(x.name.clone()), d.xml_indexes.iter().any(|y| y.name == x.name), format!("DROP INDEX {} ON {};", q(&x.name), t.name));
            }
            let mut indexes: Vec<(usize, &Index)> = t.indexes.iter().enumerate().filter(|(n, _)| r.indexes[*n]).collect();
            indexes.sort_by_key(|(_, i)| matches!(i.kind, IndexKind::Clustered | IndexKind::ClusteredColumnstore));
            for (n, i) in indexes {
                self.drop_part(&t.name, "index", &i.name, has(Some(&p.indexes), n), format!("DROP INDEX {} ON {};", q(i.name.as_deref().unwrap_or_default()), t.name));
            }
            for (n, i) in t.uniques.iter().enumerate().filter(|(n, _)| r.uniques[*n]) {
                self.drop_part(&t.name, "unique constraint", &i.name, has(Some(&p.uniques), n), drop_constraint(&t.name, &i.name, &find_unique(&t.name, i)));
            }
            if let Some(k) = t.primary_key.as_ref().filter(|_| r.primary_key) {
                self.drop_part(&t.name, "primary key", &k.name, d.primary_key.is_some(), drop_constraint(&t.name, &k.name, &find_primary_key(&t.name)));
            }
            for (n, c) in t.checks.iter().enumerate().filter(|(n, _)| r.checks[*n]) {
                self.drop_part(&t.name, "check", &c.name, has(Some(&p.checks), n), drop_constraint(&t.name, &c.name, &find_check(&t.name, c)));
            }
            for c in t.columns.iter().filter(|c| r.defaults.contains(&c.name)) {
                let name = c.default.as_ref().and_then(|x| x.name.clone());
                let again = d.columns.iter().any(|x| x.name == c.name && x.default.is_some());
                let kept = !d.columns.iter().any(|x| x.name == c.name);
                self.drop_part(&t.name, "default", &name, again || kept, drop_constraint(&t.name, &name, &find_default(&t.name, &c.name)));
                if kept {
                    if let Some(s) = self.out.steps.last_mut() {
                        (s.action, s.why) = (Action::Drop, "Goes with its column.".into());
                    }
                }
            }
            for c in self.recomputed.get(&t.name).cloned().unwrap_or_default() {
                self.gone.insert(vec![t.name.schema.clone(), t.name.name.clone(), c.clone()]);
                self.push(step(Action::Rebuild, "computed column", format!("{}.{}", t.name, q(&c)), Risk::Safe, "Dropped here, and made again below, at the end of the table.", format!("ALTER TABLE {} DROP COLUMN {};", t.name, q(&c))));
            }
        }
    }

    fn drop_tables(&mut self) {
        for t in &self.t.tables {
            if table(self.d, &t.name).is_none() {
                self.gone.insert(vec![t.name.schema.clone(), t.name.name.clone()]);
                self.push(step(Action::Drop, "table", t.name.to_string(), Risk::LosesData, "Its rows go with it.", format!("DROP TABLE {};", t.name)));
            }
        }
    }

    // --------------------------------------------------------------- what other things need

    fn names_and_types(&mut self) {
        let (d, t) = (self.d, self.t);
        let create = |kind, name: String, sql| step(Action::Create, kind, name, Risk::Safe, "", sql);
        for r in d.roles.iter().filter(|r| !t.roles.iter().any(|x| x.name == r.name)) {
            self.push(create("role", q(&r.name), format!("CREATE ROLE {};", q(&r.name))));
        }
        for u in d.users.iter().filter(|u| !t.users.iter().any(|x| x.name == u.name)) {
            match sql::user(u) {
                Some(sql) => {
                    let (risk, why) = if u.login.is_some() { (Risk::Depends, "The server has to have the login.") } else if u.sign_in == SignIn::External { (Risk::Depends, "Microsoft Entra has to know the name.") } else { (Risk::Safe, "") };
                    self.push(step(Action::Create, "user", q(&u.name), risk, why, sql));
                }
                None => self.note(format!("User {} signs in with a password, which a package doesn't have. Create that user yourself.", q(&u.name))),
            }
        }
        for u in &d.users {
            if t.users.iter().any(|x| x.name == u.name && x != u) {
                self.note(format!("User {} differs. Cobalt doesn't change users that exist.", q(&u.name)));
            }
        }
        for s in &d.schemas {
            match t.schemas.iter().find(|x| x.name == s.name) {
                None => self.push(create("schema", q(&s.name), format!("CREATE SCHEMA {} AUTHORIZATION {};", q(&s.name), q(&s.owner)))),
                // what was granted on a schema goes when its owner changes
                Some(x) if x.owner != s.owner => {
                    self.push(step(Action::Change, "schema", q(&s.name), Risk::Safe, "Gets another owner.", format!("ALTER AUTHORIZATION ON SCHEMA::{} TO {};", q(&s.name), q(&s.owner))));
                    self.gone.insert(vec![s.name.clone()]);
                }
                _ => {}
            }
        }
        for r in &d.roles {
            let old = t.roles.iter().find(|x| x.name == r.name).map_or("dbo", |x| &x.owner);
            if old != r.owner {
                self.push(step(Action::Change, "role", q(&r.name), Risk::Safe, "Gets another owner.", format!("ALTER AUTHORIZATION ON ROLE::{} TO {};", q(&r.name), q(&r.owner))));
            }
        }
        for m in d.members.iter().filter(|m| !t.members.contains(m) && (d.users.iter().all(|u| u.name != m.member || t.users.iter().any(|x| x.name == u.name) || sql::user(u).is_some()))) {
            self.push(create("role member", format!("{} of {}", q(&m.member), q(&m.role)), format!("ALTER ROLE {} ADD MEMBER {};", q(&m.role), q(&m.member))));
        }
        macro_rules! by_name {
            ($list:ident, $kind:literal, |$x:ident| $name:expr, $sql:path, $same:expr) => {
                for $x in &d.$list {
                    match t.$list.iter().find(|y| y.name == $x.name) {
                        None => self.push(create($kind, $name, $sql($x))),
                        Some(y) if !$same($x, y) => self.note(format!("The {} {} differs. Cobalt doesn't change one that exists, because tables can be using it.", $kind, $name)),
                        _ => {}
                    }
                }
            };
        }
        by_name!(partition_functions, "partition function", |x| q(&x.name), sql::partition_function, |a: &PartitionFunction, b: &PartitionFunction| a == b);
        by_name!(partition_schemes, "partition scheme", |x| q(&x.name), sql::partition_scheme, |a: &PartitionScheme, b: &PartitionScheme| a == b);
        by_name!(alias_types, "type", |x| x.name.to_string(), sql::alias_type, |a: &AliasType, b: &AliasType| a == b);
        by_name!(xml_schemas, "XML schema collection", |x| x.name.to_string(), create_xml_schemas, |a: &XmlSchemas, b: &XmlSchemas| a == b);
        for s in &d.sequences {
            match t.sequences.iter().find(|x| x.name == s.name) {
                None => self.push(create("sequence", s.name.to_string(), sql::sequence(s))),
                Some(x) if x != s => {
                    if x.data_type != s.data_type || x.start != s.start {
                        self.note(format!("Sequence {} has another type or start value. Cobalt doesn't change those: the numbers already given out could come again.", s.name));
                    }
                    let same = Sequence { data_type: x.data_type.clone(), start: x.start.clone(), ..s.clone() };
                    if same != *x {
                        self.push(step(Action::Change, "sequence", s.name.to_string(), Risk::Safe, "", sql::alter_sequence(s)));
                    }
                }
                _ => {}
            }
        }
        for s in &d.synonyms {
            let make = format!("CREATE SYNONYM {} FOR {};", s.name, s.target);
            match t.synonyms.iter().find(|x| x.name == s.name) {
                None => self.push(create("synonym", s.name.to_string(), make)),
                Some(x) if x.target != s.target => {
                    self.gone.insert(vec![s.name.schema.clone(), s.name.name.clone()]);
                    self.push(step(Action::Change, "synonym", s.name.to_string(), Risk::Safe, "", format!("DROP SYNONYM {};\n{make}", s.name)));
                }
                _ => {}
            }
        }
    }

    // -------------------------------------------------------------- tables, types, modules

    /// Each after what it needs.
    fn objects(&mut self, removed: &BTreeMap<Name, Removed>, pairs: &BTreeMap<Name, Pairs>) {
        let (d, t) = (self.d, self.t);
        let known = Known::of(d);
        let mut needs: BTreeMap<Name, BTreeSet<Name>> = BTreeMap::new();
        let mut nodes = Vec::new();
        let types = |columns: &[Column]| columns.iter().filter_map(|c| c.data_type.schema.as_ref().map(|s| Name::new(s, &c.data_type.name))).collect::<Vec<_>>();
        let changed_type = |x: &TableType| t.table_types.iter().find(|y| y.name == x.name).is_none_or(|y| !same_type(x, y));
        for x in d.table_types.iter().filter(|x| changed_type(x)) {
            if t.table_types.iter().any(|y| y.name == x.name) {
                self.gone.insert(vec![x.name.schema.clone(), x.name.name.clone()]);
                self.push(step(Action::Rebuild, "type", x.name.to_string(), Risk::Safe, AGAIN, format!("DROP TYPE {};", x.name)));
            }
            nodes.push(x.name.clone());
            needs.insert(x.name.clone(), types(&x.columns).into_iter().collect());
        }
        for x in &d.tables {
            nodes.push(x.name.clone());
            let on = expressions(x).flat_map(|e| known.named_in(e, &x.name.schema)).chain(types(&x.columns)).chain(x.history.clone());
            needs.insert(x.name.clone(), on.filter(|n| *n != x.name).collect());
        }
        // triggers last: nothing needs them
        for x in d.modules.iter().filter(|m| m.parent.is_none()).chain(d.modules.iter().filter(|m| m.parent.is_some())) {
            nodes.push(x.name.clone());
            needs.insert(x.name.clone(), known.named_in(&x.definition, &x.name.schema).into_iter().chain(x.parent.clone()).filter(|n| *n != x.name).collect());
        }
        for n in in_order(&nodes, &needs) {
            if let Some(x) = d.table_types.iter().find(|x| x.name == n) {
                let again = t.table_types.iter().any(|y| y.name == n);
                self.push(step(if again { Action::Rebuild } else { Action::Create }, "type", n.to_string(), Risk::Safe, "", sql::table_type(x)));
            } else if let Some(x) = table(d, &n) {
                match table(t, &n) {
                    None => self.new_table(x),
                    Some(old) => {
                        if let (Some(r), Some(p)) = (removed.get(&n), pairs.get(&n)) {
                            self.change_table(x, old, r, p);
                        }
                    }
                }
            } else if let Some(m) = module(d, &n) {
                self.make_module(m);
            }
        }
    }

    fn new_table(&mut self, x: &Table) {
        let mut s = step(Action::Create, "table", x.name.to_string(), Risk::Safe, "", sql::table(x));
        s.settings.0 = x.ansi_nulls;
        self.push(s);
        for c in x.checks.iter().filter(|c| c.disabled) {
            self.push(step(Action::Change, "check", part(&x.name, &c.name), Risk::Safe, "It is disabled in the package.", constraint_state(&x.name, &c.name, &find_check(&x.name, c), "NOCHECK")));
        }
        if x.memory.is_some() {
            return;
        }
        for i in clustered_first(&x.indexes) {
            self.make_index(&x.name, i, sql::home(x), false, false);
        }
        for i in xml_first(&x.xml_indexes) {
            self.push(step(Action::Create, "XML index", format!("{}.{}", x.name, q(&i.name)), Risk::Safe, "", sql::xml_index(&x.name, i)));
        }
    }

    fn make_index(&mut self, on: &Name, i: &Index, home: Option<&Place>, again: bool, rows: bool) {
        let action = if again { Action::Rebuild } else { Action::Create };
        let (risk, why) = match (rows, i.unique && !again) {
            (true, true) => (Risk::Depends, "Fails if two rows have the same values."),
            (true, false) => (Risk::Safe, LONG),
            _ => (Risk::Safe, ""),
        };
        let mut s = step(action, "index", part(on, &i.name), risk, why, sql::index(on, i, home));
        if i.disabled {
            s.batches.push(format!("ALTER INDEX {} ON {on} DISABLE;", q(i.name.as_deref().unwrap_or_default())));
        }
        self.push(s);
    }

    fn change_table(&mut self, d: &Table, t: &Table, r: &Removed, p: &Pairs) {
        let on = &d.name;
        let follows = self.follows(on);
        let of = |c: &str| format!("{on}.{}", q(c));
        let recomputed = self.recomputed.get(on).cloned().unwrap_or_default();
        if !follows {
            for c in &d.columns {
                let Some(old) = t.columns.iter().find(|x| x.name == c.name) else {
                    let fails = c.computed.is_none() && !c.nullable && c.default.is_none() && c.identity.is_none() && c.data_type.name != "timestamp";
                    let (risk, why) = if fails { (Risk::Depends, "Fails if the table has rows: the column takes no NULL and has no default.") } else { (Risk::Safe, "") };
                    self.push(step(Action::Create, "column", of(&c.name), risk, why, format!("ALTER TABLE {on} ADD {}{};", sql::column(c), if c.default.is_some() && c.nullable { " WITH VALUES" } else { "" })));
                    continue;
                };
                self.change_column(on, c, old);
            }
            for c in t.columns.iter().filter(|x| !d.columns.iter().any(|c| c.name == x.name)) {
                self.gone.insert(vec![on.schema.clone(), on.name.clone(), c.name.clone()]);
                let (risk, why) = if c.computed.is_some() { (Risk::Drops, "Only the database has it.") } else { (Risk::LosesData, "Its values go with it.") };
                self.push(step(Action::Drop, "column", of(&c.name), risk, why, format!("ALTER TABLE {on} DROP COLUMN {};", q(&c.name))));
            }
            for c in d.columns.iter().filter(|c| recomputed.contains(&c.name)) {
                self.push(step(Action::Rebuild, "computed column", of(&c.name), Risk::Safe, "", format!("ALTER TABLE {on} ADD {};", sql::column(c))));
            }
        }
        for c in &d.columns {
            let (Some(new), Some(old)) = (&c.default, t.columns.iter().find(|x| x.name == c.name)) else { continue };
            let object = format!("{} for {}", new.name.as_deref().map_or("(without a name)".into(), q), of(&c.name));
            if old.default.is_none() || r.defaults.contains(&c.name) {
                self.push(step(if old.default.is_some() { Action::Rebuild } else { Action::Create }, "default", object, Risk::Safe, "", format!("ALTER TABLE {on} ADD {} FOR {};", sql::default(new), q(&c.name))));
            } else if let (Some(n), Some(None)) = (&new.name, old.default.as_ref().map(|x| &x.name)) {
                self.push(rename(on, "default", n, &find_default(on, &c.name)));
            }
        }
        let home = sql::home(d);
        if let Some(k) = &d.primary_key {
            let old = t.primary_key.as_ref();
            if old.is_none() || r.primary_key {
                let (risk, why) = if old.is_none_or(|o| o.columns != k.columns) { (Risk::Depends, "Fails if two rows have the same values, or if a column takes NULL.") } else { (Risk::Safe, LONG) };
                self.push(step(if old.is_some() { Action::Rebuild } else { Action::Create }, "primary key", part(on, &k.name), risk, why, format!("ALTER TABLE {on} ADD {};", sql::key(k, true, home))));
            } else if let Some(o) = old {
                self.index_in_place(on, "primary key", k, o, &find_primary_key(on));
            }
        }
        // the clustered index before the others, or they would all be built twice
        for (k, kind) in [(true, "unique constraint"), (false, "index")] {
            let (ours, theirs, pairs, gone) = if k { (&d.uniques, &t.uniques, &p.uniques, &r.uniques) } else { (&d.indexes, &t.indexes, &p.indexes, &r.indexes) };
            let mut order: Vec<usize> = (0..ours.len()).collect();
            order.sort_by_key(|n| !matches!(ours[*n].kind, IndexKind::Clustered | IndexKind::ClusteredColumnstore));
            for n in order {
                let i = &ours[n];
                match pairs[n].filter(|x| !gone[*x]) {
                    Some(x) => self.index_in_place(on, kind, i, &theirs[x], &find_unique(on, &theirs[x])),
                    None if k => {
                        let again = pairs[n].is_some();
                        let (risk, why) = if again { (Risk::Safe, LONG) } else { (Risk::Depends, "Fails if two rows have the same values.") };
                        self.push(step(if again { Action::Rebuild } else { Action::Create }, kind, part(on, &i.name), risk, why, format!("ALTER TABLE {on} ADD {};", sql::key(i, false, home))));
                    }
                    None => self.make_index(on, i, home, pairs[n].is_some(), true),
                }
            }
        }
        for x in xml_first(&d.xml_indexes) {
            let old = t.xml_indexes.iter().position(|y| y.name == x.name);
            if old.is_none_or(|n| r.xml_indexes[n]) {
                self.push(step(if old.is_some() { Action::Rebuild } else { Action::Create }, "XML index", format!("{on}.{}", q(&x.name)), Risk::Safe, LONG, sql::xml_index(on, x)));
            }
        }
        for (n, c) in d.checks.iter().enumerate() {
            match p.checks[n].filter(|x| !r.checks[*x]) {
                None => {
                    let again = p.checks[n].is_some();
                    let with = if c.disabled || c.not_trusted { "NOCHECK" } else { "CHECK" };
                    let (risk, why) = if with == "CHECK" { (Risk::Depends, "Fails if a row breaks it.") } else { (Risk::Safe, "The rows aren't checked, as in the package.") };
                    let mut s = step(if again { Action::Rebuild } else { Action::Create }, "check", part(on, &c.name), risk, why, format!("ALTER TABLE {on} WITH {with} ADD {};", sql::check(c)));
                    if c.disabled {
                        s.batches.push(constraint_state(on, &c.name, &find_check(on, c), "NOCHECK"));
                    }
                    self.push(s);
                }
                Some(x) => {
                    let old = &t.checks[x];
                    if let (Some(new), None) = (&c.name, &old.name) {
                        self.push(rename(on, "check", new, &find_check(on, old)));
                    }
                    let name = c.name.clone().or(old.name.clone());
                    self.state(on, "check", &name, (c.disabled, c.not_trusted), (old.disabled, old.not_trusted), &find_check(on, old));
                }
            }
        }
        if d.compression != t.compression && t.memory.is_none() {
            let partitioned = matches!(d.place, Some(Place::Partitioned { .. }));
            self.push(step(Action::Change, "table", on.to_string(), Risk::Safe, "Rebuilds the table with other compression. Takes a while on a large table.", rebuild(&format!("TABLE {on}"), &d.compression, partitioned)));
        }
    }

    fn change_column(&mut self, on: &Name, c: &Column, old: &Column) {
        if c.computed.is_some() || old.computed.is_some() || (c.data_type.name == "timestamp") != (old.data_type.name == "timestamp") {
            return;
        }
        let object = format!("{on}.{}", q(&c.name));
        let alter = |what: String| format!("ALTER TABLE {on} ALTER COLUMN {} {what};", q(&c.name));
        if retyped(c, old) {
            let (risk, why) = match width(&old.data_type, &c.data_type) {
                Width::Other if c.data_type != old.data_type => (Risk::LosesData, "The values are converted. What doesn't fit is rounded, or stops the publish."),
                _ if old.nullable && !c.nullable => (Risk::Depends, "Fails if the column has a NULL."),
                Width::Longer => (Risk::Safe, ""),
                _ => (Risk::Safe, LONG),
            };
            let collate = c.collation.as_ref().or(self.d_collation(c)).map(|x| format!(" COLLATE {x}")).unwrap_or_default();
            self.push(step(Action::Change, "column", object.clone(), risk, why, alter(format!("{}{collate} {}", sql::data_type(&c.data_type), if c.nullable { "NULL" } else { "NOT NULL" }))));
        }
        for (new, was, word) in [(c.row_guid, old.row_guid, "ROWGUIDCOL"), (c.sparse, old.sparse, "SPARSE"), (c.hidden, old.hidden, "HIDDEN")] {
            if new != was {
                self.push(step(Action::Change, "column", object.clone(), Risk::Safe, "", alter(format!("{} {word}", if new { "ADD" } else { "DROP" }))));
            }
        }
        if c.masked != old.masked {
            let (risk, why, what) = match &c.masked {
                Some(m) => (Risk::Safe, "", format!("ADD MASKED WITH (FUNCTION = '{}')", m.replace('\'', "''"))),
                None => (Risk::Depends, "Everybody who can read the table sees the values.", "DROP MASKED".into()),
            };
            self.push(step(Action::Change, "column", object, risk, why, alter(what)));
        }
    }

    /// Text without a collation of its own has the database's: `ALTER COLUMN` would give it that
    /// anyway, but only when it is said is it clear which one that is.
    fn d_collation(&self, c: &Column) -> Option<&String> {
        let is_text = c.data_type.schema.is_none() && ["char", "varchar", "nchar", "nvarchar", "text", "ntext"].contains(&c.data_type.name.as_str());
        Some(&self.t.options.collation).filter(|x| is_text && !x.is_empty())
    }

    /// The differences that need no new index.
    fn index_in_place(&mut self, on: &Name, kind: &'static str, i: &Index, old: &Index, find: &str) {
        if let (Some(n), None) = (&i.name, &old.name) {
            self.push(rename(on, kind, n, find));
        }
        let Some(name) = i.name.as_ref().or(old.name.as_ref()) else {
            if i.compression != old.compression || i.disabled != old.disabled {
                self.note(format!("A {kind} of {on} without a name has other compression, or is disabled in only one of the two. Cobalt doesn't change that."));
            }
            return;
        };
        let object = format!("{on}.{}", q(name));
        if i.disabled && !old.disabled {
            self.push(step(Action::Change, kind, object, Risk::Safe, "It is disabled in the package.", format!("ALTER INDEX {} ON {on} DISABLE;", q(name))));
        } else if !i.disabled && (old.disabled || i.compression != old.compression) {
            let partitioned = matches!(i.place, Some(Place::Partitioned { .. }));
            let columnstore = matches!(i.kind, IndexKind::Columnstore | IndexKind::ClusteredColumnstore);
            let sql = if i.compression.is_empty() && columnstore { format!("ALTER INDEX {} ON {on} REBUILD WITH (DATA_COMPRESSION = COLUMNSTORE);", q(name)) } else { rebuild(&format!("INDEX {} ON {on}", q(name)), &i.compression, partitioned) };
            self.push(step(Action::Change, kind, object, Risk::Safe, LONG, sql));
        }
    }

    /// Enable, disable, or check again a constraint that is otherwise the same.
    fn state(&mut self, on: &Name, kind: &'static str, name: &Option<String>, (disabled, not_trusted): (bool, bool), old: (bool, bool), find: &str) {
        if (disabled, not_trusted) == old || (disabled && old.0) {
            return;
        }
        let (how, risk, why) = match (disabled, not_trusted) {
            (true, _) => ("NOCHECK", Risk::Safe, "It is disabled in the package."),
            (false, true) if old.0 => ("WITH NOCHECK CHECK", Risk::Safe, "The rows aren't checked, as in the package."),
            // the database is stricter than the package
            (false, true) => return,
            _ => ("WITH CHECK CHECK", Risk::Depends, "Checks the rows that are there, and fails if one breaks it."),
        };
        self.push(step(Action::Change, kind, part(on, name), risk, why, constraint_state(on, name, find, how)));
    }

    fn make_module(&mut self, m: &Module) {
        let old = module(self.t, &m.name);
        let again = self.rebuilt.contains(&m.name);
        let settings = (m.ansi_nulls, m.quoted_identifier);
        let mut made = true;
        match old {
            None => self.push(Step { settings, ..step(Action::Create, module_kind(m), module_name(m), Risk::Safe, "", m.definition.clone()) }),
            Some(_) if again => self.push(Step { settings, ..step(Action::Rebuild, module_kind(m), module_name(m), Risk::Safe, "", m.definition.clone()) }),
            Some(o) if !same_module(m, o) => self.push(Step { settings, ..step(Action::Change, module_kind(m), module_name(m), Risk::Safe, "", as_alter(&m.definition)) }),
            _ => made = false,
        }
        if matches!(m.kind, ModuleKind::Trigger | ModuleKind::DatabaseTrigger) {
            let was = old.filter(|_| !again).is_some_and(|o| o.disabled);
            if was != m.disabled {
                let on = m.parent.as_ref().map_or("DATABASE".into(), |p| p.to_string());
                let word = if m.disabled { "DISABLE" } else { "ENABLE" };
                self.push(step(Action::Change, module_kind(m), module_name(m), Risk::Safe, if m.disabled { "It is disabled in the package." } else { "It is enabled in the package." }, format!("{word} TRIGGER {} ON {on};", module_name(m))));
            }
        }
        if m.kind != ModuleKind::View {
            return;
        }
        let indexes: Vec<Index> = self.d.view_indexes.iter().filter(|i| i.view == m.name).map(|i| i.index.clone()).collect();
        let home = sql::view_home(self.d, &m.name).cloned();
        for i in clustered_first(&indexes) {
            let was = self.t.view_indexes.iter().find(|x| x.view == m.name && x.index.name == i.name);
            let stays = !(made && (again || old.is_none())) && was.is_some_and(|x| same_index(&x.index, i));
            match was {
                Some(x) if stays => self.index_in_place(&m.name, "index", i, &x.index, ""),
                _ => self.make_index(&m.name, i, home.as_ref(), was.is_some(), true),
            }
        }
    }

    fn foreign_keys(&mut self, removed: &BTreeMap<Name, Removed>, pairs: &BTreeMap<Name, Pairs>) {
        for d in &self.d.tables {
            let old = table(self.t, &d.name);
            for (n, f) in d.foreign_keys.iter().enumerate() {
                let was = pairs.get(&d.name).and_then(|p| p.foreign_keys.get(n).copied().flatten());
                let stays = was.filter(|x| removed.get(&d.name).is_some_and(|r| !r.foreign_keys[*x]));
                if let (Some(x), Some(t)) = (stays, old) {
                    let o = &t.foreign_keys[x];
                    if let (Some(new), None) = (&f.name, &o.name) {
                        let s = rename(&d.name, "foreign key", new, &find_foreign_key(&d.name, o));
                        self.push(s);
                    }
                    let name = f.name.clone().or(o.name.clone());
                    self.state(&d.name, "foreign key", &name, (f.disabled, f.not_trusted), (o.disabled, o.not_trusted), &find_foreign_key(&d.name, o));
                    continue;
                }
                let with = if f.disabled || (f.not_trusted && old.is_some()) { "NOCHECK" } else { "CHECK" };
                let (risk, why) = match (old.is_some(), with) {
                    (true, "CHECK") => (Risk::Depends, "Fails if a row refers to one that isn't there."),
                    (true, _) => (Risk::Safe, "The rows aren't checked, as in the package."),
                    _ => (Risk::Safe, ""),
                };
                let mut s = step(if was.is_some() { Action::Rebuild } else { Action::Create }, "foreign key", part(&d.name, &f.name), risk, why, format!("ALTER TABLE {} WITH {with} ADD {};", d.name, sql::foreign_key(f)));
                if f.disabled {
                    s.batches.push(constraint_state(&d.name, &f.name, &find_foreign_key(&d.name, f), "NOCHECK"));
                }
                self.push(s);
            }
        }
    }

    // -------------------------------------------------------------------- what goes last

    /// What tables and modules used, which only now nothing does.
    fn leftovers(&mut self) {
        let (d, t) = (self.d, self.t);
        let mut out: Vec<(&'static str, String, String, Vec<String>)> = Vec::new();
        let two = |n: &Name| vec![n.schema.clone(), n.name.clone()];
        for x in t.synonyms.iter().filter(|x| !d.synonyms.iter().any(|y| y.name == x.name)) {
            out.push(("synonym", x.name.to_string(), format!("DROP SYNONYM {};", x.name), two(&x.name)));
        }
        for x in t.sequences.iter().filter(|x| !d.sequences.iter().any(|y| y.name == x.name)) {
            out.push(("sequence", x.name.to_string(), format!("DROP SEQUENCE {};", x.name), two(&x.name)));
        }
        let types = t.table_types.iter().map(|x| &x.name).filter(|n| !d.table_types.iter().any(|y| y.name == **n)).chain(t.alias_types.iter().map(|x| &x.name).filter(|n| !d.alias_types.iter().any(|y| y.name == **n)));
        for n in types {
            out.push(("type", n.to_string(), format!("DROP TYPE {n};"), two(n)));
        }
        for x in t.xml_schemas.iter().filter(|x| !d.xml_schemas.iter().any(|y| y.name == x.name)) {
            out.push(("XML schema collection", x.name.to_string(), format!("DROP XML SCHEMA COLLECTION {};", x.name), two(&x.name)));
        }
        for x in t.partition_schemes.iter().filter(|x| !d.partition_schemes.iter().any(|y| y.name == x.name)) {
            out.push(("partition scheme", q(&x.name), format!("DROP PARTITION SCHEME {};", q(&x.name)), vec![x.name.clone()]));
        }
        for x in t.partition_functions.iter().filter(|x| !d.partition_functions.iter().any(|y| y.name == x.name)) {
            out.push(("partition function", q(&x.name), format!("DROP PARTITION FUNCTION {};", q(&x.name)), vec![x.name.clone()]));
        }
        for x in t.members.iter().filter(|x| !d.members.contains(x)) {
            out.push(("role member", format!("{} of {}", q(&x.member), q(&x.role)), format!("ALTER ROLE {} DROP MEMBER {};", q(&x.role), q(&x.member)), Vec::new()));
        }
        for x in t.schemas.iter().filter(|x| !d.schemas.iter().any(|y| y.name == x.name)) {
            out.push(("schema", q(&x.name), format!("DROP SCHEMA {};", q(&x.name)), vec![x.name.clone()]));
        }
        for x in t.users.iter().filter(|x| !d.users.iter().any(|y| y.name == x.name)) {
            out.push(("user", q(&x.name), format!("DROP USER {};", q(&x.name)), vec![x.name.clone()]));
        }
        for x in t.roles.iter().filter(|x| !d.roles.iter().any(|y| y.name == x.name)) {
            out.push(("role", q(&x.name), format!("DROP ROLE {};", q(&x.name)), vec![x.name.clone()]));
        }
        for (kind, object, sql, path) in out {
            if !path.is_empty() {
                self.gone.insert(path);
            }
            let risk = if kind == "schema" { Risk::Depends } else { Risk::Drops };
            self.push(step(Action::Drop, kind, object, risk, if kind == "schema" { "Fails if something Cobalt doesn't know is still in it." } else { "Only the database has it." }, sql));
        }
    }

    /// Did what `on` names go, or something it is part of?
    fn went(&self, on: &Host) -> bool {
        (1..=on.path.len()).any(|n| self.gone.contains(&on.path[..n].to_vec()))
    }

    fn permissions(&mut self) {
        let (d, t) = (self.d, self.t);
        let dropped = |n: &str| !d.users.iter().any(|u| u.name == n) && !d.roles.iter().any(|r| r.name == n) && (t.users.iter().any(|u| u.name == n) || t.roles.iter().any(|r| r.name == n));
        for p in t.permissions.iter().filter(|p| !d.permissions.contains(p) && !self.went(&p.on) && !dropped(&p.to)).collect::<Vec<_>>() {
            // another state of the same permission replaces it below
            if d.permissions.iter().any(|x| (&x.permission, &x.on, &x.to) == (&p.permission, &p.on, &p.to)) && p.state != PermissionState::GrantWithGrantOption {
                continue;
            }
            match sql::revoke(p, t) {
                Some(sql) => self.push(step(Action::Drop, "permission", permission_name(p), Risk::Drops, "Only the database has it.", sql)),
                None => self.note(format!("Permission {} is on something Cobalt can't take permissions from.", permission_name(p))),
            }
        }
        for p in d.permissions.iter().filter(|p| !t.permissions.contains(p) || self.went(&p.on)).collect::<Vec<_>>() {
            match sql::grant(p, d).filter(|_| exists(d, &p.on)) {
                Some(sql) => self.push(step(Action::Create, "permission", permission_name(p), Risk::Safe, "", sql)),
                None => self.note(format!("Permission {} is on something the package doesn't have.", permission_name(p))),
            }
        }
    }

    fn properties(&mut self) {
        let (d, t) = (self.d, self.t);
        let call = |p: &'static str, x: &Property, value: bool, s: &Schema| sql::property_host(&x.on, s).map(|h| format!("EXEC sys.{p} {}{}{h};", text(&x.name), if value { format!(", {}", text(&x.value)) } else { String::new() }));
        let find = |list: &'a [Property], x: &Property| list.iter().find(|y| (&y.on, &y.name) == (&x.on, &x.name));
        for x in &t.properties {
            if find(&d.properties, x).is_none() && !self.went(&x.on) {
                if let Some(sql) = call("sp_dropextendedproperty", x, false, t) {
                    self.push(step(Action::Drop, "extended property", property_name(x), Risk::Drops, "Only the database has it.", sql));
                }
            }
        }
        for x in &d.properties {
            let old = find(&t.properties, x).filter(|_| !self.went(&x.on));
            if old.is_some_and(|o| o.value == x.value) {
                continue;
            }
            let (action, p) = if old.is_some() { (Action::Change, "sp_updateextendedproperty") } else { (Action::Create, "sp_addextendedproperty") };
            match call(p, x, true, d).filter(|_| exists(d, &x.on)) {
                Some(sql) => self.push(step(action, "extended property", property_name(x), Risk::Safe, "", sql)),
                None => self.note(format!("Extended property {} is on something without a name of its own, so Cobalt can't set it.", property_name(x))),
            }
        }
    }
}

fn retyped(c: &Column, old: &Column) -> bool {
    c.data_type != old.data_type || c.nullable != old.nullable || c.collation != old.collation
}

fn create_xml_schemas(x: &XmlSchemas) -> String {
    format!("CREATE XML SCHEMA COLLECTION {} AS {};", x.name, text(&x.xsd))
}

fn part(on: &Name, name: &Option<String>) -> String {
    name.as_ref().map_or(format!("{on} (without a name)"), |n| format!("{on}.{}", q(n)))
}

fn clustered_first(list: &[Index]) -> Vec<&Index> {
    let mut out: Vec<&Index> = list.iter().collect();
    out.sort_by_key(|i| !matches!(i.kind, IndexKind::Clustered | IndexKind::ClusteredColumnstore));
    out
}

fn xml_first(list: &[XmlIndex]) -> Vec<&XmlIndex> {
    let mut out: Vec<&XmlIndex> = list.iter().collect();
    out.sort_by_key(|x| x.secondary.is_some());
    out
}

fn rebuild(what: &str, all: &[Compression], partitioned: bool) -> String {
    let level = |l| match l {
        CompressionLevel::Row => "ROW",
        CompressionLevel::Page => "PAGE",
        CompressionLevel::ColumnstoreArchive => "COLUMNSTORE_ARCHIVE",
    };
    let one = all.first().map_or("NONE", |c| level(c.level));
    if !partitioned || all.is_empty() {
        return format!("ALTER {what} REBUILD WITH (DATA_COMPRESSION = {one});");
    }
    let each = all.iter().map(|c| format!("DATA_COMPRESSION = {} ON PARTITIONS ({})", level(c.level), c.partition)).collect::<Vec<_>>();
    format!("ALTER {what} REBUILD PARTITION = ALL WITH ({});", each.join(", "))
}

// -------------------------------------------------------------- constraints without a name

/// The server's name for a part the model has no name of, found by what it is.
fn find_primary_key(t: &Name) -> String {
    format!("SELECT name FROM sys.key_constraints WHERE parent_object_id = OBJECT_ID({}) AND type = 'PK'", text(&t.to_string()))
}

fn find_default(t: &Name, column: &str) -> String {
    format!("SELECT d.name FROM sys.default_constraints d JOIN sys.columns c ON c.object_id = d.parent_object_id AND c.column_id = d.parent_column_id WHERE d.parent_object_id = OBJECT_ID({}) AND c.name = {}", text(&t.to_string()), text(column))
}

fn find_unique(t: &Name, i: &Index) -> String {
    let columns: String = i
        .columns
        .iter()
        .enumerate()
        .map(|(n, c)| format!(" AND EXISTS (SELECT 1 FROM sys.index_columns x JOIN sys.columns c ON c.object_id = x.object_id AND c.column_id = x.column_id WHERE x.object_id = k.parent_object_id AND x.index_id = k.unique_index_id AND x.key_ordinal = {} AND c.name = {})", n + 1, text(&c.name)))
        .collect();
    format!("SELECT TOP (1) k.name FROM sys.key_constraints k WHERE k.parent_object_id = OBJECT_ID({}) AND k.type = 'UQ' AND k.is_system_named = 1 AND (SELECT COUNT(*) FROM sys.index_columns x WHERE x.object_id = k.parent_object_id AND x.index_id = k.unique_index_id AND x.key_ordinal > 0) = {}{columns}", text(&t.to_string()), i.columns.len())
}

fn find_check(t: &Name, c: &Check) -> String {
    let plain = |s: &str| format!("REPLACE({s}, CHAR(13), N'')");
    // the server's text has one more pair of parentheses than the model's, and can have more
    format!("SELECT TOP (1) name FROM sys.check_constraints WHERE parent_object_id = OBJECT_ID({}) AND is_system_named = 1 ORDER BY CASE WHEN {} IN ({}, {}) THEN 0 ELSE 1 END, object_id DESC", text(&t.to_string()), plain("definition"), text(&format!("({})", c.expression)), text(&format!("(({}))", c.expression)))
}

fn find_foreign_key(t: &Name, f: &ForeignKey) -> String {
    let columns: String = f
        .columns
        .iter()
        .enumerate()
        .map(|(n, c)| format!(" AND EXISTS (SELECT 1 FROM sys.foreign_key_columns x JOIN sys.columns c ON c.object_id = x.parent_object_id AND c.column_id = x.parent_column_id WHERE x.constraint_object_id = f.object_id AND x.constraint_column_id = {} AND c.name = {})", n + 1, text(c)))
        .collect();
    format!("SELECT TOP (1) f.name FROM sys.foreign_keys f WHERE f.parent_object_id = OBJECT_ID({}) AND f.referenced_object_id = OBJECT_ID({}) AND f.is_system_named = 1{columns}", text(&t.to_string()), text(&f.to.to_string()))
}

/// `before` + the name + `after`, run with the name `find` gives.
fn with_name(find: &str, before: &str, after: &str) -> String {
    format!(
        "DECLARE @name sysname = ({find});\nIF @name IS NULL BEGIN;\n    THROW 50000, N'The constraint is not there any more. Compare again.', 1;\nEND;\nDECLARE @sql nvarchar(max) = {} + QUOTENAME(@name) + {};\nEXEC (@sql);",
        text(before),
        text(after)
    )
}

fn drop_constraint(t: &Name, name: &Option<String>, find: &str) -> String {
    match name {
        Some(n) => format!("ALTER TABLE {t} DROP CONSTRAINT {};", q(n)),
        None => with_name(find, &format!("ALTER TABLE {t} DROP CONSTRAINT "), ";"),
    }
}

/// `how`: `NOCHECK`, `WITH CHECK CHECK`.
fn constraint_state(t: &Name, name: &Option<String>, find: &str, how: &str) -> String {
    match name {
        Some(n) => format!("ALTER TABLE {t} {how} CONSTRAINT {};", q(n)),
        None => with_name(find, &format!("ALTER TABLE {t} {how} CONSTRAINT "), ";"),
    }
}

fn rename(t: &Name, kind: &'static str, to: &str, find: &str) -> Step {
    let sql = format!("DECLARE @name nvarchar(600) = {} + QUOTENAME(({find}));\nEXEC sys.sp_rename @name, {}, N'OBJECT';", text(&format!("{}.", q(&t.schema))), text(to));
    step(Action::Change, kind, format!("{t}.{}", q(to)), Risk::Safe, "Gets the name the package has for it.", sql)
}
