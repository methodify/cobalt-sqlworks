//! The floating (non-modal) windows drawn this frame: About, Keyboard shortcuts and the other
//! overlay windows, and the result-set windows (column profile, filters, top values, the row form,
//! conditional formatting, the cell viewer). Each registers its focus and how to close it while it
//! renders, so a window takes the keyboard the frame it appears, and Escape that nothing else used
//! closes the newest one.

use crate::app::CobaltView;
use gpui_kit::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

pub(crate) type Close = Rc<dyn Fn(&mut CobaltView, &mut Window, &mut Context<CobaltView>)>;

struct Float {
    id: SharedString,
    focus: FocusHandle,
    close: Close,
}

/// The floating windows of one window of the app: the main one, or a pop-out.
#[derive(Default)]
pub(crate) struct Floats {
    /// The windows drawn this frame, in drawing order (the last is on top).
    now: Vec<Float>,
    /// The windows drawn last frame.
    last: Vec<SharedString>,
    /// A focus handle per window id, kept while the window is open.
    handles: HashMap<SharedString, FocusHandle>,
}

thread_local! {
    /// The ones of the window being drawn.
    static HERE: RefCell<Floats> = RefCell::new(Floats::default());
}

/// Change places with the main window's, before a pop-out draws and again after it.
pub(crate) fn swap(with: &mut Floats) {
    HERE.with(|h| std::mem::swap(&mut *h.borrow_mut(), with));
}

/// The focus handle for window `id` (made the first time it is asked for).
pub(crate) fn handle(id: &SharedString, cx: &mut Context<CobaltView>) -> FocusHandle {
    HERE.with(|h| h.borrow_mut().handles.entry(id.clone()).or_insert_with(|| cx.focus_handle()).clone())
}

/// Window `id` is drawn this frame, focused by `focus` and closed by `close`.
pub(crate) fn register(id: SharedString, focus: FocusHandle, close: Close) {
    HERE.with(|h| h.borrow_mut().now.push(Float { id, focus, close }));
}

/// Start a frame: forget the windows of the last one.
pub(crate) fn begin() {
    HERE.with(|h| {
        let h = &mut *h.borrow_mut();
        h.last = h.now.drain(..).map(|f| f.id).collect();
    });
}

/// End a frame: give the keyboard to a window that just appeared, and drop the handles of closed
/// windows. True when the focused one just closed, so the keyboard needs a new place.
pub(crate) fn end(window: &mut Window, cx: &mut Context<CobaltView>) -> bool {
    let (new, closed) = HERE.with(|h| {
        let Floats { now, last, handles } = &mut *h.borrow_mut();
        handles.retain(|id, _| now.iter().any(|f| f.id == *id));
        (now.iter().rev().find(|f| !last.contains(&f.id)).map(|f| f.focus.clone()), last.iter().any(|id| !now.iter().any(|f| f.id == *id)))
    });
    if let Some(focus) = new {
        window.focus(&focus, cx);
        return false;
    }
    closed && window.focused(cx).is_none()
}

/// Close the newest window drawn last frame; false when none is open.
pub(crate) fn close_top(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) -> bool {
    let Some(close) = HERE.with(|h| h.borrow().now.last().map(|f| f.close.clone())) else { return false };
    close(v, window, cx);
    cx.notify();
    true
}
