//! What a connection says about exporting and importing a bacpac
//! ([`Connection::export_bacpac`](crate::Connection::export_bacpac)).

/// How far it is.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Progress {
    /// `Reading the schema`
    pub doing: &'static str,
    /// The table or the step it is at.
    pub at: String,
    /// Of `of`, in what the bar shows: rows for an export, bytes for the rows of an import, and
    /// steps after them. Zero for `of` where nobody knows.
    pub done: u64,
    pub of: u64,
    pub rows: u64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Exported {
    pub tables: usize,
    pub rows: u64,
    /// Of the rows, without the compression.
    pub data: u64,
    /// Of the file.
    pub size: u64,
    /// What the file doesn't have, one line each.
    pub left_out: Vec<String>,
    /// What to know about the rows in it.
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Imported {
    pub tables: usize,
    pub rows: u64,
    /// Steps after the rows that the server refused. The rows are there all the same.
    pub failed: Vec<Failed>,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Failed {
    /// `foreign key [dbo].[Orders].[FK_Orders_Customers]`
    pub what: String,
    pub error: String,
    pub sql: String,
}

/// Hears how far it is.
pub type Tell<'a> = &'a mut (dyn FnMut(Progress) + Send);

pub(crate) fn lines(counts: &std::collections::BTreeMap<String, usize>) -> Vec<String> {
    counts.iter().map(|(what, n)| if *n == 1 { what.clone() } else { format!("{what} ({n} times)") }).collect()
}
