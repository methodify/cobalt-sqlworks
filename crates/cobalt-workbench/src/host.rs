//! The front end, as the core sees it: something to wake up and a clipboard.
//!
//! Background tasks hold a clone and call [`Host::request_repaint`] when they have news. The
//! egui front end wraps its `egui::Context`; the GPUI one wraps a channel into its window.

use std::sync::Arc;
use std::time::Duration;

/// What a front end provides to the core.
pub trait HostImpl: Send + Sync {
    /// Draw again soon (new data arrived).
    fn request_repaint(&self);
    /// Draw again after `after` (a timer, a progress tick).
    fn request_repaint_after(&self, after: Duration);
    /// Put text on the system clipboard.
    fn copy_text(&self, text: String);
}

/// A cheap, cloneable handle to the front end.
#[derive(Clone)]
pub struct Host(Arc<dyn HostImpl>);

impl Host {
    pub fn new(imp: impl HostImpl + 'static) -> Self {
        Self(Arc::new(imp))
    }
    /// A host that does nothing (tests, headless runs).
    pub fn none() -> Self {
        Self::new(Headless)
    }
    pub fn request_repaint(&self) {
        self.0.request_repaint();
    }
    pub fn request_repaint_after(&self, after: Duration) {
        self.0.request_repaint_after(after);
    }
    pub fn copy_text(&self, text: String) {
        self.0.copy_text(text);
    }
}

impl std::fmt::Debug for Host {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Host")
    }
}

struct Headless;

impl HostImpl for Headless {
    fn request_repaint(&self) {}
    fn request_repaint_after(&self, _: Duration) {}
    fn copy_text(&self, _: String) {}
}
