//! Dashboard tiles: the tile editor (new / edit) and Pin to dashboard.

use super::{area, buttons, card, closed, dropdown, note, text};
use crate::app::CobaltView;
use cobalt_core::{ProfileId, TileKind, TileSize, TileSource, INTERVALS};
use cobalt_workbench::dashboard;
use cobalt_workbench::state::Dialog;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, Textarea},
    v_flex, ActiveTheme as _, Selectable as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

type Cx<'a> = Context<'a, CobaltView>;

fn cancel_button(v: &mut CobaltView, cx: &mut Cx) -> Button {
    crate::dialogs::choice(v, "cancel-dialog", "&Cancel", true, |v, window, cx| super::cancel(v, window, cx), cx)
}

/// A label and its control, as a row of the egui grid.
fn grid_row(label: impl Into<SharedString>, el: impl IntoElement) -> Div {
    h_flex().gap_3().items_start().child(div().w(px(90.)).pt_1().text_sm().child(label.into())).child(div().flex_1().child(el))
}

fn intervals() -> Vec<(u64, String)> {
    INTERVALS.iter().map(|(s, l)| (*s, l.to_string())).collect()
}

// ---- Tile editor ----

pub fn tile_editor(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) -> AnyElement {
    let Dialog::TileEditor { tile, draft, profile, .. } = &v.wb.state.dialog else { unreachable!() };
    let (is_edit, d, profile) = (tile.is_some(), draft.clone(), *profile);
    let (title_box, title_new) = text(v, "tile-title", &d.title, "", window, cx);
    let db = d.database.clone().unwrap_or_default();
    let model = !matches!(d.source, TileSource::Sql | TileSource::Local);
    let db_box = (!model).then(|| text(v, "tile-database", &db, "the connection's default", window, cx));
    let (sql_box, sql_new) = area(v, "tile-query", &d.sql, "SELECT … (a number tile shows the first cell; a chart or grid the first result set)", 6, window, cx);
    if let Dialog::TileEditor { draft, .. } = &mut v.wb.state.dialog {
        if let Some(t) = title_new {
            draft.title = t;
        }
        if let Some((_, Some(db))) = &db_box {
            draft.database = if db.trim().is_empty() { None } else { Some(db.clone()) };
        }
        if let Some(q) = sql_new {
            draft.sql = q;
        }
    }
    let Dialog::TileEditor { draft: d, .. } = &v.wb.state.dialog else { unreachable!() };
    let d = d.clone();
    let theme = cx.theme().clone();
    let profiles: Vec<(Option<ProfileId>, String)> = v.wb.state.library.profiles.iter().map(|p| (Some(p.id), p.display_name())).collect();
    let fallback = if d.profile.name.is_empty() { "choose…".to_string() } else { format!("{} (not in the library)", d.profile.name) };
    let source_row = match &d.source {
        TileSource::SemanticModel { target } => grid_row(
            "Model",
            h_flex()
                .gap_2()
                .child(crate::kit::icon(crate::kit::ph::CUBE).text_color(theme.accent))
                .child(div().text_sm().child(format!("{} · {}", target.model(), target.host_label())))
                .child(note("DAX, through the Fabric panel's sign-in", cx)),
        ),
        _ => {
            let defaults: Vec<(ProfileId, Option<String>)> = v.wb.state.library.profiles.iter().map(|p| (p.id, p.database.clone())).collect();
            grid_row(
                "Connection",
                dropdown("tile-profile", "tile connection", profiles, &profile, fallback, 440., move |v, pid| {
                    let db = defaults.iter().find(|(id, _)| Some(*id) == pid).and_then(|(_, db)| db.clone());
                    if let Dialog::TileEditor { draft, profile, .. } = &mut v.wb.state.dialog {
                        *profile = pid;
                        if draft.database.is_none() {
                            draft.database = db;
                        }
                    }
                }, cx),
            )
        }
    };
    let kinds = h_flex().gap_1().children(TileKind::ALL.into_iter().enumerate().map(|(i, k)| {
        Button::new(("tile-kind", i)).small().label(k.label()).accessibility_label(format!("tile kind {}", k.key())).selected(d.kind == k).on_click(cx.listener(move |v, _, _, cx| {
            if let Dialog::TileEditor { draft, .. } = &mut v.wb.state.dialog {
                draft.kind = k;
            }
            cx.notify();
        }))
    }));
    let sizes = h_flex().gap_1().children(TileSize::ALL.into_iter().enumerate().map(|(i, s)| {
        Button::new(("tile-size", i)).small().label(s.label()).accessibility_label(format!("tile size {}", s.key())).selected(d.size == s).on_click(cx.listener(move |v, _, _, cx| {
            if let Dialog::TileEditor { draft, .. } = &mut v.wb.state.dialog {
                draft.size = s;
            }
            cx.notify();
        }))
    }));
    let interval = dropdown("tile-interval", "tile interval", intervals(), &d.interval_secs, cobalt_core::interval_label(d.interval_secs), 120., |v, secs| {
        if let Dialog::TileEditor { draft, .. } = &mut v.wb.state.dialog {
            draft.interval_secs = secs;
        }
    }, cx);
    let ok = profile.is_some() && !d.sql.trim().is_empty();
    let mono = theme.mono_font_family.clone();
    card(v, if is_edit { "Edit tile" } else { "New tile" }, 620., window, cx)
        .child(
            v_flex()
                .gap_2()
                .child(grid_row("Title", Input::new(&title_box).aria_label("tile title")))
                .child(source_row)
                .when_some(db_box, |el, (b, _)| el.child(grid_row("Database", Input::new(&b).aria_label("tile database"))))
                .child(grid_row("Query", div().font_family(mono).child(Textarea::new(&sql_box).aria_label("tile query"))))
                .child(grid_row("Show as", h_flex().gap_2().child(kinds).when(d.kind == TileKind::Chart, |el| el.child(note("the chart's settings are on the tile (the sliders button)", cx)))))
                .child(grid_row("Refresh", h_flex().gap_2().child(interval).child(div().text_sm().text_color(theme.muted_foreground).child("Size")).child(sizes))),
        )
        .child(
            buttons()
                .child(crate::dialogs::choice(v, "tile-save", if is_edit { "&Save" } else { "&Add" }, ok, |v, window, cx| tile_save(v, window, cx), cx).primary())
                .child(cancel_button(v, cx))
                .when(!ok, |el| el.child(note("pick a connection and write a query", cx))),
        )
        .into_any_element()
}

/// Save or add the tile (Enter too), when it has a connection and a query.
pub fn tile_save(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) {
    let ok = matches!(&v.wb.state.dialog, Dialog::TileEditor { draft, profile, .. } if profile.is_some() && !draft.sql.trim().is_empty());
    if !ok {
        return;
    }
    let Dialog::TileEditor { tab_index, tile, mut draft, profile } = std::mem::take(&mut v.wb.state.dialog) else { return };
    if let Some(p) = profile.and_then(|id| v.wb.state.library.profile(id).cloned()) {
        draft.profile = dashboard::profile_ref(&p);
    }
    if draft.title.trim().is_empty() {
        draft.title = "Tile".into();
    }
    v.op(
        |s, c| match tile {
            Some(k) => dashboard::update_tile(s, c, tab_index, k, draft),
            None => {
                dashboard::add_tile(s, c, tab_index, draft);
            }
        },
        cx,
    );
    closed(v, window, cx);
}

// ---- Pin to dashboard ----

pub fn pin_tile(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) -> AnyElement {
    let Dialog::PinTile { title, target, interval_secs, kind, .. } = &v.wb.state.dialog else { unreachable!() };
    let (title, target, interval_secs, kind) = (title.clone(), *target, *interval_secs, *kind);
    let (title_box, title_new) = text(v, "pin-title", &title, "", window, cx);
    if let (Some(t), Dialog::PinTile { title, .. }) = (title_new, &mut v.wb.state.dialog) {
        *title = t;
    }
    let mut dashboards: Vec<(Option<usize>, String)> = vec![(None, "a new dashboard".into())];
    dashboards.extend(v.wb.state.tabs.iter().enumerate().filter(|(_, t)| t.is_dashboard()).map(|(i, t)| (Some(i), t.dashboard.as_deref().map(|d| d.file.title.clone()).unwrap_or_else(|| t.title.clone()))));
    let target_dd = dropdown("pin-target", "pin target", dashboards, &target, "a new dashboard".into(), 300., |v, t| {
        if let Dialog::PinTile { target, .. } = &mut v.wb.state.dialog {
            *target = t;
        }
    }, cx);
    let kinds = h_flex().gap_1().children(TileKind::ALL.into_iter().enumerate().map(|(i, k)| {
        Button::new(("pin-kind", i)).small().label(k.label()).accessibility_label(format!("pin kind {}", k.key())).selected(kind == k).on_click(cx.listener(move |v, _, _, cx| {
            if let Dialog::PinTile { kind, .. } = &mut v.wb.state.dialog {
                *kind = k;
            }
            cx.notify();
        }))
    }));
    let interval = dropdown("pin-interval", "pin interval", intervals(), &interval_secs, cobalt_core::interval_label(interval_secs), 120., |v, secs| {
        if let Dialog::PinTile { interval_secs, .. } = &mut v.wb.state.dialog {
            *interval_secs = secs;
        }
    }, cx);
    card(v, "Pin to dashboard", 460., window, cx)
        .child(note("The tab's query runs on its connection as a tile, refreshed on the interval; the chart settings come along.", cx))
        .child(
            v_flex()
                .gap_2()
                .child(grid_row("Title", Input::new(&title_box).aria_label("pin title")))
                .child(grid_row("Dashboard", target_dd))
                .child(grid_row("Show as", kinds))
                .child(grid_row("Refresh", interval)),
        )
        .child(buttons().child(crate::dialogs::choice(v, "pin-ok", "&Pin", true, |v, window, cx| pin_ok(v, window, cx), cx).primary()).child(cancel_button(v, cx)))
        .into_any_element()
}

pub fn pin_ok(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) {
    let Dialog::PinTile { tab_index, set, title, target, interval_secs, kind } = std::mem::take(&mut v.wb.state.dialog) else { return };
    let from = v.wb.state.active_tab;
    v.op(|s, c| dashboard::pin(s, c, tab_index, set, title, target, interval_secs, kind), cx);
    // a dashboard in its own window shows the tile there: stay on the query
    if v.wb.state.active().is_some_and(|t| crate::popout::is_out(v, t.id, crate::popout::Kind::Dashboard)) {
        v.wb.state.active_tab = from;
    }
    closed(v, window, cx);
}
