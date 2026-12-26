//! Edit Data in the grid: the Pending changes strip (count, add / delete rows, Save, Discard,
//! the statements, the last error) and the inline cell editor (double click, F2 or typing;
//! Enter commits, Tab moves on, Escape cancels, a click away commits). The staged changes are
//! the workbench's `GridEdits`; Save and Discard are `ResultsAction`s.

use super::{act, plain_fmt, view, view_fmt, view_mut};
use crate::app::CobaltView;
use crate::kit::ph;
use cobalt_core::TabId;
use cobalt_workbench::actions::ResultsAction;
use cobalt_workbench::state::{ResultSetView, Selection};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;

/// The inline editors' inputs: one for each window, which moves to whichever cell is edited there.
#[derive(Default)]
pub(crate) struct Editors {
    map: std::collections::HashMap<WindowId, Editor>,
}

#[derive(Default)]
struct Editor {
    input: Option<(Entity<InputState>, Subscription)>,
    /// The cell the input was last filled for: (tab, set, row, col).
    filled: Option<(TabId, usize, usize, usize)>,
    /// The input lost the keyboard: commit on the next frame.
    blurred: bool,
}

impl Editors {
    fn of(&mut self, window: &Window) -> &mut Editor {
        self.map.entry(window.window_handle().window_id()).or_default()
    }

    /// Fill the inputs again: the edit moved to another cell.
    fn refill(&mut self) {
        self.map.values_mut().for_each(|e| e.filled = None);
    }

    pub(crate) fn forget(&mut self, window: WindowId) {
        self.map.remove(&window);
    }

    pub(crate) fn input(&self, window: &Window) -> Option<Entity<InputState>> {
        self.map.get(&window.window_handle().window_id())?.input.as_ref().map(|(i, _)| i.clone())
    }

    pub(crate) fn focused(&self, window: &Window, cx: &App) -> bool {
        self.input(window).is_some_and(|i| i.read(cx).focus_handle(cx).is_focused(window))
    }
}

/// How an edit ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Commit {
    /// Enter, or a click away.
    Stay,
    /// Tab: commit and edit the next editable cell.
    Next,
    /// Shift+Tab: the previous one.
    Back,
    /// Escape: drop what was typed.
    Cancel,
}

/// Begin typing into a cell (`text` replaces the value as the starting text).
pub(crate) fn start(v: &mut CobaltView, idx: usize, set: usize, row: usize, col: usize, text: Option<String>, cx: &mut Context<CobaltView>) -> bool {
    let fmt = plain_fmt(&view_fmt(v, idx, set));
    let Some(view) = view_mut(v, idx, set) else { return false };
    let rs = view.rs.clone();
    let started = view.edits.as_mut().map(|e| e.start_edit(&rs, &fmt, row, col, text)).unwrap_or(false);
    if started {
        view.grid.selection = Selection::Cells { r0: row, c0: col, r1: row, c1: col };
        view.grid.anchor = Some((row, col));
        view.grid.scroll_to = Some((row, col));
        v.grid_ui.edit.refill();
        cx.notify();
    }
    started
}

/// End the edit in progress.
pub(crate) fn commit(v: &mut CobaltView, idx: usize, set: usize, how: Commit, window: &mut Window, cx: &mut Context<CobaltView>) {
    let fmt = plain_fmt(&view_fmt(v, idx, set));
    let typed = v.grid_ui.edit.input(window).map(|i| i.read(cx).value().to_string());
    v.grid_ui.edit.of(window).filled = None;
    v.grid_ui.edit.of(window).blurred = false;
    let Some(view) = view_mut(v, idx, set) else { return };
    let rs = view.rs.clone();
    let rows = rs.visible_count() + view.edits.as_ref().map(|e| e.inserted.len()).unwrap_or(0);
    let Some(e) = view.edits.as_mut() else { return };
    let Some(mut ce) = e.editing.take() else { return };
    if how == Commit::Cancel {
        return;
    }
    if let Some(t) = typed {
        ce.text = t;
    }
    e.set_cell(&rs, &fmt, ce.row, ce.col, Some(ce.text));
    if matches!(how, Commit::Next | Commit::Back) {
        if let Some((nr, nc)) = e.next_cell(rows, ce.row, ce.col, how == Commit::Back) {
            e.start_edit(&rs, &fmt, nr, nc, None);
            view.grid.selection = Selection::Cells { r0: nr, c0: nc, r1: nr, c1: nc };
            view.grid.anchor = Some((nr, nc));
            view.grid.scroll_to = Some((nr, nc));
        }
    }
}

/// Mark rows for deletion (again to unmark); a new row is removed.
pub(crate) fn toggle_delete(view: &mut ResultSetView, rows: &[usize]) {
    let data_rows = view.rs.visible_count();
    if let Some(e) = view.edits.as_mut() {
        if e.saving {
            return;
        }
        for &row in rows.iter().rev() {
            if row >= data_rows {
                if row - data_rows < e.inserted.len() {
                    e.inserted.remove(row - data_rows);
                }
            } else if !e.deleted.remove(&row) {
                e.deleted.insert(row);
            }
        }
        e.editing = None;
    }
}

/// Each frame: the input follows the cell being edited (filled and focused once), its text goes
/// into the staged edit, and a click away commits.
pub(crate) fn frame(v: &mut CobaltView, idx: usize, set: usize, window: &mut Window, cx: &mut Context<CobaltView>) {
    let Some(tab) = v.wb.state.tabs.get(idx).map(|t| t.id) else { return };
    let editing = view(v, idx, set).and_then(|vw| vw.edits.as_ref()).and_then(|e| e.editing.as_ref()).map(|ce| (ce.row, ce.col, ce.text.clone()));
    let Some((row, col, text)) = editing else {
        v.grid_ui.edit.of(window).blurred = false;
        return;
    };
    if v.grid_ui.edit.of(window).input.is_none() {
        let input = cx.new(|cx| InputState::new(window, cx));
        let sub = cx.subscribe_in(&input, window, |v: &mut CobaltView, _, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::Blur) {
                v.grid_ui.edit.of(window).blurred = true;
                cx.notify();
            }
        });
        v.grid_ui.edit.of(window).input = Some((input, sub));
    }
    let Some(input) = v.grid_ui.edit.input(window) else { return };
    let here = (tab, set, row, col);
    if v.grid_ui.edit.of(window).filled != Some(here) {
        v.grid_ui.edit.of(window).filled = Some(here);
        v.grid_ui.edit.of(window).blurred = false;
        input.update(cx, |s, cx| {
            s.set_value(text, window, cx);
            s.focus(window, cx);
        });
        return;
    }
    if v.grid_ui.edit.of(window).blurred && !v.grid_ui.edit.focused(window, cx) {
        commit(v, idx, set, Commit::Stay, window, cx);
        return;
    }
    v.grid_ui.edit.of(window).blurred = false;
    let typed = input.read(cx).value().to_string();
    if let Some(ce) = view_mut(v, idx, set).and_then(|vw| vw.edits.as_mut()).and_then(|e| e.editing.as_mut()) {
        ce.text = typed;
        ce.focused = true;
    }
}

/// The Pending changes strip over an editable grid.
pub(crate) fn strip(v: &mut CobaltView, idx: usize, set: usize, cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    let theme = cx.theme().clone();
    let fmt = view_fmt(v, idx, set);
    let view = view(v, idx, set)?;
    let e = view.edits.as_ref()?;
    let n = e.pending_count();
    let saving = e.saving;
    let err = e.error.clone();
    let show_sql = e.show_sql;
    let table = e.table.clone();
    let stmts = if show_sql { cobalt_workbench::editq::statements(view, &fmt) } else { Vec::new() };
    let cols_n = view.rs.column_count();
    let data_rows = view.rs.visible_count();
    let sel_rows: Vec<usize> = match view.grid.selection {
        Selection::Rows { r0, r1 } | Selection::Cells { r0, r1, .. } => (r0.min(r1)..=r0.max(r1)).collect(),
        _ => view.grid.anchor.map(|(r, _)| vec![r]).unwrap_or_default(),
    };
    let pending = if n == 0 { "no pending changes".to_string() } else { format!("{n} pending change{}", if n == 1 { "" } else { "s" }) };
    let del_label = format!("Delete row{}", if sel_rows.len() == 1 { "" } else { "s" });
    let bar = h_flex()
        .flex_wrap()
        .gap_2()
        .child(
            h_flex()
                .id("edit-title")
                .gap_1()
                .text_color(theme.primary)
                .font_weight(FontWeight::SEMIBOLD)
                .child(crate::kit::icon(ph::PENCIL_SIMPLE))
                .child(format!("Edit Data · {table}"))
                .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("Double-click or F2 edits a cell, Tab moves on, Delete marks the selected rows. Nothing is written until Save.").build(window, cx)),
        )
        .child(div().id("edit-pending").role(Role::Status).aria_label(format!("edit pending {n}")).test_support().text_color(if n == 0 { theme.muted_foreground } else { theme.warning }).child(pending))
        .child(
            Button::new("edit-add-row")
                .xsmall()
                .accessibility_label("edit add row")
                .tooltip("A new row at the bottom; fill its cells, Save inserts it")
                .disabled(saving)
                .child(h_flex().gap_1().child(crate::kit::icon(ph::PLUS)).child("Row"))
                .on_click(cx.listener(move |v, _, _, cx| {
                    if let Some(view) = view_mut(v, idx, set) {
                        if let Some(e) = view.edits.as_mut() {
                            e.inserted.push(vec![None; cols_n]);
                            view.grid.scroll_to = Some((data_rows + e.inserted.len() - 1, 0));
                        }
                    }
                    cx.notify();
                })),
        )
        .child(
            Button::new("edit-delete-rows")
                .xsmall()
                .accessibility_label("edit delete rows")
                .tooltip("Mark the selected rows for deletion (again to unmark); a new row is removed")
                .disabled(saving || sel_rows.is_empty())
                .child(h_flex().gap_1().child(crate::kit::icon(ph::TRASH)).child(del_label))
                .on_click(cx.listener(move |v, _, _, cx| {
                    if let Some(view) = view_mut(v, idx, set) {
                        toggle_delete(view, &sel_rows);
                    }
                    cx.notify();
                })),
        )
        .child(
            Button::new("edit-save")
                .xsmall()
                .primary()
                .accessibility_label("edit save")
                .tooltip("Run the statements in one transaction, then run the query again")
                .disabled(n == 0 || saving)
                .child(h_flex().gap_1().child(crate::kit::icon(ph::CHECK)).child("Save"))
                .on_click(cx.listener(move |v, _, _, cx| act(v, idx, ResultsAction::EditSave { set }, cx))),
        )
        .child(
            Button::new("edit-discard")
                .xsmall()
                .accessibility_label("edit discard")
                .tooltip("Drop every pending change")
                .disabled(saving)
                .child(h_flex().gap_1().child(crate::kit::icon(ph::ARROW_COUNTER_CLOCKWISE)).child("Discard"))
                .on_click(cx.listener(move |v, _, _, cx| act(v, idx, ResultsAction::EditDiscard { set, off: false }, cx))),
        )
        .child(
            Button::new("edit-show-sql")
                .xsmall()
                .when(show_sql, |b| b.primary())
                .when(!show_sql, |b| b.ghost())
                .accessibility_label("edit show sql")
                .tooltip("The statements Save will run")
                .label("SQL")
                .on_click(cx.listener(move |v, _, _, cx| {
                    if let Some(e) = view_mut(v, idx, set).and_then(|vw| vw.edits.as_mut()) {
                        e.show_sql = !e.show_sql;
                    }
                    cx.notify();
                })),
        )
        .when(saving, |d| d.child(div().text_color(theme.muted_foreground).child("Saving…")))
        .when_some(err, |d, e| d.child(div().text_color(theme.danger).child(e)));
    Some(
        v_flex()
            .id("edit-strip")
            .px_2()
            .py_1()
            .gap_1()
            .border_t_1()
            .border_color(theme.border)
            .bg(theme.sidebar)
            .text_sm()
            .child(bar)
            .when(show_sql, |d| {
                d.child(
                    v_flex()
                        .id("edit-sql")
                        .max_h(px(120.))
                        .overflow_y_scroll()
                        .font_family(crate::fonts::mono())
                        .text_xs()
                        .when(stmts.is_empty(), |d| d.child(div().text_color(theme.muted_foreground).child("No statements yet.")))
                        .children(stmts.into_iter().map(|s| div().child(s))),
                )
            })
            .into_any_element(),
    )
}
