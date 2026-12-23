//! Showplan XML parser, plan model, and layered tree layout for the plan viewer.
//!
//! - [`parse`] turns showplan XML (estimated or actual, `.sqlplan` files) into a [`Plan`].
//! - [`layout`] places a statement's operators SSMS-style (root left, children right).
//! - [`icon_for`] maps operators to Cobalt's icon set; [`OpIcon::category`] tints them.
//! - [`statement_summary`] / [`plan_to_json`] describe a plan for status text and agents.
//!
//! No egui here: everything is plain data so the app, tests, and agents share one model.

pub mod compare;
pub mod error;
pub mod flame;
pub mod icons;
pub mod import;
pub mod insights;
pub mod layout;
pub mod model;
pub mod parse;
pub mod stats;
pub mod summary;

pub use compare::{compare_figures, compare_operators, Figure, OpAgg, OpRow};
pub use error::PlanError;
pub use flame::{flame, times, Bar, OpTime};
pub use icons::{icon_for, IconCategory, OpIcon};
pub use insights::{analyze, Confidence, Finding, FindingKind, Insights, Severity, ShareBasis};
pub use layout::{layout, Edge, Layout, LayoutOptions, Rect};
pub use model::{
    ActualStats, Metric, MissingIndex, Node, Plan, PlanObject, PlanParameter, PlanSource, Statement,
    StatementKind, WaitStat, Warning, WarningKind,
};
pub use import::{from_duckdb_json, from_postgres_json};
pub use parse::parse;
pub use stats::{parse_statistics, parse_table_io, StatementStats, Statistics, TableIo};
pub use summary::{fmt_cost, fmt_thousands, node_label, plan_to_json, statement_summary};
