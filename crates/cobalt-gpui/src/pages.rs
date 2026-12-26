//! Tabs that are not a query editor: notebooks, Explore, dashboards (Slate 6 step F; ported from
//! `cobalt-app/src/ui/{notebook,explore,dashboard}.rs`).
//!
//! Each kind of page lives in its own module under `pages/`; this file holds the entry point, the
//! widget state they share (result grids, the page's focus) and small building blocks.

mod dashboard;
mod explore;
mod notebook;

use crate::app::CobaltView;
use crate::grid::{Grid, GridCmd, Queue};
use cobalt_core::TabId;
use cobalt_results::{CellFormatter, ResultSet, SortKey};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    menu::PopupMenuItem,
    table::{TableSelection, TableState},
    Disableable as _, Sizable as _,
};
use gpui_kit::*;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Widget state kept between frames, per tab where needed.
#[derive(Default)]
pub struct State {
    notebook: notebook::NbUi,
    explore: HashMap<TabId, explore::ExUi>,
    dash: HashMap<TabId, dashboard::DashUi>,
    /// Result grids shown on pages (notebook outputs, Explore's flat grid, dashboard tiles).
    grids: HashMap<GridKey, GridUi>,
    /// The grids drawn this frame (the rest of the shown tab's are dropped).
    seen: HashSet<GridKey>,
    /// The page's own focus: a notebook's command mode (no cell editor focused).
    focus: Option<FocusHandle>,
    /// The active tab at the last frame.
    front: Option<TabId>,
}

/// One result grid on a page: its tab, what owns it (a cell id, a tile, "explore") and the set.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct GridKey {
    pub tab: TabId,
    pub owner: String,
    pub set: usize,
}

struct GridUi {
    table: Entity<TableState<Grid>>,
    queue: Queue,
}

/// The whole body of tab `idx` when it is a notebook, Explore or dashboard tab; `None` for a
/// query tab (the window draws the editor and results).
pub fn render(v: &mut CobaltView, idx: usize, window: &mut Window, cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    let t = v.wb.state.tabs.get(idx)?;
    let tab = t.id;
    let (nb, ex, dash) = (t.is_notebook(), t.is_explore(), t.is_dashboard());
    if !(nb || ex || dash) {
        return None;
    }
    if dash && crate::popout::is_out(v, tab, crate::popout::Kind::Dashboard) {
        let el = gpui_kit::component::v_flex().size_full().child(crate::popout::placeholder(tab, crate::popout::Kind::Dashboard, cx)).into_any_element();
        return Some(keyboard(v, idx, el, cx));
    }
    v.pages_ui.seen.clear();
    let el = if nb {
        notebook::render(v, idx, window, cx)
    } else if ex {
        explore::render(v, idx, window, cx)
    } else {
        dashboard::render(v, idx, window, cx)
    };
    prune(v, tab);
    Some(if nb { el } else { keyboard(v, idx, el, cx) })
}

/// The page around `el` takes the keyboard, so the shortcuts work before you click in it (a
/// notebook has its own command mode). The focus is the active tab's: a split can show two pages.
fn keyboard(v: &mut CobaltView, idx: usize, el: AnyElement, cx: &mut Context<CobaltView>) -> AnyElement {
    let focus = page_focus(v, cx);
    let d = div().size_full().flex().flex_col();
    let d = if v.wb.state.active_tab == Some(idx) { d.track_focus(&focus) } else { d };
    d.child(el).into_any_element()
}

/// Once per frame of the app: an Explore or dashboard tab that came to the front takes the keyboard.
pub(crate) fn follow_front(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) {
    let now = v.wb.state.active().map(|t| t.id);
    if std::mem::replace(&mut v.pages_ui.front, now) == now || v.wb.state.dialog.is_open() {
        return;
    }
    if v.wb.state.active().is_some_and(|t| t.is_explore() || t.is_dashboard()) {
        focus(v, window, cx);
    }
}

/// The dashboard of tab `idx`, in the window it popped out to.
pub(crate) fn render_dashboard(v: &mut CobaltView, idx: usize, window: &mut Window, cx: &mut Context<CobaltView>) -> AnyElement {
    let tab = v.wb.state.tabs[idx].id;
    v.pages_ui.seen.clear();
    let el = dashboard::render(v, idx, window, cx);
    prune(v, tab);
    el
}

/// A dashboard went to another window: its title box belongs to the one that made it, and the
/// title is in the state.
pub(crate) fn dashboard_moved(v: &mut CobaltView, tab: TabId) {
    v.pages_ui.dash.remove(&tab);
}

/// Focus the page itself (a notebook's command mode). The window can call this when a page tab
/// becomes active, instead of focusing the (hidden) query editor.
pub fn focus(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) {
    let f = page_focus(v, cx);
    window.focus(&f, cx);
}

/// Notebook cell editors into the state (part of `CobaltView::pull_editors`).
pub(crate) fn pull_cells(v: &mut CobaltView, cx: &App) {
    notebook::pull(v, None, cx);
}

/// Drop the widgets of closed tabs, and the grids the shown tab no longer has.
fn prune(v: &mut CobaltView, shown: TabId) {
    let ids: HashSet<TabId> = v.wb.state.tabs.iter().map(|t| t.id).collect();
    let ui = &mut v.pages_ui;
    let seen = std::mem::take(&mut ui.seen);
    ui.grids.retain(|k, _| ids.contains(&k.tab) && (k.tab != shown || seen.contains(k)));
    ui.explore.retain(|id, _| ids.contains(id));
    ui.dash.retain(|id, _| ids.contains(id));
    ui.notebook.retain(&ids);
}

pub(crate) fn page_focus(v: &mut CobaltView, cx: &mut Context<CobaltView>) -> FocusHandle {
    v.pages_ui.focus.get_or_insert_with(|| cx.focus_handle()).clone()
}

/// The grid entity for `key`, created on first use and showing `rs` (sorted by `sort`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn grid_for(ui: &mut State, key: GridKey, rs: &Arc<ResultSet>, fmt: &CellFormatter, sort: &[SortKey], totals: bool, window: &mut Window, cx: &mut Context<CobaltView>) -> Entity<TableState<Grid>> {
    ui.seen.insert(key.clone());
    let g = ui.grids.entry(key).or_insert_with(|| {
        let grid = Grid::default();
        let queue = grid.queue.clone();
        let table = cx.new(|cx| TableState::new(grid, window, cx).cell_selectable(true).sortable(true));
        GridUi { table, queue }
    });
    g.table.update(cx, |t, cx| {
        t.delegate_mut().set(rs, fmt, sort, totals);
        t.refresh(cx);
    });
    g.table.clone()
}

/// What a page grid asked for since the last frame, with its selection.
pub(crate) fn take_grid_cmds(ui: &State, key: &GridKey, cx: &App) -> Option<(Vec<GridCmd>, TableSelection)> {
    let g = ui.grids.get(key)?;
    let cmds: Vec<GridCmd> = g.queue.borrow_mut().drain(..).collect();
    if cmds.is_empty() {
        return None;
    }
    Some((cmds, g.table.read(cx).selection()))
}

/// Queue a copy on a page grid (Ctrl+C inside it).
pub(crate) fn push_grid_cmd(ui: &State, key: &GridKey, cmd: GridCmd) {
    if let Some(g) = ui.grids.get(key) {
        g.queue.borrow_mut().push(cmd);
    }
}

pub(crate) type Weak = WeakEntity<CobaltView>;

/// A popup-menu item that runs `f` on the window's view.
pub(crate) fn item(w: &Weak, label: impl Into<SharedString>, f: impl Fn(&mut CobaltView, &mut Window, &mut Context<CobaltView>) + 'static) -> PopupMenuItem {
    let w = w.clone();
    PopupMenuItem::new(label).on_click(move |_, window, cx| {
        let _ = w.update(cx, |v, cx| f(v, window, cx));
    })
}

/// [`item`] with a tooltip that says what it does.
pub(crate) fn tip_item(w: &Weak, label: impl Into<SharedString>, tip: impl Into<SharedString>, f: impl Fn(&mut CobaltView, &mut Window, &mut Context<CobaltView>) + 'static) -> PopupMenuItem {
    let w = w.clone();
    crate::kit::tip_item(label, tip, false).on_click(move |_, window, cx| {
        let _ = w.update(cx, |v, cx| f(v, window, cx));
    })
}

/// What a lakehouse write mode does, for the menus that offer them.
pub(crate) fn write_mode_tip(mode: &str) -> &'static str {
    match mode {
        "sandbox" => "The default. Cobalt never writes to OneLake.",
        "readonly" => "Reads come from OneLake; any write fails",
        _ => "Tables are external OneLake tables: INSERT and CREATE change the lakehouse. Needs a session started in this mode.",
    }
}

pub(crate) const LAKEHOUSE_PANE_TIP: &str = "Tables and Files of this lakehouse in the sidebar";

/// A small icon-only button with a tooltip; its accessible name is `name`.
pub(crate) fn icon_button(id: impl Into<ElementId>, glyph: &'static str, tip: impl Into<SharedString>, name: impl Into<SharedString>, enabled: bool) -> Button {
    Button::new(id).xsmall().ghost().accessibility_label(name).tooltip(tip).disabled(!enabled).child(crate::kit::icon(glyph))
}

/// An icon-only button named by its tooltip's first line (as the egui `icon_button`).
pub(crate) fn icon_tip(id: impl Into<ElementId>, glyph: &'static str, tip: &str, enabled: bool) -> Button {
    let name = tip.lines().next().unwrap_or("").to_string();
    icon_button(id, glyph, tip.to_string(), name, enabled)
}

/// A small button with a glyph and a label.
pub(crate) fn glyph_button(id: impl Into<ElementId>, glyph: &'static str, label: impl Into<SharedString>) -> Button {
    Button::new(id).xsmall().ghost().child(gpui_kit::component::h_flex().gap_1().child(crate::kit::icon(glyph)).child(label.into()))
}

/// "5 s", "3 min", "1 h 4 min".
pub(crate) fn fmt_age(s: u64) -> String {
    if s < 60 {
        format!("{s} s")
    } else if s < 3600 {
        format!("{} min", s / 60)
    } else {
        format!("{} h {} min", s / 3600, (s % 3600) / 60)
    }
}

impl State {
    /// The open notebooks' cell editors, and whether each is a Markdown cell's.
    pub(crate) fn cell_editors(&self) -> Vec<(Entity<gpui_kit::component::input::EditorState>, bool)> {
        self.notebook.editors()
    }

    /// The cell editor that keys and commands act on in notebook tab `t` (`editkeys::target`).
    pub(crate) fn cell_target(&self, t: &cobalt_workbench::state::EditorTab, window: &Window, cx: &App) -> Option<crate::editkeys::Target> {
        self.notebook.target(t, window, cx)
    }
}
