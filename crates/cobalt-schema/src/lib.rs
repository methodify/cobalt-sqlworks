//! A SQL Server database's schema as one model ([`Schema`]), whichever way it was read: from the
//! `model.xml` in a dacpac or bacpac ([`dac`]), or from the catalog of a live database
//! ([`catalog`]). Reading one database both ways gives equal models. [`pack`] writes a model as a
//! dacpac, and [`publish`] plans what makes one database like another.
//!
//! Neither reader drops anything silently: what it met and could not put in the model is counted in
//! [`Reading::unread`]. No UI, no driver: the driver runs [`catalog::queries`] and hands back rows.

pub mod catalog;
pub mod dac;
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
