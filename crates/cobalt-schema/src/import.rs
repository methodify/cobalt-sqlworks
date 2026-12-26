//! Splits what makes an empty database like a bacpac's into what comes before the rows and what
//! comes after them.
//!
//! Before: the tables with their clustered indexes and primary keys, and what those stand on. After:
//! everything that is quicker to make over rows that are there, that the rows could break while they
//! arrive in no order, or that would act on them (triggers, the times of a system-versioned table).

use crate::pack::Platform;
use crate::publish::{expressions, plan, step, Action, Choices, Plan, Risk, Step};
use crate::refs::Known;
use crate::{model::*, sql, State};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Default)]
pub struct Stages {
    pub before: Plan,
    /// Every step stands alone: one that fails costs only itself and what needs it.
    pub after: Vec<Step>,
    /// What isn't made, and why.
    pub notes: Vec<String>,
}

/// How to import `source` into a database that has nothing but `target`, which is what a new one has.
pub fn stages(source: &Schema, target: &Schema, platform: Platform) -> Stages {
    let bare = bare(source);
    let before = plan(&bare, target, platform, Choices { options: true, ..Default::default() });
    if before.blocked.is_some() {
        return Stages { before, ..Default::default() };
    }
    let mut after = Vec::new();
    // as the database is once the rows and their times are in
    let mut there = bare;
    for (t, full) in there.tables.iter_mut().zip(&source.tables) {
        after.extend(times(full));
        t.history = full.history.clone();
        for (c, f) in t.columns.iter_mut().zip(&full.columns) {
            (c.generated, c.hidden) = (f.generated, f.hidden);
        }
    }
    there.options = source.options.clone();
    there.schemas.iter_mut().for_each(|s| s.owner = "dbo".into());
    (there.users, there.roles, there.members, there.permissions) = (target.users.clone(), target.roles.clone(), target.members.clone(), target.permissions.clone());
    let rest = plan(source, &there, platform, Choices { sign_ins: true, options: true, drops: false });
    after.extend(rest.before);
    after.extend(rest.steps);
    let mut notes = before.notes.clone();
    // both plans say some things
    notes.extend(rest.notes.into_iter().filter(|n| !before.notes.contains(n)));
    // the bare plan leaves these to the second one
    notes.retain(|n| !n.contains("**"));
    Stages { before, after, notes }
}

/// The tables as the rows go in.
fn bare(source: &Schema) -> Schema {
    let mut s = source.clone();
    for t in &mut s.tables {
        t.foreign_keys.clear();
        t.checks.clear();
        t.history = None;
        for c in &mut t.columns {
            (c.generated, c.hidden) = (None, false);
        }
        // a memory-optimized table is made with its indexes, and keeps those
        if t.memory.is_none() {
            t.uniques.retain(|i| i.is_clustered());
            t.indexes.retain(|i| i.is_clustered());
            t.xml_indexes.clear();
        }
    }
    s.view_indexes.clear();
    s.properties.clear();
    // the functions that computed columns and defaults call, and what those call
    let known = Known::of(source);
    let mut wanted: BTreeSet<Name> = s.tables.iter().flat_map(|t| expressions(t).flat_map(|e| known.named_in(e, &t.name.schema)).collect::<Vec<_>>()).collect();
    loop {
        let more: Vec<Name> = source.modules.iter().filter(|m| wanted.contains(&m.name)).flat_map(|m| known.named_in(&m.definition, &m.name.schema)).filter(|n| !wanted.contains(n)).collect();
        if more.is_empty() {
            break;
        }
        wanted.extend(more);
    }
    s.modules.retain(|m| m.parent.is_none() && wanted.contains(&m.name));
    s
}

/// Gives a table with its rows the period and the history that it has in the package.
fn times(t: &Table) -> Vec<Step> {
    let of = |g| t.columns.iter().find(|c| c.generated == Some(g));
    let Some((from, to)) = of(Generated::RowStart).zip(of(Generated::RowEnd)) else { return Vec::new() };
    let mut s = step(Action::Change, "table", t.name.to_string(), Risk::Depends, "", format!("ALTER TABLE {} ADD PERIOD FOR SYSTEM_TIME ({}, {});", t.name, sql::q(&from.name), sql::q(&to.name)));
    for c in [from, to].into_iter().filter(|c| c.hidden) {
        s.batches.push(format!("ALTER TABLE {} ALTER COLUMN {} ADD HIDDEN;", t.name, sql::q(&c.name)));
    }
    s.batches.extend(t.history.iter().map(|h| format!("ALTER TABLE {} SET (SYSTEM_VERSIONING = ON (HISTORY_TABLE = {h}));", t.name)));
    vec![s]
}

/// Sets the next value of a table's identity column, once its rows are in. `rows`: whether it has
/// any, because the server takes the number for the next one where a table has had none.
pub fn reseed(t: &Table, state: &State, rows: bool) -> Option<String> {
    let last: i128 = state.identities.get(&t.name)?.parse().ok()?;
    let identity = t.columns.iter().find_map(|c| c.identity.as_ref())?;
    let (seed, by): (i128, i128) = (identity.seed.parse().ok()?, identity.increment.parse().ok()?);
    // SqlPackage writes 0 for a table that has had no rows
    if if by > 0 { last < seed } else { last > seed } {
        return None;
    }
    let n = if rows { last } else { last.checked_add(by)? };
    // the server has no such command for a memory-optimized table
    t.memory.is_none().then(|| format!("DBCC CHECKIDENT ({}, RESEED, {n}) WITH NO_INFOMSGS;", sql::text(&t.name.to_string())))
}

/// Uses up the numbers of a new sequence that the original has given out.
pub fn use_up(s: &Sequence, state: &State) -> Option<String> {
    let now = state.sequences.get(&s.name)?;
    // older files say only the current value, which is the start value for a sequence not used yet
    let last = now.last_used.as_ref().or(Some(&now.current).filter(|c| **c != s.start))?;
    let [start, last, by] = [&s.start, last, &s.increment].map(|n| n.parse::<i128>().ok());
    let (start, last, by) = (start?, last?, by?);
    let used = (last - start) / by + 1;
    if used > 0 {
        let used = i64::try_from(used).ok()?;
        return Some(format!("DECLARE @first sql_variant;\nEXEC sys.sp_sequence_get_range @sequence_name = {}, @range_size = {used}, @range_first_value = @first OUTPUT;", sql::text(&s.name.to_string())));
    }
    // one that has gone past its end and begun again. This changes its start value too, which is why
    // it isn't done to the others.
    Some(format!("ALTER SEQUENCE {} RESTART WITH {};", s.name, last.checked_add(by)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column(name: &str) -> Column {
        Column { name: name.into(), data_type: DataType::built_in("int", None, None, None), ..Default::default() }
    }

    fn sequence() -> Sequence {
        Sequence { name: Name::new("dbo", "s"), data_type: DataType::built_in("int", None, None, None), start: "5".into(), increment: "2".into(), min: Some("1".into()), max: Some("9".into()), cycle: true, ..Default::default() }
    }

    fn used(last: &str) -> State {
        let s = crate::SequenceState { current: last.into(), last_used: Some(last.into()) };
        State { sequences: [(Name::new("dbo", "s"), s)].into(), ..Default::default() }
    }

    #[test]
    fn numbers_go_on() {
        assert!(use_up(&sequence(), &used("9")).unwrap().contains("@sequence_name = N'[dbo].[s]', @range_size = 3,"));
        assert_eq!(use_up(&sequence(), &used("1")).unwrap(), "ALTER SEQUENCE [dbo].[s] RESTART WITH 3;");
        assert_eq!(use_up(&sequence(), &State::default()), None);
        let mut t = Table { name: Name::new("dbo", "t"), columns: vec![column("id")], ..Default::default() };
        t.columns[0].identity = Some(Identity { seed: "5".into(), increment: "3".into(), not_for_replication: false });
        let state = State { identities: [(t.name.clone(), "14".to_string())].into(), ..Default::default() };
        assert_eq!(reseed(&t, &state, true).unwrap(), "DBCC CHECKIDENT (N'[dbo].[t]', RESEED, 14) WITH NO_INFOMSGS;");
        assert_eq!(reseed(&t, &state, false).unwrap(), "DBCC CHECKIDENT (N'[dbo].[t]', RESEED, 17) WITH NO_INFOMSGS;");
        let unused = State { identities: [(t.name.clone(), "0".to_string())].into(), ..Default::default() };
        assert_eq!(reseed(&t, &unused, false), None);
    }

    #[test]
    fn what_could_act_on_the_rows_comes_after_them() {
        let index = |kind, name: &str| Index { name: Some(name.into()), kind, columns: vec![IndexColumn { name: "a".into(), descending: false }], ..Default::default() };
        let module = |kind, name: &str, definition: &str, parent: Option<Name>| Module { kind, name: Name::new("dbo", name), definition: definition.into(), ansi_nulls: true, quoted_identifier: true, parent, ..Default::default() };
        let mut t = Table { name: Name::new("dbo", "t"), ansi_nulls: true, columns: vec![column("a"), column("s"), column("e"), column("c")], ..Default::default() };
        (t.columns[1].generated, t.columns[2].generated) = (Some(Generated::RowStart), Some(Generated::RowEnd));
        t.columns[2].hidden = true;
        t.columns[3].computed = Some(Computed { expression: "(dbo.f(a))".into(), persisted: false, not_null: false });
        t.history = Some(Name::new("dbo", "t_history"));
        t.indexes = vec![index(IndexKind::Clustered, "first"), index(IndexKind::Nonclustered, "second")];
        t.checks = vec![Check { name: Some("positive".into()), expression: "a > 0".into(), ..Default::default() }];
        let history = Table { name: Name::new("dbo", "t_history"), ansi_nulls: true, columns: vec![column("a"), column("s"), column("e")], ..Default::default() };
        let source = Schema {
            tables: vec![t, history],
            modules: vec![
                module(ModuleKind::ScalarFunction, "f", "CREATE FUNCTION dbo.f(@a int) RETURNS int AS BEGIN RETURN @a END", None),
                module(ModuleKind::View, "v", "CREATE VIEW dbo.v AS SELECT a FROM dbo.t FOR SYSTEM_TIME ALL", None),
                module(ModuleKind::Trigger, "x", "CREATE TRIGGER dbo.x ON dbo.t AFTER INSERT AS THROW 50000, 'no', 1", Some(Name::new("dbo", "t"))),
            ],
            ..Default::default()
        };
        let s = stages(&source, &Schema::default(), Platform::SqlServer(16));
        let sql = |steps: &mut dyn Iterator<Item = &Step>| steps.flat_map(|s| s.batches.clone()).collect::<Vec<_>>().join("\n");
        let (before, after) = (sql(&mut s.before.all()), sql(&mut s.after.iter()));
        for there in ["FUNCTION dbo.f", "[first]", "CREATE TABLE [dbo].[t_history]"] {
            assert!(before.contains(there) && !after.contains(there), "{there}\n{before}\n--\n{after}");
        }
        for later in ["PERIOD FOR SYSTEM_TIME ([s], [e])", "[e] ADD HIDDEN", "SYSTEM_VERSIONING = ON", "[second]", "[positive]", "VIEW dbo.v", "TRIGGER dbo.x"] {
            assert!(!before.contains(later) && after.contains(later), "{later}\n{before}\n--\n{after}");
        }
        assert!(after.find("SYSTEM_VERSIONING").unwrap() < after.find("VIEW dbo.v").unwrap());
    }
}
