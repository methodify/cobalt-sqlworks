//! The grid's keyboard, ported from the egui grid: arrows, Page Up/Down, Home/End and
//! Ctrl+Home/End move the anchor (with Shift they extend the selection), Ctrl+A selects every
//! cell, Enter opens the cell viewer, Ctrl+F the find bar, Escape restores a maximized result.
//! With Edit Data on: F2 or typing edits the anchor cell, Delete marks the selected rows; in
//! the inline editor Enter commits, Tab / Shift+Tab commit and move on, Escape cancels.
//! The find box takes Enter / Shift+Enter (next / previous) and Escape (close).
//!
//! The keys reach the window through a keystroke interceptor (`State::keys`), since the grid's
//! table owns its key context; a key is taken only while the grid or one of its inputs has the
//! keyboard.

use super::{view, view_mut};
use crate::app::CobaltView;
use cobalt_workbench::state::Selection;
use gpui_kit::*;

/// Handle a keystroke for the active tab's grid; `true` when it was taken.
pub(crate) fn on_key(v: &mut CobaltView, ev: &KeystrokeEvent, window: &mut Window, cx: &mut Context<CobaltView>) -> bool {
    let Some(idx) = v.active_index() else { return false };
    let tab = v.wb.state.tabs[idx].id;
    let Some(ui) = v.tabs.get(&tab) else { return false };
    let Some(set) = ui.shown else { return false };
    let grid = ui.grid.clone();
    let k = &ev.keystroke;
    let m = k.modifiers;
    let key = k.key.as_str();
    let ctrl = m.control || m.platform;

    // the inline editor
    if v.grid_ui.edit.focused(window, cx) {
        let done = match key {
            "enter" if !ctrl => Some(super::edit::Commit::Stay),
            "tab" => Some(if m.shift { super::edit::Commit::Back } else { super::edit::Commit::Next }),
            "escape" => Some(super::edit::Commit::Cancel),
            _ => None,
        };
        if let Some(how) = done {
            super::edit::commit(v, idx, set, how, window, cx);
            if !matches!(how, super::edit::Commit::Next | super::edit::Commit::Back) {
                grid.read(cx).focus_handle(cx).focus(window, cx);
            }
            cx.notify();
            return true;
        }
        return false;
    }

    // the find box
    if v.grid_ui.find.focused(tab, set, window, cx) {
        match key {
            "enter" => {
                super::find::step(v, idx, set, if m.shift { -1 } else { 1 });
                cx.notify();
                return true;
            }
            "escape" => {
                if let Some(view) = view_mut(v, idx, set) {
                    view.grid.find = None;
                }
                grid.read(cx).focus_handle(cx).focus(window, cx);
                cx.notify();
                return true;
            }
            _ => return false,
        }
    }

    if !grid.read(cx).focus_handle(cx).is_focused(window) {
        return false;
    }
    let Some(vw) = view(v, idx, set) else { return false };
    let data_rows = vw.rs.visible_count();
    let rows = data_rows + vw.edits.as_ref().map(|e| e.inserted.len()).unwrap_or(0);
    let cols = vw.rs.column_count();
    if rows == 0 || cols == 0 {
        return false;
    }
    let editable = vw.edits.as_ref().map(|e| !e.saving).unwrap_or(false);
    let anchor = vw.grid.anchor;

    // Edit Data
    if editable {
        if key == "f2" && !ctrl {
            if let Some((r, c)) = anchor {
                super::edit::start(v, idx, set, r, c, None, cx);
            }
            return true;
        }
        if key == "delete" && !ctrl {
            if let Some(view) = view_mut(v, idx, set) {
                let sel: Vec<usize> = match view.grid.selection {
                    Selection::Rows { r0, r1 } | Selection::Cells { r0, r1, .. } => (r0.min(r1)..=r0.max(r1)).collect(),
                    Selection::All => (0..rows).collect(),
                    _ => view.grid.anchor.map(|(r, _)| vec![r]).unwrap_or_default(),
                };
                super::edit::toggle_delete(view, &sel);
            }
            cx.notify();
            return true;
        }
        if let (Some(ch), false, false) = (k.key_char.as_ref(), ctrl, m.alt) {
            if !ch.is_empty() && !ch.chars().any(char::is_control) {
                if let Some((r, c)) = anchor {
                    super::edit::start(v, idx, set, r, c, Some(ch.clone()), cx);
                    return true;
                }
            }
        }
    }

    let page = 20isize;
    let mv: Option<(isize, isize)> = match key {
        "down" if !ctrl => Some((1, 0)),
        "up" if !ctrl => Some((-1, 0)),
        "left" if !ctrl => Some((0, -1)),
        "right" if !ctrl => Some((0, 1)),
        "pagedown" => Some((page, 0)),
        "pageup" => Some((-page, 0)),
        "home" if ctrl => Some((-(rows as isize), -(cols as isize))),
        "end" if ctrl => Some((rows as isize, cols as isize)),
        "home" => Some((0, -(cols as isize))),
        "end" => Some((0, cols as isize)),
        _ => None,
    };
    if let Some((dr, dc)) = mv {
        let Some(view) = view_mut(v, idx, set) else { return false };
        let g = &mut view.grid;
        let (ar, ac) = g.anchor.unwrap_or((0, 0));
        let nr = (ar as isize + dr).clamp(0, rows as isize - 1) as usize;
        let nc = (ac as isize + dc).clamp(0, cols as isize - 1) as usize;
        if m.shift && g.anchor.is_some() {
            // the anchor stays; the selection runs from it to the moved corner
            let (fr, fc) = far_corner(&g.selection, (ar, ac)).unwrap_or((ar, ac));
            let fr = (fr as isize + dr).clamp(0, rows as isize - 1) as usize;
            let fc = (fc as isize + dc).clamp(0, cols as isize - 1) as usize;
            g.selection = Selection::Cells { r0: ar.min(fr), c0: ac.min(fc), r1: ar.max(fr), c1: ac.max(fc) };
            g.scroll_to = Some((fr, fc));
        } else {
            g.selection = Selection::Cells { r0: nr, c0: nc, r1: nr, c1: nc };
            g.anchor = Some((nr, nc));
            g.scroll_to = Some((nr, nc));
        }
        g.focused = true;
        cx.notify();
        return true;
    }
    match key {
        "a" if ctrl && !m.shift => {
            if let Some(view) = view_mut(v, idx, set) {
                view.grid.selection = Selection::All;
                view.grid.anchor.get_or_insert((0, 0));
            }
            cx.notify();
            true
        }
        "f" if ctrl && !m.shift => {
            if let Some(view) = view_mut(v, idx, set) {
                view.grid.find.get_or_insert_with(Default::default);
                v.grid_ui.find.want_focus(tab, set);
            }
            cx.notify();
            true
        }
        "enter" if !ctrl => {
            if let Some((r, c)) = anchor {
                super::act(v, idx, cobalt_workbench::actions::ResultsAction::OpenViewer { set, row: r, col: c }, cx);
            }
            true
        }
        "escape" => {
            let close = {
                let Some(view) = view_mut(v, idx, set) else { return false };
                if view.grid.filter_popup.is_some() {
                    view.grid.filter_popup = None;
                    true
                } else if view.grid.viewer.is_some() {
                    view.grid.viewer = None;
                    true
                } else if view.grid.find.is_some() {
                    view.grid.find = None;
                    true
                } else {
                    false
                }
            };
            if close {
                cx.notify();
                return true;
            }
            // Escape in a maximized grid brings the editor back
            if let Some(run) = v.wb.state.tabs[idx].run.as_mut().filter(|r| r.maximized.is_some()) {
                run.maximized = None;
                cx.notify();
                return true;
            }
            false
        }
        _ => false,
    }
}

/// The corner of a cell range away from the anchor (where Shift+arrows move).
fn far_corner(sel: &Selection, (ar, ac): (usize, usize)) -> Option<(usize, usize)> {
    match *sel {
        Selection::Cells { r0, c0, r1, c1 } => Some((if r0 == ar { r1 } else { r0 }, if c0 == ac { c1 } else { c0 })),
        _ => None,
    }
}
