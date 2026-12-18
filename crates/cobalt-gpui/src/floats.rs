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

thread_local! {
    /// The windows drawn this frame, in drawing order (the last is on top).
    static NOW: RefCell<Vec<Float>> = const { RefCell::new(Vec::new()) };
    /// The windows drawn last frame.
    static LAST: RefCell<Vec<SharedString>> = const { RefCell::new(Vec::new()) };
    /// A focus handle per window id, kept while the window is open.
    static HANDLES: RefCell<HashMap<SharedString, FocusHandle>> = RefCell::new(HashMap::new());
}

/// The focus handle for window `id` (made the first time it is asked for).
pub(crate) fn handle(id: &SharedString, cx: &mut Context<CobaltView>) -> FocusHandle {
    HANDLES.with(|h| h.borrow_mut().entry(id.clone()).or_insert_with(|| cx.focus_handle()).clone())
}

/// Window `id` is drawn this frame, focused by `focus` and closed by `close`.
pub(crate) fn register(id: SharedString, focus: FocusHandle, close: Close) {
    NOW.with(|n| n.borrow_mut().push(Float { id, focus, close }));
}

/// Start a frame: forget the windows of the last one.
pub(crate) fn begin() {
    let ids: Vec<SharedString> = NOW.with(|n| n.borrow_mut().drain(..).map(|f| f.id).collect());
    LAST.with(|l| *l.borrow_mut() = ids);
}

/// End a frame: give the keyboard to a window that just appeared, back to the editor when the
/// focused window just closed, and drop the handles of closed windows.
pub(crate) fn end(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) {
    let last = LAST.with(|l| l.borrow().clone());
    let (new, ids): (Option<FocusHandle>, Vec<SharedString>) = NOW.with(|n| {
        let n = n.borrow();
        (n.iter().rev().find(|f| !last.contains(&f.id)).map(|f| f.focus.clone()), n.iter().map(|f| f.id.clone()).collect())
    });
    if let Some(focus) = new {
        window.focus(&focus, cx);
    } else if last.iter().any(|id| !ids.contains(id)) && window.focused(cx).is_none() {
        v.focus_editor(window, cx);
    }
    HANDLES.with(|h| h.borrow_mut().retain(|id, _| ids.contains(id)));
}

/// Close the newest window drawn last frame; false when none is open.
pub(crate) fn close_top(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) -> bool {
    let Some(close) = NOW.with(|n| n.borrow().last().map(|f| f.close.clone())) else { return false };
    close(v, window, cx);
    cx.notify();
    true
}
