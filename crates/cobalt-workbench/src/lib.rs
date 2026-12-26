//! Cobalt's workbench: everything the app does that is not drawing.
//!
//! App state, the operations that change it, the session actors that own database connections,
//! Fabric, Spark, notebooks, the local query engine bridge and the update check. Front ends
//! (egui today, GPUI next) draw from [`state::AppState`] and send actions back through [`ops`].
//! Nothing in here depends on a UI toolkit; the front end is reached only through [`host::Host`].

// lints a binary never sees: this was the app crate until the GPUI port
#![allow(clippy::too_many_arguments, clippy::type_complexity, clippy::new_without_default, clippy::result_unit_err)]

pub mod actions;
pub mod azure;
pub mod capacity;
#[cfg(feature = "agent")]
pub mod agent;
pub mod agents;
pub mod commands;
pub mod copy;
pub mod bacpac;
pub mod dacpac;
pub mod dashboard;
pub mod delta_schema;
pub mod diagnostics;
pub mod querystore;
pub mod dispatch;
pub mod drop;
pub mod editor_core;
pub mod editor_text;
pub mod editq;
pub mod exploreq;
pub mod fabric;
pub mod font_packs;
pub mod host;
pub mod icons;
pub mod instance;
pub mod kernel;
pub mod layout;
pub mod localq;
pub mod notebook;
pub mod onelake_tokens;
pub mod ops;
pub mod plan;
pub mod runtime;
pub mod sail_catalog;
pub mod session;
pub mod sparkq;
pub mod state;
pub mod studio;
pub mod tabular_root;
pub mod tabularq;
pub mod update;
pub mod workbench;

pub mod results {
    //! Result-grid logic: filters, row links, pivots, conditional formats, column profiles,
    //! chart data, selection summaries.
    pub mod chart;
    pub mod condfmt;
    pub mod filters;
    pub mod pivotview;
    pub mod profile;
    pub mod rowform;
    pub mod summary;
}

pub use host::Host;
pub use workbench::Workbench;

/// File import (formats, inspection, table names), for front ends that do not depend on it.
pub use cobalt_import;

/// A slot a front end fills with its own per-item cache (a Markdown renderer's, for example).
/// The core never looks inside.
#[derive(Default)]
pub struct UiSlot(Option<Box<dyn std::any::Any>>);

impl UiSlot {
    /// The value in the slot, created on first use. A slot holds one type for its life.
    pub fn get<T: Default + 'static>(&mut self) -> &mut T {
        if !self.0.as_ref().is_some_and(|b| b.is::<T>()) {
            self.0 = Some(Box::new(T::default()));
        }
        self.0.as_mut().and_then(|b| b.downcast_mut::<T>()).expect("slot holds T")
    }
}

impl std::fmt::Debug for UiSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("UiSlot")
    }
}
