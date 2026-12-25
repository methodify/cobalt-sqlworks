//! The History pane: past runs, searchable, starred ones kept by Clear. Its `HistoryAction`s
//! are handled by `ops::history_action`, as in the egui pane.

use super::{eff, header, icon_button, input_el, pane, Eff, Menu};
use crate::app::CobaltView;
use crate::kit::{self, ph};
use cobalt_workbench::actions::HistoryAction;
use cobalt_workbench::ops;
use cobalt_workbench::state::fmt_count;
use gpui_kit::component::{h_flex, menu::ContextMenuExt as _, tooltip::Tooltip, v_flex, ActiveTheme as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;
use std::rc::Rc;

fn act(a: HistoryAction) -> Eff {
    eff(move |v, window, cx| {
        let a = a.clone();
        super::run_op(v, window, cx, |s, c| ops::history_action(s, c, a));
    })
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
                super::run_op(v, window, cx, |s, c| ops::history_action(s, c, HistoryAction::Refresh));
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
        let ((), toasts) = v.wb.with_cx(ops::refresh_history);
        v.add_toasts(toasts);
    }
    out.push(input_el(&input, "history search"));

    let weak = cx.entity().downgrade();
    let state = &v.wb.state;
    let mut items: Vec<AnyElement> = Vec::new();
    for (i, e) in state.history.entries.iter().enumerate() {
        let selected = state.history.selected == Some(e.id);
        let first_line: String = e.sql.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with("--") && !l.starts_with("//")).unwrap_or("").chars().take(90).collect();
        let (icon, color) = match e.status.as_str() {
            "success" => (ph::CHECK_CIRCLE, theme.success),
            "error" => (ph::X_CIRCLE, theme.danger),
            "cancelled" => (ph::PROHIBIT, theme.warning),
            _ => (ph::CIRCLE_NOTCH, theme.muted_foreground),
        };
        let mut meta = e.agent.as_ref().map(|a| format!("agent {a} · ")).unwrap_or_default();
        meta.push_str(&e.server);
        if let Some(db) = &e.database {
            meta.push_str(&format!(" · {db}"));
        }
        meta.push_str(&format!(" · {}", ops::history_time_ago(e.started)));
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
