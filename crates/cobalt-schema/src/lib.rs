//! A SQL Server database's schema as one model ([`Schema`]), whichever way it was read: from the
//! `model.xml` in a dacpac or bacpac ([`dac`]), or from the catalog of a live database
//! ([`catalog`]). Reading one database both ways gives equal models. [`pack`] writes a model as a
//! dacpac, [`publish`] plans what makes one database like another, and [`import`] splits that plan
//! around the rows of a bacpac.
//!
//! Neither reader drops anything silently: what it met and could not put in the model is counted in
//! [`Reading::unread`]. No UI, no driver: the driver runs [`catalog::queries`] and hands back rows.

pub mod catalog;
pub mod dac;
pub mod import;
mod model;
pub mod pack;
pub mod publish;
mod refs;
mod sql;
mod text;

pub use model::*;
pub use text::{expression, name_parts};

use std::collections::BTreeMap;

/// What a reader made of a database.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reading {
    pub schema: Schema,
    /// What the model has no place for, with how often it was met: `SqlTable.LockEscalation`,
    /// `encrypted module`. A dacpac written from a reading with any of these would lose them.
    pub unread: BTreeMap<String, usize>,
    /// Only a bacpac's has any.
    pub state: State,
}

/// How far the numbers a database gives out have come: part of its data, not of its schema.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct State {
    /// The last value of an identity column, by its table. None for one that never had a row.
    pub identities: BTreeMap<Name, String>,
    pub sequences: BTreeMap<Name, SequenceState>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SequenceState {
    /// The start value for a sequence that nothing has used.
    pub current: String,
    pub last_used: Option<String>,
}

impl Reading {
    pub(crate) fn miss(&mut self, what: impl Into<String>) {
        *self.unread.entry(what.into()).or_default() += 1;
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("this file is not a dacpac or a bacpac: {0}")]
    Package(String),
    #[error("model.xml could not be read: {0}")]
    Xml(String),
    #[error("the catalog query {query} gave something unexpected: {detail}")]
    Catalog { query: &'static str, detail: String },
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// The script that makes a table, with its indexes and foreign keys.
pub fn table_script(t: &Table) -> String {
    let mut out = vec![sql::table(t)];
    if t.memory.is_none() {
        out.extend(t.indexes.iter().map(|i| sql::index(&t.name, i, sql::home(t))));
    }
    out.extend(t.xml_indexes.iter().map(|x| sql::xml_index(&t.name, x)));
    out.extend(t.foreign_keys.iter().map(|f| format!("ALTER TABLE {} ADD {};", t.name, sql::foreign_key(f))));
    out.join("\nGO\n") + "\n"
}

/// The script that makes a sequence.
pub fn sequence_script(s: &Sequence) -> String {
    sql::sequence(s) + "\n"
}
