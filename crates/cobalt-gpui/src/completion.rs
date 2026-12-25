//! Editor completion: a gpui-kit `CompletionProvider` over `cobalt_sql::completion` (and DAX),
//! fed with each tab's catalog, databases, dialect and snippets. A notebook's cells each have
//! their own provider and list, over the notebook's connection.
//!
//! The provider runs inside the editor entity and can't reach `AppState`, so `refresh` copies
//! what it needs into `Shared` (only when something changed) and carries its asks back: the
//! column whose values completion wants (`values_request`, served by
//! `ops::completion_values` in the workbench pump) and the list to reopen once they arrive.
//!
//! gpui-kit's menu has no snippet mode, so snippet items insert their expanded text and
//! `refresh` selects the first tab stop once it sees the insert landed. Tab and Shift+Tab then
//! walk the stops (`step_snippet`) until the last one, Escape, or the caret leaves them.

use crate::app::CobaltView;
use crate::editkeys::{EditorKey, Target};
use cobalt_sql::completion::{CompletionKind, ValueColumn};
use cobalt_workbench::editor_core::SnippetSession;
use cobalt_workbench::editor_text::{CompletionReport, Syntax, COMPLETION_OPTIONS, USER_SNIPPETS};
use gpui_kit::component::input::{CompletionProvider, EditorState, Rope, RopeExt};
use gpui_kit::*;
use lsp_types::{CompletionItem, CompletionItemKind, CompletionResponse, CompletionTextEdit, CompletionTriggerKind, TextEdit};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

/// Items per list, as in the egui editor.
const MAX_ITEMS: usize = 60;

/// What changed decides whether `refresh` copies an editor's inputs again.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Sig {
    syntax: Option<Syntax>,
    catalog: usize,
    databases: (usize, usize),
    model: usize,
    dax: usize,
    local: usize,
    values: usize,
}

/// A snippet item offered in the last list: once its text lands, select the first stop.
struct SnippetCandidate {
    /// Text length (bytes) when the list was computed.
    len_before: usize,
    start: usize,
    removed: usize,
    expanded: String,
    /// The tab stops in order, relative to `start`; never empty.
    stops: Vec<(usize, usize)>,
}

/// One editor's completion inputs, plus what the provider asks of the app.
#[derive(Default)]
struct EditorData {
    sig: Sig,
    syntax: Syntax,
    catalog: Option<Arc<cobalt_core::DatabaseCatalog>>,
    databases: Vec<String>,
    model: Option<Arc<cobalt_core::tabular::ModelCatalog>>,
    dax_functions: Option<Arc<Vec<cobalt_sql::dax::DaxFunctionDoc>>>,
    local_functions: Option<Arc<Vec<String>>>,
    column_values: cobalt_sql::ColumnValues,
    /// A column whose values the last list wanted; `refresh` hands it to the workbench.
    values_request: Option<ValueColumn>,
    /// Reopen the list when these values arrive, if the caret is still at this byte.
    values_wait: Option<(String, usize)>,
    /// The next request is the reopen after values came: open only for joins / values.
    data_only_next: bool,
    snippets: Vec<SnippetCandidate>,
    /// The last list offered (or an empty one asked for with Ctrl+Space), for `save_report`.
    last_list: Option<CompletionReport>,
}

#[derive(Default)]
struct Shared {
    /// Settings › Editor: suggestions on, and opening while typing.
    on_type: bool,
    editors: HashMap<EditorKey, EditorData>,
}

/// Shared state the providers read (filled by `refresh`).
#[derive(Default)]
pub struct State {
    shared: Rc<RefCell<Shared>>,
    editors: HashMap<EditorKey, WeakEntity<EditorState>>,
}

/// A new editor was made for `key`: give it a completion provider.
pub fn attach(st: &mut State, key: EditorKey, editor: &Entity<EditorState>, cx: &mut Context<CobaltView>) {
    st.shared.borrow_mut().editors.insert(key.clone(), EditorData::default());
    st.editors.insert(key.clone(), editor.downgrade());
    let provider = Provider { key, shared: st.shared.clone() };
    editor.update(cx, |state, _| state.lsp_mut().completion_provider = Some(Rc::new(provider)));
}

/// Ctrl+Space (`Command::TriggerCompletion`): open the list at the caret of the editor in use,
/// whatever is before it.
pub fn trigger(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) {
    let Some(on) = crate::editkeys::target(v, window, cx) else { return };
    on.editor.update(cx, |s, cx| s.show_completions(window, cx));
}

/// Close every open list: a dialog opened, and the list would draw over it.
pub fn dismiss(v: &mut CobaltView, cx: &mut Context<CobaltView>) {
    for ed in v.completion_ui.editors.values().filter_map(|w| w.upgrade()) {
        if ed.read(cx).completion_menu_state().open {
            ed.update(cx, |s, cx| s.dismiss_completion_overlay(cx));
        }
    }
}

/// `Command::SaveCompletionReport`: write the last list of the editor in use to a JSON test case and say
/// where. gpui-component's list has no footer for this, and opening a menu or the palette closes
/// the list, so the provider keeps the last one.
pub fn save_report(v: &mut CobaltView, window: &Window, cx: &App) {
    use cobalt_workbench::state::ToastKind;
    let last = crate::editkeys::target(v, window, cx).and_then(|on| v.completion_ui.shared.borrow().editors.get(&on.key)?.last_list.clone());
    let dir = cobalt_workbench::editor_text::REPORT_DIR.read().ok().and_then(|d| d.clone());
    let toast = match (last, dir) {
        (None, _) => (ToastKind::Info, "No suggestions to save yet: open the list where it goes wrong, then run this again.".to_string()),
        (_, None) => (ToastKind::Error, "No folder for test cases.".to_string()),
        (Some(r), Some(dir)) => match r.save(&dir) {
            Ok(path) => (ToastKind::Success, format!("Saved a completion test case to {}", path.display())),
            Err(e) => (ToastKind::Error, format!("Could not save the test case: {e}")),
        },
    };
    v.add_toasts(vec![toast]);
}

/// Once per pump: copy what completion needs (catalogs, databases, dialect, snippets, options)
/// where the providers can read it, and serve any column-value requests.
pub fn refresh(v: &mut CobaltView, cx: &mut Context<CobaltView>) {
    let e = &v.wb.settings.editor;
    let on_type = e.completion_enabled && e.completion_on_type;
    let st = &mut v.completion_ui;
    let local_functions = v.wb.state.local_functions.clone();
    let mut sh = st.shared.borrow_mut();
    sh.on_type = on_type;
    let mut reopen: Vec<(EditorKey, Entity<EditorState>)> = Vec::new();
    for t in v.wb.state.tabs.iter_mut() {
        // the query editor, or a notebook's cells
        let mut list = vec![(EditorKey::tab(t.id), t.syntax(), None)];
        if let Some(nb) = t.notebook.as_deref() {
            list = nb.cells.iter().enumerate().map(|(i, c)| (EditorKey { tab: t.id, cell: Some(c.id.clone()) }, t.cell_syntax(i), Some(i))).collect();
        }
        for (key, syntax, cell) in list {
            // the Spark kernel does not run on the tab's connection
            let spark_cell = cell.is_some() && syntax == Syntax::SparkSql;
            let Some(d) = sh.editors.get_mut(&key) else { continue };
            let sig = Sig {
                syntax: Some(syntax),
                catalog: t.catalog.as_ref().map(|c| Arc::as_ptr(c) as usize).unwrap_or(0),
                databases: t.databases.get().map(|d| (d.as_ptr() as usize, d.len())).unwrap_or((0, 0)),
                model: t.model_catalog.as_ref().map(|c| Arc::as_ptr(c) as usize).unwrap_or(0),
                dax: t.dax_functions.as_ref().map(|c| Arc::as_ptr(c) as usize).unwrap_or(0),
                local: t.local.as_ref().map(|l| Arc::as_ptr(&l.functions) as usize).unwrap_or(0),
                values: t.editor.column_values.len(),
            };
            if sig != d.sig {
                d.sig = sig;
                if let Some(ed) = st.editors.get(&key).and_then(|w| w.upgrade()) {
                    crate::highlight::follow(&ed, d.syntax, syntax, cx);
                }
                d.syntax = syntax;
                d.catalog = t.catalog.clone();
                d.databases = t.databases.get().map(|d| d.iter().map(|x| x.name.clone()).collect()).unwrap_or_default();
                d.model = t.model_catalog.clone();
                d.dax_functions = t.dax_functions.clone();
                d.local_functions = t.local.as_ref().map(|l| l.functions.clone()).or_else(|| (syntax == Syntax::Local).then(|| local_functions.clone()));
                d.column_values = t.editor.column_values.clone();
            }
            // the provider's ask goes to the workbench (`ops::completion_values` loads it); the values
            // belong to the tab's connection, so a notebook's cells share them
            if let Some(vc) = d.values_request.take().filter(|_| !spark_cell) {
                if !t.editor.values_loading.contains(&vc.key) && !t.editor.column_values.contains_key(&vc.key) {
                    t.editor.values_request = Some(vc);
                }
            }
            let ed = st.editors.get(&key).and_then(|w| w.upgrade());
            if let (Some((wanted, at)), Some(ed)) = (d.values_wait.clone(), ed.as_ref()) {
                if ed.read(cx).cursor() != at {
                    d.values_wait = None;
                } else if t.editor.column_values.contains_key(&wanted) {
                    d.values_wait = None;
                    reopen.push((key.clone(), ed.clone()));
                }
            }
            let snippet = match cell {
                None => &mut t.editor.snippet,
                Some(i) => &mut t.notebook.as_deref_mut().unwrap().cells[i].editor.snippet,
            };
            if let (false, Some(ed)) = (d.snippets.is_empty(), ed.as_ref()) {
                let s = ed.read(cx);
                let (len, cur) = (s.text().len(), s.cursor());
                let landed = d.snippets.iter().find(|c| {
                    len + c.removed == c.len_before + c.expanded.len()
                        && cur == c.start + c.expanded.len()
                        && s.text().is_char_boundary(c.start)
                        && s.text().slice(c.start..cur) == c.expanded
                });
                if let Some(c) = landed {
                    let stops: Vec<(usize, usize)> = c.stops.iter().map(|(a, b)| (c.start + a, c.start + b)).collect();
                    let range = stops[0].0..stops[0].1;
                    *snippet = SnippetSession::new(s.text().to_string(), stops);
                    d.snippets.clear();
                    ed.update(cx, |s, cx| s.set_selected_range(range, cx));
                } else if d.snippets.first().is_some_and(|c| c.len_before != len) {
                    // the text changed some other way: that list is gone
                    d.snippets.clear();
                }
            }
            if let Some(ed) = ed.as_ref() {
                follow_snippet(snippet, ed, cx);
            }
        }
    }
    // forget the editors of closed tabs and deleted cells
    st.editors.retain(|_, w| w.upgrade().is_some());
    if sh.editors.len() > st.editors.len() {
        sh.editors.retain(|k, _| st.editors.contains_key(k));
    }
    drop(sh);
    // values arrived for the list we were waiting on: show it again (joins / values only)
    if !reopen.is_empty() {
        let Some(win) = cx.active_window() else { return };
        let shared = st.shared.clone();
        cx.defer(move |cx| {
            let _ = win.update(cx, |_, window, cx| {
                for (key, ed) in reopen {
                    if !ed.read(cx).focus_handle(cx).is_focused(window) {
                        continue;
                    }
                    if let Some(d) = shared.borrow_mut().editors.get_mut(&key) {
                        d.data_only_next = true;
                    }
                    ed.update(cx, |s, cx| s.show_completions(window, cx));
                }
            });
        });
    }
}

/// Move `snippet`'s stops with the editor's text, and drop it once the caret has left them.
fn follow_snippet(snippet: &mut Option<SnippetSession>, ed: &Entity<EditorState>, cx: &App) {
    let Some(s) = snippet.as_mut() else { return };
    let e = ed.read(cx);
    let sels = e.selections();
    if !(sels.len() == 1 && s.follow(&e.text().to_string(), (sels[0].0.start, sels[0].0.end))) {
        *snippet = None;
    }
}

/// Tab (or Shift+Tab, `back`) in an editor: select the next stop of the snippet the caret
/// is in. False when it isn't in one. The last stop ends the snippet, so Tab indents from there.
pub fn step_snippet(v: &mut CobaltView, on: &Target, back: bool, cx: &mut Context<CobaltView>) -> bool {
    let Some(st) = on.key.state(&mut v.wb.state) else { return false };
    follow_snippet(&mut st.snippet, &on.editor, cx);
    let Some(s) = st.snippet.as_mut() else { return false };
    if let Some((a, b)) = s.step(back) {
        if s.at_end() {
            st.snippet = None;
        }
        on.editor.update(cx, |e, cx| e.set_selected_range(a..b, cx));
    }
    true
}

/// Escape in an editor: leave the snippet, with the caret where it is. False without one.
pub fn leave_snippet(v: &mut CobaltView, on: &Target) -> bool {
    on.key.state(&mut v.wb.state).is_some_and(|st| st.snippet.take().is_some())
}

struct Provider {
    key: EditorKey,
    shared: Rc<RefCell<Shared>>,
}

fn empty() -> Task<Result<CompletionResponse>> {
    Task::ready(Ok(CompletionResponse::Array(Vec::new())))
}

impl CompletionProvider for Provider {
    fn completions(&self, rope: &Rope, offset: usize, trigger: lsp_types::CompletionContext, _: &mut Window, _: &mut App) -> Task<Result<CompletionResponse>> {
        let mut sh = self.shared.borrow_mut();
        let Some(d) = sh.editors.get_mut(&self.key) else { return empty() };
        // a Python or Markdown cell has nothing to offer, not even on Ctrl+Space
        if !d.syntax.is_sql() && !matches!(d.syntax, Syntax::Dax | Syntax::Kql) {
            return empty();
        }
        let text = rope.to_string();
        let mut cursor = offset.min(text.len());
        while !text.is_char_boundary(cursor) {
            cursor -= 1;
        }
        // the egui rule: an identifier (or `.`) opens the list; a space, `(`, `'` or `,` only
        // when a join, a value or a directive leads it; Ctrl+Space always
        let (force, data_only) = if std::mem::take(&mut d.data_only_next) {
            (false, true)
        } else if trigger.trigger_kind == CompletionTriggerKind::INVOKED {
            (true, false)
        } else {
            match text[..cursor].chars().next_back() {
                // the names of KQL's operators have hyphens, and a `|` leads one
                Some('-') if d.syntax == Syntax::Kql => (false, false),
                Some(' ') if d.syntax == Syntax::Kql && text[..cursor].trim_end_matches(' ').ends_with('|') => (true, false),
                Some(' ' | '(' | '\'' | ',') if d.syntax == Syntax::Kql => return empty(),
                Some(c) if c.is_alphanumeric() || matches!(c, '_' | '.' | '@' | '#') => (c == '.', false),
                Some(' ' | '(' | '\'' | ',') => (false, true),
                _ => return empty(),
            }
        };
        if data_only && d.syntax == Syntax::Dax {
            return empty();
        }
        d.snippets.clear();
        let c = if d.syntax == Syntax::Dax {
            let functions = d.dax_functions.as_deref().map(|v| v.as_slice()).unwrap_or(&[]);
            let req = cobalt_sql::dax::DaxCompletionRequest { text: &text, cursor, model: d.model.as_deref(), functions, max_items: MAX_ITEMS };
            cobalt_sql::dax::complete_dax(&req)
        } else if d.syntax == Syntax::Kql {
            let user = USER_SNIPPETS.read().map(|v| v.clone()).unwrap_or_default();
            let req = cobalt_sql::kql::KqlCompletionRequest { text: &text, cursor, catalog: d.catalog.as_deref(), databases: &d.databases, user_snippets: &user, max_items: MAX_ITEMS };
            cobalt_sql::kql::complete_kql(&req)
        } else {
            let user = USER_SNIPPETS.read().map(|v| v.clone()).unwrap_or_default();
            let options = COMPLETION_OPTIONS.read().map(|o| *o).unwrap_or_default();
            let extra = d.local_functions.as_deref().map(|v| v.as_slice()).unwrap_or(&[]);
            let req = cobalt_sql::completion::CompletionRequest {
                text: &text,
                cursor,
                catalog: d.catalog.as_deref(),
                databases: &d.databases,
                max_items: MAX_ITEMS,
                user_snippets: &user,
                dialect: d.syntax.dialect(),
                extra_functions: extra,
                options,
                column_values: Some(&d.column_values),
            };
            cobalt_sql::completion::complete(&req)
        };
        if let Some(vc) = &c.value_column {
            // ask the app for this column's values; the list reopens when they come
            d.values_request = Some(vc.clone());
            d.values_wait = Some((vc.key.clone(), cursor));
        }
        let prefix_len = c.replace_end.saturating_sub(c.replace_start);
        let data = c.items.first().is_some_and(|i| matches!(i.kind, CompletionKind::Join | CompletionKind::Value | CompletionKind::Directive));
        let offered = !(c.items.is_empty() || (!force && prefix_len == 0 && !data) || (data_only && !data));
        if offered || trigger.trigger_kind == CompletionTriggerKind::INVOKED && !data_only {
            d.last_list = Some(CompletionReport {
                syntax: d.syntax,
                database: d.catalog.as_ref().map(|c| c.database.clone()),
                text: text.clone(),
                cursor,
                replace: (c.replace_start, c.replace_end),
                items: c.items.iter().map(|i| (i.label.clone(), i.insert.clone(), i.detail.clone())).collect(),
            });
        }
        if !offered {
            return empty();
        }
        let range = lsp_types::Range { start: rope.offset_to_position(c.replace_start), end: rope.offset_to_position(c.replace_end) };
        let mut out = Vec::with_capacity(c.items.len());
        for (n, i) in c.items.into_iter().enumerate() {
            let snippet = i.insert.contains("${") || (i.insert.contains('$') && i.kind == CompletionKind::Snippet);
            let new_text = if snippet {
                let (expanded, mut stops) = cobalt_sql::snippets::expand(&i.insert);
                // a body that doesn't say where it ends ($0) ends after its text
                if stops.is_empty() || !(i.insert.contains("$0") || i.insert.contains("${0")) {
                    stops.push((expanded.len(), expanded.len()));
                }
                d.snippets.push(SnippetCandidate { len_before: text.len(), start: c.replace_start, removed: prefix_len, expanded: expanded.clone(), stops });
                expanded
            } else {
                i.insert
            };
            out.push(CompletionItem {
                label: i.label,
                kind: Some(item_kind(i.kind)),
                detail: i.detail,
                sort_text: Some(format!("{n:04}")),
                text_edit: Some(CompletionTextEdit::Edit(TextEdit { range, new_text })),
                ..Default::default()
            });
        }
        Task::ready(Ok(CompletionResponse::Array(out)))
    }

    fn is_completion_trigger(&self, _offset: usize, new_text: &str, _: &mut App) -> bool {
        // typed characters only (not pastes); `completions` decides whether a list opens, and
        // an empty answer closes one that is open
        let sh = self.shared.borrow();
        sh.on_type && new_text.chars().count() == 1 && sh.editors.get(&self.key).is_some_and(|d| d.syntax.is_sql() || d.syntax == Syntax::Kql)
    }
}

/// The LSP kind nearest each of Cobalt's (the egui list drew a Phosphor icon per kind).
fn item_kind(kind: CompletionKind) -> CompletionItemKind {
    use CompletionKind as K;
    match kind {
        K::Keyword => CompletionItemKind::KEYWORD,
        K::Function | K::ScalarFunction | K::TableFunction => CompletionItemKind::FUNCTION,
        K::Type => CompletionItemKind::TYPE_PARAMETER,
        K::Schema => CompletionItemKind::MODULE,
        K::Table => CompletionItemKind::CLASS,
        K::View => CompletionItemKind::INTERFACE,
        K::Procedure => CompletionItemKind::METHOD,
        K::Column => CompletionItemKind::FIELD,
        K::Measure => CompletionItemKind::PROPERTY,
        K::Alias => CompletionItemKind::REFERENCE,
        K::Variable => CompletionItemKind::VARIABLE,
        K::Snippet => CompletionItemKind::SNIPPET,
        K::Database => CompletionItemKind::FOLDER,
        K::Join => CompletionItemKind::OPERATOR,
        K::Value => CompletionItemKind::VALUE,
        K::Directive => CompletionItemKind::ENUM_MEMBER,
    }
}
