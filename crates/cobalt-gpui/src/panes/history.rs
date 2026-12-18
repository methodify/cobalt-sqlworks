//! The History pane: past runs, searchable, starred ones kept by Clear. The egui pane raises
//! `HistoryAction`s handled by `history_action` in `cobalt-app/src/ui/shell.rs`; that handling
//! is copied here (`act`).

use super::{eff, header, icon_button, input_el, pane, Eff, Menu};
use crate::app::CobaltView;
use crate::kit::{self, ph};
use cobalt_workbench::ops;
use cobalt_workbench::state::{fmt_count, AppState};
use gpui_kit::component::{h_flex, menu::ContextMenuExt as _, tooltip::Tooltip, v_flex, ActiveTheme as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;
use std::rc::Rc;

#[derive(Debug, Clone)]
enum HistoryAction {
    Refresh,
    OpenInTab(i64),
    Run(i64),
    Star(i64, bool),
    Delete(i64),
    ClearAll,
    Copy(String),
}

// TODO(shared): a copy of `history_action` in `cobalt-app/src/ui/shell.rs`.
fn apply(state: &mut AppState, cx: &ops::Ctx, a: HistoryAction) {
    use HistoryAction as H;
    match a {
        H::Refresh => ops::refresh_history(state, cx),
        H::OpenInTab(id) | H::Run(id) => {
            let run = matches!(a, H::Run(_));
            if let Some(e) = state.history.entries.iter().find(|e| e.id == id).cloned() {
                // TODO(deps): local time (chrono::Local) once cobalt-gpui depends on chrono
                let title = format!("History {}", e.started.format("%m-%d %H:%M"));
                let profile = e.profile_id.filter(|p| state.library.profile(*p).is_some());
                ops::new_query_tab(state, cx, profile, e.database.clone(), Some((title, e.sql.clone())), run && profile.is_some());
            }
        }
        H::Star(id, on) => {
            let _ = cx.store.set_starred(id, on);
            state.history.loaded = false;
        }
        H::Delete(id) => {
            let _ = cx.store.delete_history(id);
            state.history.loaded = false;
        }
        H::ClearAll => {
            let _ = cx.store.clear_history(true);
            state.history.loaded = false;
        }
        H::Copy(s) => {
            cx.host.copy_text(s);
            state.flash("Copied");
        }
    }
}

fn act(a: HistoryAction) -> Eff {
    eff(move |v, window, cx| {
        let a = a.clone();
        super::run_op(v, window, cx, |s, c| apply(s, c, a));
    })
}

/// "3 min ago" from seconds since the Unix epoch.
fn time_ago(t: i64, started: &str) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(t);
    let d = now - t;
    if d < 60 {
        "just now".into()
    } else if d < 3600 {
        format!("{} min ago", d / 60)
    } else if d < 86400 {
        format!("{} h ago", d / 3600)
    } else if d < 7 * 86400 {
        format!("{} d ago", d / 86400)
    } else {
        started.to_string()
    }
}

pub fn render(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) -> AnyElement {
    let theme = cx.theme().clone();
    let starred_only = v.wb.state.history.starred_only;
    let buttons = vec![
        icon_button("history-clear", ph::TRASH, "Clear history (keeps starred)", "Clear history (keeps starred)", true, act(HistoryAction::ClearAll), cx).into_any_element(),
        icon_button(
            "history-starred",
            ph::STAR,
            "Starred only",
            "Starred only",
            true,
            eff(|v, window, cx| {
                v.wb.state.history.starred_only = !v.wb.state.history.starred_only;
                super::run_op(v, window, cx, |s, c| apply(s, c, HistoryAction::Refresh));
            }),
            cx,
        )
        .when(starred_only, |b| b.text_color(theme.warning))
        .into_any_element(),
        icon_button("history-refresh", ph::ARROWS_CLOCKWISE, "Refresh", "Refresh", true, act(HistoryAction::Refresh), cx).into_any_element(),
    ];
    let mut out = vec![header("History", buttons, cx)];
    let current = v.wb.state.history.query.clone();
    let (input, typed) = super::bound_input(v, "history", "Search history", &current, window, cx);
    let mut refresh = !v.wb.state.history.loaded;
    if let Some(t) = typed {
        v.wb.state.history.query = t;
        refresh = true;
    }
    if refresh {
        // during drawing: no notify (the list below reads the fresh entries)
        let ((), toasts) = v.wb.with_cx(|s, c| ops::refresh_history(s, c));
        v.add_toasts(toasts);
    }
    out.push(input_el(&input, "history search"));

    let weak = cx.entity().downgrade();
    let state = &v.wb.state;
    let mut items: Vec<AnyElement> = Vec::new();
    for (i, e) in state.history.entries.iter().enumerate() {
        let selected = state.history.selected == Some(e.id);
        let first_line: String = e.sql.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with("--")).unwrap_or("").chars().take(90).collect();
        let (icon, color) = match e.status.as_str() {
            "success" => (ph::CHECK_CIRCLE, theme.success),
            "error" => (ph::X_CIRCLE, theme.danger),
            "cancelled" => (ph::PROHIBIT, theme.warning),
            _ => (ph::CIRCLE_NOTCH, theme.muted_foreground),
        };
        let mut meta = e.server.to_string();
        if let Some(db) = &e.database {
            meta.push_str(&format!(" · {db}"));
        }
        meta.push_str(&format!(" · {}", time_ago(e.started.timestamp(), &e.started.format("%Y-%m-%d %H:%M").to_string())));
        if let Some(ms) = e.duration_ms {
            meta.push_str(&format!(" · {:.2}s", ms as f64 / 1000.0));
        }
        if let Some(rows) = e.rows {
            meta.push_str(&format!(" · {} rows", fmt_count(rows as u64)));
        }
        let id = e.id;
        let starred = e.starred;
        let mut tip: String = e.sql.chars().take(1500).collect();
        if let Some(err) = &e.error {
            tip.push_str(&format!("\n\n{err}"));
        }
        let menu = Rc::new(vec![
            Menu::item("Open in new tab", act(HistoryAction::OpenInTab(id))),
            Menu::item("Open and run", act(HistoryAction::Run(id))),
            Menu::item("Copy SQL", act(HistoryAction::Copy(e.sql.clone()))),
            Menu::item(if starred { "Unstar" } else { "Star" }, act(HistoryAction::Star(id, !starred))),
            Menu::Sep,
            Menu::danger("Delete", act(HistoryAction::Delete(id))),
        ]);
        let w = weak.clone();
        let open = act(HistoryAction::OpenInTab(id));
        let run = act(HistoryAction::Run(id));
        let star = act(HistoryAction::Star(id, !starred));
        let card = v_flex()
            .id(("history", i))
            .role(Role::Button)
            .aria_label(format!("history {first_line}"))
            .when(selected, |d| d.aria_selected(true))
            .test_support()
            .mx_1()
            .px_2()
            .py_1()
            .gap_0p5()
            .rounded(px(4.))
            .flex_shrink_0()
            .bg(if selected { theme.list_active } else { theme.sidebar })
            .hover(|s| s.bg(theme.list_hover))
            .child(
                h_flex()
                    .gap_1()
                    .overflow_hidden()
                    .child(kit::icon(icon).text_color(color))
                    .child(div().min_w_0().truncate().font_family(theme.mono_font_family.clone()).text_xs().text_color(theme.foreground).child(first_line.clone())),
            )
            .child(
                h_flex()
                    .gap_1()
                    .child(div().flex_1().min_w_0().truncate().text_size(px(10.5)).text_color(theme.muted_foreground).child(meta))
                    .child(
                        div()
                            .id(("history-run", i))
                            .role(Role::Button)
                            .aria_label("history run")
                            .test_support()
                            .text_xs()
                            .text_color(theme.primary)
                            .child(kit::icon(ph::PLAY))
                            .tooltip(|w, cx| Tooltip::new("Open in a new tab and run").build(w, cx))
                            .on_click(cx.listener(move |v, _: &ClickEvent, window, cx| {
                                cx.stop_propagation();
                                run(v, window, cx);
                            })),
                    )
                    .child(
                        div()
                            .id(("history-star", i))
                            .role(Role::Button)
                            .aria_label(if starred { "Unstar" } else { "Star" })
                            .test_support()
                            .text_xs()
                            .text_color(if starred { theme.warning } else { theme.muted_foreground })
                            .child(kit::icon(ph::STAR))
                            .on_click(cx.listener(move |v, _: &ClickEvent, window, cx| {
                                cx.stop_propagation();
                                star(v, window, cx);
                            })),
                    ),
            )
            .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
            .on_click(cx.listener(move |v, e: &ClickEvent, window, cx| {
                if e.click_count() >= 2 {
                    open(v, window, cx);
                } else {
                    v.wb.state.history.selected = Some(id);
                    cx.notify();
                }
            }))
            .context_menu(move |m, window, cx| super::build_menu(m, &menu, &w, window, cx));
        items.push(card.into_any_element());
    }
    if state.history.entries.is_empty() && state.history.loaded {
        items.push(div().w_full().pt_3().flex().justify_center().text_sm().text_color(theme.muted_foreground).child("No history yet").into_any_element());
    }
    out.push(v_flex().id("history-list").flex_1().min_h_0().overflow_y_scroll().gap_0p5().pt_1().pb_8().children(items).into_any_element());
    pane(out)
}
