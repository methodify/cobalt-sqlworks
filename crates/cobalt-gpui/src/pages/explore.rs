//! The Explore tab: a pivot-table-style builder on a semantic model (or a table). Fields on the
//! left (the model's tables with their columns and measures), the wells (Rows, Columns, Values,
//! Filters) and the generated query on the right, the results (the matrix or the flat grid)
//! below. Ported from `cobalt-app/src/ui/explore.rs`; the behaviour is `cobalt_workbench::exploreq`.

use super::{grid_for, icon_tip, item, take_grid_cmds, GridKey, Weak};
use crate::app::CobaltView;
use crate::kit::{icon, ph};
use cobalt_core::chart::Agg;
use cobalt_core::explore::{DateUnit, ExploreSpec, FieldRef, FilterOp, SortBy, SortSpec};
use cobalt_core::tabular::{ModelCatalog, TabularDataType};
use cobalt_core::TabId;
use cobalt_results::pivot::PivotTable;
use cobalt_workbench::exploreq::{self as xops, DragField, Well};
use cobalt_workbench::ops;
use cobalt_workbench::state::{AppState, ConnState, Loadable, ResultsTab, RunViewState, ToastKind};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputState},
    menu::{DropdownMenu as _, PopupMenu},
    table::{Column, DataTable, TableDelegate, TableState},
    v_flex, ActiveTheme as _, Disableable as _, Sizable as _,
};
use gpui_kit::component::menu::ContextMenuExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;
use std::sync::Arc;

const FIELDS_W: f32 = 240.0;
const AGGS: [(Agg, &str); 6] = [(Agg::Sum, "Sum"), (Agg::Count, "Count"), (Agg::CountDistinct, "Count distinct"), (Agg::Avg, "Average"), (Agg::Min, "Min"), (Agg::Max, "Max")];

/// Per-tab widget state: the text boxes and the matrix.
pub(crate) struct ExUi {
    title: Entity<InputState>,
    title_synced: String,
    filter: Entity<InputState>,
    top: Entity<InputState>,
    top_synced: Option<u64>,
    matrix: Entity<TableState<Matrix>>,
    // the filter editor's boxes, filled for the filter they were opened on
    f_search: Entity<InputState>,
    f_a: Entity<InputState>,
    f_b: Entity<InputState>,
    f_last: Entity<InputState>,
    f_for: Option<(String, String, Option<usize>, std::mem::Discriminant<FilterOp>)>,
}

impl ExUi {
    fn new(spec: &ExploreSpec, window: &mut Window, cx: &mut Context<CobaltView>) -> Self {
        let title = spec.title.clone();
        let top = spec.top_n;
        fn input(window: &mut Window, cx: &mut Context<CobaltView>, ph: &str, val: String) -> Entity<InputState> {
            let ph = ph.to_string();
            cx.new(|cx| InputState::new(window, cx).placeholder(ph).default_value(val))
        }
        Self {
            title: input(window, cx, "Explore title", title.clone()),
            title_synced: title,
            filter: input(window, cx, "Find a field", String::new()),
            top: input(window, cx, "all", top.map(|n| n.to_string()).unwrap_or_default()),
            top_synced: top,
            matrix: cx.new(|cx| TableState::new(Matrix::default(), window, cx).cell_selectable(true)),
            f_search: input(window, cx, "Find a value", String::new()),
            f_a: input(window, cx, "", String::new()),
            f_b: input(window, cx, "", String::new()),
            f_last: input(window, cx, "", String::new()),
            f_for: None,
        }
    }
}

/// The matrix of an Explore with fields in Columns: row keys down, (column key × value) across.
#[derive(Default)]
pub(crate) struct Matrix {
    pt: Option<Arc<PivotTable>>,
}

impl Matrix {
    fn text(&self, row: usize, col: usize) -> SharedString {
        let Some(pt) = &self.pt else { return SharedString::default() };
        let nkeys = pt.row_key_names.len();
        let Some(key) = pt.row_keys.get(row) else { return SharedString::default() };
        if col < nkeys {
            return key.labels.get(col).map(|l| SharedString::from(l.to_string())).unwrap_or_default();
        }
        let nvals = pt.spec.values.len().max(1);
        let m = col - nkeys;
        pt.cell(row, m / nvals, m % nvals).map(|c| SharedString::from(c.text.to_string())).unwrap_or_default()
    }
}

impl TableDelegate for Matrix {
    fn columns_count(&self, _: &App) -> usize {
        self.pt.as_ref().map(|p| p.row_key_names.len() + p.column_count()).unwrap_or(0)
    }
    fn rows_count(&self, _: &App) -> usize {
        self.pt.as_ref().map(|p| p.row_keys.len()).unwrap_or(0)
    }
    fn column(&self, col: usize, _: &App) -> Column {
        let Some(pt) = &self.pt else { return Column::new("c", "") };
        let nkeys = pt.row_key_names.len();
        let (name, right) = if col < nkeys {
            (pt.row_key_names[col].clone(), false)
        } else {
            let nvals = pt.spec.values.len().max(1);
            let m = col - nkeys;
            (pt.column_name(m / nvals, m % nvals), true)
        };
        let c = Column::new(SharedString::from(format!("m{col}")), SharedString::from(name)).width(px(if right { 130. } else { 170. }));
        if right { c.text_right() } else { c.fixed_left() }
    }
    fn render_td(&mut self, row: usize, col: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        let subtotal = self.pt.as_ref().and_then(|p| p.row_keys.get(row)).map(|k| k.is_subtotal()).unwrap_or(false);
        div().when(subtotal, |d| d.font_weight(FontWeight::SEMIBOLD)).child(self.text(row, col))
    }
    fn cell_label(&self, row: usize, col: usize, _: &App) -> Option<SharedString> {
        Some(self.text(row, col))
    }
    fn cell_text(&self, row: usize, col: usize, _: &App) -> String {
        self.text(row, col).to_string()
    }
}

/// What a drag shows under the pointer.
struct DragLabel(SharedString);

impl Render for DragLabel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div().px_2().py_0p5().rounded_lg().bg(theme.popover).border_1().border_color(theme.primary).text_sm().child(self.0.clone())
    }
}

fn drag_label(d: &DragField, _: Point<Pixels>, _: &mut Window, cx: &mut App) -> Entity<DragLabel> {
    let text = SharedString::from(d.field.label());
    cx.new(|_| DragLabel(text))
}

fn with_ex(v: &mut CobaltView, idx: usize, f: impl FnOnce(&mut cobalt_workbench::state::ExploreState)) {
    if let Some(ex) = v.wb.state.tabs.get_mut(idx).and_then(|t| t.explore.as_deref_mut()) {
        f(ex);
    }
}

/// Text boxes into the state and back; the filter editor's values; the grid's requests.
fn sync(v: &mut CobaltView, idx: usize, window: &mut Window, cx: &mut Context<CobaltView>) {
    let tab = v.wb.state.tabs[idx].id;
    let mut top_change: Option<Option<u64>> = None;
    let mut load_distinct: Option<(String, String)> = None;
    {
        let CobaltView { wb, pages_ui, .. } = &mut *v;
        let t = &mut wb.state.tabs[idx];
        let Some(ex) = t.explore.as_deref_mut() else { return };
        let ui = pages_ui.explore.entry(tab).or_insert_with(|| ExUi::new(&ex.spec, window, cx));
        // title
        let typed = ui.title.read(cx).value().to_string();
        if typed != ui.title_synced {
            ui.title_synced = typed.clone();
            ex.spec.title = typed;
        } else if ex.spec.title != ui.title_synced {
            ui.title_synced = ex.spec.title.clone();
            let s = ex.spec.title.clone();
            ui.title.update(cx, |e, cx| e.set_value(s, window, cx));
        }
        // field filter
        let f = ui.filter.read(cx).value().to_string();
        if f != ex.field_filter {
            ex.field_filter = f;
        }
        // top N ("all" or empty = every row)
        let typed = ui.top.read(cx).value().trim().to_string();
        let parsed = if typed.is_empty() || typed.eq_ignore_ascii_case("all") { Some(None) } else { typed.parse::<u64>().ok().map(|n| if n == 0 { None } else { Some(n) }) };
        if let Some(n) = parsed {
            if n != ui.top_synced {
                ui.top_synced = n;
                if n != ex.spec.top_n {
                    top_change = Some(n);
                }
            } else if ex.spec.top_n != ui.top_synced {
                ui.top_synced = ex.spec.top_n;
                let s = ex.spec.top_n.map(|n| n.to_string()).unwrap_or_default();
                ui.top.update(cx, |e, cx| e.set_value(s, window, cx));
            }
        }
        // the filter editor: its boxes are filled when it opens (or its operator changes), then read
        if let Some(ed) = ex.filter_editor.as_mut() {
            let key = (ed.table.clone(), ed.column.clone(), ed.index, std::mem::discriminant(&ed.op));
            if ui.f_for.as_ref() != Some(&key) {
                ui.f_for = Some(key);
                let (s, a, b, l) = (ed.search.clone(), ed.text_a.clone(), ed.text_b.clone(), ed.last_n.to_string());
                ui.f_search.update(cx, |e, cx| e.set_value(s, window, cx));
                ui.f_a.update(cx, |e, cx| e.set_value(a, window, cx));
                ui.f_b.update(cx, |e, cx| e.set_value(b, window, cx));
                ui.f_last.update(cx, |e, cx| e.set_value(l, window, cx));
            }
            ed.search = ui.f_search.read(cx).value().to_string();
            let a = ui.f_a.read(cx).value().to_string();
            let b = ui.f_b.read(cx).value().to_string();
            let a_changed = a != ed.text_a;
            let b_changed = b != ed.text_b;
            ed.text_a = a;
            ed.text_b = b;
            if let Ok(n) = ui.f_last.read(cx).value().trim().parse::<u32>() {
                ed.last_n = n.clamp(1, 3650);
            }
            match &mut ed.op {
                FilterOp::Between { lo, hi } => {
                    if a_changed {
                        *lo = Some(ed.text_a.trim().to_string()).filter(|s| !s.is_empty());
                    }
                    if b_changed {
                        *hi = Some(ed.text_b.trim().to_string()).filter(|s| !s.is_empty());
                    }
                }
                FilterOp::Contains { text } | FilterOp::StartsWith { text } => *text = ed.text_a.clone(),
                FilterOp::RelativeDate { last, .. } => *last = ed.last_n,
                FilterOp::In { .. } | FilterOp::NotIn { .. } if !ex.distinct.contains_key(&(ed.table.clone(), ed.column.clone())) => {
                    load_distinct = Some((ed.table.clone(), ed.column.clone()));
                }
                _ => {}
            }
        } else {
            ui.f_for = None;
        }
    }
    if let Some(n) = top_change {
        v.op(|s, c| xops::set_top_n(s, c, idx, n), cx);
    }
    if let Some((t, c)) = load_distinct {
        let (_, toasts) = v.wb.with_cx(|s, cx| xops::load_distinct(s, cx, idx, &t, &c));
        v.add_toasts(toasts);
    }
    // the flat grid's requests (sort, copy, save, totals) as results actions
    if let Some(set) = data_set(&v.wb.state, idx) {
        if let Some((cmds, sel)) = take_grid_cmds(&v.pages_ui, &GridKey { tab, owner: "explore".into(), set }, cx) {
            crate::grid::apply(v, idx, set, cmds, sel, cx);
        }
    }
}

/// The result set the Explore shows (the first that is not a plan).
fn data_set(state: &AppState, idx: usize) -> Option<usize> {
    state.tabs.get(idx)?.run.as_ref()?.result_sets.iter().position(|s| !s.is_plan)
}

pub(crate) fn render(v: &mut CobaltView, idx: usize, window: &mut Window, cx: &mut Context<CobaltView>) -> AnyElement {
    sync(v, idx, window, cx);
    let theme = cx.theme().clone();
    let w: Weak = cx.entity().downgrade();
    let tab = v.wb.state.tabs[idx].id;
    let toolbar = toolbar(v, idx, cx);
    let cat: Option<Arc<ModelCatalog>> = v.wb.state.tabs[idx].model_catalog.clone();
    let fields = fields_pane(v, idx, cat.as_deref(), &w, cx);
    let wells = wells_pane(v, idx, cx);
    let results_visible = v.wb.state.tabs[idx].run.is_some();
    let frac = v.wb.state.tabs[idx].results_fraction.clamp(0.1, 0.92);
    let top = h_flex().w_full().min_h(px(120.)).items_start().child(fields).child(wells);
    let top = if results_visible { top.h(relative(1.0 - frac)) } else { top.flex_1() };
    let mut page = v_flex().id("explore").size_full().flex_1().min_h_0().relative().child(toolbar).child(top);
    if results_visible {
        page = page.child(div().h(px(4.)).w_full().bg(theme.border)).child(results(v, idx, tab, window, cx));
    }
    if let Some(f) = filter_window(v, idx, cat.as_deref(), &w, cx) {
        page = page.child(f);
    }
    page.into_any_element()
}

fn toolbar(v: &mut CobaltView, idx: usize, cx: &mut Context<CobaltView>) -> AnyElement {
    let theme = cx.theme().clone();
    let tab_id = v.wb.state.tabs[idx].id;
    let st = &v.wb.state;
    let tab = &st.tabs[idx];
    let running = tab.is_running();
    let ex = tab.explore.as_deref().unwrap();
    let local_table = ex.spec.source.as_ref().and_then(|s| s.local_table()).map(str::to_string);
    let sql_table = ex.spec.source.as_ref().and_then(|s| s.sql_table()).map(|(_, db, s, t)| (db.to_string(), format!("{s}.{t}")));
    let is_local = local_table.is_some() || sql_table.is_some();
    let is_sql = sql_table.is_some();
    let model = tab.tabular.as_ref().map(|tt| tt.target.model().to_string()).or_else(|| local_table.clone()).or_else(|| sql_table.as_ref().map(|(_, t)| t.clone())).unwrap_or_default();
    let host = tab
        .tabular
        .as_ref()
        .map(|tt| tt.target.host_label())
        .or_else(|| sql_table.as_ref().map(|(db, _)| format!("{} · {db}", tab.profile.as_ref().and_then(|p| p.name.clone()).unwrap_or_else(|| tab.profile.as_ref().map(|p| p.server.clone()).unwrap_or_default()))))
        .unwrap_or_else(|| "a local table".into());
    let sql_state = if is_sql { Some(match &tab.conn { ConnState::Connected { .. } => "reading the columns", ConnState::Connecting => "connecting", _ => "not connected" }) } else { None };
    let local_cols = if is_local { tab.model_catalog.as_ref().and_then(|c| c.tables.first()).map(|t| t.columns.len()) } else { None };
    let cat_state = tab.tabular.as_ref().and_then(|tt| st.model_catalogs.get(&tt.model_key()));
    let status: Option<(String, Hsla, Option<String>, bool)> = match cat_state {
        Some(Loadable::Loaded(c)) => Some((format!("{} tables · {} measures", c.tables.len(), c.measure_count()), theme.muted_foreground, None, false)),
        Some(Loadable::Loading) => Some(("loading the model…".into(), theme.muted_foreground, None, false)),
        Some(Loadable::Failed(e)) => Some(("model not loaded".into(), theme.warning, Some(e.clone()), true)),
        None if local_cols.is_some() => Some((format!("{} · {} columns", if is_sql { "table" } else { "local table" }, local_cols.unwrap_or(0)), theme.muted_foreground, None, false)),
        None if is_sql => Some((format!("{}…", sql_state.unwrap_or_default()), theme.muted_foreground, Some("Connecting and reading the table's columns".into()), false)),
        _ => None,
    };
    let empty = ex.spec.is_empty();
    let dirty = ex.dirty && !empty;
    let auto = ex.auto_run;
    let subtotals = ex.spec.subtotals;
    let has_cols = !ex.spec.columns.is_empty();
    let matrix = ex.matrix;
    let show_dax = ex.show_dax;
    let has_dax = ex.dax.is_some();
    let ui = v.pages_ui.explore.get(&tab_id).unwrap();
    let (title, top) = (ui.title.clone(), ui.top.clone());
    let model_tip = if is_sql { format!("Table {model} on {host}\nThe builder writes T-SQL and runs it on this connection") } else if is_local { format!("Local table {model}") } else { format!("Semantic model {model} in {host}\nClick to explore another model") };
    let sep = || div().w(px(1.)).h(px(18.)).bg(theme.border);
    let toggle = |b: Button, on: bool| if on { b.primary() } else { b.ghost() };

    let mut left = h_flex().gap_1().items_center().flex_wrap();
    left = left
        .child(div().w(px(200.)).child(Input::new(&title).small().aria_label("explore title")))
        .child(
            Button::new("ex-model")
                .xsmall()
                .ghost()
                .accessibility_label("explore model")
                .tooltip(model_tip)
                .child(h_flex().gap_1().child(div().text_color(theme.primary).child(icon(if is_local { ph::TABLE } else { ph::CUBE }))).child(div().font_weight(FontWeight::SEMIBOLD).child(model)))
                .on_click(cx.listener(move |v, _, _, cx| choose_model(v, idx, cx))),
        );
    if let Some((text, color, tip, retry)) = status {
        let mut s = div().id("ex-status").text_xs().text_color(color).child(text);
        if let Some(tip) = tip {
            s = s.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx));
        }
        left = left.child(s);
        if retry {
            left = left.child(Button::new("ex-retry").xsmall().ghost().label("Retry").on_click(cx.listener(move |v, _, _, cx| refresh(v, idx, cx))));
        }
    }
    left = left.child(sep());
    left = if running {
        left.child(Button::new("ex-stop").xsmall().ghost().accessibility_label("Stop").tooltip("Stop the query").child(h_flex().gap_1().child(icon(ph::STOP)).child("Stop")).on_click(cx.listener(move |v, _, _, cx| v.op(|s, c| ops::cancel(s, c, idx), cx))))
    } else {
        left.child(
            Button::new("ex-run")
                .xsmall()
                .ghost()
                .accessibility_label("explore run")
                .tooltip("Run the query for the current wells (F5)")
                .disabled(empty)
                .child(h_flex().gap_1().child(icon(ph::PLAY)).child(if dirty { "Run" } else { "Refresh" }))
                .on_click(cx.listener(move |v, _, _, cx| v.op(|s, c| xops::run(s, c, idx), cx))),
        )
    };
    left = left
        .child(Checkbox::new("ex-auto").label("Auto").accessibility_label("explore auto run").tooltip("Run again whenever a well changes").checked(auto).on_click(cx.listener(move |v, on: &bool, _, cx| {
            let on = *on;
            with_ex(v, idx, |ex| ex.auto_run = on);
            cx.notify();
        })))
        .child(sep())
        .child(div().text_xs().text_color(theme.muted_foreground).child("Top"))
        .child(div().w(px(70.)).child(Input::new(&top).small().aria_label("explore top n")))
        .child(Checkbox::new("ex-subtotals").label("Subtotals").accessibility_label("explore subtotals").tooltip("Subtotal rows per grouping field (ROLLUPADDISSUBTOTAL)").checked(subtotals).on_click(cx.listener(move |v, on: &bool, _, cx| {
            let on = *on;
            v.op(|s, c| xops::set_subtotals(s, c, idx, on), cx);
        })));
    if has_cols {
        left = left
            .child(toggle(Button::new("ex-matrix").xsmall().label("Matrix").accessibility_label("explore matrix").tooltip("Column fields across the top (a local pivot of the result)"), matrix).on_click(cx.listener(move |v, _, _, cx| {
                with_ex(v, idx, |ex| ex.matrix = true);
                cx.notify();
            })))
            .child(toggle(Button::new("ex-flat").xsmall().label("Flat").accessibility_label("explore flat"), !matrix).on_click(cx.listener(move |v, _, _, cx| {
                with_ex(v, idx, |ex| ex.matrix = false);
                cx.notify();
            })));
    }
    left = left
        .child(sep())
        .child(toggle(Button::new("ex-show-dax").xsmall().accessibility_label("explore show dax").tooltip("Show the generated query").child(h_flex().gap_1().child(icon(ph::CODE)).child(if is_local { "SQL" } else { "DAX" })), show_dax).on_click(cx.listener(move |v, _, _, cx| {
            with_ex(v, idx, |ex| ex.show_dax = !ex.show_dax);
            cx.notify();
        })))
        .child(
            Button::new("ex-open-query")
                .xsmall()
                .ghost()
                .accessibility_label("Open in query tab")
                .tooltip(if is_sql { "The generated T-SQL in a query tab on this connection, to edit and run" } else if is_local { "The generated SQL in a Local query tab, to edit and run" } else { "The generated DAX in a DAX query tab, to edit and run" })
                .disabled(!has_dax)
                .child(h_flex().gap_1().child(icon(ph::ARROW_SQUARE_OUT)).child("Open in query tab"))
                .on_click(cx.listener(move |v, _, window, cx| {
                    v.op(|s, c| xops::open_in_query_tab(s, c, idx), cx);
                    v.sync_tabs(window, cx);
                })),
        );
    let right = h_flex()
        .gap_0p5()
        .child(icon_tip("ex-save", ph::FLOPPY_DISK, "Save (.cobalt-explore.json)", !empty).on_click(cx.listener(move |v, _, _, cx| {
            v.op(|s, c| {
                xops::save(s, c, idx, false);
            }, cx);
        })))
        .child(icon_tip("ex-pin", ph::PUSH_PIN, "Pin to dashboard", !empty).on_click(cx.listener(move |v, _, _, cx| v.op(|s, c| cobalt_workbench::dashboard::open_pin_dialog(s, c, idx, 0), cx))));
    h_flex()
        .id("explore-toolbar")
        .px_2()
        .py_1()
        .gap_2()
        .justify_between()
        .items_center()
        .bg(theme.sidebar)
        .border_b_1()
        .border_color(theme.border)
        .child(left)
        .child(right)
        .into_any_element()
}

/// Reload the model (or the local and SQL tables' columns).
fn refresh(v: &mut CobaltView, idx: usize, cx: &mut Context<CobaltView>) {
    let target = v.wb.state.tabs[idx].tabular.as_ref().map(|tt| tt.target.clone());
    v.op(
        |s, c| match &target {
            Some(t) => cobalt_workbench::tabularq::load_catalog(s, c, t, true),
            None => cobalt_workbench::localq::refresh_all_catalogs(s, c),
        },
        cx,
    );
}

/// The model button: another model for a semantic-model Explore; a hint for a table's.
fn choose_model(v: &mut CobaltView, idx: usize, cx: &mut Context<CobaltView>) {
    let t = &v.wb.state.tabs[idx];
    if t.tabular.is_some() {
        v.op(|s, c| cobalt_workbench::tabularq::open_chooser(s, c, Some(idx), true), cx);
    } else if t.explore.as_ref().and_then(|e| e.spec.source.as_ref()).and_then(|s| s.sql_table()).is_some() {
        v.add_toasts(vec![(ToastKind::Info, "This Explore is over a table on a connection; right-click another table in the Servers tree › Explore.".into())]);
        cx.notify();
    } else {
        v.add_toasts(vec![(ToastKind::Info, "This Explore is over a local table; pick another one in the Local sidebar (right-click › Explore).".into())]);
        cx.notify();
    }
}

fn add(v: &mut CobaltView, idx: usize, f: FieldRef, well: Well, cx: &mut Context<CobaltView>) {
    v.op(|s, c| xops::add_field(s, c, idx, f, well), cx);
}

fn remove(v: &mut CobaltView, idx: usize, f: FieldRef, cx: &mut Context<CobaltView>) {
    v.op(|s, c| xops::remove_field(s, c, idx, &f), cx);
}

/// The field list: the model's tables, their measures and columns; click adds or removes, drag
/// onto a well, right-click for the wells.
fn fields_pane(v: &mut CobaltView, idx: usize, cat: Option<&ModelCatalog>, w: &Weak, cx: &mut Context<CobaltView>) -> AnyElement {
    let theme = cx.theme().clone();
    let tab = v.wb.state.tabs[idx].id;
    let filter_box = v.pages_ui.explore.get(&tab).map(|u| u.filter.clone()).unwrap();
    let ex = v.wb.state.tabs[idx].explore.as_deref().unwrap();
    let mut col = v_flex()
        .id("ex-fields")
        .w(px(FIELDS_W))
        .flex_none()
        .h_full()
        .border_r_1()
        .border_color(theme.border)
        .p_1()
        .gap_1()
        // a chip dropped back on the field list leaves its well
        .on_drop(cx.listener(move |v, d: &DragField, _, cx| {
            if d.from.is_some() {
                remove(v, idx, d.field.clone(), cx);
            }
        }))
        .child(Input::new(&filter_box).small().aria_label("explore field filter"));
    let Some(cat) = cat else {
        return col.child(div().p_2().text_xs().text_color(theme.muted_foreground).child("The model's fields appear here once it is loaded.")).into_any_element();
    };
    col = col.child(div().px_1().text_xs().italic().text_color(theme.muted_foreground).child("drag a field onto a well, or click it"));
    let filter = ex.field_filter.trim().to_lowercase();
    let mut list = v_flex().id("ex-field-list").flex_1().min_h_0().overflow_y_scroll().text_sm();
    let mut k = 0usize;
    for (ti, t) in cat.tables.iter().enumerate().filter(|(_, t)| !t.hidden) {
        let cols: Vec<&cobalt_core::tabular::Column> = t.columns.iter().filter(|c| !c.hidden && (filter.is_empty() || c.name.to_lowercase().contains(&filter))).collect();
        let meas: Vec<&cobalt_core::tabular::Measure> = t.measures.iter().filter(|m| !m.hidden && (filter.is_empty() || m.name.to_lowercase().contains(&filter))).collect();
        if !filter.is_empty() && cols.is_empty() && meas.is_empty() && !t.name.to_lowercase().contains(&filter) {
            continue;
        }
        let open = !filter.is_empty() || ex.field_expanded.contains(&t.name);
        let name = t.name.clone();
        let filtering = !filter.is_empty();
        list = list.child(
            h_flex()
                .id(("ex-table", ti))
                .role(Role::TreeItem)
                .aria_label(format!("explore table {}", t.name))
                .aria_expanded(open)
                .test_support()
                .h(px(24.))
                .px_1()
                .gap_1()
                .rounded_sm()
                .hover(|s| s.bg(theme.list_hover))
                .child(div().w(px(12.)).text_color(theme.muted_foreground).child(if open { "▾" } else { "▸" }))
                .child(div().text_color(theme.muted_foreground).child(icon(ph::TABLE)))
                .child(div().flex_1().child(t.name.clone()))
                .child(div().text_xs().text_color(theme.muted_foreground).child(format!("{} · {}", cols.len(), meas.len())))
                .on_click(cx.listener({
                    let name = name.clone();
                    move |v, _, _, cx| {
                        if !filtering {
                            with_ex(v, idx, |ex| {
                                if !ex.field_expanded.remove(&name) {
                                    ex.field_expanded.insert(name.clone());
                                }
                            });
                        }
                        cx.notify();
                    }
                }))
                // assistive tech expands and collapses the table as a click does
                .when(!filtering, |d| {
                    let act = |want_open: bool| {
                        let (weak, name) = (cx.entity().downgrade(), name.clone());
                        move |_: Option<&gpui::accesskit::ActionData>, _: &mut Window, cx: &mut App| {
                            let _ = weak.update(cx, |v, cx| {
                                with_ex(v, idx, |ex| {
                                    if want_open {
                                        ex.field_expanded.insert(name.clone());
                                    } else {
                                        ex.field_expanded.remove(&name);
                                    }
                                });
                                cx.notify();
                            });
                        }
                    };
                    d.on_a11y_action(AccessibleAction::Expand, act(true)).on_a11y_action(AccessibleAction::Collapse, act(false))
                }),
        );
        if !open {
            continue;
        }
        let mut leaf = |field: FieldRef, glyph: &'static str, label: String, sub: String, numeric_value: bool| {
            let used = ex.spec.contains(&field);
            let is_measure = field.is_measure();
            let f_click = field.clone();
            let f_menu = field.clone();
            let w2 = w.clone();
            k += 1;
            h_flex()
                .id(("ex-field", k))
                .role(Role::TreeItem)
                .aria_label(format!("explore field {}", field.qualified()))
                .test_support()
                .h(px(22.))
                .pl(px(22.))
                .pr_1()
                .gap_1()
                .rounded_sm()
                .cursor_grab()
                .hover(|s| s.bg(theme.list_hover))
                .child(div().text_color(theme.muted_foreground).child(icon(glyph)))
                .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(label))
                .child(div().text_xs().text_color(if used { theme.primary } else { theme.muted_foreground }).child(sub))
                .on_drag(DragField { field: field.clone(), from: None }, drag_label)
                .on_click(cx.listener(move |v, _, _, cx| {
                    let f = f_click.clone();
                    if used {
                        remove(v, idx, f, cx);
                    } else if is_measure || numeric_value {
                        add(v, idx, f, Well::Values, cx);
                    } else {
                        add(v, idx, f, Well::Rows, cx);
                    }
                }))
                .context_menu(move |m: PopupMenu, _, _| {
                    let f = f_menu.clone();
                    let w = &w2;
                    let mut m = if f.is_measure() {
                        let f1 = f.clone();
                        m.item(item(w, "Add to Values", move |v, _, cx| add(v, idx, f1.clone(), Well::Values, cx)))
                    } else {
                        let (f1, f2, f3, f4) = (f.clone(), f.clone(), f.clone(), f.clone());
                        m.item(item(w, "Add to Rows", move |v, _, cx| add(v, idx, f1.clone(), Well::Rows, cx)))
                            .item(item(w, "Add to Columns", move |v, _, cx| add(v, idx, f2.clone(), Well::Columns, cx)))
                            .item(item(w, "Add to Values", move |v, _, cx| add(v, idx, f3.clone(), Well::Values, cx)))
                            .item(item(w, "Filter on…", move |v, _, cx| add(v, idx, f4.clone(), Well::Filters, cx)))
                    };
                    if used {
                        let f5 = f.clone();
                        m = m.item(item(w, "Remove", move |v, _, cx| remove(v, idx, f5.clone(), cx)));
                    }
                    m
                })
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        for m in &meas {
            let field = FieldRef::Measure { name: m.name.clone() };
            let used = ex.spec.contains(&field);
            rows.push(leaf(field, ph::SIGMA, m.name.clone(), if used { "in Values".into() } else { "measure".into() }, false).into_any_element());
        }
        for c in &cols {
            let field = FieldRef::Column { table: t.name.clone(), column: c.name.clone() };
            let used = ex.spec.contains(&field);
            let glyph = match c.data_type {
                TabularDataType::String => ph::TEXT_AA,
                TabularDataType::DateTime => ph::CALENDAR_BLANK,
                TabularDataType::Boolean => ph::TOGGLE_LEFT,
                TabularDataType::Int64 | TabularDataType::Double | TabularDataType::Decimal => ph::HASH,
                _ => ph::COLUMNS,
            };
            let numeric_value = c.data_type.is_numeric() && c.summarize_by.as_deref().map(|s| !s.eq_ignore_ascii_case("none")).unwrap_or(true);
            rows.push(leaf(field, glyph, c.name.clone(), if used { "in use".into() } else { c.data_type.label().to_string() }, numeric_value).into_any_element());
        }
        list = list.children(rows);
    }
    col.child(list).into_any_element()
}

/// The wells (Rows, Columns, Values, Filters) as drop zones with their chips, any error, and the
/// generated query.
fn wells_pane(v: &mut CobaltView, idx: usize, cx: &mut Context<CobaltView>) -> AnyElement {
    let theme = cx.theme().clone();
    let w: Weak = cx.entity().downgrade();
    let ex = v.wb.state.tabs[idx].explore.as_deref().unwrap();
    let spec = ex.spec.clone();
    let mut col = v_flex().id("ex-wells").flex_1().min_w_0().h_full().overflow_y_scroll().p_2().gap_2();
    let wells = [(Well::Rows, "Rows", ph::ROWS, "explore well rows"), (Well::Columns, "Columns", ph::COLUMNS, "explore well columns"), (Well::Values, "Values", ph::SIGMA, "explore well values"), (Well::Filters, "Filters", ph::FUNNEL, "explore well filters")];
    for (k, (which, title, glyph, a11y)) in wells.into_iter().enumerate() {
        let mut zone = h_flex()
            .id(("ex-well", k))
            .role(Role::Group)
            .aria_label(a11y)
            .test_support()
            .flex_wrap()
            .gap_1()
            .min_h(px(30.))
            .p_1()
            .rounded_md()
            .border_1()
            .border_color(theme.border.opacity(0.5))
            .drag_over::<DragField>(move |s, d, _, cx| {
                let t = cx.theme();
                if xops::accepts(which, &d.field) {
                    s.border_color(t.primary).bg(t.primary.opacity(0.08))
                } else {
                    s
                }
            })
            .on_drop(cx.listener(move |v, d: &DragField, _, cx| {
                if xops::accepts(which, &d.field) {
                    let d = d.clone();
                    v.op(|s, c| xops::drop_field(s, c, idx, d.field, d.from, which, None), cx);
                }
            }));
        let hint = |text: &'static str| div().text_xs().italic().text_color(theme.muted_foreground).child(text);
        match which {
            Well::Rows | Well::Columns => {
                let list = if which == Well::Rows { &spec.rows } else { &spec.columns };
                let n = list.len();
                for (i, f) in list.iter().enumerate() {
                    zone = zone.child(field_chip(&w, idx, f, which, i, n, &spec, cx));
                }
                if list.is_empty() {
                    zone = zone.child(hint(if which == Well::Rows { "drag a column here, or click it in the list" } else { "optional: a field across the top makes a matrix" }));
                }
            }
            Well::Values => {
                for (i, val) in spec.values.iter().enumerate() {
                    zone = zone.child(value_chip(&w, idx, i, val, &spec, cx));
                }
                if spec.values.is_empty() {
                    zone = zone.child(hint("a measure, or a column with Sum / Count / Average…"));
                }
            }
            Well::Filters => {
                for (i, fl) in spec.filters.iter().enumerate() {
                    zone = zone.child(
                        h_flex()
                            .id(("ex-filter", i))
                            .gap_1()
                            .px_2()
                            .py_0p5()
                            .rounded_lg()
                            .bg(theme.muted)
                            .text_sm()
                            .child(
                                div()
                                    .id("label")
                                    .role(Role::Button)
                                    .aria_label(format!("explore filter {}", fl.column))
                                    .test_support()
                                    .cursor_pointer()
                                    .child(fl.summary())
                                    .on_click(cx.listener(move |v, _, _, cx| {
                                        xops::edit_filter(&mut v.wb.state, idx, i);
                                        cx.notify();
                                    })),
                            )
                            .child(Button::new("remove").xsmall().ghost().accessibility_label(format!("remove filter {}", fl.column)).tooltip("Remove").child(icon(ph::X)).on_click(cx.listener(move |v, _, _, cx| v.op(|s, c| xops::remove_filter(s, c, idx, i), cx)))),
                    );
                }
                if spec.filters.is_empty() {
                    zone = zone.child(hint("drag a column here, or right-click it › Filter on…"));
                }
            }
        }
        col = col.child(h_flex().gap_1().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(theme.muted_foreground).child(icon(glyph)).child(title)).child(zone);
    }
    if let Some(e) = &ex.dax_error {
        col = col.child(h_flex().gap_1().text_xs().text_color(theme.warning).child(icon(ph::WARNING)).child(e.clone()));
    }
    if ex.show_dax {
        let is_sql_text = ex.spec.source.as_ref().map(|s| s.local_table().is_some() || s.sql_table().is_some()).unwrap_or(false);
        let text = ex.dax.as_ref().map(|q| q.text.clone());
        let copy = text.clone();
        col = col
            .child(
                h_flex()
                    .gap_2()
                    .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(theme.muted_foreground).child(if is_sql_text { "SQL" } else { "DAX" }))
                    .when_some(copy, |d, q| d.child(Button::new("ex-copy-dax").xsmall().ghost().label("Copy").on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(q.clone()))))),
            )
            .child(
                div()
                    .id("ex-dax")
                    .role(Role::Document)
                    .aria_label("explore query")
                    .test_support()
                    .p_2()
                    .rounded_md()
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.muted)
                    .text_xs()
                    .font_family(crate::fonts::mono())
                    .whitespace_normal()
                    .child(text.unwrap_or_else(|| "— add fields to the wells —".into())),
            );
    }
    col.into_any_element()
}

/// A Rows / Columns chip: drag to reorder or to another well, right-click to sort or move, ✕ removes.
#[allow(clippy::too_many_arguments)]
fn field_chip(w: &Weak, idx: usize, f: &FieldRef, well: Well, i: usize, n: usize, spec: &ExploreSpec, cx: &mut Context<CobaltView>) -> AnyElement {
    let theme = cx.theme().clone();
    let by = SortBy::Field { field: f.clone() };
    let sorted = xops::sort_label(spec, &by);
    let label = if sorted.is_empty() { f.label() } else { format!("{} {sorted}", f.label()) };
    let has_sort = spec.sort.is_some();
    let (f_drop, f_rm, f_menu) = (f.clone(), f.clone(), f.clone());
    let w2 = w.clone();
    h_flex()
        .id(("ex-chip", i))
        .gap_1()
        .px_2()
        .py_0p5()
        .rounded_lg()
        .bg(theme.muted)
        .text_sm()
        .child(
            div()
                .id("label")
                .role(Role::Button)
                .aria_label(format!("explore chip {}", f.qualified()))
                .test_support()
                .cursor_grab()
                .child(label)
                .tooltip({
                    let tip = format!("{}\nright-click: sort, move · drag to reorder or to another well · ✕ removes", f.qualified());
                    move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                })
                .on_drag(DragField { field: f.clone(), from: Some(well) }, drag_label),
        )
        .child(Button::new("remove").xsmall().ghost().accessibility_label(format!("remove {}", f.qualified())).tooltip("Remove").child(icon(ph::X)).on_click(cx.listener(move |v, _, _, cx| remove(v, idx, f_rm.clone(), cx))))
        .drag_over::<DragField>(|s, _, _, cx| s.border_1().border_color(cx.theme().primary))
        .on_drop(cx.listener(move |v, d: &DragField, _, cx| {
            cx.stop_propagation();
            if d.field != f_drop && xops::accepts(well, &d.field) {
                let (d, before) = (d.clone(), f_drop.clone());
                v.op(|s, c| xops::drop_field(s, c, idx, d.field, d.from, well, Some(before)), cx);
            }
        }))
        .context_menu(move |m: PopupMenu, _, _| {
            let f = f_menu.clone();
            let w = &w2;
            let by = SortBy::Field { field: f.clone() };
            let (b1, b2) = (by.clone(), by);
            let mut m = m
                .item(item(w, "Sort ascending", move |v, _, cx| {
                    let s = SortSpec { by: b1.clone(), desc: false };
                    v.op(|st, c| xops::set_sort(st, c, idx, Some(s)), cx);
                }))
                .item(item(w, "Sort descending", move |v, _, cx| {
                    let s = SortSpec { by: b2.clone(), desc: true };
                    v.op(|st, c| xops::set_sort(st, c, idx, Some(s)), cx);
                }));
            if has_sort {
                m = m.item(item(w, "No sort", move |v, _, cx| v.op(|st, c| xops::set_sort(st, c, idx, None), cx)));
            }
            m = m.separator();
            if i > 0 {
                let f1 = f.clone();
                m = m.item(item(w, "Move left", move |v, _, cx| {
                    let f = f1.clone();
                    v.op(|s, c| xops::move_field(s, c, idx, &f, well, -1), cx);
                }));
            }
            if i + 1 < n {
                let f1 = f.clone();
                m = m.item(item(w, "Move right", move |v, _, cx| {
                    let f = f1.clone();
                    v.op(|s, c| xops::move_field(s, c, idx, &f, well, 1), cx);
                }));
            }
            let other = if well == Well::Rows { Well::Columns } else { Well::Rows };
            let f1 = f.clone();
            m = m.item(item(w, format!("Move to {}", if other == Well::Rows { "Rows" } else { "Columns" }), move |v, _, cx| add(v, idx, f1.clone(), other, cx)));
            if let FieldRef::Column { .. } = f {
                let f1 = f.clone();
                m = m.item(item(w, "Filter on…", move |v, _, cx| add(v, idx, f1.clone(), Well::Filters, cx)));
            }
            let f1 = f.clone();
            m.separator().item(item(w, "Remove", move |v, _, cx| remove(v, idx, f1.clone(), cx)))
        })
        .into_any_element()
}

/// A Values chip: right-click for the aggregation, the number format and the sort.
fn value_chip(w: &Weak, idx: usize, i: usize, val: &cobalt_core::explore::ValueRef, spec: &ExploreSpec, cx: &mut Context<CobaltView>) -> AnyElement {
    let theme = cx.theme().clone();
    let by = SortBy::Value { index: i };
    let sorted = xops::sort_label(spec, &by);
    let label = if sorted.is_empty() { val.name() } else { format!("{} {sorted}", val.name()) };
    let has_sort = spec.sort.is_some();
    let field = val.field.clone();
    let (f_drop, f_rm) = (field.clone(), field.clone());
    let (format, agg) = (val.format, val.agg);
    let is_column = matches!(field, FieldRef::Column { .. });
    let w2 = w.clone();
    let f_menu = field.clone();
    h_flex()
        .id(("ex-value", i))
        .gap_1()
        .px_2()
        .py_0p5()
        .rounded_lg()
        .bg(theme.muted)
        .text_sm()
        .child(
            div()
                .id("label")
                .role(Role::Button)
                .aria_label(format!("explore value {}", val.name()))
                .test_support()
                .cursor_grab()
                .child(label)
                .tooltip({
                    let tip = format!("{}\nright-click: aggregation, number format, sort · drag to reorder · ✕ removes", field.qualified());
                    move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                })
                .on_drag(DragField { field: field.clone(), from: Some(Well::Values) }, drag_label),
        )
        .child(Button::new("remove").xsmall().ghost().accessibility_label(format!("remove {}", val.name())).tooltip("Remove").child(icon(ph::X)).on_click(cx.listener(move |v, _, _, cx| remove(v, idx, f_rm.clone(), cx))))
        .drag_over::<DragField>(|s, _, _, cx| s.border_1().border_color(cx.theme().primary))
        .on_drop(cx.listener(move |v, d: &DragField, _, cx| {
            cx.stop_propagation();
            if d.field != f_drop && xops::accepts(Well::Values, &d.field) {
                let (d, before) = (d.clone(), f_drop.clone());
                v.op(|s, c| xops::drop_field(s, c, idx, d.field, d.from, Well::Values, Some(before)), cx);
            }
        }))
        .context_menu(move |m: PopupMenu, _, _| {
            let w = &w2;
            let mut m = m.label("Number format").item(item(w, "Auto (the model's format, else as sent)", move |v, _, cx| {
                xops::set_format(&mut v.wb.state, idx, i, None);
                cx.notify();
            }).checked(format.is_none()));
            for p in cobalt_core::NumberFormat::PRESETS {
                m = m.item(item(w, p.label(), move |v, _, cx| {
                    xops::set_format(&mut v.wb.state, idx, i, Some(p));
                    cx.notify();
                }).checked(format == Some(p)));
            }
            m = m.separator();
            if is_column {
                for (a, label) in AGGS {
                    m = m.item(item(w, label, move |v, _, cx| v.op(|s, c| xops::set_agg(s, c, idx, i, a), cx)).checked(agg == a));
                }
                m = m.separator();
            }
            m = m
                .item(item(w, "Sort descending", move |v, _, cx| v.op(|s, c| xops::set_sort(s, c, idx, Some(SortSpec { by: SortBy::Value { index: i }, desc: true })), cx)))
                .item(item(w, "Sort ascending", move |v, _, cx| v.op(|s, c| xops::set_sort(s, c, idx, Some(SortSpec { by: SortBy::Value { index: i }, desc: false })), cx)));
            if has_sort {
                m = m.item(item(w, "No sort", move |v, _, cx| v.op(|s, c| xops::set_sort(s, c, idx, None), cx)));
            }
            let f1 = f_menu.clone();
            m.separator().item(item(w, "Remove", move |v, _, cx| remove(v, idx, f1.clone(), cx)))
        })
        .into_any_element()
}

/// The results under the builder: Results / Messages, the matrix or the flat grid.
fn results(v: &mut CobaltView, idx: usize, tab: TabId, window: &mut Window, cx: &mut Context<CobaltView>) -> AnyElement {
    let theme = cx.theme().clone();
    let fmt = v.wb.state.formatter.clone();
    let CobaltView { wb, pages_ui, .. } = &mut *v;
    let t = &mut wb.state.tabs[idx];
    if t.results_tab == ResultsTab::Plan {
        t.results_tab = ResultsTab::Results;
    }
    let pane = t.results_tab;
    let explore = t.explore.as_deref();
    let catalog = t.model_catalog.clone();
    let matrix_pt = explore.filter(|e| e.matrix && !e.spec.columns.is_empty()).and_then(|e| e.pivot.clone());
    let Some(run) = t.run.as_ref() else { return div().into_any_element() };
    let errors = run.messages.iter().filter(|m| m.is_error).count();
    let (status, color) = match run.state {
        RunViewState::Running => ("Executing…", theme.muted_foreground),
        RunViewState::Paused => ("Paused at row cap", theme.warning),
        RunViewState::Cancelling => ("Cancelling…", theme.muted_foreground),
        RunViewState::Done => ("Completed", theme.success),
        RunViewState::Failed => ("Completed with errors", theme.danger),
        RunViewState::Cancelled => ("Cancelled", theme.muted_foreground),
    };
    let set = run.result_sets.iter().position(|s| !s.is_plan);
    let rows = set.map(|s| run.result_sets[s].rs.visible_count()).unwrap_or(0);
    let mut strip = h_flex().id("ex-results-strip").h(px(30.)).px_2().gap_3().border_b_1().border_color(theme.border).bg(theme.sidebar).text_sm();
    for (which, label) in [(ResultsTab::Results, "Results"), (ResultsTab::Messages, "Messages")] {
        let text = if which == ResultsTab::Messages && errors > 0 { format!("{label} ({errors} error{})", if errors == 1 { "" } else { "s" }) } else { label.to_string() };
        let selected = pane == which;
        strip = strip.child(
            div()
                .id(SharedString::from(format!("ex-results-tab-{label}")))
                .role(Role::Tab)
                .aria_label(format!("results tab {label}"))
                .aria_selected(selected)
                .test_support()
                .px_1()
                .py_1()
                .when(selected, |d| d.text_color(theme.primary).border_b_2().border_color(theme.primary))
                .when(!selected, |d| d.text_color(theme.muted_foreground))
                .child(text)
                .on_click(cx.listener(move |v, _, _, cx| {
                    if let Some(t) = v.wb.state.tabs.get_mut(idx) {
                        t.results_tab = which;
                    }
                    cx.notify();
                })),
        );
    }
    strip = strip.child(div().text_xs().text_color(color).child(status)).child(div().id("ex-rows").role(Role::Status).aria_label(format!("{rows} rows")).test_support().text_xs().text_color(theme.muted_foreground).child(format!("{} rows", cobalt_workbench::state::fmt_count(rows as u64))));
    let body: AnyElement = match (pane, set) {
        (ResultsTab::Messages, _) => {
            let msgs: Vec<(SharedString, bool)> = run.messages.iter().filter(|m| !m.is_batch_header).map(|m| (SharedString::from(m.text.clone()), m.is_error)).collect();
            v_flex()
                .id("ex-messages")
                .role(Role::List)
                .aria_label("messages")
                .test_support()
                .flex_1()
                .min_h_0()
                .p_2()
                .gap_1()
                .overflow_y_scroll()
                .text_sm()
                .font_family(crate::fonts::mono())
                .children(msgs.into_iter().map(|(m, err)| div().when(err, |d| d.text_color(theme.danger)).child(m)))
                .into_any_element()
        }
        (_, None) => {
            let text = if run.is_live() { "Waiting for results…" } else { "The query returned no result sets." };
            div().flex_1().p_4().text_sm().text_color(theme.muted_foreground).child(text).into_any_element()
        }
        (_, Some(set)) => {
            if let Some(pt) = matrix_pt.filter(|p| p.error.is_none()) {
                let ui = pages_ui.explore.get(&tab).unwrap();
                ui.matrix.update(cx, |m, cx| {
                    let same = m.delegate().pt.as_ref().map(|p| Arc::ptr_eq(p, &pt)).unwrap_or(false);
                    if !same {
                        m.delegate_mut().pt = Some(pt.clone());
                        m.refresh(cx);
                    }
                });
                let truncated = pt.truncated;
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .child(div().flex_1().min_h_0().child(crate::grid::dense(DataTable::new(&ui.matrix).stripe(true).accessibility_label("explore matrix"))))
                    .when(truncated, |d| d.child(div().px_2().text_xs().text_color(theme.warning).child("The matrix was cut short: too many row or column keys.")))
                    .into_any_element()
            } else {
                let view = &run.result_sets[set];
                let vfmt = xops::view_formatter(&fmt, explore, catalog.as_deref(), &view.grid).unwrap_or_else(|| fmt.clone());
                let key = GridKey { tab, owner: "explore".into(), set };
                let table = grid_for(pages_ui, key, &view.rs, &vfmt, &view.grid.view.sort, view.grid.totals.is_some(), window, cx);
                div().flex_1().min_h_0().child(crate::grid::dense(DataTable::new(&table).stripe(true).accessibility_label("explore results"))).into_any_element()
            }
        }
    };
    v_flex().id("ex-results").flex_1().min_h_0().child(strip).child(body).into_any_element()
}

/// The filter editor: operator, then values (a picker of the column's distinct values for "is one
/// of", text boxes otherwise). Drawn over the page while a filter is being edited.
fn filter_window(v: &mut CobaltView, idx: usize, cat: Option<&ModelCatalog>, w: &Weak, cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    let theme = cx.theme().clone();
    let tab = v.wb.state.tabs[idx].id;
    let ex = v.wb.state.tabs[idx].explore.as_deref()?;
    let ed = ex.filter_editor.as_ref()?;
    let ui = v.pages_ui.explore.get(&tab)?;
    let dtype = xops::column_type(cat, &ed.table, &ed.column);
    let distinct = ex.distinct.get(&(ed.table.clone(), ed.column.clone()));
    let ops_list: Vec<(&'static str, FilterOp)> = {
        let mut l = vec![("is one of", FilterOp::In { values: Vec::new() }), ("is not one of", FilterOp::NotIn { values: Vec::new() })];
        if dtype.is_numeric() || dtype == TabularDataType::DateTime || dtype == TabularDataType::Unknown {
            l.push(("between", FilterOp::Between { lo: None, hi: None }));
        }
        if dtype == TabularDataType::String || dtype == TabularDataType::Unknown {
            l.push(("contains", FilterOp::Contains { text: String::new() }));
            l.push(("starts with", FilterOp::StartsWith { text: String::new() }));
        }
        if dtype == TabularDataType::DateTime {
            l.push(("in the last…", FilterOp::RelativeDate { unit: DateUnit::Days, last: 30 }));
        }
        l.push(("is blank", FilterOp::IsBlank));
        l.push(("is not blank", FilterOp::NotBlank));
        l
    };
    let current = ops_list.iter().find(|(_, o)| std::mem::discriminant(o) == std::mem::discriminant(&ed.op)).map(|(l, _)| *l).unwrap_or("?");
    let w2 = w.clone();
    let cur_disc = std::mem::discriminant(&ed.op);
    let op_btn = Button::new("ex-filter-op").small().outline().label(current).accessibility_label("explore filter operator").on_click(crate::kit::invoke_opens).dropdown_menu(move |mut m, _, _| {
        for (label, op) in &ops_list {
            let op = op.clone();
            let same = std::mem::discriminant(&op) == cur_disc;
            m = m.item(item(&w2, *label, move |v, _, cx| {
                if !same {
                    let op = op.clone();
                    with_ex(v, idx, |ex| {
                        if let Some(ed) = ex.filter_editor.as_mut() {
                            ed.op = op;
                        }
                    });
                }
                cx.notify();
            }).checked(same));
        }
        m
    });
    let mut card = v_flex()
        .id("ex-filter-window")
        .role(Role::Dialog)
        .aria_label(format!("Filter: {}", ed.column))
        .test_support()
        .absolute()
        .top(px(48.))
        .right(px(24.))
        .w(px(380.))
        .max_h(px(560.))
        .p_3()
        .gap_2()
        .rounded_lg()
        .bg(theme.popover)
        .border_1()
        .border_color(theme.border)
        .shadow_lg()
        .text_sm()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child(format!("Filter: {}", ed.column)))
        .child(div().text_xs().text_color(theme.muted_foreground).child(format!("{}[{}] · {}", ed.table, ed.column, dtype.label())))
        .child(op_btn);
    match &ed.op {
        FilterOp::In { values } | FilterOp::NotIn { values } => {
            let picked = values.len();
            card = card.child(Input::new(&ui.f_search).small().aria_label("explore filter search")).child(div().text_xs().text_color(theme.muted_foreground).child(if picked == 0 { "no value picked yet".to_string() } else { format!("{picked} picked") }));
            match distinct {
                Some(Loadable::Loaded(list)) => {
                    let search = ed.search.to_lowercase();
                    let mut vals = v_flex().id("ex-filter-values").max_h(px(260.)).overflow_y_scroll().gap_0p5();
                    for (k, val) in list.iter().filter(|x| search.is_empty() || x.to_lowercase().contains(&search)).enumerate() {
                        let on = values.contains(val);
                        let val2 = val.clone();
                        vals = vals.child(Checkbox::new(("ex-fv", k)).label(if val.is_empty() { "(blank)".to_string() } else { val.clone() }).accessibility_label(format!("explore filter value {val}")).checked(on).on_click(cx.listener(move |v, on: &bool, _, cx| {
                            let (on, val) = (*on, val2.clone());
                            with_ex(v, idx, |ex| {
                                if let Some(FilterOp::In { values } | FilterOp::NotIn { values }) = ex.filter_editor.as_mut().map(|e| &mut e.op) {
                                    if on {
                                        if !values.contains(&val) {
                                            values.push(val);
                                        }
                                    } else {
                                        values.retain(|x| *x != val);
                                    }
                                }
                            });
                            cx.notify();
                        })));
                    }
                    if list.len() >= 500 {
                        vals = vals.child(div().text_xs().text_color(theme.muted_foreground).child("first 500 values"));
                    }
                    card = card.child(vals);
                }
                Some(Loadable::Failed(e)) => card = card.child(div().text_xs().text_color(theme.warning).child(e.clone())),
                _ => card = card.child(div().text_xs().text_color(theme.muted_foreground).child("loading values…")),
            }
            card = card.child(
                h_flex()
                    .gap_2()
                    .child(div().text_xs().text_color(theme.muted_foreground).child("or type one:"))
                    .child(div().w(px(160.)).child(Input::new(&ui.f_a).small().aria_label("explore filter typed value")))
                    .child(Button::new("ex-filter-add").xsmall().label("Add").on_click(cx.listener(move |v, _, window, cx| {
                        let tab = v.wb.state.tabs[idx].id;
                        with_ex(v, idx, |ex| {
                            if let Some(ed) = ex.filter_editor.as_mut() {
                                let val = ed.text_a.trim().to_string();
                                if let FilterOp::In { values } | FilterOp::NotIn { values } = &mut ed.op {
                                    if !val.is_empty() && !values.contains(&val) {
                                        values.push(val);
                                    }
                                }
                                ed.text_a.clear();
                            }
                        });
                        if let Some(ui) = v.pages_ui.explore.get(&tab) {
                            ui.f_a.update(cx, |e, cx| e.set_value("", window, cx));
                        }
                        cx.notify();
                    }))),
            );
        }
        FilterOp::Between { .. } => {
            card = card
                .child(
                    h_flex()
                        .gap_2()
                        .child("from")
                        .child(div().w(px(120.)).child(Input::new(&ui.f_a).small().aria_label("explore filter from")))
                        .child("to")
                        .child(div().w(px(120.)).child(Input::new(&ui.f_b).small().aria_label("explore filter to"))),
                )
                .child(div().text_xs().text_color(theme.muted_foreground).child(if dtype == TabularDataType::DateTime { "YYYY-MM-DD; either end may stay empty" } else { "either end may stay empty" }));
        }
        FilterOp::Contains { .. } | FilterOp::StartsWith { .. } => {
            card = card.child(Input::new(&ui.f_a).small().aria_label("explore filter text"));
        }
        FilterOp::RelativeDate { unit, .. } => {
            let mut row = h_flex().gap_2().child("last").child(div().w(px(70.)).child(Input::new(&ui.f_last).small().aria_label("explore filter last n")));
            for (u, l) in [(DateUnit::Days, "days"), (DateUnit::Months, "months"), (DateUnit::Years, "years")] {
                let b = Button::new(SharedString::from(format!("ex-unit-{l}"))).xsmall().label(l);
                let b = if *unit == u { b.primary() } else { b.ghost() };
                row = row.child(b.on_click(cx.listener(move |v, _, _, cx| {
                    with_ex(v, idx, |ex| {
                        if let Some(FilterOp::RelativeDate { unit, .. }) = ex.filter_editor.as_mut().map(|e| &mut e.op) {
                            *unit = u;
                        }
                    });
                    cx.notify();
                })));
            }
            card = card.child(row);
        }
        FilterOp::IsBlank | FilterOp::NotBlank => {}
    }
    card = card.child(
        h_flex()
            .gap_2()
            .pt_1()
            .child(Button::new("ex-filter-apply").small().primary().label("Apply").accessibility_label("explore filter apply").on_click(cx.listener(move |v, _, _, cx| v.op(|s, c| xops::apply_filter(s, c, idx), cx))))
            .child(Button::new("ex-filter-cancel").small().label("Cancel").on_click(cx.listener(move |v, _, _, cx| {
                with_ex(v, idx, |ex| ex.filter_editor = None);
                cx.notify();
            }))),
    );
    Some(card.into_any_element())
}
