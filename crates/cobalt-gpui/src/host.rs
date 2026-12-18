//! The workbench's handle into the GPUI window.
//!
//! Background tasks (session actors, Fabric calls, the Spark kernel) hold a `Host` and call it from
//! any thread. Each call becomes a [`Wake`] on a channel; the window's foreground task receives
//! them, runs a workbench tick and redraws (see `app::CobaltView::listen`).

use cobalt_workbench::host::{Host, HostImpl};
use futures_channel::mpsc::{unbounded, UnboundedReceiver, UnboundedSender};
use std::time::Duration;

pub enum Wake {
    /// New data: tick and redraw soon.
    Repaint,
    /// Tick and redraw after this long (a progress timer).
    After(Duration),
    /// Put text on the clipboard (only the foreground can).
    Copy(String),
}

struct GpuiHost(UnboundedSender<Wake>);

impl HostImpl for GpuiHost {
    fn request_repaint(&self) {
        let _ = self.0.unbounded_send(Wake::Repaint);
    }
    fn request_repaint_after(&self, after: Duration) {
        let _ = self.0.unbounded_send(Wake::After(after));
    }
    fn copy_text(&self, text: String) {
        let _ = self.0.unbounded_send(Wake::Copy(text));
    }
}

/// A host and the receiving end the window listens on.
pub fn channel() -> (Host, UnboundedReceiver<Wake>) {
    let (tx, rx) = unbounded();
    (Host::new(GpuiHost(tx)), rx)
}
