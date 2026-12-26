//! The dashboard tab: a toolbar (title, columns, add, refresh, save) and the tiles laid out in
//! rows, each a card with its own header (age, refresh, configure, edit, remove) and body (a
//! number, a chart, or a small grid). Ported from `cobalt-app/src/ui/dashboard.rs`; the behaviour
//! is `cobalt_workbench::dashboard`.

use crate::grid::results::chart::{self as results_chart, ChartHost, ChartKey};
use super::{fmt_age, glyph_button, grid_for, icon_button, GridKey};
use crate::app::CobaltView;
use crate::kit::{icon, ph};
use cobalt_core::{interval_label, TabId, TileKind};
use cobalt_workbench::dashboard as dops;
use cobalt_workbench::state::{Dialog, RunViewState};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputState},
    table::DataTable,
    v_flex, ActiveTheme as _, Disableable as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;

/// Per-tab widget state: the title box.
pub(crate) struct DashUi {
    title: Entity<InputState>,
    synced: String,
}

pub(crate) fn render(v: &mut CobaltView, idx: usize, window: &mut Window, cx: &mut Context<CobaltView>) -> AnyElement {
    let theme = cx.theme().clone();
    let tab: TabId = v.wb.state.tabs[idx].id;
    // the title box follows the file's title, and the other way round
    {
        let CobaltView { wb, pages_ui, .. } = &mut *v;
        let Some(d) = wb.state.tabs[idx].dashboard.as_deref_mut() else { return div().into_any_element() };
        let ui = pages_ui.dash.entry(tab).or_insert_with(|| {
            let t = d.file.title.clone();
            DashUi { title: cx.new(|cx| InputState::new(window, cx).default_value(t.clone())), synced: t }
        });
        let typed = ui.title.read(cx).value().to_string();
        if typed != ui.synced {
            ui.synced = typed.clone();
            d.file.title = typed;
            d.dirty = true;
            // the tab's unsaved mark can be in another window
            cx.notify();
        } else if d.file.title != ui.synced {
            ui.synced = d.file.title.clone();
            let t = d.file.title.clone();
            ui.title.update(cx, |e, cx| e.set_value(t, window, cx));
        }
    }
    let can_pop = crate::popout::offered(v, tab, crate::popout::Kind::Dashboard);
    let title_input = v.pages_ui.dash.get(&tab).map(|u| u.title.clone()).unwrap();
    let d = v.wb.state.tabs[idx].dashboard.as_deref().unwrap();
    let columns = d.file.columns.max(1);
    let dirty = d.dirty;
    let live = d.tiles.iter().filter(|t| t.is_live()).count();
    let count = format!("{} tile{}{}", d.tiles.len(), if d.tiles.len() == 1 { "" } else { "s" }, if live > 0 { format!(" · {live} refreshing") } else { String::new() });
    let home = d.home_for.map(|p| v.wb.state.library.profile(p).map(|x| x.display_name()).unwrap_or_default());

    // ---- toolbar ----
    let mut cols = h_flex().gap_0p5().items_center().child(div().text_xs().text_color(theme.muted_foreground).mr_1().child("Columns"));
    for n in 2..=4u32 {
        let b = Button::new(("dash-cols", n as usize)).xsmall().label(n.to_string()).accessibility_label(format!("dashboard columns {n}"));
        let b = if columns == n { b.primary() } else { b.ghost() };
        cols = cols.child(b.on_click(cx.listener(move |v, _, _, cx| {
            if let Some(d) = v.wb.state.tabs.get_mut(idx).and_then(|t| t.dashboard.as_deref_mut()) {
                if d.file.columns != n {
                    d.file.columns = n;
                    d.dirty = true;
                }
            }
            cx.notify();
        })));
    }
    let toolbar = h_flex()
        .id("dashboard-toolbar")
        .flex_wrap()
        .gap_2()
        .px_2()
        .py_1()
        .items_center()
        .justify_between()
        .bg(theme.sidebar)
        .border_b_1()
        .border_color(theme.border)
        .child(
            h_flex()
                .flex_wrap()
                .gap_2()
                .items_center()
                .child(div().w(px(260.)).child(Input::new(&title_input).small().aria_label("dashboard title")))
                .child(cols)
                .child(div().w(px(1.)).h(px(18.)).bg(theme.border))
                .child(glyph_button("dash-add", ph::PLUS, "Add tile…").accessibility_label("dashboard add tile").on_click(cx.listener(move |v, _, _, cx| edit_tile(v, idx, None, cx))))
                .child(glyph_button("dash-refresh-all", ph::ARROWS_CLOCKWISE, "Refresh all").accessibility_label("dashboard refresh all").on_click(cx.listener(move |v, _, _, cx| v.op(|s, c| dops::refresh_all(s, c, idx), cx))))
                .child(
                    glyph_button("dash-save", ph::FLOPPY_DISK, "Save")
                        .accessibility_label("dashboard save")
                        .tooltip("Ctrl+S. A dashboard is a .cobalt-dash.json file you can share; connections are named by profile.")
                        .disabled(!dirty)
                        .on_click(cx.listener(move |v, _, _, cx| v.op(|s, c| dops::save(s, c, idx, false), cx))),
                )
                .when(can_pop, |d| {
                    d.child(icon_button("dash-pop-out", ph::ARROW_SQUARE_OUT, "Pop out: move the dashboard to its own window, where it keeps refreshing", "pop out dashboard", true).on_click(cx.listener(move |v, _, window, cx| crate::popout::open(v, tab, crate::popout::Kind::Dashboard, window, cx))))
                }),
        )
        .child(
            h_flex()
                .gap_3()
                .text_xs()
                .text_color(theme.muted_foreground)
                .when_some(home, |d, name| d.child(h_flex().gap_1().child(icon(ph::HOUSE)).child(format!("home page of {name}"))))
                .child(div().id("dash-count").role(Role::Status).aria_label(count.clone()).test_support().child(count)),
        );

    // ---- tiles: a tile spans its size's columns; a row wraps when the next one does not fit ----
    let d = v.wb.state.tabs[idx].dashboard.as_deref().unwrap();
    let mut body = v_flex().id(SharedString::from(format!("dash-tiles-{tab:?}"))).flex_1().min_h_0().overflow_y_scroll().p_2().gap_2();
    if d.tiles.is_empty() {
        body = body.child(
            v_flex()
                .pt_10()
                .items_center()
                .gap_2()
                .child(div().text_color(theme.muted_foreground).child("No tiles yet."))
                .child(div().text_xs().text_color(theme.muted_foreground).child("Add tile… writes a query here; a result in any query tab pins itself with its context menu › Pin to dashboard….")),
        );
    } else {
        let mut rows: Vec<Vec<usize>> = vec![Vec::new()];
        let mut used = 0usize;
        for (k, t) in d.tiles.iter().enumerate() {
            let span = (t.spec.size.span() as usize).min(columns as usize);
            if used + span > columns as usize && used > 0 {
                rows.push(Vec::new());
                used = 0;
            }
            rows.last_mut().unwrap().push(k);
            used += span;
        }
        for (r, row) in rows.into_iter().enumerate() {
            let d = v.wb.state.tabs[idx].dashboard.as_deref().unwrap();
            let row_h = row.iter().map(|k| d.tiles[*k].spec.size.height()).fold(0.0_f32, f32::max);
            let mut line = h_flex().id(("dash-row", r)).w_full().h(px(row_h)).items_start();
            for k in row {
                let d = v.wb.state.tabs[idx].dashboard.as_deref().unwrap();
                let span = (d.tiles[k].spec.size.span() as usize).min(columns as usize) as f32;
                let card = tile_card(v, idx, k, row_h, window, cx);
                line = line.child(div().w(relative(span / columns as f32)).h_full().px_1().child(card));
            }
            body = body.child(line);
        }
    }
    v_flex().id("dashboard").size_full().flex_1().min_h_0().child(toolbar).child(body).into_any_element()
}

/// Open the tile editor on tile `k`, or on a new tile.
fn edit_tile(v: &mut CobaltView, idx: usize, k: Option<usize>, cx: &mut Context<CobaltView>) {
    let st = &mut v.wb.state;
    match k {
        None => {
            let profile = st.tabs.iter().find_map(|t| t.profile.as_ref().map(|p| p.id)).or_else(|| st.library.profiles.first().map(|p| p.id));
            let mut draft = cobalt_core::TileSpec::default();
            if let Some(p) = profile.and_then(|id| st.library.profile(id)) {
                draft.profile = dops::profile_ref(p);
                draft.database = p.database.clone();
            }
            st.dialog = Dialog::TileEditor { tab_index: idx, tile: None, draft, profile };
        }
        Some(k) => {
            if let Some(t) = st.tabs[idx].dashboard.as_deref().and_then(|d| d.tiles.get(k)) {
                let draft = t.spec.clone();
                let profile = dops::resolve_profile(st, &draft.profile).map(|p| p.id);
                st.dialog = Dialog::TileEditor { tab_index: idx, tile: Some(k), draft, profile };
            }
        }
    }
    // the dialog is the main window's, also when this is a window of its own
    v.wb.host.request_repaint();
    cx.notify();
}

fn tile_card(v: &mut CobaltView, idx: usize, k: usize, height: f32, window: &mut Window, cx: &mut Context<CobaltView>) -> AnyElement {
    let theme = cx.theme().clone();
    let fmt = v.wb.state.formatter.clone();
    let tab = v.wb.state.tabs[idx].id;
    let n1 = k + 1;
    let CobaltView { wb, pages_ui, setviews_ui, .. } = &mut *v;
    let tile = &mut wb.state.tabs[idx].dashboard.as_deref_mut().unwrap().tiles[k];
    let (status, color) = if let Some(e) = &tile.error {
        (e.lines().next().unwrap_or("").to_string(), theme.danger)
    } else if tile.is_live() {
        ("refreshing…".to_string(), theme.primary)
    } else if tile.pending {
        ("connecting…".to_string(), theme.muted_foreground)
    } else if let Some(r) = tile.tab.run.as_ref().filter(|r| r.state == RunViewState::Failed) {
        (r.messages.iter().find(|m| m.is_error).map(|m| m.text.lines().next().unwrap_or("").to_string()).unwrap_or_else(|| "failed".into()), theme.danger)
    } else {
        match tile.age_secs() {
            Some(s) => (format!("{} ago{}", fmt_age(s), if tile.spec.interval_secs > 0 { format!(" · every {}", interval_label(tile.spec.interval_secs)) } else { String::new() }), theme.muted_foreground),
            None => ("not run yet".to_string(), theme.muted_foreground),
        }
    };
    let configure = tile.configure;
    let is_chart = tile.spec.kind == TileKind::Chart;
    let has_explore = tile.spec.explore.is_some();
    let live = tile.is_live();
    let title = tile.spec.title.clone();
    let mut tools = h_flex().gap_0p5().flex_none();
    tools = tools.child(icon_button("tile-refresh", ph::ARROWS_CLOCKWISE, "Refresh now", format!("tile {n1} refresh"), !live).on_click(cx.listener(move |v, _, _, cx| v.op(|s, c| dops::refresh_tile(s, c, idx, k), cx))));
    if is_chart {
        tools = tools.child(icon_button("tile-configure", ph::SLIDERS_HORIZONTAL, if configure { "Hide the chart settings" } else { "Chart settings (kind, X, Y, aggregation…)" }, format!("tile {n1} configure"), true).on_click(cx.listener(move |v, _, _, cx| {
            if let Some(t) = v.wb.state.tabs.get_mut(idx).and_then(|t| t.dashboard.as_deref_mut()).and_then(|d| d.tiles.get_mut(k)) {
                t.configure = !t.configure;
            }
            cx.notify();
        })));
    }
    if has_explore {
        tools = tools.child(icon_button("tile-explore", ph::TABLE, "Open in Explore (the pivot builder this tile came from)", format!("tile {n1} explore"), true).on_click(cx.listener(move |v, _, _, cx| {
            let spec = v.wb.state.tabs.get(idx).and_then(|t| t.dashboard.as_deref()).and_then(|d| d.tiles.get(k)).map(|t| t.spec.clone());
            if let Some(spec) = spec {
                if let (cobalt_core::TileSource::SemanticModel { target }, Some(ex)) = (spec.source, spec.explore) {
                    v.op(|s, c| {
                        cobalt_workbench::exploreq::new_tab(s, c, target, Some(*ex), None);
                    }, cx);
                    // the main window's next frame makes the tab's editor there
                    v.wb.host.request_repaint();
                }
            }
        })));
    }
    tools = tools
        .child(icon_button("tile-edit", ph::PENCIL_SIMPLE, "Edit tile (title, query, connection, interval, size)", format!("tile {n1} edit"), true).on_click(cx.listener(move |v, _, _, cx| edit_tile(v, idx, Some(k), cx))))
        .child(icon_button("tile-remove", ph::TRASH, "Remove tile", format!("tile {n1} remove"), true).on_click(cx.listener(move |v, _, _, cx| v.op(|s, c| dops::remove_tile(s, c, idx, k), cx))));
    let header = h_flex()
        .gap_2()
        .items_center()
        .child(div().flex_none().text_sm().font_weight(FontWeight::SEMIBOLD).child(title))
        .child(div().id("tile-status").role(Role::Status).aria_label(format!("tile {n1} status {status}")).test_support().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_xs().text_color(color).child(status))
        .child(tools);

    // ---- body ----
    let tile_tab = tile.tab.id;
    let body: AnyElement = match tile.tab.run.as_mut() {
        None => div().text_xs().text_color(theme.muted_foreground).child(if tile.error.is_some() { "" } else { "Waiting for the first refresh…" }).into_any_element(),
        Some(run) => {
            let failed = run.state == RunViewState::Failed;
            let is_live = run.is_live();
            let errors: Vec<String> = run.messages.iter().filter(|m| m.is_error).take(3).map(|m| m.text.clone()).collect();
            match run.result_sets.iter_mut().find(|s| !s.is_plan) {
                None if failed => v_flex().gap_1().text_xs().text_color(theme.danger).children(errors).into_any_element(),
                None if !is_live => div().text_xs().text_color(theme.muted_foreground).child("The query returned no rows.").into_any_element(),
                None => div().into_any_element(),
                Some(view) => match tile.spec.kind {
                    TileKind::Number => {
                        let text = if view.rs.visible_count() > 0 { view.rs.cell_text(0, 0, &fmt).to_string() } else { "–".into() };
                        let name = view.rs.columns.first().map(|c| c.name.clone()).unwrap_or_default();
                        let size = ((height - 40.) * 0.35).clamp(22., 64.);
                        v_flex()
                            .size_full()
                            .items_center()
                            .justify_center()
                            .child(div().id("tile-value").role(Role::Status).aria_label(format!("tile {n1} value {text}")).test_support().text_size(px(size)).font_weight(FontWeight::BOLD).text_color(theme.primary).child(text.clone()))
                            .when(!name.is_empty() && name != text, |d| d.child(div().text_xs().text_color(theme.muted_foreground).child(name)))
                            .into_any_element()
                    }
                    TileKind::Chart => {
                        if view.chart.is_none() {
                            div().text_xs().text_color(theme.muted_foreground).child("Preparing the chart…").into_any_element()
                        } else {
                            // the query tab's chart; its strip (with Copy image and Save PNG) while configuring
                            let plot_h = (height - if configure { 124. } else { 60. }).max(60.);
                            results_chart::render_on_page(ChartHost::Tile { tab: idx, tile: k }, ChartKey::tile(tile_tab), view, &fmt, &mut setviews_ui.charts, plot_h, configure, cx)
                        }
                    }
                    TileKind::Grid => {
                        let key = GridKey { tab, owner: format!("tile:{tile_tab:?}"), set: 0 };
                        let table = grid_for(pages_ui, key.clone(), &view.rs, &fmt, &view.grid.view.sort, false, window, cx);
                        // a tile's grid is for reading: sorts and copies are not taken from it
                        if let Some(g) = pages_ui.grids.get(&key) {
                            g.queue.borrow_mut().clear();
                        }
                        div().size_full().child(crate::grid::dense(DataTable::new(&table).stripe(true).accessibility_label(format!("tile {n1} grid")))).into_any_element()
                    }
                },
            }
        }
    };
    v_flex()
        .id(("tile", k))
        .role(Role::Group)
        .aria_label(format!("tile {n1}"))
        .test_support()
        .size_full()
        .p_2()
        .gap_1()
        .rounded_md()
        .border_1()
        .border_color(theme.border)
        .bg(theme.background)
        .child(header)
        .child(div().flex_1().min_h_0().w_full().overflow_hidden().child(body))
        .into_any_element()
}
