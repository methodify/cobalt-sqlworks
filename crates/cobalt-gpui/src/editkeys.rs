//! The code editors' own keys (query tabs and notebook cells) that GPUI's editor lacks, done the way the egui editor does them
//! (VS Code's keys) over the workbench's editor model (`cobalt_workbench::editor_core`): move,
//! duplicate and delete lines, Ctrl+D and Ctrl+Shift+L, a cursor at each line end, whole-line
//! copy, cut and paste, column select, smart Home, Ctrl+Up/Down, Ctrl+Shift+Z, Tab to accept a completion, and
//! Tab, Shift+Tab and Escape in a snippet.
//!
//! The keys are bound in the editor's "Input" context after GPUI's own bindings, so they win over
//! it at the same depth and over the app's command keys (Ctrl+Shift+L shows Local tables
//! elsewhere). Only the query editor and notebook cells handle [`Ed`]: in any other text box the
//! action finds no handler, and GPUI goes on to the next binding for the key. A handler that
//! leaves a key to the editor (Ctrl+C with a selection) propagates it the same way.
//!
//! Every tab has a query editor, also a notebook, where it is hidden. Keys and commands find the
//! editor they act on with [`target`], which never answers a hidden one.

use crate::app::CobaltView;
use cobalt_workbench::editor_core::{self as core, MatchMode, Sel};
use gpui_kit::component::input::{EditorState, InputHitArea, TabSize};
use cobalt_core::TabId;
use cobalt_workbench::state::AppState;
use gpui_kit::*;

/// A code editor: a tab's query editor, or a notebook tab's cell (by cell id).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct EditorKey {
    pub tab: TabId,
    pub cell: Option<String>,
}

impl EditorKey {
    pub fn tab(tab: TabId) -> Self {
        Self { tab, cell: None }
    }

    /// The workbench's state for this editor.
    pub fn state<'a>(&self, s: &'a mut AppState) -> Option<&'a mut cobalt_workbench::state::EditorState> {
        let t = s.tabs.iter_mut().find(|t| t.id == self.tab)?;
        match &self.cell {
            None => Some(&mut t.editor),
            Some(id) => t.notebook.as_deref_mut()?.cells.iter_mut().find(|c| c.id == *id).map(|c| &mut c.editor),
        }
    }
}

/// The editor a key or an editor command acts on.
pub struct Target {
    pub key: EditorKey,
    pub editor: Entity<EditorState>,
    /// The editor's language: `sql`, `kql`, `python`, `scala`, `r`, `markdown` or `text`.
    pub lang: &'static str,
}

/// The active tab's editor. In a notebook that is the cell with the keyboard, else the selected
/// cell when its editor shows (a command from the menu or the palette). None on a tab without one.
pub fn target(v: &CobaltView, window: &Window, cx: &App) -> Option<Target> {
    let t = &v.wb.state.tabs[v.active_index()?];
    if t.is_notebook() {
        return v.pages_ui.cell_target(t, window, cx);
    }
    if t.is_explore() || t.is_dashboard() {
        return None;
    }
    let lang = match t.syntax() {
        cobalt_workbench::editor_text::Syntax::Python => "python",
        cobalt_workbench::editor_text::Syntax::Kql => "kql",
        _ => "sql",
    };
    Some(Target { key: EditorKey::tab(t.id), editor: v.tabs.get(&t.id)?.editor.clone(), lang })
}

/// An editor key.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EdOp {
    MoveLines { down: bool },
    DuplicateLines { down: bool },
    DeleteLines,
    NextOccurrence,
    AllOccurrences,
    CursorsAtLineEnds,
    ColumnSelect(core::Dir),
    Copy,
    Cut,
    Paste,
    Home { extend: bool },
    /// Up: from the start of each selection.
    Up,
    DocEdge { end: bool, extend: bool },
    /// Tab: accept the highlighted completion when the list is open, else go to the snippet's next
    /// stop, else indent.
    AcceptCompletion,
    /// Shift+Tab: go to the snippet's previous stop, else outdent.
    PreviousStop,
    /// Escape: close the completion list when it is open, else leave the snippet.
    LeaveSnippet,
}

#[derive(Action, Clone, PartialEq)]
#[action(namespace = cobalt, no_json)]
pub struct Ed(pub EdOp);

/// The editor's context (gpui-base's `InputState`).
const INPUT: &str = "Input";

/// The editor's selections as it reports them (bytes, reversed).
type Selections = Vec<(std::ops::Range<usize>, bool)>;

/// Per-window state of these keys.
#[derive(Default)]
pub struct State {
    /// How Ctrl+D matches, fixed by the first press from a bare caret (whole word, match case).
    ctrl_d: Option<MatchMode>,
    /// Sees typed characters before the editor does (`watch_typing`).
    typing: Option<Subscription>,
    /// What the last whole-line copy or cut put on the clipboard: pasting it inserts lines above.
    line_clip: Option<String>,
    /// The box keyboard column select is growing, in this editor, while its selections are still
    /// the ones the last step made.
    column: Option<(EntityId, core::ColumnBox, Selections)>,
}

pub fn bind(cx: &mut App) {
    use EdOp::*;
    let b = |k: &'static str, op: EdOp| KeyBinding::new(k, Ed(op), Some(INPUT));
    cx.bind_keys([
        b("alt-up", MoveLines { down: false }),
        b("alt-down", MoveLines { down: true }),
        b("shift-alt-up", DuplicateLines { down: false }),
        b("shift-alt-down", DuplicateLines { down: true }),
        b("ctrl-shift-k", DeleteLines),
        b("ctrl-d", NextOccurrence),
        b("ctrl-shift-l", AllOccurrences),
        b("shift-alt-i", CursorsAtLineEnds),
        b("ctrl-alt-shift-up", ColumnSelect(core::Dir::Up)),
        b("ctrl-alt-shift-down", ColumnSelect(core::Dir::Down)),
        b("ctrl-alt-shift-left", ColumnSelect(core::Dir::Left)),
        b("ctrl-alt-shift-right", ColumnSelect(core::Dir::Right)),
        b("ctrl-c", Copy),
        b("ctrl-x", Cut),
        b("ctrl-v", Paste),
        b("up", Up),
        b("home", Home { extend: false }),
        b("shift-home", Home { extend: true }),
        b("ctrl-up", DocEdge { end: false, extend: false }),
        b("ctrl-down", DocEdge { end: true, extend: false }),
        b("ctrl-shift-up", DocEdge { end: false, extend: true }),
        b("ctrl-shift-down", DocEdge { end: true, extend: true }),
        b("tab", AcceptCompletion),
        b("shift-tab", PreviousStop),
        b("escape", LeaveSnippet),
    ]);
    cx.bind_keys([KeyBinding::new("ctrl-shift-z", gpui_kit::component::input::Redo, Some(INPUT))]);
    // gpui-base binds these on Windows only; elsewhere they reached the tab groups' shortcuts
    cx.bind_keys([
        KeyBinding::new("ctrl-alt-up", gpui_kit::base::input::AddCursorAbove, Some(INPUT)),
        KeyBinding::new("ctrl-alt-down", gpui_kit::base::input::AddCursorBelow, Some(INPUT)),
    ]);
}

/// Run an editor key on the editor in use.
pub fn run(v: &mut CobaltView, op: EdOp, window: &mut Window, cx: &mut Context<CobaltView>) {
    use EdOp::*;
    let Some(on) = target(v, window, cx) else { return cx.propagate() };
    if matches!(op, AcceptCompletion | PreviousStop | LeaveSnippet) {
        let list_open = list_open(&on.editor, cx);
        let done = match op {
            // the list open: do what Enter does there (insert the item)
            AcceptCompletion if list_open => {
                window.dispatch_action(Box::new(gpui_kit::component::input::Enter { secondary: false, shift: false }), cx);
                true
            }
            LeaveSnippet => !list_open && crate::completion::leave_snippet(v, &on),
            _ => crate::completion::step_snippet(v, &on, op == PreviousStop, cx),
        };
        // else the editor's own Tab, Shift+Tab or Escape
        if !done {
            cx.propagate();
        }
        return;
    }
    if op == Up {
        // The editor's own Up does the move, but from a selection it starts two characters before
        // the selection (gpui-base 1.0, `move_vertical`). So leave it carets, not selections.
        if !list_open(&on.editor, cx) {
            on.editor.update(cx, |e, cx| {
                let sels = e.selections();
                if sels.iter().any(|(r, _)| !r.is_empty()) {
                    e.set_selections(sels.into_iter().map(|(r, _)| (r.start..r.start, false)).collect(), cx);
                }
            });
        }
        return cx.propagate();
    }
    let text = on.editor.read(cx).value().to_string();
    let cursors = crate::app::cursors_of(&text, &on.editor.read(cx).selections());
    match op {
        MoveLines { down } => v.edit_active(window, cx, |t, c| core::move_lines(t, c, down)),
        DuplicateLines { down } => v.edit_active(window, cx, |t, c| core::duplicate_lines(t, c, down)),
        DeleteLines => v.edit_active(window, cx, core::delete_lines),
        NextOccurrence => {
            let had_selection = cursors.has_selection();
            let mode = if had_selection { v.edit_keys.ctrl_d.unwrap_or(MatchMode { case_sensitive: false, whole_word: false }) } else { MatchMode { case_sensitive: true, whole_word: true } };
            let mut c = cursors;
            match core::add_next_occurrence(&text, &mut c, mode) {
                Some(m) => {
                    if !had_selection {
                        v.edit_keys.ctrl_d = Some(m);
                    }
                    v.edit_active(window, cx, |_, cur| *cur = c);
                }
                None => v.add_toasts(vec![(cobalt_workbench::state::ToastKind::Info, "No more matches".to_string())]),
            }
        }
        AllOccurrences => {
            let mode = v.edit_keys.ctrl_d.filter(|_| cursors.has_selection()).unwrap_or(MatchMode { case_sensitive: !cursors.has_selection(), whole_word: !cursors.has_selection() });
            v.edit_active(window, cx, |t, c| core::select_all_occurrences(t, c, mode));
        }
        CursorsAtLineEnds => v.edit_active(window, cx, |t, c| core::cursors_at_line_ends(t, c)),
        ColumnSelect(dir) => {
            let tab = v.wb.settings.editor.tab_size as usize;
            let (id, now) = (on.editor.entity_id(), on.editor.read(cx).selections());
            let going = v.edit_keys.column.take().filter(|(e, _, sels)| *e == id && *sels == now).map(|(_, b, _)| b);
            let mut area = going.unwrap_or_else(|| core::ColumnBox::start(&text, cursors.primary(), tab));
            area.step(&text, dir, tab);
            v.edit_active(window, cx, |t, c| *c = area.cursors(t, tab));
            v.edit_keys.column = Some((id, area, on.editor.read(cx).selections()));
        }
        Copy | Cut => {
            // one plain selection: the editor's own copy and cut
            if cursors.sels.len() == 1 && cursors.has_selection() {
                v.edit_keys.line_clip = None;
                return cx.propagate();
            }
            let (s, line) = core::copy_text(&text, &cursors);
            cx.write_to_clipboard(ClipboardItem::new_string(s.clone()));
            v.edit_keys.line_clip = line.then_some(s);
            if op == Cut {
                v.edit_active(window, cx, |t, c| if c.has_selection() { core::delete_at_cursors(t, c, false, false) } else { core::delete_lines(t, c) });
            }
        }
        Paste => {
            let Some(clip) = cx.read_from_clipboard().and_then(|c| c.text()) else { return cx.propagate() };
            let line = v.edit_keys.line_clip.as_deref() == Some(clip.as_str());
            // one caret and an ordinary clipboard: the editor's own paste
            if !line && cursors.sels.len() == 1 {
                return cx.propagate();
            }
            let clip = clip.replace("\r\n", "\n");
            v.edit_active(window, cx, |t, c| core::paste_at_cursors(t, c, &clip, line));
        }
        Home { extend } => {
            let chars: Vec<char> = text.chars().collect();
            v.edit_active(window, cx, |_, c| {
                for s in c.sels.iter_mut() {
                    let start = core::line_start(&chars, s.head);
                    let first = start + core::line_indent(&chars, s.head).chars().count();
                    // the first non-blank, then the line start
                    let to = if s.head == first { start } else { first };
                    s.move_head(to, extend);
                }
                c.normalize();
            });
        }
        DocEdge { end, extend } => {
            let to = if end { text.chars().count() } else { 0 };
            v.edit_active(window, cx, |_, c| {
                let mut p = c.primary();
                p.move_head(to, extend);
                c.set_single(if extend { p } else { Sel::cursor(to) });
            });
        }
        AcceptCompletion | PreviousStop | LeaveSnippet | Up => {}
    }
}

/// A name dragged from a sidebar was dropped on editor `e`: it goes in at the pointer, one undo step.
pub fn drop_text(e: &Entity<EditorState>, d: &crate::kit::DragText, window: &mut Window, cx: &mut App) {
    e.update(cx, |e, cx| {
        let (at, _) = e.index_for_mouse_position(window.mouse_position());
        e.set_selected_range(at..at, cx);
        e.insert(d.0.clone(), window, cx);
        e.focus(window, cx);
    });
}

/// Alt+click on a cursor or in a selection removes it, while there is another. The editor's own
/// Alt+click adds one, so this sees the press first and stops it when it removed something.
pub fn alt_click(v: &mut CobaltView, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<CobaltView>) {
    let m = &ev.modifiers;
    if ev.button != MouseButton::Left || ev.click_count != 1 || !m.alt || m.shift || m.control || m.platform {
        return;
    }
    let Some(on) = target(v, window, cx) else { return };
    let removed = on.editor.update(cx, |e, cx| {
        if !e.focus_handle(cx).is_focused(window) {
            return false;
        }
        let Some(InputHitArea::Text { offset, .. }) = e.hit_test(ev.position).map(|h| h.area) else { return false };
        let text = e.value().to_string();
        let mut cursors = crate::app::cursors_of(&text, &e.selections());
        let removed = cursors.remove_at(cobalt_workbench::editor_text::byte_to_char(&text, offset));
        if removed {
            crate::app::put_edit(e, &text, &text, &cursors, window, cx);
        }
        removed
    });
    if removed {
        cx.stop_propagation();
        v.pull_editors(cx);
        cx.notify();
    }
}

/// The completion list is open with something to accept.
pub fn list_open(e: &Entity<EditorState>, cx: &App) -> bool {
    let m = e.read(cx).completion_menu_state();
    m.open && !m.items.is_empty()
}

/// Settings › Appearance › Editor font size, for the query editor and notebook cells.
pub fn font_size(s: &cobalt_core::Settings) -> Pixels {
    px(s.appearance.editor_font_size.clamp(9.0, 32.0) * s.appearance.ui_scale.clamp(0.5, 3.0))
}

/// Watch for a bracket or quote typed over a selection. The editor has no wrapping of its own,
/// and it gets characters as text input, not as key bindings.
pub fn watch_typing(v: &mut CobaltView, cx: &mut Context<CobaltView>) {
    if v.edit_keys.typing.is_some() {
        return;
    }
    let host = cx.weak_entity();
    v.edit_keys.typing = Some(cx.intercept_keystrokes(move |ev, window, cx| {
        let k = &ev.keystroke;
        // Ctrl+Alt together is AltGr, which types brackets on many keyboards
        if k.modifiers.control != k.modifiers.alt || k.modifiers.platform {
            return;
        }
        let mut chars = k.key_char.as_deref().unwrap_or_default().chars();
        let (Some(ch), None) = (chars.next(), chars.next()) else { return };
        if !matches!(ch, '(' | '[' | '{' | '\'' | '"' | '`') {
            return;
        }
        if host.update(cx, |v, cx| surround(v, ch, window, cx)).unwrap_or(false) {
            cx.stop_propagation();
        }
    }));
}

/// Wrap the selections of the editor that has the keyboard in `ch` and its partner. False when
/// there is nothing to wrap, or Settings › Editor says not to.
fn surround(v: &mut CobaltView, ch: char, window: &mut Window, cx: &mut Context<CobaltView>) -> bool {
    if !v.wb.settings.editor.auto_surround {
        return false;
    }
    let Some(editor) = target(v, window, cx).map(|t| t.editor).filter(|e| e.read(cx).focus_handle(cx).is_focused(window)) else { return false };
    editor.update(cx, |e, cx| {
        let sels = e.selections();
        if sels.iter().all(|(r, _)| r.is_empty()) {
            return false;
        }
        let old = e.value().to_string();
        let mut text = old.clone();
        let mut cursors = crate::app::cursors_of(&old, &sels);
        // the editor closes brackets at a bare caret itself
        let wrapped = core::type_pair_char(&mut text, &mut cursors, ch, core::PairPolicy { surround: true, auto_close: false });
        if wrapped {
            crate::app::put_edit(e, &old, &text, &cursors, window, cx);
        }
        wrapped
    })
}

/// The editor settings (tab size, spaces, closing brackets) on a new editor. `wrap` is the word
/// wrap setting for a query editor; a cell is as tall as its lines, so a code cell never wraps.
pub fn configure(e: EditorState, s: &cobalt_core::EditorSettings, wrap: bool) -> EditorState {
    e.tab_size(TabSize { tab_size: s.tab_size.max(1) as usize, hard_tabs: !s.insert_spaces }).soft_wrap(wrap).auto_close(s.auto_close_brackets)
}

/// The editor settings on an open editor (after a change in Settings).
pub fn apply(e: &mut EditorState, s: &cobalt_core::EditorSettings, wrap: bool, window: &mut Window, cx: &mut Context<EditorState>) {
    e.set_tab_size(TabSize { tab_size: s.tab_size.max(1) as usize, hard_tabs: !s.insert_spaces }, cx);
    e.set_soft_wrap(wrap, window, cx);
    e.set_auto_close(s.auto_close_brackets, window, cx);
}
