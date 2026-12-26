//! Find in results: the bar under the grid (text, match case, whole word, regex, previous /
//! next, status). The scan over every visible cell runs on a thread and reports in blocks, so
//! the first match is instant while a million-row set keeps scanning; the first match selects
//! and scrolls, Enter / Shift+Enter step through the rest.

use super::{icon_button, view, view_fmt, view_mut};
use crate::app::CobaltView;
use crate::kit::ph;
use cobalt_core::TabId;
use cobalt_results::{CellFormatter, ResultSet};
use cobalt_workbench::state::{FindMsg, Selection};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, ActiveTheme as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

type Key = (TabId, usize);

/// The find bars' inputs and scans, per (tab, set).
#[derive(Default)]
pub(crate) struct Finds {
    inputs: HashMap<Key, (Entity<InputState>, String, Subscription)>,
    scans: HashMap<Key, Scan>,
    /// What the matches were found for: text, case, whole word, regex, view generation.
    found_for: HashMap<Key, (String, bool, bool, bool, u64)>,
    want_focus: HashSet<Key>,
}

impl Finds {
    pub(crate) fn focused(&self, tab: TabId, set: usize, window: &Window, cx: &App) -> bool {
        self.inputs.get(&(tab, set)).is_some_and(|(i, _, _)| i.read(cx).focus_handle(cx).is_focused(window))
    }

    pub(crate) fn want_focus(&mut self, tab: TabId, set: usize) {
        self.want_focus.insert((tab, set));
    }

    /// The results of a tab went to another window, which needs text boxes of its own.
    pub(crate) fn moved(&mut self, tab: TabId) {
        self.inputs.retain(|k, _| k.0 != tab);
    }

    fn forget(&mut self, key: Key) {
        self.inputs.remove(&key);
        self.scans.remove(&key);
        self.found_for.remove(&key);
        self.want_focus.remove(&key);
    }
}

/// A running scan; dropping it stops the thread.
// TODO(shared): the egui app's `spawn_find_scan` (results/mod.rs) puts a crossbeam receiver in
// `GridFind::scan`; cobalt-gpui has no crossbeam dependency, so its scan lives here and
// `GridFind::scan` stays `None` (the agent's `complete` reads true while this one runs).
struct Scan {
    rx: mpsc::Receiver<FindMsg>,
    cancel: Arc<AtomicBool>,
}

impl Drop for Scan {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn spawn_scan(rs: Arc<ResultSet>, fmt: CellFormatter, is_match: cobalt_workbench::results::profile::FindMatcher) -> Scan {
    let (tx, rx) = mpsc::channel::<FindMsg>();
    let cancel = Arc::new(AtomicBool::new(false));
    let c2 = cancel.clone();
    std::thread::Builder::new()
        .name("results-find".into())
        .spawn(move || {
            let cols = rs.column_count().max(1);
            // about 50,000 cells per block: a few ms of work, one message
            let block = (50_000 / cols).clamp(64, 5_000);
            let mut stopped = false;
            rs.find_cells(&fmt, &*is_match, block, &c2, |found, scanned_rows| {
                if tx.send(FindMsg::Block { matches: found, scanned_rows }).is_err() {
                    stopped = true;
                    return false;
                }
                true
            });
            if !stopped && !c2.load(Ordering::Relaxed) {
                let _ = tx.send(FindMsg::Done);
            }
        })
        .ok();
    Scan { rx, cancel }
}

/// Open a set's find bar and give it the keyboard; a bar that is open gets its text selected.
pub(crate) fn open(v: &mut CobaltView, idx: usize, set: usize, window: &mut Window, cx: &mut Context<CobaltView>) {
    let tab = v.wb.state.tabs[idx].id;
    let Some(view) = view_mut(v, idx, set) else { return };
    view.grid.find.get_or_insert_with(Default::default);
    v.wb.state.tabs[idx].results_visible = true;
    if let Some((input, ..)) = v.grid_ui.find.inputs.get(&(tab, set)) {
        input.update(cx, |s, cx| s.select_all(window, cx));
    }
    v.grid_ui.find.want_focus(tab, set);
    cx.notify();
}

/// The set that Find looks in when the keyboard is in the shown grid or its find bar.
pub(crate) fn focused_set(v: &CobaltView, idx: usize, window: &Window, cx: &App) -> Option<usize> {
    let tab = v.wb.state.tabs[idx].id;
    let ui = v.tabs.get(&tab)?;
    let set = ui.shown?;
    (ui.grid.read(cx).focus_handle(cx).is_focused(window) || v.grid_ui.find.focused(tab, set, window, cx)).then_some(set)
}

/// Move to the next (`1`) or previous (`-1`) match.
pub(crate) fn step(v: &mut CobaltView, idx: usize, set: usize, dir: i32) {
    let Some(view) = view_mut(v, idx, set) else { return };
    let Some(find) = view.grid.find.as_mut() else { return };
    if find.matches.is_empty() {
        return;
    }
    let n = find.matches.len();
    find.current = ((find.current as i32 + dir).rem_euclid(n as i32)) as usize;
    let (r0, c0) = find.matches[find.current];
    view.grid.anchor = Some((r0, c0));
    view.grid.selection = Selection::Cells { r0, c0, r1: r0, c1: c0 };
    view.grid.scroll_to = Some((r0, c0));
}

/// The find bar of a set, when it is open.
pub(crate) fn bar(v: &mut CobaltView, idx: usize, set: usize, window: &mut Window, cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    let tab = v.wb.state.tabs.get(idx)?.id;
    let key = (tab, set);
    if view(v, idx, set)?.grid.find.is_none() {
        v.grid_ui.find.forget(key);
        return None;
    }
    let fmt = view_fmt(v, idx, set);
    // the input, two-way with `GridFind::text`
    if !v.grid_ui.find.inputs.contains_key(&key) {
        let text = view(v, idx, set).and_then(|vw| vw.grid.find.as_ref()).map(|f| f.text.clone()).unwrap_or_default();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Find in results").default_value(text.clone()));
        let sub = cx.subscribe(&input, |_, _, _: &InputEvent, cx| cx.notify());
        v.grid_ui.find.inputs.insert(key, (input, text, sub));
        v.grid_ui.find.want_focus.insert(key);
    }
    let finds = &mut v.grid_ui.find;
    let (input, last, _) = finds.inputs.get_mut(&key)?;
    let input = input.clone();
    let typed = input.read(cx).value().to_string();
    let state_text = v.wb.state.tabs[idx].run.as_ref()?.result_sets[set].grid.find.as_ref()?.text.clone();
    let mut new_text = None;
    if state_text != *last {
        let t = state_text.clone();
        input.update(cx, |s, cx| s.set_value(t, window, cx));
        *last = state_text;
    } else if typed != *last {
        *last = typed.clone();
        new_text = Some(typed);
    }
    if v.grid_ui.find.want_focus.remove(&key) {
        input.update(cx, |s, cx| s.focus(window, cx));
    }

    // scan again when the text, the options or the rows changed
    let view = view_mut(v, idx, set)?;
    let rs = view.rs.clone();
    let find = view.grid.find.as_mut()?;
    if let Some(t) = new_text {
        find.text = t;
    }
    let want = (find.text.clone(), find.case_sensitive, find.whole_word, find.use_regex, rs.generation());
    let mut restart = find.dirty || v.grid_ui.find.found_for.get(&key) != Some(&want);
    // through the fields, so the find state and `grid_ui` borrow apart
    let find = v.wb.state.tabs.get_mut(idx)?.run.as_mut()?.result_sets.get_mut(set)?.grid.find.as_mut()?;
    if restart {
        find.dirty = false;
        find.matches.clear();
        find.match_set = Default::default();
        find.current = 0;
        find.error = None;
        find.scanned_rows = 0;
        find.total_rows = rs.visible_count();
        v.grid_ui.find.scans.remove(&key);
        if !find.text.is_empty() {
            match cobalt_workbench::results::profile::find_matcher(&find.text, find.case_sensitive, find.use_regex, find.whole_word) {
                Ok(m) => {
                    v.grid_ui.find.scans.insert(key, spawn_scan(rs.clone(), fmt, m));
                }
                Err(e) => find.error = Some(e),
            }
        }
        v.grid_ui.find.found_for.insert(key, want);
        restart = false;
    }
    let _ = restart;
    // blocks from the scan: the first match selects and scrolls, the rest accumulate
    let mut done = false;
    let mut first_hit = None;
    if let Some(scan) = v.grid_ui.find.scans.get(&key) {
        let view = v.wb.state.tabs[idx].run.as_mut()?.result_sets.get_mut(set)?;
        let find = view.grid.find.as_mut()?;
        while let Ok(m) = scan.rx.try_recv() {
            match m {
                FindMsg::Block { matches, scanned_rows } => {
                    find.scanned_rows = scanned_rows;
                    if matches.is_empty() {
                        continue;
                    }
                    let first = find.matches.is_empty();
                    Arc::make_mut(&mut find.match_set).extend(matches.iter().copied());
                    find.matches.extend(matches);
                    if first {
                        first_hit = Some(find.matches[0]);
                    }
                }
                FindMsg::Done => done = true,
            }
        }
        if let Some((r0, c0)) = first_hit {
            view.grid.anchor = Some((r0, c0));
            view.grid.selection = Selection::Cells { r0, c0, r1: r0, c1: c0 };
            view.grid.scroll_to = Some((r0, c0));
        }
    }
    let scanning = v.grid_ui.find.scans.contains_key(&key) && !done;
    if done {
        v.grid_ui.find.scans.remove(&key);
        if let Some(f) = view_mut(v, idx, set).and_then(|vw| vw.grid.find.as_mut()) {
            f.scanned_rows = f.total_rows;
        }
    }
    if scanning {
        v.schedule_wake(Duration::from_millis(80), cx);
    }

    let theme = cx.theme().clone();
    let find = super::view(v, idx, set)?.grid.find.as_ref()?;
    let progress = if !scanning || find.total_rows == 0 { String::new() } else { format!(" · scanning {}%", (find.scanned_rows * 100 / find.total_rows).min(99)) };
    let (label, color) = match (&find.error, find.text.is_empty(), find.matches.is_empty()) {
        (Some(e), _, _) => (e.clone(), theme.danger),
        (None, true, _) => (String::new(), theme.muted_foreground),
        (None, false, true) if !scanning => ("No matches".into(), theme.muted_foreground),
        (None, false, true) => (format!("No match yet{progress}"), theme.muted_foreground),
        (None, false, false) => (format!("{} of {}{progress}", find.current + 1, find.matches.len()), theme.muted_foreground),
    };
    let toggle = |id: &'static str, on: bool, text: &'static str, tip: &'static str, a11y: &'static str, which: u8, cx: &mut Context<CobaltView>| {
        Button::new(id)
            .xsmall()
            .when(on, |b| b.primary())
            .when(!on, |b| b.ghost())
            .label(text)
            .tooltip(tip)
            .accessibility_label(a11y)
            .on_click(cx.listener(move |v, _, _, cx| {
                if let Some(f) = view_mut(v, idx, set).and_then(|vw| vw.grid.find.as_mut()) {
                    match which {
                        0 => f.case_sensitive = !f.case_sensitive,
                        1 => f.whole_word = !f.whole_word,
                        _ => f.use_regex = !f.use_regex,
                    }
                }
                cx.notify();
            }))
    };
    let (case, word, regex) = (find.case_sensitive, find.whole_word, find.use_regex);
    Some(
        h_flex()
            .id("find-bar")
            .px_2()
            .py_1()
            .gap_1()
            .border_t_1()
            .border_color(theme.border)
            .bg(theme.sidebar)
            .text_sm()
            .child(crate::kit::icon(ph::MAGNIFYING_GLASS).text_color(theme.muted_foreground))
            .child(div().w(px(240.)).child(Input::new(&input).xsmall().aria_label("find in results")))
            .child(toggle("find-case", case, "Aa", "Match case", "find match case", 0, cx))
            .child(toggle("find-word", word, "ab", "Whole word", "find whole word", 1, cx))
            .child(toggle("find-regex", regex, ".*", "Regular expression", "find regex", 2, cx))
            .child(icon_button("find-prev", ph::CARET_UP, "Previous (Shift+Enter)", "find previous").on_click(cx.listener(move |v, _, _, cx| {
                step(v, idx, set, -1);
                cx.notify();
            })))
            .child(icon_button("find-next", ph::CARET_DOWN, "Next (Enter)", "find next").on_click(cx.listener(move |v, _, _, cx| {
                step(v, idx, set, 1);
                cx.notify();
            })))
            .child(div().id("find-status").role(Role::Status).aria_label("find status").test_support().text_xs().text_color(color).child(label))
            .child(div().flex_1())
            .child(icon_button("find-close", ph::X, "Close (Esc)", "find close").on_click(cx.listener(move |v, _, _, cx| {
                if let Some(view) = view_mut(v, idx, set) {
                    view.grid.find = None;
                }
                cx.notify();
            })))
            .into_any_element(),
    )
}
