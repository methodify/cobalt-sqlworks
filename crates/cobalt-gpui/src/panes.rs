//! The sidebar panes other than Servers: Local, History, Fabric, Files, Lakehouse.
//! (Slate 6 step E/F; ported from `cobalt-app/src/ui/{local,history,fabric,files,lakehouse}.rs`.)
//!
//! Each pane builds a list of [`Row`]s (a flattened tree, as the Servers pane does) and the
//! shared code here draws them: chevron, icon, label, detail, a tooltip, a context menu, and
//! what a click or a double click does. What a row does is an [`Eff`], a closure over the view
//! that calls the same workbench function the egui pane's action reaches.

mod fabric;
mod files;
mod history;
mod lakehouse;
mod local;
mod model_tree;
mod objects;

use crate::app::CobaltView;
use crate::kit;
use cobalt_workbench::ops;
use cobalt_workbench::state::{AppState, SidebarView};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputState},
    menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem},
    spinner::Spinner,
    theme::Theme,
    tooltip::Tooltip,
    v_flex, ActiveTheme as _, Disableable as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;
use std::collections::HashMap;
use std::rc::Rc;

/// Widget state the panes keep between frames (input boxes and the like).
#[derive(Default)]
pub struct State {
    /// Filter and search boxes by key, with the text last copied between box and state.
    inputs: HashMap<&'static str, Bound>,
}

struct Bound {
    input: Entity<InputState>,
    last: String,
}

/// The body of the sidebar for `pane` (never `Servers`, which `servers.rs` draws).
pub fn render(v: &mut CobaltView, pane: SidebarView, window: &mut Window, cx: &mut Context<CobaltView>) -> AnyElement {
    match pane {
        SidebarView::Local => local::render(v, window, cx),
        SidebarView::History => history::render(v, window, cx),
        SidebarView::Files => files::render(v, window, cx),
        SidebarView::Fabric => fabric::render(v, window, cx),
        SidebarView::Lakehouse => lakehouse::render(v, window, cx),
        SidebarView::Servers => div().into_any_element(),
    }
}

// ---------------------------------------------------------------------------------------------
// What rows do
// ---------------------------------------------------------------------------------------------

/// Something a row, a button or a menu item does to the view.
pub(crate) type Eff = Rc<dyn Fn(&mut CobaltView, &mut Window, &mut Context<CobaltView>)>;

pub(crate) fn eff(f: impl Fn(&mut CobaltView, &mut Window, &mut Context<CobaltView>) + 'static) -> Eff {
    Rc::new(f)
}

/// Run a workbench op (its toasts shown), then bring the tab strip up to date (ops open tabs).
pub(crate) fn run_op(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>, f: impl FnOnce(&mut AppState, &ops::Ctx)) {
    v.op(f, cx);
    v.sync_tabs(window, cx);
}

/// Change state only (open or close a node); the view redraws.
pub(crate) fn state_eff(f: impl Fn(&mut AppState) + 'static) -> Eff {
    eff(move |v, _, cx| {
        f(&mut v.wb.state);
        cx.notify();
    })
}

/// Text to the clipboard.
pub(crate) fn copy_eff(text: String) -> Eff {
    eff(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(text.clone())))
}

/// A web page in the browser.
pub(crate) fn url_eff(url: String) -> Eff {
    eff(move |_, _, cx| cx.open_url(&url))
}

/// One entry of a row's context menu.
#[derive(Clone)]
pub(crate) enum Menu {
    Item { label: String, a11y: Option<String>, eff: Eff, enabled: bool, danger: bool, tip: Option<String> },
    Sep,
    Label(String),
    Sub(String, Rc<Vec<Menu>>),
}

impl Menu {
    pub(crate) fn item(label: impl Into<String>, eff: Eff) -> Menu {
        Menu::Item { label: label.into(), a11y: None, eff, enabled: true, danger: false, tip: None }
    }
    pub(crate) fn item_if(label: impl Into<String>, enabled: bool, eff: Eff) -> Menu {
        Menu::Item { label: label.into(), a11y: None, eff, enabled, danger: false, tip: None }
    }
    /// An item whose accessible name differs from its text (the egui `widget_info` label).
    pub(crate) fn named(label: impl Into<String>, a11y: impl Into<String>, enabled: bool, eff: Eff) -> Menu {
        Menu::Item { label: label.into(), a11y: Some(a11y.into()), eff, enabled, danger: false, tip: None }
    }
    pub(crate) fn danger(label: impl Into<String>, eff: Eff) -> Menu {
        Menu::Item { label: label.into(), a11y: None, eff, enabled: true, danger: true, tip: None }
    }
    /// What the entry does, shown when the pointer rests on it.
    pub(crate) fn tip(mut self, text: impl Into<String>) -> Menu {
        if let Menu::Item { tip, .. } = &mut self {
            *tip = Some(text.into());
        }
        self
    }
}

fn build_menu(mut menu: PopupMenu, items: &[Menu], weak: &WeakEntity<CobaltView>, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    // a separator first or twice in a row reads as a glitch
    let mut last_sep = true;
    for it in items {
        match it {
            Menu::Item { label, a11y, eff, enabled, danger, tip } => {
                let (w, e) = (weak.clone(), eff.clone());
                let mut item = match tip {
                    Some(t) => kit::tip_item(label.clone(), t.clone(), *danger),
                    None => PopupMenuItem::new(label.clone()),
                };
                item = item.disabled(!*enabled).on_click(move |_, window, cx| {
                    let e = e.clone();
                    let _ = w.update(cx, |v, cx| e(v, window, cx));
                });
                if let Some(a) = a11y {
                    item = item.accessibility_label(a.clone());
                }
                if let Some(g) = kit::menu_glyph(label) {
                    item = item.icon(kit::menu_icon(g));
                }
                if *danger {
                    item = item.danger();
                }
                menu = menu.item(item);
                last_sep = false;
            }
            Menu::Sep => {
                if !last_sep {
                    menu = menu.separator();
                }
                last_sep = true;
            }
            Menu::Label(s) => {
                menu = menu.item(PopupMenuItem::label(s.clone()));
                last_sep = false;
            }
            Menu::Sub(label, subs) => {
                let (w, subs) = (weak.clone(), subs.clone());
                menu = menu.submenu(label.clone(), window, cx, move |m, window, cx| build_menu(m, &subs, &w, window, cx));
                last_sep = false;
            }
        }
    }
    menu
}

// ---------------------------------------------------------------------------------------------
// Rows
// ---------------------------------------------------------------------------------------------

/// One line of a pane's tree.
#[derive(Default)]
pub(crate) struct Row {
    pub depth: usize,
    /// `Some(open)` for rows that open and close.
    pub chevron: Option<bool>,
    pub icon: Option<&'static str>,
    pub icon_color: Option<Hsla>,
    pub label: String,
    pub label_color: Option<Hsla>,
    pub mono: bool,
    pub detail: Option<String>,
    /// The accessible name (the egui `widget_info` label).
    pub a11y: String,
    pub tip: Option<String>,
    pub dot: Option<Hsla>,
    /// A small glyph at the right edge (a pin).
    pub trailing: Option<&'static str>,
    pub spinner: bool,
    pub selected: bool,
    pub click: Option<Eff>,
    pub dbl: Option<Eff>,
    /// A chevron that is its own target (`(accessible name, what it does)`), as Fabric items have.
    pub chevron_click: Option<(String, Eff)>,
    pub menu: Vec<Menu>,
    /// Text the row drags into an editor or a notebook cell (a table's name, a Files/ path).
    pub drag: Option<String>,
    /// A file the row drags onto an editor group (opens it there).
    pub drag_file: Option<std::path::PathBuf>,
}

impl Row {
    /// A tree row named `kind: label`, as the egui `tree_row` names it.
    pub(crate) fn tree(depth: usize, kind: &str, label: impl Into<String>) -> Row {
        let label = label.into();
        let a11y = if kind.is_empty() { label.clone() } else { format!("{kind}: {label}") };
        Row { depth, a11y, label, ..Default::default() }
    }
}

/// Everything a pane's scroll list holds: rows, and lines of text between them.
// Rows are the common case and are moved once into the list; boxing them would only add an
// allocation per row per frame.
#[allow(clippy::large_enum_variant)]
pub(crate) enum Line {
    Row(Row),
    /// A small heading (`Recent`, `Workspaces`, a Local group).
    Section { text: String, count: Option<String>, tip: Option<String> },
    /// A note at `depth` (loading, an error, nothing here); `spin` shows a spinner first.
    Note { depth: usize, text: String, color: NoteColor, spin: bool },
}

#[derive(Clone, Copy)]
pub(crate) enum NoteColor {
    Muted,
    Faint,
    Error,
}

impl Line {
    pub(crate) fn note(depth: usize, text: impl Into<String>) -> Line {
        Line::Note { depth, text: text.into(), color: NoteColor::Muted, spin: false }
    }
    pub(crate) fn faint(depth: usize, text: impl Into<String>) -> Line {
        Line::Note { depth, text: text.into(), color: NoteColor::Faint, spin: false }
    }
    pub(crate) fn error(depth: usize, text: impl Into<String>) -> Line {
        Line::Note { depth, text: text.into(), color: NoteColor::Error, spin: false }
    }
    pub(crate) fn loading(depth: usize, text: impl Into<String>) -> Line {
        Line::Note { depth, text: text.into(), color: NoteColor::Muted, spin: true }
    }
    pub(crate) fn section(text: impl Into<String>) -> Line {
        Line::Section { text: text.into(), count: None, tip: None }
    }
}

/// The scroll list of a pane (`id` must be unique in the window).
pub(crate) fn list(id: &'static str, lines: Vec<Line>, cx: &mut Context<CobaltView>) -> AnyElement {
    let theme = cx.theme().clone();
    let weak = cx.entity().downgrade();
    let mut children: Vec<AnyElement> = Vec::with_capacity(lines.len());
    for (i, line) in lines.into_iter().enumerate() {
        children.push(match line {
            Line::Row(r) => row_el(r, i, &theme, &weak, cx),
            Line::Section { text, count, tip } => {
                let el = h_flex()
                    .id(("section", i))
                    .pt_2()
                    .pb_0p5()
                    .px_2()
                    .gap_1()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.muted_foreground)
                    .child(text)
                    .when_some(count, |d, c| d.child(div().font_weight(FontWeight::NORMAL).child(c)));
                match tip {
                    Some(t) => el.tooltip(move |w, cx| Tooltip::new(t.clone()).build(w, cx)).into_any_element(),
                    None => el.into_any_element(),
                }
            }
            Line::Note { depth, text, color, spin } => {
                let c = match color {
                    NoteColor::Muted => theme.muted_foreground,
                    NoteColor::Faint => theme.muted_foreground.opacity(0.7),
                    NoteColor::Error => theme.danger,
                };
                h_flex()
                    .pl(px(8. + 16. * depth as f32))
                    .pr_2()
                    .py_0p5()
                    .gap_1()
                    .text_xs()
                    .text_color(c)
                    .when(spin, |d| d.child(Spinner::new().xsmall()))
                    .child(div().flex_1().min_w_0().child(text))
                    .into_any_element()
            }
        });
    }
    v_flex().id(id).flex_1().min_h_0().overflow_y_scroll().pb_4().children(children).into_any_element()
}

fn row_el(r: Row, i: usize, theme: &Theme, weak: &WeakEntity<CobaltView>, cx: &mut Context<CobaltView>) -> AnyElement {
    let Row { depth, chevron, icon, icon_color, label, label_color, mono, detail, a11y, tip, dot, trailing, spinner, selected, click, dbl, chevron_click, menu, drag, drag_file } = r;
    // the scripts tree rows use, for the font suggestion (as the egui tree rows note them)
    cobalt_workbench::font_packs::note_system(&label);
    if let Some(d) = &detail {
        cobalt_workbench::font_packs::note_system(d);
    }
    let caret = match chevron {
        Some(true) => kit::ph::CARET_DOWN,
        Some(false) => kit::ph::CARET_RIGHT,
        None => "",
    };
    // assistive tech expands and collapses a row as its caret (or, without one, the row) does
    let toggle: Option<Eff> = chevron.and(chevron_click.as_ref().map(|(_, e)| e.clone()).or_else(|| click.clone()));
    let caret_el = match chevron_click {
        Some((name, e)) => div()
            .id(("chev", i))
            .role(Role::Button)
            .aria_label(name)
            .test_support()
            .w(px(14.))
            .text_size(px(11.))
            .text_color(theme.muted_foreground)
            .child(kit::icon(caret))
            .on_click(cx.listener(move |v, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                e(v, window, cx);
            }))
            .into_any_element(),
        None => div().w(px(14.)).text_size(px(11.)).text_color(theme.muted_foreground).child(kit::icon(caret)).into_any_element(),
    };
    let mut el = h_flex()
        .id(("row", i))
        .role(Role::Button)
        .aria_label(a11y)
        .test_support()
        .when_some(chevron, |d, open| d.aria_expanded(open))
        .when(selected, |d| d.aria_selected(true).bg(theme.list_active))
        .pl(px(6. + 16. * depth as f32))
        .pr_2()
        .h(px(24.))
        .flex_shrink_0()
        .gap_1()
        .text_sm()
        .overflow_hidden()
        .hover(|s| s.bg(theme.list_hover))
        .child(caret_el)
        .when_some(icon, |d, g| d.child(kit::icon(g).text_color(icon_color.unwrap_or(theme.primary))))
        .when_some(dot, |d, c| d.child(div().size(px(7.)).rounded_full().bg(c)))
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .when(mono, |d| d.font_family(theme.mono_font_family.clone()).text_xs())
                .text_color(label_color.unwrap_or(theme.foreground))
                .child(label),
        )
        .when_some(detail, |d, det| d.child(div().min_w_0().flex_shrink(1000.).truncate().text_xs().text_color(theme.muted_foreground).child(det)))
        .when(spinner, |d| d.child(Spinner::new().xsmall()))
        .when_some(trailing, |d, g| d.child(div().flex_1()).child(kit::icon(g).text_xs().text_color(theme.muted_foreground)));
    if click.is_some() || dbl.is_some() {
        el = el.on_click(cx.listener(move |v, e: &ClickEvent, window, cx| {
            if e.click_count() >= 2 {
                if let Some(d) = &dbl {
                    d(v, window, cx);
                    return;
                }
            }
            if let Some(c) = &click {
                c(v, window, cx);
            }
        }));
    }
    if let (Some(open), Some(t)) = (chevron, toggle) {
        let act = |want_open: bool| {
            let (weak, t) = (weak.clone(), t.clone());
            move |_: Option<&gpui::accesskit::ActionData>, window: &mut Window, cx: &mut App| {
                if open != want_open {
                    let _ = weak.update(cx, |v, cx| t(v, window, cx));
                }
            }
        };
        el = el.on_a11y_action(AccessibleAction::Expand, act(true)).on_a11y_action(AccessibleAction::Collapse, act(false));
    }
    if let Some(t) = tip {
        el = el.tooltip(move |w, cx| Tooltip::new(t.clone()).build(w, cx));
    }
    if let Some(text) = drag {
        el = el.on_drag(kit::DragText(text.into()), |d, _, _, cx| cx.new(|_| d.clone()));
    }
    if let Some(path) = drag_file {
        el = el.on_drag(kit::DragFile(path), |d, _, _, cx| cx.new(|_| d.clone()));
    }
    if menu.is_empty() {
        el.into_any_element()
    } else {
        let (items, weak) = (Rc::new(menu), weak.clone());
        el.context_menu(move |m, window, cx| build_menu(m, &items, &weak, window, cx)).into_any_element()
    }
}

// ---------------------------------------------------------------------------------------------
// Pane chrome: header, buttons, boxes
// ---------------------------------------------------------------------------------------------

/// The pane's title row with its buttons on the right.
pub(crate) fn header(title: &str, buttons: Vec<AnyElement>, cx: &mut Context<CobaltView>) -> AnyElement {
    let theme = cx.theme().clone();
    h_flex()
        .px_2()
        .h(px(30.))
        .flex_shrink_0()
        .justify_between()
        .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(theme.muted_foreground).child(title.to_uppercase()))
        .child(h_flex().gap_0p5().children(buttons))
        .into_any_element()
}

/// An icon button in a pane header. `a11y` is the egui `widget_info` label (or its tooltip when
/// the egui button had none).
pub(crate) fn icon_button(id: &'static str, glyph: &'static str, a11y: &str, tip: &str, enabled: bool, e: Eff, cx: &mut Context<CobaltView>) -> Button {
    Button::new(id)
        .xsmall()
        .ghost()
        .disabled(!enabled)
        .accessibility_label(a11y.to_string())
        .tooltip(tip.to_string())
        .child(kit::icon(glyph).text_size(px(15.)))
        .on_click(cx.listener(move |v, _, window, cx| e(v, window, cx)))
}

/// A text button (sign in, open folder…).
pub(crate) fn text_button(id: impl Into<ElementId>, label: &str, a11y: &str, e: Eff, cx: &mut Context<CobaltView>) -> Button {
    Button::new(id).small().label(label.to_string()).accessibility_label(a11y.to_string()).on_click(cx.listener(move |v, _, window, cx| e(v, window, cx)))
}

/// A one-line box bound to a string in the state: typing comes back as `Some(text)`; a change
/// made elsewhere is pushed into the box (only when it differs, so typing is not fought).
pub(crate) fn bound_input(v: &mut CobaltView, key: &'static str, placeholder: &'static str, current: &str, window: &mut Window, cx: &mut Context<CobaltView>) -> (Entity<InputState>, Option<String>) {
    let bound = v.panes_ui.inputs.entry(key).or_insert_with(|| {
        let text = current.to_string();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).default_value(text.clone()));
        Bound { input, last: text }
    });
    let value = bound.input.read(cx).value().to_string();
    if value != bound.last {
        bound.last = value.clone();
        return (bound.input.clone(), Some(value));
    }
    if current != value {
        let text = current.to_string();
        bound.last = text.clone();
        bound.input.update(cx, |s, cx| s.set_value(text, window, cx));
    }
    (bound.input.clone(), None)
}

/// The box element for a bound input.
pub(crate) fn input_el(input: &Entity<InputState>, a11y: &str) -> AnyElement {
    div().px_2().pb_1().flex_shrink_0().child(Input::new(input).small().cleanable(true).aria_label(a11y.to_string())).into_any_element()
}

/// Muted paragraph text (empty states).
pub(crate) fn para(text: &str, cx: &mut Context<CobaltView>) -> AnyElement {
    let theme = cx.theme().clone();
    div().px_2().py_1().text_xs().text_color(theme.muted_foreground).child(text.to_string()).into_any_element()
}

/// The pane: header, then the rest stacked.
pub(crate) fn pane(children: Vec<AnyElement>) -> AnyElement {
    v_flex().size_full().min_h_0().children(children).into_any_element()
}

pub(crate) use cobalt_workbench::state::fmt_bytes;
