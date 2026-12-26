//! The Settings window: a page list on the left, the page on the right, Save / Cancel / Reset
//! this page below. It edits a draft (`state.settings_draft`); Save applies it through
//! `Workbench::apply_settings`, and the window follows the parts it draws with (theme, scale,
//! keys) in `super::follow_settings`. Ported from `cobalt-app/src/ui/settings.rs` and the
//! settings block of `cobalt-app/src/app.rs`.

use super::{handle, note, section, track_open};
use crate::app::CobaltView;
use cobalt_core::{QueryShortcut, ResultLayout, Settings, ThemeChoice};
use cobalt_workbench::commands::COMMANDS;
use cobalt_workbench::runtime::{self, RuntimeAction};
use cobalt_workbench::font_packs;
use cobalt_workbench::state::{FontAction, ToastKind};
use crate::kit::{icon, ph};
use cobalt_workbench::workbench::Workbench;
use gpui_kit::base::Selectable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Enter, Escape, Input, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _, Theme};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;
use std::collections::HashMap;
use std::path::PathBuf;
use std::str::FromStr;

/// One page of the settings window.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Tab {
    #[default]
    Appearance,
    Fonts,
    Editor,
    Execution,
    Results,
    Connections,
    Notebooks,
    Agents,
    Keyboard,
    Advanced,
}

const TABS: &[(Tab, &str, &str)] = &[
    (Tab::Appearance, crate::kit::ph::PALETTE, "Appearance"),
    (Tab::Fonts, crate::kit::ph::TEXT_AA, "Fonts"),
    (Tab::Editor, crate::kit::ph::CODE, "Editor"),
    (Tab::Execution, crate::kit::ph::PLAY, "Query execution"),
    (Tab::Results, crate::kit::ph::TABLE, "Results & export"),
    (Tab::Connections, crate::kit::ph::PLUGS_CONNECTED, "Connections"),
    (Tab::Notebooks, crate::kit::ph::NOTEBOOK, "Notebooks & Spark"),
    (Tab::Agents, crate::kit::ph::ROBOT, "Agents"),
    (Tab::Keyboard, crate::kit::ph::KEYBOARD, "Keyboard"),
    (Tab::Advanced, crate::kit::ph::GEAR_SIX, "Advanced"),
];

/// An input bound to a value in the draft.
struct Field {
    input: Entity<InputState>,
    /// The text last copied between the input and the draft.
    synced: String,
}

#[derive(Default)]
pub struct State {
    tab: Tab,
    fields: HashMap<String, Field>,
    focus: Option<FocusHandle>,
    was_open: bool,
}

/// A path to one value of the draft.
type Acc<T> = fn(&mut Settings) -> &mut T;

/// Change the draft from an event handler.
fn edit(v: &mut CobaltView, f: impl FnOnce(&mut Settings)) {
    if let Some(d) = v.wb.state.settings_draft.as_mut() {
        f(d);
    }
}

/// The settings window, when open.
pub fn render(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    let open = v.wb.state.settings_open;
    let focus = handle(&mut v.overlays_ui.settings.focus, cx);
    let mut was = v.overlays_ui.settings.was_open;
    track_open(v, open, &mut was, &focus, window, cx);
    v.overlays_ui.settings.was_open = was;
    if !open {
        if v.wb.state.settings_draft.is_some() {
            v.wb.state.settings_draft = None;
        }
        return None;
    }
    if v.wb.state.settings_draft.is_none() {
        v.wb.state.settings_draft = Some(v.wb.settings.clone());
        if v.wb.state.runtime.status.is_none() {
            let wb = &mut v.wb;
            runtime::refresh_status(&mut wb.state.runtime, &wb.settings, &wb.paths, &wb.host);
        }
    }
    match v.wb.state.settings_scroll_to.take() {
        Some("Spark runtime") => v.overlays_ui.settings.tab = Tab::Notebooks,
        Some("Fonts") => v.overlays_ui.settings.tab = Tab::Fonts,
        _ => {}
    }
    let theme = cx.theme().clone();
    let tab = v.overlays_ui.settings.tab;
    let mut draft = v.wb.state.settings_draft.take().expect("set above");
    let mut wake = false;
    let page = {
        let CobaltView { wb, overlays_ui, .. } = v;
        let mut p = P { d: &mut draft, wb, st: &mut overlays_ui.settings, window, cx, theme: theme.clone(), wake: &mut wake };
        match tab {
            Tab::Appearance => p.appearance(),
            Tab::Fonts => p.fonts(),
            Tab::Editor => p.editor(),
            Tab::Execution => p.execution(),
            Tab::Results => p.results(),
            Tab::Connections => p.connections(),
            Tab::Notebooks => p.notebooks(),
            Tab::Agents => p.agents(),
            Tab::Keyboard => p.keyboard(),
            Tab::Advanced => p.advanced(),
        }
    };
    v.wb.state.settings_draft = Some(draft);
    if wake {
        v.schedule_wake(std::time::Duration::from_millis(500), cx);
    }

    let nav = v_flex().w(px(184.)).flex_shrink_0().gap_0p5().pr_2().border_r_1().border_color(theme.border).children(TABS.iter().map(|(t, glyph, label)| {
        let selected = *t == tab;
        let t = *t;
        h_flex()
            .id(SharedString::from(format!("settings-tab-{label}")))
            .role(Role::Tab)
            .aria_label(format!("settings tab {label}"))
            .aria_selected(selected)
            .test_support()
            .h(px(30.))
            .px_2()
            .gap_2()
            .rounded_md()
            .text_sm()
            .when(selected, |d| d.bg(theme.accent).text_color(theme.accent_foreground))
            .when(!selected, |d| d.text_color(theme.muted_foreground).hover(|s| s.bg(theme.list_hover)))
            .child(crate::kit::icon(glyph))
            .child(*label)
            .on_click(cx.listener(move |v, _, _, cx| {
                v.overlays_ui.settings.tab = t;
                cx.notify();
            }))
    }));
    let footer = h_flex()
        .gap_2()
        .pt_2()
        .border_t_1()
        .border_color(theme.border)
        .child(Button::new("settings-save").primary().label("Save").on_click(cx.listener(|v, _, _, cx| save(v, cx))))
        .child(Button::new("settings-cancel").label("Cancel").on_click(cx.listener(|v, _, _, cx| close(v, cx))))
        .child(Button::new("settings-reset-page").label("Reset this page to defaults").tooltip("Only the settings on the current page").on_click(cx.listener(move |v, _, _, cx| {
            edit(v, |d| reset_page(d, tab));
            cx.notify();
        })))
        .child(div().flex_1())
        .child(note("Changes apply when you save", cx));
    let card = v_flex()
        .id("settings-window")
        .role(Role::Dialog)
        .aria_label("Settings")
        .test_support()
        .track_focus(&focus)
        .occlude()
        .w(px(900.))
        .max_w(relative(0.95))
        .h(px(640.))
        .max_h(relative(0.92))
        .p_3()
        .gap_2()
        .rounded_lg()
        .bg(theme.background)
        .border_1()
        .border_color(theme.border)
        .shadow_lg()
        .capture_action(cx.listener(|v, _: &Escape, _, cx| {
            cx.stop_propagation();
            close(v, cx);
        }))
        .on_key_down(cx.listener(|v, e: &KeyDownEvent, _, cx| {
            if e.keystroke.key == "escape" {
                cx.stop_propagation();
                close(v, cx);
            }
        }))
        .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child("Settings"))
        .child(
            h_flex()
                .flex_1()
                .min_h_0()
                .items_start()
                .gap_3()
                .child(nav)
                .child(v_flex().id(SharedString::from(format!("settings-page-{tab:?}"))).flex_1().h_full().min_w_0().overflow_y_scroll().pr_3().gap_2().text_sm().child(page)),
        )
        .child(footer);
    Some(crate::app::modal(card.into_any_element(), cx))
}

fn close(v: &mut CobaltView, cx: &mut Context<CobaltView>) {
    v.wb.state.settings_open = false;
    v.wb.state.settings_draft = None;
    cx.notify();
}

fn save(v: &mut CobaltView, cx: &mut Context<CobaltView>) {
    if let Some(mut s) = v.wb.state.settings_draft.take() {
        clamp(&mut s);
        v.wb.apply_settings(s);
    }
    close(v, cx);
}

/// Save the draft, then act on the Spark runtime (the window stays open).
fn runtime_action(v: &mut CobaltView, a: RuntimeAction, cx: &mut Context<CobaltView>) {
    if let Some(mut s) = v.wb.state.settings_draft.clone() {
        clamp(&mut s);
        v.wb.apply_settings(s);
    }
    let wb = &mut v.wb;
    if let Some(err) = runtime::action(&mut wb.state.runtime, &wb.settings, &wb.paths, &wb.host, a) {
        v.add_toasts(vec![(ToastKind::Warning, err)]);
    }
    cx.notify();
}

/// Inspect the runtime the draft describes (its engine, profile, folder) without saving.
fn runtime_status_for_draft(v: &mut CobaltView) {
    if let Some(d) = v.wb.state.settings_draft.clone() {
        let wb = &mut v.wb;
        runtime::refresh_status(&mut wb.state.runtime, &d, &wb.paths, &wb.host);
    }
}

/// The ranges the egui window's drag values keep (numbers are typed freely here and held to
/// them on save).
fn clamp(d: &mut Settings) {
    let a = &mut d.appearance;
    a.ui_scale = a.ui_scale.clamp(0.75, 2.0);
    a.editor_font_size = a.editor_font_size.clamp(9.0, 32.0);
    a.grid_font_size = a.grid_font_size.clamp(9.0, 28.0);
    let e = &mut d.editor;
    e.tab_size = e.tab_size.clamp(1, 8);
    e.format_indent = e.format_indent.clamp(1, 8);
    e.format_blank_lines = e.format_blank_lines.min(3);
    let x = &mut d.execution;
    x.row_cap = x.row_cap.min(100_000_000);
    x.command_timeout_secs = x.command_timeout_secs.min(86_400);
    x.select_top_n = x.select_top_n.clamp(1, 1_000_000);
    if let Some(ms) = x.session.lock_timeout_ms.as_mut() {
        *ms = (*ms).max(-1);
    }
    d.results.max_column_width = d.results.max_column_width.clamp(60.0, 2000.0);
    d.history.retention_days = d.history.retention_days.clamp(1, 3650);
    d.history.max_entries = d.history.max_entries.clamp(100, 1_000_000);
    let n = &mut d.notebooks;
    n.max_output_rows = n.max_output_rows.min(100_000);
    n.grid_rows = n.grid_rows.clamp(3, 60);
    n.spark_row_limit = n.spark_row_limit.clamp(1, 1_000_000);
    d.spark.idle_minutes = d.spark.idle_minutes.clamp(5, 24 * 60);
    let g = &mut d.agents;
    g.rows = g.rows.clamp(1, 100_000);
    g.max_rows = g.max_rows.clamp(g.rows, 100_000);
    g.max_chars = g.max_chars.clamp(1000, 1_000_000);
    g.max_cell_chars = g.max_cell_chars.clamp(10, 100_000);
    g.timeout_secs = g.timeout_secs.clamp(1, 3600);
    let mb = (d.advanced.memory_budget_bytes / (1024 * 1024)).clamp(64, 65536);
    d.advanced.memory_budget_bytes = mb * 1024 * 1024;
}

fn reset_page(d: &mut Settings, tab: Tab) {
    let def = Settings::default();
    match tab {
        Tab::Appearance => d.appearance = def.appearance,
        Tab::Fonts => d.fonts = def.fonts,
        Tab::Editor => d.editor = def.editor,
        Tab::Execution => {
            d.execution = def.execution;
            d.local = def.local;
        }
        Tab::Results => {
            d.results = def.results;
            d.export = def.export;
        }
        Tab::Connections => {
            d.connections = def.connections;
            d.history = def.history;
            d.semantic = def.semantic;
        }
        Tab::Notebooks => {
            d.notebooks = def.notebooks;
            d.spark = def.spark;
        }
        Tab::Agents => d.agents = def.agents,
        Tab::Keyboard => d.keybindings = def.keybindings,
        Tab::Advanced => {
            d.updates = def.updates;
            d.advanced = def.advanced;
            d.features = def.features;
        }
    }
}

/// One choice of a row of buttons.
struct Opt<T> {
    value: T,
    label: String,
    tip: Option<String>,
    /// The accessible name when it is not the label.
    name: Option<String>,
}

fn opt<T>(value: T, label: impl Into<String>) -> Opt<T> {
    Opt { value, label: label.into(), tip: None, name: None }
}

impl<T> Opt<T> {
    fn tip(mut self, t: impl Into<String>) -> Self {
        self.tip = Some(t.into());
        self
    }
    fn name(mut self, n: impl Into<String>) -> Self {
        self.name = Some(n.into());
        self
    }
}

/// The page being built: the draft, the workbench, the widget state.
struct P<'a, 'c> {
    d: &'a mut Settings,
    wb: &'a mut Workbench,
    st: &'a mut State,
    window: &'a mut Window,
    cx: &'a mut Context<'c, CobaltView>,
    theme: Theme,
    /// Draw again shortly (a runtime job's progress and elapsed time move on their own).
    wake: &'a mut bool,
}

impl P<'_, '_> {
    // ---- building blocks ----

    /// A labelled row.
    fn row(&self, label: impl Into<SharedString>) -> Div {
        h_flex().gap_2().flex_wrap().child(div().child(label.into()))
    }

    fn muted(&self, text: impl Into<SharedString>) -> Div {
        div().text_xs().text_color(self.theme.muted_foreground).child(text.into())
    }

    /// The input for `key`, in step with `cur`: what the user typed comes back; a change made
    /// elsewhere (Reset, a removed row) is written into the input. `same` says whether the input's
    /// text already stands for `cur` (so "007" is not rewritten to "7" while typing).
    fn input(&mut self, key: &str, cur: &str, hint: &str, same: impl Fn(&str, &str) -> bool) -> (Entity<InputState>, Option<String>) {
        let (window, cx) = (&mut *self.window, &mut *self.cx);
        let f = self.st.fields.entry(key.to_string()).or_insert_with(|| {
            let (hint, cur) = (hint.to_string(), cur.to_string());
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(hint).default_value(cur.clone()));
            Field { input, synced: cur }
        });
        let typed = f.input.read(cx).value().to_string();
        if typed != f.synced {
            f.synced = typed.clone();
            return (f.input.clone(), Some(typed));
        }
        if !same(&f.synced, cur) {
            f.synced = cur.to_string();
            let text = cur.to_string();
            f.input.update(cx, |i, cx| i.set_value(text, window, cx));
        }
        (f.input.clone(), None)
    }

    /// A text box over a string of the draft.
    fn text(&mut self, key: &str, name: &str, hint: &str, width: f32, acc: Acc<String>) -> AnyElement {
        let cur = acc(self.d).clone();
        let (e, typed) = self.input(key, &cur, hint, |a, b| a == b);
        if let Some(t) = typed {
            *acc(self.d) = t;
        }
        div().w(px(width)).child(Input::new(&e).small().aria_label(name.to_string())).into_any_element()
    }

    /// A text box over an optional string of the draft (empty = none).
    fn text_opt(&mut self, key: &str, name: &str, hint: &str, width: f32, acc: Acc<Option<String>>) -> AnyElement {
        let cur = acc(self.d).clone().unwrap_or_default();
        let (e, typed) = self.input(key, &cur, hint, |a, b| a.trim() == b.trim());
        if let Some(t) = typed {
            *acc(self.d) = if t.trim().is_empty() { None } else { Some(t.trim().to_string()) };
        }
        div().w(px(width)).child(Input::new(&e).small().aria_label(name.to_string())).into_any_element()
    }

    /// A number box (held to its range on save).
    fn num<T: FromStr + ToString + Copy + PartialEq>(&mut self, key: &str, name: &str, width: f32, acc: Acc<T>) -> AnyElement {
        let cur = *acc(self.d);
        let (e, typed) = self.input(key, &cur.to_string(), "", same_num::<T>);
        if let Some(t) = typed {
            if let Ok(n) = t.trim().parse::<T>() {
                *acc(self.d) = n;
            }
        }
        div().w(px(width)).child(Input::new(&e).small().aria_label(name.to_string())).into_any_element()
    }

    /// A labelled number box.
    fn num_row<T: FromStr + ToString + Copy + PartialEq>(&mut self, key: &str, label: &str, width: f32, acc: Acc<T>) -> Div {
        let el = self.num(key, label, width, acc);
        self.row(label.to_string()).child(el)
    }

    /// A checkbox over a flag of the draft; its accessible name is the label.
    fn check(&mut self, id: &str, label: impl Into<SharedString>, acc: Acc<bool>) -> Checkbox {
        let value = *acc(self.d);
        Checkbox::new(SharedString::from(format!("settings-check-{id}"))).label(label.into()).checked(value).on_click(self.cx.listener(move |v, c: &bool, _, cx| {
            let c = *c;
            edit(v, |d| *acc(d) = c);
            cx.notify();
        }))
    }

    /// A row of buttons, one selected.
    fn choice<T: Copy + PartialEq + 'static>(&mut self, id: &'static str, opts: Vec<Opt<T>>, acc: Acc<T>) -> Div {
        let cur = *acc(self.d);
        let mut row = h_flex().gap_1().flex_wrap();
        for (i, o) in opts.into_iter().enumerate() {
            let value = o.value;
            let mut b = Button::new((id, i)).small().outline().label(o.label.clone()).selected(cur == value).on_click(self.cx.listener(move |v, _, _, cx| {
                edit(v, |d| *acc(d) = value);
                cx.notify();
            }));
            if let Some(n) = o.name {
                b = b.accessibility_label(n);
            }
            if let Some(t) = o.tip {
                b = b.tooltip(t);
            }
            row = row.child(b);
        }
        row
    }

    /// A row of buttons over a string setting.
    fn choice_str(&mut self, id: &'static str, opts: Vec<Opt<&'static str>>, acc: Acc<String>) -> Div {
        let cur = acc(self.d).clone();
        let mut row = h_flex().gap_1().flex_wrap();
        for (i, o) in opts.into_iter().enumerate() {
            let value = o.value;
            let mut b = Button::new((id, i)).small().outline().label(o.label.clone()).selected(cur == value).on_click(self.cx.listener(move |v, _, _, cx| {
                edit(v, |d| *acc(d) = value.to_string());
                cx.notify();
            }));
            if let Some(n) = o.name {
                b = b.accessibility_label(n);
            }
            if let Some(t) = o.tip {
                b = b.tooltip(t);
            }
            row = row.child(b);
        }
        row
    }

    /// A row of buttons over a string setting whose choices are not known until run time.
    fn choice_string(&mut self, id: &'static str, opts: Vec<Opt<String>>, acc: Acc<String>) -> Div {
        let cur = acc(self.d).clone();
        let mut row = h_flex().gap_1().flex_wrap();
        for (i, o) in opts.into_iter().enumerate() {
            let value = o.value.clone();
            let mut b = Button::new((id, i)).small().outline().label(o.label.clone()).selected(cur == value).on_click(self.cx.listener(move |v, _, _, cx| {
                let value = value.clone();
                edit(v, |d| *acc(d) = value);
                cx.notify();
            }));
            if let Some(n) = o.name {
                b = b.accessibility_label(n);
            }
            if let Some(t) = o.tip {
                b = b.tooltip(t);
            }
            row = row.child(b);
        }
        row
    }

    /// A drop-down list over a value of the draft.
    fn dropdown<T: Clone + PartialEq + 'static>(&mut self, id: &'static str, name: impl Into<SharedString>, opts: Vec<(T, String)>, acc: Acc<T>) -> AnyElement {
        let cur = acc(self.d).clone();
        let label = opts.iter().find(|(v, _)| *v == cur).map(|(_, l)| l.clone()).unwrap_or_default();
        let weak = self.cx.entity().downgrade();
        Button::new(id).small().outline().accessibility_label(name.into()).child(h_flex().gap_1().child(label).child(crate::kit::icon(crate::kit::ph::CARET_DOWN))).on_click(crate::kit::invoke_opens).dropdown_menu(move |mut menu, _, _| {
            for (value, label) in &opts {
                let (w, value) = (weak.clone(), value.clone());
                menu = menu.item(PopupMenuItem::new(label.clone()).checked(value == cur).on_click(move |_, _, cx| {
                    let value = value.clone();
                    let _ = w.update(cx, |v, cx| {
                        edit(v, |d| *acc(d) = value);
                        cx.notify();
                    });
                }));
            }
            menu
        })
        .into_any_element()
    }

    /// A `(default) / ON / OFF` list for a session option: the name and the list.
    fn tri_state(&mut self, name: &'static str, acc: Acc<Option<bool>>) -> Div {
        let list = self.dropdown(name, name, vec![(None, "(default)".to_string()), (Some(true), "ON".to_string()), (Some(false), "OFF".to_string())], acc);
        h_flex().gap_2().w(px(330.)).child(div().w(px(220.)).font_family(self.theme.mono_font_family.clone()).text_xs().child(name)).child(list)
    }

    /// Ask for files, then hand them to `f` with the draft.
    fn pick_files(&mut self, multiple: bool, f: fn(&mut Settings, Vec<PathBuf>)) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static + use<> {
        let weak = self.cx.entity().downgrade();
        move |_, _, cx: &mut App| {
            let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple, prompt: None });
            let weak = weak.clone();
            cx.spawn(async move |cx| {
                if let Ok(Ok(Some(paths))) = rx.await {
                    let _ = weak.update(cx, |v, cx| {
                        edit(v, |d| f(d, paths));
                        cx.notify();
                    });
                }
            })
            .detach();
        }
    }

    // ---- pages ----

    fn appearance(&mut self) -> AnyElement {
        let theme_row = self.choice("theme", ThemeChoice::ALL.into_iter().map(|t| opt(t, t.label())).collect(), |s| &mut s.appearance.theme);
        let scale = self.num("ui-scale", "UI scale", 80., |s| &mut s.appearance.ui_scale);
        let ed = self.num("editor-font-size", "Editor font size", 70., |s| &mut s.appearance.editor_font_size);
        let grid = self.num("grid-font-size", "Grid font size", 70., |s| &mut s.appearance.grid_font_size);
        v_flex()
            .gap_2()
            .child(section("Appearance", self.cx))
            .child(self.row("Theme").child(theme_row))
            .child(self.row("UI scale").child(scale).child(self.muted("0.75 to 2")))
            .child(self.row("Editor font size").child(ed).child(div().child("Grid font size")).child(grid))
            .child(self.check("spid", "Show the connection's SPID in tab titles", |s| &mut s.appearance.spid_in_tab_title))
            .child(self.check("tab-end", "New tabs open at the end of the strip (otherwise right of the active tab)", |s| &mut s.appearance.new_tab_at_end))
            .child(self.check("results-side", "Results beside the editor in new tabs (each tab's toolbar can switch it)", |s| &mut s.appearance.results_side))
            .child(self.check("preview-tabs", "Preview tabs: a single click in the Files sidebar opens a tab the next click reuses (double-click keeps it)", |s| &mut s.appearance.preview_tabs))
            .child(self.check("welcome", "Show the getting-started pane next to a new empty query tab", |s| &mut s.appearance.show_welcome))
            .into_any_element()
    }

    fn fonts(&mut self) -> AnyElement {
        const PREVIEW: &str = "The quick brown fox jumps over the lazy dog · 田中 タロウ · 北京 · 서울 · القاهرة · 𝓚𝓲𝔂𝓪 ✕";
        const PREVIEW_MONO: &str = "SELECT TOP (10) [Name] FROM dbo.Customers WHERE Id = @id -- 日本語 ✕ → ∑";
        let ui = self.text("ui-font", "settings ui-font", "Ubuntu Light (bundled)", 300., |s| &mut s.fonts.ui_font);
        let mono = self.text("mono-font", "settings mono-font", "Hack (bundled)", 300., |s| &mut s.fonts.mono_font);
        let pick_ui = Button::new("ui-font-file").small().label("A font file on this computer…").on_click(self.pick_files(false, |d, p| {
            if let Some(p) = p.into_iter().next() {
                d.fonts.ui_font = p.to_string_lossy().to_string();
            }
        }));
        let pick_mono = Button::new("mono-font-file").small().label("A font file on this computer…").on_click(self.pick_files(false, |d, p| {
            if let Some(p) = p.into_iter().next() {
                d.fonts.mono_font = p.to_string_lossy().to_string();
            }
        }));
        let dir = font_packs::fonts_dir(&self.wb.paths);
        let reg = font_packs::registry();
        let mono_family = self.theme.mono_font_family.clone();
        font_packs::note_system(PREVIEW);
        font_packs::note_system(PREVIEW_MONO);
        // the chosen fonts by name (an installed pack's id, a file's name, else the bundled font)
        let chosen = |field: &str, default: &str| -> String {
            if field.is_empty() {
                default.to_string()
            } else {
                reg.entries.iter().find(|e| e.id == field).map(|e| e.name.clone()).unwrap_or_else(|| std::path::Path::new(field).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| field.to_string()))
            }
        };
        let ui_name = chosen(&self.d.fonts.ui_font, "Ubuntu Light (bundled)");
        let mono_name = chosen(&self.d.fonts.mono_font, "Hack (bundled)");
        let ui_menu = self.font_menu("ui-font-pick", "ui", "Ubuntu Light (bundled)", &dir, |s| &mut s.fonts.ui_font);
        let mono_menu = self.font_menu("mono-font-pick", "mono", "Hack (bundled)", &dir, |s| &mut s.fonts.mono_font);
        let fonts = &self.wb.state.fonts;
        let fallback: Vec<AnyElement> = reg.entries.iter().filter(|e| e.kind == "fallback").map(|e| self.pack_row(e, &dir, fonts)).collect();
        let alternative: Vec<AnyElement> = reg.entries.iter().filter(|e| e.kind != "fallback").map(|e| self.pack_row(e, &dir, fonts)).collect();
        let fetching = fonts.registry_fetch.is_some();
        let registry_note = fonts.registry_note.clone();
        let sys = font_packs::requested();
        if !fonts.downloads.is_empty() {
            *self.wake = true;
        }
        v_flex()
            .gap_2()
            .child(section("Fonts", self.cx))
            .child(note("Cobalt's bundled fonts (Ubuntu Light for the interface, Hack for the editor and grid) cover Latin, Greek and Cyrillic. Other scripts use the fonts your system has; the packs below cover them on any computer.", self.cx))
            .child(self.row("Interface font").child(ui_menu.child(div().text_sm().child(ui_name))).child(ui).child(pick_ui))
            .child(self.row("Editor and grid font").child(mono_menu.child(div().text_sm().child(mono_name))).child(mono).child(pick_mono))
            .child(self.muted("Empty uses the bundled font; otherwise a font pack id or a font file. Changes apply when you save; the previews below use the fonts in effect now."))
            .child(div().text_base().child(PREVIEW))
            .child(div().font_family(mono_family).child(PREVIEW_MONO))
            .child(section("Font packs for other scripts", self.cx))
            .child(note(format!("From the Noto project (OFL licence), stored in {}. A pack loads at startup and comes before any system font.", dir.display()), self.cx))
            .child(self.check("suggest-fonts", "Suggest a pack when text uses a script no font on this computer draws", |s| &mut s.fonts.suggest_downloads).accessibility_label("settings suggest font downloads"))
            .children(fallback)
            .child(section("Alternative interface and editor fonts", self.cx))
            .children(alternative)
            .child(
                h_flex()
                    .gap_2()
                    .child(Button::new("font-registry-refresh").small().label("Refresh the list from cobaltsql.org").accessibility_label("settings refresh font registry").disabled(fetching).on_click(self.cx.listener(|v, _, _, cx| {
                        v.wb.state.fonts.actions.push(FontAction::Refresh);
                        cx.notify();
                    })))
                    .when_some(registry_note, |d, n| d.child(self.muted(n))),
            )
            .when(!sys.is_empty(), |d| d.child(self.muted(format!("Served by system fonts this session: {}", sys.join(", ")))))
            .into_any_element()
    }

    /// A pick list for the interface or editor font: the bundled font, the installed packs of
    /// `kind` (`ui` / `mono`; packs not downloaded yet are shown disabled).
    fn font_menu(&mut self, id: &'static str, kind: &'static str, default_name: &'static str, dir: &std::path::Path, acc: Acc<String>) -> Div {
        let reg = font_packs::registry();
        let cur = acc(self.d).clone();
        let mut row = h_flex().gap_1().flex_wrap();
        let mut opts: Vec<(String, String, bool)> = vec![(String::new(), default_name.to_string(), true)];
        for e in reg.entries.iter().filter(|e| e.kind == kind) {
            let installed = e.is_installed(dir);
            opts.push((e.id.clone(), if installed { e.name.clone() } else { format!("{} (download it below first)", e.name) }, installed));
        }
        for (i, (value, label, enabled)) in opts.into_iter().enumerate() {
            row = row.child(Button::new((id, i)).xsmall().outline().label(label).selected(cur == value).disabled(!enabled).on_click(self.cx.listener(move |v, _, _, cx| {
                edit(v, |d| *acc(d) = value.clone());
                cx.notify();
            })));
        }
        row
    }

    /// One downloadable pack: name, size, installed mark, description; Download / Remove, or the
    /// download's progress.
    fn pack_row(&self, e: &font_packs::Entry, dir: &std::path::Path, fonts: &cobalt_workbench::state::FontsState) -> AnyElement {
        let installed = e.is_installed(dir);
        let theme = &self.theme;
        let id = e.id.clone();
        let action: AnyElement = if let Some(p) = fonts.downloads.get(&e.id) {
            let p = p.lock();
            let frac = if p.total > 0 { p.done as f32 / p.total as f32 } else { 0.0 };
            v_flex()
                .w(px(140.))
                .gap_1()
                .child(Progress::new(SharedString::from(format!("font-progress-{id}"))).value(frac * 100.))
                .child(div().text_xs().child(format!("{} / {}", font_packs::human_size(p.done), font_packs::human_size(p.total))))
                .into_any_element()
        } else if installed {
            Button::new(SharedString::from(format!("font-remove-{id}")))
                .small()
                .label("Remove")
                .accessibility_label(format!("font pack remove {id}"))
                .on_click(self.cx.listener(move |v, _, _, cx| {
                    v.wb.state.fonts.actions.push(FontAction::Remove(id.clone()));
                    cx.notify();
                }))
                .into_any_element()
        } else {
            Button::new(SharedString::from(format!("font-download-{id}")))
                .small()
                .child(h_flex().gap_1().child(icon(ph::DOWNLOAD_SIMPLE)).child("Download"))
                .accessibility_label(format!("font pack download {id}"))
                .on_click(self.cx.listener(move |v, _, _, cx| {
                    v.wb.state.fonts.actions.push(FontAction::Download(id.clone()));
                    cx.notify();
                }))
                .into_any_element()
        };
        h_flex()
            .gap_2()
            .px_3()
            .py_1p5()
            .rounded(px(6.))
            .bg(theme.sidebar)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(e.name.clone()))
                            .child(div().text_xs().text_color(theme.muted_foreground).child(font_packs::human_size(e.total_size())))
                            .when(installed, |d| d.child(h_flex().gap_1().text_xs().text_color(theme.success).child(icon(ph::CHECK)).child("installed"))),
                    )
                    .child(div().text_xs().text_color(theme.muted_foreground).child(e.description.clone())),
            )
            .child(action)
            .into_any_element()
    }

    fn editor(&mut self) -> AnyElement {
        let tab = self.num("tab-size", "Tab size", 50., |s| &mut s.editor.tab_size);
        let alias = self.dropdown(
            "alias-style",
            "Aliases in suggested joins",
            vec![("initials".to_string(), "Initials (ol)".to_string()), ("first_letter".to_string(), "First letter (o)".to_string()), ("none".to_string(), "None (qualify by table name)".to_string())],
            |s| &mut s.editor.alias_style,
        );
        let indent = self.num("format-indent", "indent", 50., |s| &mut s.editor.format_indent);
        let blanks = self.num("format-blank-lines", "blank lines between statements", 50., |s| &mut s.editor.format_blank_lines);
        let apply = self.d.editor.view_directives_apply;
        let write = apply && self.d.editor.view_directives_write;
        let values = self.d.editor.completion_values;
        v_flex()
            .gap_2()
            .child(section("Editor", self.cx))
            .child(self.row("Tab size").child(tab).child(self.check("insert-spaces", "Insert spaces", |s| &mut s.editor.insert_spaces)).child(self.check("word-wrap", "Word wrap", |s| &mut s.editor.word_wrap)))
            .child(self.check("auto-close", "Auto-close brackets and quotes", |s| &mut s.editor.auto_close_brackets).tooltip("Typing ( [ { ' \" ` inserts the partner with the caret between; typing the closer over it steps past; Backspace in an empty pair removes both. Pairs are not inserted before a word character, nor quotes right after one or inside an open string."))
            .child(self.check("auto-surround", "Wrap the selection when typing a bracket or quote", |s| &mut s.editor.auto_surround).tooltip("With text selected, ( [ { ' \" ` wrap it instead of replacing it — at every cursor — and the selection stays on the wrapped text, so a second bracket wraps again. A closing bracket still replaces the selection."))
            .child(self.check("highlight-statement", "Highlight the current statement", |s| &mut s.editor.highlight_current_statement))
            .child(self.check("intellisense", "IntelliSense", |s| &mut s.editor.completion_enabled))
            .child(self.check("suggest-typing", "Suggest while typing", |s| &mut s.editor.completion_on_type))
            .child(self.check("uppercase-complete", "Uppercase keywords on completion", |s| &mut s.editor.uppercase_keywords_on_complete).tooltip("Off: SQL keywords, functions, and types are suggested and inserted in lower case. Snippets and DAX keep their own case."))
            .child(self.check("joins", "Suggest joins from foreign keys", |s| &mut s.editor.completion_joins).tooltip("After JOIN, offer whole joins (Customers c ON c.Id = o.CustomerId) to tables a foreign key links to the ones already in the query; after ON, offer the condition."))
            .child(self.check("values", "Suggest a column's values", |s| &mut s.editor.completion_values).tooltip("After col =, col IN ( or inside a quote, offer the column's values. Reads up to 100 distinct values from the first 10,000 rows of the table over the metadata connection, once per column."))
            .child(div().pl_4().child(self.check("fk-names", "Show names beside foreign-key values", |s| &mut s.editor.completion_fk_names).disabled(!values).tooltip("For a column with a foreign key, such as customer_id, show the name of the row each value refers to. Type a name to find its id. Looks up at most 100 rows of the other table by key, once per column.")))
            .child(self.row("Aliases in suggested joins").child(alias).child(self.check("alias-insert", "Alias tables picked after FROM / JOIN too", |s| &mut s.editor.alias_on_table_insert)))
            .child(self.check("parameter-strip", "Ask for parameter values before running", |s| &mut s.editor.parameter_strip).tooltip("When the script uses @name (T-SQL, not declared in its batch), :name or ? placeholders, a strip above the editor takes a value for each. On run, T-SQL gets a DECLARE on the batch's first line; other engines get the value in place. Empty means NULL."))
            .child(self.check("directives-apply", "Apply -- cobalt view directives when a script runs", |s| &mut s.editor.view_directives_apply).tooltip("A comment such as -- cobalt chart bar x=Region y=Sales above a statement charts its result; pivot, format and layout lines work the same way."))
            .child(div().pl_4().child(self.check("directives-write", "Write view changes back into the script", |s| &mut s.editor.view_directives_write).disabled(!apply).tooltip("When you change a result's chart, pivot, formats or the layout, the -- cobalt lines above the statement are rewritten (Ctrl+Z undoes it). Never in notebooks, dashboards, DAX or Spark tabs.")))
            .child(div().pl_8().child(self.check("directives-add", "Also in a script that has no -- cobalt lines yet", |s| &mut s.editor.view_directives_add).disabled(!write).tooltip("Your first chart, pivot, format or layout change adds a comment above the statement, so the view comes back when you run the script again. Off: Cobalt changes only scripts that have a -- cobalt line.")))
            .child(self.check("kql-render", "Draw the chart that KQL's render asks for", |s| &mut s.editor.kql_render).tooltip("A Kusto query that ends in render timechart, barchart and so on opens as that chart. Close the chart to see the rows."))
            .child(self.row("Format document:").child(self.check("format-upper", "Uppercase keywords", |s| &mut s.editor.format_uppercase_keywords)).child(div().child("indent")).child(indent).child(div().child("blank lines between statements")).child(blanks))
            .child(self.muted("Your own snippets: edit snippets.toml next to settings.toml (see the template there); it is reloaded automatically. Tab walks the placeholders."))
            .into_any_element()
    }

    fn execution(&mut self) -> AnyElement {
        let cap = self.num_row("row-cap", "Row cap per result set (0 = unlimited)", 120., |s| &mut s.execution.row_cap);
        let timeout = self.num_row("timeout", "Command timeout (seconds, 0 = none)", 90., |s| &mut s.execution.command_timeout_secs);
        let top = self.num_row("top-n", "Select Top N rows", 90., |s| &mut s.execution.select_top_n);
        let mut tri = div().flex().flex_wrap().gap_x_4().gap_y_1();
        for (name, acc) in [
            ("ANSI_NULLS", (|s| &mut s.execution.session.ansi_nulls) as Acc<Option<bool>>),
            ("ANSI_PADDING", |s| &mut s.execution.session.ansi_padding),
            ("ANSI_WARNINGS", |s| &mut s.execution.session.ansi_warnings),
            ("QUOTED_IDENTIFIER", |s| &mut s.execution.session.quoted_identifier),
            ("CONCAT_NULL_YIELDS_NULL", |s| &mut s.execution.session.concat_null_yields_null),
            ("NUMERIC_ROUNDABORT", |s| &mut s.execution.session.numeric_roundabort),
            ("IMPLICIT_TRANSACTIONS", |s| &mut s.execution.session.implicit_transactions),
        ] {
            tri = tri.child(self.tri_state(name, acc));
        }
        // LOCK_TIMEOUT and DEADLOCK_PRIORITY
        let lock_set = self.d.execution.session.lock_timeout_ms.is_some();
        let lock = Checkbox::new("settings-lock-timeout").label("LOCK_TIMEOUT (ms, -1 = wait)").checked(lock_set).on_click(self.cx.listener(|v, c: &bool, _, cx| {
            let c = *c;
            edit(v, |d| {
                let o = &mut d.execution.session.lock_timeout_ms;
                *o = if c { Some(o.unwrap_or(-1)) } else { None };
            });
            cx.notify();
        }));
        let mut lock_row = h_flex().gap_2().child(lock);
        if lock_set {
            let cur = self.d.execution.session.lock_timeout_ms.unwrap_or(-1);
            let (e, typed) = self.input("lock-timeout", &cur.to_string(), "", same_num::<i32>);
            if let Some(n) = typed.and_then(|t| t.trim().parse::<i32>().ok()) {
                self.d.execution.session.lock_timeout_ms = Some(n);
            }
            lock_row = lock_row.child(div().w(px(90.)).child(Input::new(&e).small().aria_label("LOCK_TIMEOUT")));
        }
        let deadlock = self.dropdown(
            "deadlock",
            "DEADLOCK_PRIORITY",
            {
                let mut o = vec![(None, "(default)".to_string()), (Some(-5i8), "LOW".to_string()), (Some(0), "NORMAL".to_string()), (Some(5), "HIGH".to_string())];
                if let Some(n) = self.d.execution.session.deadlock_priority.filter(|n| ![-5, 0, 5].contains(n)) {
                    o.push((Some(n), n.to_string()));
                }
                o
            },
            |s| &mut s.execution.session.deadlock_priority,
        );
        lock_row = lock_row.child(div().w(px(12.))).child(div().child("DEADLOCK_PRIORITY")).child(deadlock);

        // query shortcuts
        let n = self.d.execution.query_shortcuts.len();
        let mut shortcuts = v_flex().gap_1();
        for i in 0..n {
            let q = self.d.execution.query_shortcuts[i].clone();
            let (ke, kt) = self.input(&format!("qs-keys-{i}"), &q.keys, "Alt+F1", |a, b| a == b);
            let (se, stx) = self.input(&format!("qs-sql-{i}"), &q.sql, "EXEC sp_help N'{sel}'", |a, b| a == b);
            if let Some(t) = kt {
                self.d.execution.query_shortcuts[i].keys = t;
            }
            if let Some(t) = stx {
                self.d.execution.query_shortcuts[i].sql = t;
            }
            let keys = &self.d.execution.query_shortcuts[i].keys;
            let ok = keys.trim().is_empty() || crate::keymap::to_gpui(keys).is_some();
            shortcuts = shortcuts.child(
                h_flex()
                    .gap_2()
                    .child(div().w(px(110.)).rounded_md().when(!ok, |d| d.border_1().border_color(self.theme.danger)).child(Input::new(&ke).small().aria_label(format!("query shortcut {} keys", i + 1))))
                    .child(div().w(px(380.)).child(Input::new(&se).small().font_family(self.theme.mono_font_family.clone()).aria_label(format!("query shortcut {} sql", i + 1))))
                    .child(Button::new(("qs-remove", i)).xsmall().ghost().label("×").accessibility_label(format!("remove query shortcut {}", i + 1)).on_click(self.cx.listener(move |v, _, _, cx| {
                        edit(v, |d| {
                            if i < d.execution.query_shortcuts.len() {
                                d.execution.query_shortcuts.remove(i);
                            }
                        });
                        cx.notify();
                    }))),
            );
        }
        let qs_buttons = h_flex()
            .gap_2()
            .child(Button::new("qs-add").xsmall().label("Add shortcut").on_click(self.cx.listener(|v, _, _, cx| {
                edit(v, |d| d.execution.query_shortcuts.push(QueryShortcut::default()));
                cx.notify();
            })))
            .child(Button::new("qs-defaults").xsmall().label("Restore defaults").on_click(self.cx.listener(|v, _, _, cx| {
                edit(v, |d| d.execution.query_shortcuts = QueryShortcut::defaults());
                cx.notify();
            })));
        v_flex()
            .gap_2()
            .child(section("Execution", self.cx))
            .child(cap)
            .child(self.check("tsql-sugar", "Local queries: rewrite T-SQL habits ([brackets], TOP n, ISNULL, GETDATE(), LEN) for the local engine, noted in Messages", |s| &mut s.local.tsql_sugar).accessibility_label("settings local tsql sugar"))
            .child(timeout)
            .child(top)
            .child(self.muted("Session options for new tabs ((default) = leave the server's setting)"))
            .child(tri)
            .child(lock_row)
            .child(section("Query shortcuts", self.cx))
            .child(self.muted("A key combination runs the SQL in the current tab; {sel} is the selected text or the word at the caret (quotes doubled)."))
            .child(shortcuts)
            .child(qs_buttons)
            .into_any_element()
    }

    fn results(&mut self) -> AnyElement {
        let layout = self.choice("layout", vec![opt(ResultLayout::Stacked, "Stacked"), opt(ResultLayout::Tabs, "Tabs")], |s| &mut s.results.layout);
        let null_text = self.text("null-text", "NULL text", "", 90., |s| &mut s.results.null_text);
        let max_w = self.num("max-col-width", "Max column width", 80., |s| &mut s.results.max_column_width);
        let dt = self.text("datetime-format", "Date/time format", "", 190., |s| &mut s.results.datetime_format);
        let copy_null = self.text("copy-null", "Copy NULL as", "", 90., |s| &mut s.results.copy_null_as);
        let delim = self.text("csv-delimiter", "CSV delimiter", "", 50., |s| &mut s.export.csv_delimiter);
        let pq = self.dropdown("pq-comp", "Parquet compression", ["zstd", "snappy", "lz4", "none"].into_iter().map(|c| (c.to_string(), c.to_string())).collect(), |s| &mut s.export.parquet_compression);
        v_flex()
            .gap_2()
            .child(section("Results", self.cx))
            .child(self.row("Layout").child(layout))
            .child(self.row("NULL text").child(null_text).child(self.check("bit-number", "bit as 1/0", |s| &mut s.results.bit_as_number)).child(self.check("row-numbers", "Row numbers", |s| &mut s.results.show_row_numbers)))
            .child(self.row("Max column width").child(max_w).child(div().child("Date/time format")).child(dt))
            .child(self.row("Copy NULL as").child(copy_null))
            .child(section("Export defaults", self.cx))
            .child(self.row("CSV delimiter").child(delim).child(self.check("csv-headers", "Headers", |s| &mut s.export.csv_include_headers)).child(self.check("csv-bom", "UTF-8 BOM", |s| &mut s.export.csv_bom)).child(self.check("csv-quote", "Quote all", |s| &mut s.export.csv_quote_all)))
            .child(h_flex().gap_3().child(self.check("json-pretty", "Pretty JSON", |s| &mut s.export.json_pretty)).child(self.check("excel-freeze", "Excel: freeze header", |s| &mut s.export.excel_freeze_header)).child(self.check("excel-filter", "Excel: autofilter", |s| &mut s.export.excel_autofilter)))
            .child(self.row("Parquet compression").child(pq).child(self.check("open-after", "Open file after save", |s| &mut s.export.open_after_save).tooltip("Opens an exported file with the program for its type, and a Delta table's folder. When a run writes several files, the first one opens. Files saved to a lakehouse don't open.")))
            .into_any_element()
    }

    fn connections(&mut self) -> AnyElement {
        let client = self.text("entra-client", "Entra client ID", "00000000-0000-0000-0000-000000000000", 320., |s| &mut s.connections.entra_client_id);
        let tenant = self.text_opt("entra-tenant", "Default tenant", "organizations, common, or a tenant ID/domain", 320., |s| &mut s.connections.entra_default_tenant);
        let transports: Vec<Opt<&'static str>> = cobalt_core::SemanticSettings::TRANSPORTS.into_iter().map(|(k, label, hint)| opt(k, label).tip(hint).name(format!("semantic transport {k}"))).collect();
        let transport = self.choice_str("semantic-transport", transports, |s| &mut s.semantic.transport);
        let keep = self.num("retention", "Keep for (days)", 80., |s| &mut s.history.retention_days);
        let max = self.num("max-entries", "Max entries", 100., |s| &mut s.history.max_entries);
        v_flex()
            .gap_2()
            .child(section("Connections", self.cx))
            .child(self.muted("Microsoft Entra ID sign-in uses a public-client app registration. Cobalt's default is used when this is empty; set your own if your tenant requires it."))
            .child(self.row("Entra client ID").child(client))
            .child(self.row("Default tenant").child(tenant))
            .child(self.check("reconnect", "Reconnect automatically when a run finds the session closed", |s| &mut s.connections.reconnect_on_run).tooltip("Off: the run stops and tells you, because temporary tables, SET options, and open transactions went with the session. Run again to open a new one. Dashboards always reconnect."))
            .child(section("Semantic models", self.cx))
            .child(self.muted("How DAX query tabs, Explore, the model explorer and dashboard tiles reach a Power BI / Fabric semantic model. Azure Analysis Services and HTTP endpoints always use XMLA."))
            .child(self.row("Transport").child(transport))
            .child(section("History", self.cx))
            .child(self.check("history", "Record query history", |s| &mut s.history.capture))
            .child(self.row("Keep for (days)").child(keep).child(div().child("Max entries")).child(max))
            .into_any_element()
    }

    fn notebooks(&mut self) -> AnyElement {
        let libraries = self.libraries();
        let lang = self.choice_str("nb-language", vec![opt("sql", "SQL"), opt("pyspark", "PySpark")], |s| &mut s.notebooks.default_language);
        let saved = self.num("nb-rows", "Rows saved per result set in the .ipynb", 90., |s| &mut s.notebooks.max_output_rows);
        let grid = self.num("nb-grid", "Grid height (rows)", 60., |s| &mut s.notebooks.grid_rows);
        let df = self.num("spark-rows", "Rows a Spark DataFrame brings back", 90., |s| &mut s.notebooks.spark_row_limit);
        let start = self.choice_str(
            "early-start",
            vec![
                opt("notebook_open", "when a Spark notebook opens").tip("A new or opened notebook on the Local Spark kernel brings the session up in the background, so its first cell does not wait (20–60 s). Costs the driver's memory while you read."),
                opt("app_start", "when Cobalt starts").tip("A plain session starts a minute after launch; a lakehouse notebook rebinds it on first use."),
                opt("first_cell", "only when a cell runs").tip("Nothing starts until you run something."),
            ],
            |s| &mut s.spark.early_start,
        );
        let end = self.choice_str(
            "lifecycle",
            vec![
                opt("idle", "after idle minutes").tip("Stops when no cell has run and no preload has been active for the given time; the next cell starts a fresh session."),
                opt("keep", "only when I stop it").tip("The session runs until Stop, Restart or Cobalt exits."),
                opt("last_notebook", "when the last Spark notebook closes").tip("Closing the last notebook on the Local Spark kernel stops the session."),
            ],
            |s| &mut s.spark.lifecycle,
        );
        let idle = (self.d.spark.lifecycle == "idle").then(|| self.num("idle-minutes", "idle minutes", 70., |s| &mut s.spark.idle_minutes));
        let files = self.choice_str(
            "files-mode",
            vec![
                opt("lazy", "stream from OneLake, fetch on first open").tip("Spark reads and writes Files/ straight from OneLake (nothing is copied; writes need write-through). Python's /lakehouse/default/Files fetches a single file the first time it is opened and lists folders from OneLake. Native readers that bypass Python's open (DuckDB, Arrow files) need the folder pulled first: sync_files(paths=[...])."),
                opt("mirror", "mirror folders locally").tip("The worker's full mirror: folders you pull with sync_files live under the runtime's state folder and Spark's Files/ points there. Use when you need whole folders on disk."),
            ],
            |s| &mut s.spark.files_mode,
        );
        let spark = self.spark_runtime();
        v_flex()
            .gap_2()
            .child(section("Libraries", self.cx))
            .child(libraries)
            .child(section("Notebooks", self.cx))
            .child(self.row("New notebooks start as").child(lang))
            .child(self.row("Rows saved per result set in the .ipynb").child(saved).child(div().child("Grid height (rows)")).child(grid))
            .child(self.row("Rows a Spark DataFrame brings back").child(df).child(self.muted("(bare expressions and %%sql cells; display(df) shows 1,000 like Fabric unless given limit=)")))
            .child(self.muted("Saved rows travel inside the notebook as Arrow (plus HTML/Markdown previews for other tools), so grids come back when the notebook is reopened."))
            .child(section("Session lifecycle", self.cx))
            .child(self.muted("One local Spark session serves every notebook; each notebook runs in its own context (variables, temp views and default lakehouse of its own; tables and clones shared). These settings decide when the session starts and ends on its own."))
            .child(self.row("Start the session").child(start))
            .child(self.row("End the session").child(end).when_some(idle, |d, el| d.child(el).child(div().child("min"))))
            .child(self.row("Lakehouse Files").child(files).child(self.muted("(applies to the next session)")))
            .child(self.muted("Per lakehouse (lakehouse button on a notebook): what to preload when a session attaches it and whether to keep its clones between sessions."))
            .child(section("Spark runtime", self.cx))
            .child(spark)
            .into_any_element()
    }

    /// Settings › Notebooks & Spark › Libraries: Python packages and Java libraries for the runtime.
    fn libraries(&mut self) -> AnyElement {
        let theme = self.theme.clone();
        let (py_status, jar_status) = self.wb.state.runtime.library_status(self.d, &self.wb.paths);
        let busy = self.wb.state.runtime.job.is_some();
        let mut col = v_flex().gap_1().child(self.muted("Python packages are installed with uv into every installed engine environment (Local Spark and LakeSail) and are importable in Spark sessions (restart a running session). Jar files and Maven coordinates are handed to each Spark session as it starts: jars join spark.jars, Maven packages are resolved by Ivy with their dependencies (the first start with a new package waits on the download)."));
        // ---- Python ----
        col = col.child(div().mt_1().font_weight(FontWeight::SEMIBOLD).child("Python packages"));
        for (i, spec) in self.d.spark.python_packages.clone().into_iter().enumerate() {
            let installed = py_status.iter().find(|(s, _)| *s == spec).and_then(|(_, v)| v.clone());
            let (glyph, color) = if installed.is_some() { (crate::kit::ph::CHECK_CIRCLE, theme.success) } else { (crate::kit::ph::CIRCLE_DASHED, theme.muted_foreground) };
            col = col.child(
                h_flex()
                    .gap_2()
                    .child(crate::kit::icon(glyph).text_color(color))
                    .child(div().font_family(theme.mono_font_family.clone()).text_xs().child(spec.clone()))
                    .child(self.muted(match installed {
                        Some(v) => format!("installed {v}"),
                        None => "not installed".to_string(),
                    }))
                    .child(Button::new(("py-remove", i)).xsmall().ghost().label("×").accessibility_label(format!("remove {spec}")).tooltip("Remove from the list (does not uninstall)").on_click(self.cx.listener(move |v, _, _, cx| {
                        edit(v, |d| {
                            if i < d.spark.python_packages.len() {
                                d.spark.python_packages.remove(i);
                            }
                        });
                        cx.notify();
                    }))),
            );
        }
        let (py_input, _) = self.input("lib-py", "", "package, package==1.2, or a path to a .whl", |_, _| true);
        let add_py = |v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>| take_input(v, "lib-py", window, cx).map(|t| edit(v, |d| d.spark.python_packages.push(t)));
        col = col.child(
            h_flex()
                .id("lib-py-row")
                .gap_2()
                .capture_action(self.cx.listener(move |v, _: &Enter, window, cx| {
                    cx.stop_propagation();
                    add_py(v, window, cx);
                    cx.notify();
                }))
                .child(div().w(px(380.)).child(Input::new(&py_input).small().aria_label("python package")))
                .child(Button::new("lib-py-add").xsmall().label("Add").on_click(self.cx.listener(move |v, _, window, cx| {
                    add_py(v, window, cx);
                    cx.notify();
                })))
                .child(Button::new("lib-py-wheel").xsmall().label("Add wheel…").on_click(self.pick_files(false, |d, p| {
                    d.spark.python_packages.extend(p.into_iter().map(|p| p.to_string_lossy().to_string()));
                }))),
        );
        // ---- Java ----
        col = col.child(div().mt_2().font_weight(FontWeight::SEMIBOLD).child("Java libraries"));
        for (i, j) in self.d.spark.jars.clone().into_iter().enumerate() {
            let ok = jar_status.iter().find(|(s, _)| *s == j).map(|(_, ok)| *ok).unwrap_or(false);
            col = col.child(
                h_flex()
                    .gap_2()
                    .child(crate::kit::icon(if ok { crate::kit::ph::CHECK_CIRCLE } else { crate::kit::ph::WARNING }).text_color(if ok { theme.success } else { theme.warning }))
                    .child(div().font_family(theme.mono_font_family.clone()).text_xs().child(j.clone()))
                    .when(!ok, |d| d.child(div().text_xs().text_color(theme.warning).child("file not found")))
                    .child(Button::new(("jar-remove", i)).xsmall().ghost().label("×").accessibility_label(format!("remove {j}")).on_click(self.cx.listener(move |v, _, _, cx| {
                        edit(v, |d| {
                            if i < d.spark.jars.len() {
                                d.spark.jars.remove(i);
                            }
                        });
                        cx.notify();
                    }))),
            );
        }
        for (i, m) in self.d.spark.maven.clone().into_iter().enumerate() {
            let valid = cobalt_runtime::libraries::MavenCoord::parse(&m).is_some();
            let (glyph, color, what) = if valid { (crate::kit::ph::CHECK_CIRCLE, theme.success, "resolved at session start") } else { (crate::kit::ph::WARNING, theme.danger, "not group:artifact:version") };
            col = col.child(
                h_flex()
                    .gap_2()
                    .child(crate::kit::icon(glyph).text_color(color))
                    .child(h_flex().gap_1().font_family(theme.mono_font_family.clone()).text_xs().child(crate::kit::icon(crate::kit::ph::PACKAGE)).child(m.clone()))
                    .child(self.muted(what))
                    .child(Button::new(("mvn-remove", i)).xsmall().ghost().label("×").accessibility_label(format!("remove {m}")).on_click(self.cx.listener(move |v, _, _, cx| {
                        edit(v, |d| {
                            if i < d.spark.maven.len() {
                                d.spark.maven.remove(i);
                            }
                        });
                        cx.notify();
                    }))),
            );
        }
        let (mvn_input, _) = self.input("lib-mvn", "", "Maven coordinate: group:artifact:version", |_, _| true);
        let add_mvn = |v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>| take_input(v, "lib-mvn", window, cx).map(|t| edit(v, |d| d.spark.maven.push(t)));
        col = col.child(
            h_flex()
                .id("lib-mvn-row")
                .gap_2()
                .capture_action(self.cx.listener(move |v, _: &Enter, window, cx| {
                    cx.stop_propagation();
                    add_mvn(v, window, cx);
                    cx.notify();
                }))
                .child(div().w(px(380.)).child(Input::new(&mvn_input).small().aria_label("maven coordinate")))
                .child(Button::new("lib-mvn-add").xsmall().label("Add").on_click(self.cx.listener(move |v, _, window, cx| {
                    add_mvn(v, window, cx);
                    cx.notify();
                })))
                .child(Button::new("lib-jar-add").xsmall().label("Add jar…").on_click(self.pick_files(true, |d, p| {
                    d.spark.jars.extend(p.into_iter().map(|p| p.to_string_lossy().to_string()));
                }))),
        );
        let any = !self.d.spark.python_packages.is_empty();
        let mut install = h_flex().gap_2().mt_1().child(
            Button::new("install-libraries")
                .small()
                .label("Install Python packages")
                .accessibility_label("install libraries")
                .tooltip("Saves these settings and installs the Python packages into the environment (jars and Maven packages need no install step)")
                .disabled(busy || !any)
                .on_click(self.cx.listener(|v, _, _, cx| runtime_action(v, RuntimeAction::InstallLibraries, cx))),
        );
        if let Some(job) = self.wb.state.runtime.job.as_ref().filter(|j| j.kind == runtime::JobKind::Libraries) {
            install = install.child(Spinner::new().small()).child(self.muted(job.step.as_ref().map(|(_, l)| l.clone()).unwrap_or_else(|| "Working…".into())));
        }
        col.child(install).into_any_element()
    }

    /// Settings › Spark runtime: engine, profile and JDK choices, component status, install /
    /// smoke test / remove, and the live log of the running job.
    fn spark_runtime(&mut self) -> AnyElement {
        let theme = self.theme.clone();
        let manifest = cobalt_runtime::Manifest::embedded();
        let sail = cobalt_runtime::Engine::parse(&self.d.spark.engine).is_sail();
        let sail_version = manifest.sail.version.clone();
        let mut col = v_flex().gap_2().child(self.muted("Cobalt provisions a local Spark into its own folder; nothing is downloaded until you ask. Two engines: Local Spark (a JVM Spark matching a Fabric runtime: uv, Python, pyspark + delta-spark via local-spark-mcp, a non-Oracle JDK) and LakeSail (experimental: Sail, a Rust Spark Connect server — Python only, no Java). PySpark and Spark SQL cells and Spark SQL query tabs run on the chosen engine; switching restarts the session."));
        // the engine: the component readout follows the engine being looked at, not the saved one
        let mut engines = h_flex().gap_1();
        for (i, (key, label, tip)) in [
            ("pyspark", "Local Spark (JVM)".to_string(), "local-spark-mcp on a Fabric runtime profile: sandbox clones, shadows, lazy Files, notebookutils. About 600 MB with the JDK."),
            ("sail", format!("LakeSail {sail_version} (experimental)"), "Sail: Spark SQL and the DataFrame API on OneLake without a JVM; read-only or write-through (no sandbox), no RDDs; notebookutils and lakehouse Files for Python work as on Local Spark. About 250 MB, starts in seconds."),
        ]
        .into_iter()
        .enumerate()
        {
            let selected = (key == "sail") == sail;
            engines = engines.child(Button::new(("engine", i)).small().outline().label(label).accessibility_label(format!("engine {key}")).tooltip(tip).selected(selected).on_click(self.cx.listener(move |v, _, _, cx| {
                edit(v, |d| d.spark.engine = key.to_string());
                runtime_status_for_draft(v);
                cx.notify();
            })));
        }
        col = col.child(self.row("Engine").child(engines));
        if sail {
            col = col.child(self.muted(manifest.sail.describe()));
            let mut opts = vec![opt("none".to_string(), "None").name("sail profile none").tip("Only what LakeSail itself needs (pysail, the PySpark Connect client, IPython, pandas, pyarrow) plus your Libraries.")];
            for (name, roster) in &manifest.engine_rosters(cobalt_runtime::Engine::Sail) {
                opts.push(opt(name.clone(), format!("{name} ({} packages)", roster.packages.len())).name(format!("sail profile {name}")).tip(format!("{}\nSource: {}\nInstalled by \"Install\" / \"Reinstall / update LakeSail\"; packages without a wheel for this machine are skipped and listed.", roster.note, roster.source)));
            }
            let rosters = self.choice_string("sail-profile", opts, |s| &mut s.spark.sail_profile);
            col = col.child(self.row("Fabric packages").child(rosters).child(self.muted("Java, Spark and Delta are Sail's own; this only adds the runtime's Python packages.")));
        } else {
            let profiles: Vec<(String, String)> = manifest.profiles.keys().map(|n| (n.clone(), n.clone())).collect();
            let profile = self.dropdown("spark-profile", "Runtime profile", profiles, |s| &mut s.spark.profile);
            let describe = manifest.profile(&self.d.spark.profile).map(|p| p.describe()).unwrap_or_default();
            col = col.child(self.row("Runtime profile").child(profile).child(self.muted(describe)));
            if let Some(roster) = manifest.engine_roster(cobalt_runtime::Engine::PySpark, &self.d.spark.profile) {
                let label = format!("{} ({} packages at Fabric Runtime {}'s versions)", roster.profile, roster.packages.len(), roster.fabric_runtime);
                let tip = format!("{}\nSource: {}\nInstalled by \"Install\" / \"Reinstall / update\" and by \"Install Python packages\"; packages without a wheel for this machine are skipped and listed. A few hundred MB.", roster.note, roster.source);
                col = col.child(self.row("Fabric packages").child(self.check("profile-packages", label, |s| &mut s.spark.profile_packages).accessibility_label("profile packages").tooltip(tip)).child(self.muted("pandas, scikit-learn, plotly, the azure-* clients… so notebooks written for Fabric import what they expect.")));
            }
            let jdks = cobalt_runtime::JdkVendor::ALL
                .into_iter()
                .map(|v| {
                    let key = match v {
                        cobalt_runtime::JdkVendor::Microsoft => "microsoft",
                        cobalt_runtime::JdkVendor::Temurin => "temurin",
                    };
                    (key.to_string(), v.label().to_string())
                })
                .collect();
            let jdk = self.dropdown("spark-jdk", "JDK", jdks, |s| &mut s.spark.jdk_vendor);
            let mem = self.text("driver-memory", "Driver memory", "", 60., |s| &mut s.spark.driver_memory);
            col = col.child(self.row("JDK").child(jdk).child(div().child("Driver memory")).child(mem));
            // "Use what I have": pick an existing JDK
            let candidates: Vec<(Option<String>, String)> = self.wb.state.runtime.status.as_ref().map(|st| st.jdk_candidates.iter().filter(|c| c.source != "managed").map(|c| (Some(c.home.to_string_lossy().to_string()), c.label())).collect()).unwrap_or_default();
            if !candidates.is_empty() {
                let mut opts = vec![(None, "Let Cobalt install one".to_string())];
                opts.extend(candidates);
                let java = self.dropdown("spark-java-home", "Java on this machine", opts, |s| &mut s.spark.java_home);
                col = col.child(self.row("Java on this machine").child(java));
            }
        }
        let folder = self.text_opt("runtime-dir", "Folder", "default: the app's local data folder", 380., |s| &mut s.spark.runtime_dir);
        col = col.child(self.row("Folder").child(folder).child(Button::new("runtime-open-folder").xsmall().label("Open").on_click(self.cx.listener(|v, _, _, cx| runtime_action(v, RuntimeAction::OpenFolder, cx)))));

        // status
        let rt = &self.wb.state.runtime;
        let busy = rt.job.is_some();
        match &rt.status {
            None => {
                let pending = rt.status_pending;
                col = col.child(h_flex().gap_2().child(div().text_color(theme.muted_foreground).child(if pending { "Checking what is installed…" } else { "Status unknown" })).when(!pending, |d| {
                    d.child(Button::new("runtime-check").xsmall().label("Check").on_click(self.cx.listener(|v, _, _, cx| runtime_action(v, RuntimeAction::Refresh, cx))))
                }));
            }
            Some(st) => {
                let st_sail = st.engine.is_sail();
                let cs = |c: &cobalt_runtime::ComponentState| (c.is_ready(), c.detail().to_string(), matches!(c, cobalt_runtime::ComponentState::Managed { .. }));
                let comp = |name: &str, (ready, text, managed): (bool, String, bool)| {
                    let what = if !ready { "missing" } else if managed { "installed by Cobalt" } else { "found on this machine" };
                    h_flex()
                        .gap_2()
                        .child(crate::kit::icon(if ready { crate::kit::ph::CHECK_CIRCLE } else { crate::kit::ph::CIRCLE_DASHED }).text_color(if ready { theme.success } else { theme.muted_foreground }))
                        .child(div().w(px(70.)).font_weight(FontWeight::SEMIBOLD).child(name.to_string()))
                        .child(div().text_xs().child(text))
                        .child(div().text_xs().text_color(theme.muted_foreground).child(what))
                };
                col = col.child(comp("uv", cs(&st.uv))).child(comp("Python", cs(&st.python))).child(comp(if st_sail { "LakeSail" } else { "Spark" }, cs(&st.env)));
                if !st_sail {
                    col = col.child(comp("Java", cs(&st.jdk)));
                }
                let ready = st.is_ready();
                let msg = if ready && st.warm && st_sail {
                    format!("Ready — Sail {} verified (PySpark Connect client {})", st.package_version.clone().unwrap_or_default(), st.spark_version.clone().unwrap_or_default())
                } else if ready && st.warm {
                    format!("Ready — Spark {} verified", st.spark_version.clone().unwrap_or_default())
                } else if ready {
                    "Installed; run the smoke test to verify".to_string()
                } else {
                    "Not installed".to_string()
                };
                let mut line = h_flex().gap_2().child(div().font_weight(FontWeight::SEMIBOLD).text_color(if ready { theme.success } else { theme.muted_foreground }).child(msg)).child(self.muted(format!("· {} on disk", cobalt_runtime::fmt_bytes(st.disk_bytes))));
                let stale = st_sail != sail || (!sail && (st.profile != self.d.spark.profile || st.roster.is_some() != self.d.spark.profile_packages)) || (sail && st.roster.as_ref().map(|r| r.profile.clone()).unwrap_or_else(|| "none".into()) != self.d.spark.sail_profile);
                if stale {
                    line = line.child(div().text_xs().text_color(theme.warning).child(format!("(status is for {}; save to re-check)", if st_sail { "LakeSail".to_string() } else { st.profile.clone() })));
                }
                col = col.child(line);
                if let Some(e) = &st.last_error {
                    col = col.child(div().text_xs().text_color(theme.danger).child(format!("Last run failed: {e}")));
                }
                if let Some(r) = &st.roster {
                    let ok = r.complete();
                    let text = if ok {
                        format!("Fabric packages ({}): all {} at Fabric's version", r.profile, r.total)
                    } else if r.missing.is_empty() {
                        format!("Fabric packages ({}): {} of {} at Fabric's version", r.profile, r.installed, r.total)
                    } else {
                        format!("Fabric packages ({}): {} of {} at Fabric's version, {} missing — install to add the rest", r.profile, r.installed, r.total, r.missing.len())
                    };
                    col = col.child(div().text_xs().text_color(if ok { theme.success } else { theme.warning }).child(text));
                    for (what, list) in [("platform fallback", &r.variants), ("other version", &r.mismatched), ("not installable here", &r.failed)] {
                        if !list.is_empty() {
                            col = col.child(self.muted(format!("  {what}: {}", list.join(", "))));
                        }
                    }
                } else if (st_sail && self.d.spark.sail_profile != "none") || (!st_sail && self.d.spark.profile_packages) {
                    col = col.child(div().text_xs().text_color(theme.warning).child(format!("Fabric packages ({}): not installed yet — Install adds them", if sail { self.d.spark.sail_profile.clone() } else { self.d.spark.profile.clone() })));
                }
                if let Some(h) = &st.health {
                    let text = if h.ok { format!("Healthcheck OK{}", h.protocol_version.map(|v| format!(" · worker protocol v{v}")).unwrap_or_default()) } else { format!("Healthcheck: {} problem{}", h.problems.len(), if h.problems.len() == 1 { "" } else { "s" }) };
                    col = col.child(div().text_xs().text_color(if h.ok { theme.success } else { theme.danger }).child(text));
                    for p in &h.problems {
                        col = col.child(div().text_xs().text_color(theme.danger).child(format!("  {p}")));
                    }
                    for w in &h.warnings {
                        col = col.child(div().text_xs().text_color(theme.warning).child(format!("  {w}")));
                    }
                }
            }
        }

        // the actions: what the install will do, present components are kept
        let ready = rt.status.as_ref().map(|s| s.is_ready()).unwrap_or(false);
        let st_sail = rt.status.as_ref().map(|s| s.engine.is_sail()).unwrap_or(sail);
        let (label, plan) = match rt.status.as_ref() {
            Some(st) => {
                let kept = |ready: bool| if ready { "kept" } else { "downloaded" };
                let mut lines = vec![format!("uv: {}", kept(st.uv.is_ready())), format!("Python: {}", if st.python.is_ready() { "kept" } else { "installed by uv" })];
                if sail || st_sail {
                    lines.push(format!("LakeSail: pysail {sail_version} {}", if st.env.is_ready() { "reinstalled over itself (fast, cached)" } else { "installed (about 250 MB)" }));
                    lines.push("then one Sail session to verify the wheel (a few seconds)".into());
                    (if ready && st_sail { "Reinstall / update LakeSail" } else { "Install LakeSail for me" }, lines.join("\n"))
                } else {
                    lines.push(format!("Spark package: local-spark-mcp {}", if st.env.is_ready() { "reinstalled over itself (fast, cached)" } else { "+ pyspark/delta-spark installed" }));
                    lines.push(format!("JDK: {}", kept(st.jdk.is_ready())));
                    lines.push("then one Spark start to cache its jars (~20 s)".into());
                    (if ready { "Reinstall / update" } else { "Install for me" }, lines.join("\n"))
                }
            }
            None if sail => ("Install LakeSail for me", "Downloads what is missing (uv, Python, pysail + pyspark-client), then starts Sail once to verify it.".to_string()),
            None => ("Install for me", "Downloads what is missing (uv, Python, pyspark/delta-spark, a JDK), then starts Spark once so its jars are cached.".to_string()),
        };
        let buttons = h_flex()
            .gap_2()
            .flex_wrap()
            .child(Button::new("runtime-install").small().label(label).accessibility_label("install spark runtime").tooltip(format!("What this will do:\n{plan}\nHash-checked and resumable; nothing present is downloaded again.")).disabled(busy).on_click(self.cx.listener(|v, _, _, cx| runtime_action(v, RuntimeAction::Install, cx))))
            .child(Button::new("runtime-smoke").small().label("Run smoke test").accessibility_label("spark smoke test").tooltip(if sail { "Starts a Sail session in the worker and runs SELECT 1" } else { "Starts a Spark session in the worker and runs SELECT 1" }).disabled(busy || !ready).on_click(self.cx.listener(|v, _, _, cx| runtime_action(v, RuntimeAction::SmokeTest, cx))))
            .child(Button::new("runtime-cancel").small().label("Cancel").disabled(!busy).on_click(self.cx.listener(|v, _, _, cx| runtime_action(v, RuntimeAction::Cancel, cx))))
            .child(Button::new("runtime-recheck").small().label("Re-check").disabled(busy).on_click(self.cx.listener(|v, _, _, cx| runtime_action(v, RuntimeAction::Refresh, cx))))
            .child(Button::new("runtime-remove").small().danger().label(if sail { "Remove LakeSail" } else { "Remove runtime" }).tooltip(if sail { "Deletes the LakeSail environment (the JVM runtime, uv and Python stay)" } else { "Deletes everything Cobalt installed in the runtime folder (tools found on the machine are untouched)" }).disabled(busy).on_click(self.cx.listener(|v, _, _, cx| runtime_action(v, RuntimeAction::Remove, cx))))
            .child(Button::new("runtime-log-file").xsmall().label("Log file").on_click(self.cx.listener(|v, _, _, cx| runtime_action(v, RuntimeAction::OpenLog, cx))));
        col = col.child(buttons);
        if let Some(st) = rt.status.as_ref().filter(|s| !s.engine.is_sail()) {
            let mb = st.mirror_bytes as f64 / 1_048_576.0;
            let size = if st.mirror_bytes == 0 { "empty".to_string() } else if mb < 1024.0 { format!("{mb:.0} MB") } else { format!("{:.1} GB", mb / 1024.0) };
            let has = st.mirror_bytes > 0;
            col = col.child(h_flex().gap_2().child(self.muted(format!("Lakehouse Files mirror: {size}"))).when(has, |d| {
                d.child(Button::new("runtime-clear-mirror").xsmall().label("Clear").tooltip("Deletes the lazily fetched files and pulled folders of every lakehouse (local writes not yet pushed go with them); they are fetched again on first use. Stop the Spark session first.").disabled(busy).on_click(self.cx.listener(|v, _, _, cx| runtime_action(v, RuntimeAction::ClearMirror, cx))))
            }));
        }
        if let Some(job) = &rt.job {
            let (label, frac) = match (&job.step, &job.bytes) {
                (Some((_, l)), Some((done, Some(total)))) if *total > 0 => (format!("{l} — {} / {}", cobalt_runtime::fmt_bytes(*done), cobalt_runtime::fmt_bytes(*total)), Some(*done as f32 / *total as f32)),
                (Some((_, l)), Some((done, None))) => (format!("{l} — {}", cobalt_runtime::fmt_bytes(*done)), None),
                (Some((_, l)), None) => (l.clone(), None),
                _ => ("Starting…".to_string(), None),
            };
            col = col
                .child(div().text_xs().child(label.clone()))
                .child(Progress::new("runtime-progress").accessibility_label(label).value(frac.map(|f| f * 100.).unwrap_or(0.)).loading(frac.is_none()))
                .child(self.muted(format!("{}s elapsed", job.started.elapsed().as_secs())));
            *self.wake = true;
        }
        if let Some(r) = &rt.last_result {
            col = col.child(match r {
                Ok(m) => div().text_xs().text_color(theme.success).child(m.clone()),
                Err(e) => div().text_xs().text_color(theme.danger).child(e.clone()),
            });
        }
        if let Some(s) = &rt.last_smoke {
            col = col.child(self.muted(s.clone()));
        }
        let has_log = rt.job.as_ref().map(|j| !j.log.is_empty()).unwrap_or(false);
        let log_open = rt.log_open;
        if has_log || log_open {
            col = col.child(Checkbox::new("runtime-show-log").label("Show log").checked(log_open).on_click(self.cx.listener(|v, c: &bool, _, cx| {
                v.wb.state.runtime.log_open = *c;
                cx.notify();
            })));
            if let (true, Some(job)) = (log_open, rt.job.as_ref()) {
                let lines: Vec<String> = job.log.iter().rev().take(400).cloned().collect::<Vec<_>>().into_iter().rev().collect();
                col = col.child(v_flex().id("spark-log").max_h(px(180.)).overflow_y_scroll().p_2().rounded_md().bg(theme.muted).font_family(theme.mono_font_family.clone()).text_xs().children(lines));
            }
        }
        col.into_any_element()
    }

    fn keyboard(&mut self) -> AnyElement {
        let mut grid = v_flex().gap_0p5();
        for (i, c) in COMMANDS.iter().enumerate() {
            let default_text = c.default_key.unwrap_or("").to_string();
            let cur = self.d.keybindings.get(c.id).cloned().unwrap_or_else(|| default_text.clone());
            let (e, typed) = self.input(&format!("kb-{}", c.id), &cur, "unbound", |a, b| a == b);
            if let Some(t) = typed {
                if t == default_text {
                    self.d.keybindings.remove(c.id);
                } else {
                    self.d.keybindings.insert(c.id.to_string(), t);
                }
            }
            let text = self.d.keybindings.get(c.id).cloned().unwrap_or(default_text);
            let valid = text.trim().is_empty() || crate::keymap::to_gpui(&text).is_some();
            let overridden = self.d.keybindings.contains_key(c.id);
            let id = c.id;
            grid = grid.child(
                h_flex()
                    .gap_2()
                    .py_0p5()
                    .px_1()
                    .when(i % 2 == 1, |d| d.bg(self.theme.table_even))
                    .child(div().w(px(300.)).child(c.label))
                    .child(div().w(px(170.)).rounded_md().when(!valid, |d| d.border_1().border_color(self.theme.danger)).child(Input::new(&e).small().aria_label(format!("shortcut {}", c.label))))
                    .child(Button::new(("kb-reset", i)).xsmall().label("Reset").accessibility_label(format!("reset {}", c.label)).disabled(!overridden).on_click(self.cx.listener(move |v, _, _, cx| {
                        edit(v, |d| {
                            d.keybindings.remove(id);
                        });
                        cx.notify();
                    }))),
            );
        }
        v_flex()
            .gap_2()
            .child(section("Keyboard shortcuts", self.cx))
            .child(self.muted("Type a combination such as Ctrl+Shift+R, F6 or Alt+Enter; clear the box to unbind; Reset returns the default."))
            .child(grid)
            .into_any_element()
    }

    fn agents(&mut self) -> AnyElement {
        let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_else(|_| "cobalt".into());
        let command = format!("claude mcp add --transport stdio cobalt -- \"{exe}\" mcp");
        let allowed: Vec<String> = self.wb.state.library.profiles.iter().filter(|p| p.options.agents && cobalt_workbench::agents::can_allow(p.engine)).map(|p| p.display_name()).collect();
        let allowed = if allowed.is_empty() { "No connection allows agents yet.".to_string() } else { format!("Allowed: {}", allowed.join(", ")) };
        let problem = self.wb.agents.problem();
        let copy = command.clone();
        let rows = self.num_row("agent-rows", "Rows per query", 80., |s| &mut s.agents.rows);
        let max_rows = self.num_row("agent-max-rows", "Most rows an agent can ask for", 80., |s| &mut s.agents.max_rows);
        let chars = self.num_row("agent-chars", "Characters per answer", 90., |s| &mut s.agents.max_chars);
        let cell = self.num_row("agent-cell", "Characters per value", 80., |s| &mut s.agents.max_cell_chars);
        let secs = self.num_row("agent-secs", "Seconds per query", 80., |s| &mut s.agents.timeout_secs);
        v_flex()
            .gap_2()
            .child(section("Coding agents", self.cx))
            .child(self.muted("A coding agent such as Claude Code can look at the tables of the connections you allow, and run queries that only read. It never sees a password, and works only while Cobalt is open."))
            .child(self.check("agents", "Let coding agents use Cobalt", |s| &mut s.agents.enabled))
            .when_some(problem, |d, p| d.child(self.muted(p)))
            .child(self.muted("Then allow each connection: edit it, and turn on Let coding agents query this connection. What a query returns goes to the agent, and from there to the company that runs its model."))
            .child(self.muted(allowed))
            .child(section("Connect an agent", self.cx))
            .child(self.muted("For Claude Code, run this once in a terminal. Other agents need the same program with the argument mcp, over stdio."))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().id("agent-command").role(Role::Label).aria_label(command.clone()).test_support().flex_1().min_w_0().px_2().py_1().rounded_md().bg(self.theme.muted).font_family(self.theme.mono_font_family.clone()).text_xs().child(command))
                    .child(Button::new("agent-copy").small().outline().label("Copy").accessibility_label("Copy the agent command").on_click(self.cx.listener(move |v, _, _, _| v.wb.host.copy_text(copy.clone())))),
            )
            .child(section("Limits", self.cx))
            .child(rows)
            .child(max_rows)
            .child(chars)
            .child(cell)
            .child(secs)
            .child(section("Proposed scripts", self.cx))
            .child(self.muted("An agent can propose a script that changes data. It opens in a tab, and runs only if you run it. The agent learns the rows affected or the error."))
            .child(self.check("agent-proposal-rows", "Return a proposal's rows", |s| &mut s.agents.proposal_rows).tooltip("Also give the agent the rows and messages that the script returned, up to the limits above."))
            .child(self.muted("Cobalt checks that a query only reads, and runs it where the database refuses or undoes a change. That doesn't replace permissions: for a production server, allow a connection whose login can only read."))
            .into_any_element()
    }

    fn advanced(&mut self) -> AnyElement {
        let skipped = self.d.updates.skipped_version.clone();
        let mb_cur = self.d.advanced.memory_budget_bytes / (1024 * 1024);
        let (mb_input, typed) = self.input("memory-budget", &mb_cur.to_string(), "", same_num::<u64>);
        if let Some(mb) = typed.and_then(|t| t.trim().parse::<u64>().ok()) {
            self.d.advanced.memory_budget_bytes = mb * 1024 * 1024;
        }
        let log_level = self.dropdown("log-level", "Log level", crate::logs::LEVELS.into_iter().map(|c| (c.to_string(), c.to_string())).collect(), |s| &mut s.advanced.log_level);
        let paths = &self.wb.paths;
        let info = format!(
            "Settings: {}\nData: {}\nLog: {}{}\nSpill: {}\nSpark runtime: {}",
            paths.settings_file().display(),
            paths.db_file().display(),
            crate::logs::file(&paths.log_dir).display(),
            if crate::logs::from_env() { " (COBALT_LOG is set, so it decides the level)" } else { "" },
            paths.spill_dir().display(),
            runtime::dirs(&self.wb.settings, paths).root.display()
        );
        v_flex()
            .gap_2()
            .child(section("Features", self.cx))
            .child(self.muted("These work on their own and depend on things outside Cobalt (a plan format, a catalog query). If one gets in your way, turn it off."))
            .child(self.check("plan-findings", "Plan findings", |s| &mut s.features.plan_findings).tooltip("The verdict and the ranked findings above the plan graph. Off: the plan shows without them."))
            .child(self.check("plan-minimap", "Plan minimap", |s| &mut s.features.plan_minimap).tooltip("The overview in the corner of a plan that doesn't fit."))
            .child(self.check("plan-flame", "Plan flame chart", |s| &mut s.features.plan_flame_chart).tooltip("The plan viewer's chart of where the time went, operator by operator."))
            .child(self.check("pop-out", "Pop-out windows", |s| &mut s.features.pop_out_windows).tooltip("Pop out on the results, a plan, the cell viewer, and a dashboard: the view moves to a window of its own, and comes back when you close it."))
            .child(self.check("result-graph", "Graph view for results", |s| &mut s.features.result_graph).tooltip("The Graph button above a result: rows with a from and a to column, drawn as nodes and edges."))
            .child(self.check("result-map", "Map view for results", |s| &mut s.features.result_map).tooltip("The Map button above a result with a latitude and a longitude column, or a column of shapes. The outlines are in the app: a map asks the network for nothing."))
            .child(self.check("ssh-tunnels", "SSH tunnels", |s| &mut s.features.ssh_tunnels).tooltip("The SSH section in the connection dialog, for SQL Server and PostgreSQL. Connections that already use a tunnel keep it."))
            .child(self.check("azure-discovery", "Azure SQL browsing and firewall rules", |s| &mut s.features.azure_discovery).tooltip("Browse Azure in the connection dialog, and the offer to add a firewall rule when an Azure SQL server refuses this computer's address."))
            .child(self.check("dacpac", "Dacpacs", |s| &mut s.features.dacpac).tooltip("Extract dacpac and Publish dacpac in the menu of a SQL Server, Azure SQL, or Fabric SQL database."))
            .child(self.check("bacpac", "Bacpac files", |s| &mut s.features.bacpac).tooltip("Open a .bacpac as a read-only connection. Queries read the rows from the file, and nothing is imported."))
            .child(self.check("bacpac-transfer", "Bacpac export and import", |s| &mut s.features.bacpac_transfer).tooltip("Export bacpac in the menu of a SQL Server, Azure SQL, or Fabric SQL database, and Import bacpac in the menu of its server."))
            .child(self.check("kusto", "Kusto connections", |s| &mut s.features.kusto).tooltip("Azure Data Explorer and Fabric Eventhouses in the connection dialog's list of engines. Connections you have keep working."))
            .child(self.check("duckdb-servers", "DuckDB server connections", |s| &mut s.features.duckdb_servers).tooltip("DuckDB servers in the connection dialog's list of engines, over DuckDB's Quack protocol, which is new and can change. Connections you have keep working."))
            .child(self.check("query-store", "Query Store insights", |s| &mut s.features.query_store).tooltip("Top queries and Regressed queries in the menu of a SQL Server 2016+, Azure SQL, or Fabric SQL database. They only read."))
            .child(self.check("feedback", "Send feedback", |s| &mut s.features.feedback).tooltip("Help › Send Feedback: a picture of the window to mark up and redact, and a note. Cobalt sends nothing."))
            .child(self.check("fabric-studio", "Fabric Studio reports", |s| &mut s.features.fabric_studio).tooltip("Inventory, Lineage, Capacity usage, SQL endpoint drift and Query Insights in the Fabric panel's menus. They only read; turn them off if a Fabric API change breaks one."))
            .child(self.check("engine-plans", "PostgreSQL and DuckDB plans as graphs", |s| &mut s.features.engine_plan_graphs).tooltip("Est. plan and Actual plan run EXPLAIN (FORMAT JSON) and show a graph. Off: plain EXPLAIN text in the results and on the Messages tab."))
            .child(self.check("catalog-fks", "Load foreign keys with the catalog", |s| &mut s.features.catalog_foreign_keys).tooltip("One more query when a database's catalog loads; join suggestions need it. Off: no join suggestions."))
            .child(section("Updates", self.cx))
            .child(self.check("update-check", "Check for updates at start-up (one anonymous request to GitHub)", |s| &mut s.updates.check_on_startup))
            .when_some(skipped, |d, v| {
                d.child(h_flex().gap_2().child(div().child(format!("Skipping version {v}"))).child(Button::new("stop-skipping").xsmall().label("Stop skipping").on_click(self.cx.listener(|v, _, _, cx| {
                    edit(v, |d| d.updates.skipped_version = None);
                    cx.notify();
                }))))
            })
            .child(section("Advanced", self.cx))
            .child(self.row("Result memory budget (MB)").child(div().w(px(100.)).child(Input::new(&mb_input).small().aria_label("Result memory budget (MB)"))))
            .child(self.row("Log level").child(log_level))
            .child(self.muted(info))
            .into_any_element()
    }
}

/// Does the text in a number box stand for `cur`? Text that is not a number yet (a cleared box,
/// a half-typed value) is left alone rather than overwritten while the user types.
fn same_num<T: FromStr + PartialEq>(typed: &str, cur: &str) -> bool {
    match typed.trim().parse::<T>() {
        Ok(n) => cur.parse::<T>().ok() == Some(n),
        Err(_) => true,
    }
}

/// Empty an unbound input (`lib-py`, `lib-mvn`) and return its trimmed text, if any.
fn take_input(v: &mut CobaltView, key: &str, window: &mut Window, cx: &mut Context<CobaltView>) -> Option<String> {
    let f = v.overlays_ui.settings.fields.get_mut(key)?;
    let text = f.input.read(cx).value().trim().to_string();
    if text.is_empty() {
        return None;
    }
    f.synced.clear();
    f.input.update(cx, |i, cx| i.set_value("", window, cx));
    Some(text)
}

