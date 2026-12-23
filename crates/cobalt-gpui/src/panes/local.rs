//! The Local pane: the in-process engine's tables (results, files and Delta folders, scratch
//! tables, OneLake tables, database-file tables, tables made by statements) with what each
//! costs, and what to do with one. Actions go through `ops::local_action`, as in egui.

use super::{eff, header, icon_button, input_el, list, pane, para, run_op, text_button, Line, Menu, Row};
use crate::app::CobaltView;
use crate::kit::ph;
use cobalt_workbench::actions::LocalAction;
use cobalt_local::{TableInfo, TableSource};
use cobalt_workbench::{localq, ops};
use gpui_kit::component::{menu::{DropdownMenu as _, PopupMenuItem}, ActiveTheme as _};
use gpui_kit::*;

fn icon_of(t: &TableInfo) -> &'static str {
    match t.source {
        TableSource::Result { .. } => ph::TABLE,
        TableSource::File { ref path } => {
            if path.is_dir() {
                ph::FOLDER_OPEN
            } else {
                ph::FILE
            }
        }
        TableSource::Scratch { .. } => ph::ARCHIVE,
        TableSource::OneLake { .. } => ph::CLOUD,
        TableSource::Sqlite { .. } | TableSource::DuckDb { .. } | TableSource::Bacpac { .. } => ph::FILE_SQL,
        TableSource::Statement => ph::CODE,
    }
}

/// `ops::local_action` with `a`, then the tab strip brought up to date.
fn act(make: impl Fn() -> LocalAction + 'static) -> super::Eff {
    eff(move |v, window, cx| {
        let a = make();
        run_op(v, window, cx, |s, c| ops::local_action(s, c, a));
    })
}

pub fn render(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) -> AnyElement {
    let theme = cx.theme().clone();
    let tables = v.wb.local.tables();
    let weak = cx.entity().downgrade();
    let register = icon_button("local-register", ph::FILE_ARROW_UP, "local register", "Register a file or a Delta folder as a local table…", true, eff(|_, _, _| {}), cx).on_click(crate::kit::invoke_opens).dropdown_menu(move |menu, _, _| {
        let (w1, w2) = (weak.clone(), weak.clone());
        menu.item(PopupMenuItem::new("A file (Parquet, CSV, JSON lines, Arrow)…").on_click(move |_, window, cx| {
            let _ = w1.update(cx, |v, cx| run_op(v, window, cx, |s, c| ops::local_action(s, c, LocalAction::RegisterFile)));
        }))
        .item(PopupMenuItem::new("A Delta folder…").on_click(move |_, window, cx| {
            let _ = w2.update(cx, |v, cx| run_op(v, window, cx, |s, c| ops::local_action(s, c, LocalAction::RegisterDelta)));
        }))
    });
    let buttons = vec![
        icon_button("local-new-query", ph::LIGHTNING, "local new query", "New local query (SQL over these tables)", true, act(|| LocalAction::Query(None)), cx).into_any_element(),
        register.into_any_element(),
        icon_button("local-refresh", ph::ARROWS_CLOCKWISE, "Refresh the list and every Local tab's completion", "Refresh the list and every Local tab's completion", true, act(|| LocalAction::Refresh), cx).into_any_element(),
    ];
    let mut out = vec![header("Local tables", buttons, cx)];

    let memory: u64 = tables.iter().filter_map(|t| t.memory_bytes).map(|b| b as u64).sum();
    let scratch = tables.iter().filter(|t| matches!(t.source, TableSource::Scratch { .. })).count();
    let mut summary = format!("{} tables · {} in memory", tables.len(), super::fmt_bytes(memory));
    if scratch > 0 {
        summary.push_str(&format!(" · {scratch} scratch"));
    }
    out.push(
        div()
            .id("local-summary")
            .px_2()
            .pb_1()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(summary)
            .tooltip(|w, cx| gpui_kit::component::tooltip::Tooltip::new("Result tables share their tab's memory (nothing is copied); files and scratch tables are read from disk when queried. DataFusion 53 in-process.").build(w, cx))
            .into_any_element(),
    );
    if tables.is_empty() {
        out.push(para("Nothing here yet. Every result set of every tab becomes a local table named after its tab the moment it starts arriving. Drop a Parquet, CSV, JSON lines or Arrow file, or a Delta folder, on the window to query it in place; Save as local table on a result keeps it across sessions.", cx));
        out.push(div().px_2().child(text_button("local-empty-new", "New local query", "New local query", act(|| LocalAction::Query(None)), cx)).into_any_element());
        return pane(out);
    }
    let current = v.wb.state.local_filter.clone();
    let (input, typed) = super::bound_input(v, "local", "Filter tables and columns", &current, window, cx);
    if let Some(t) = typed {
        v.wb.state.local_filter = t;
    }
    out.push(input_el(&input, "local filter"));

    let state = &v.wb.state;
    let filter = state.local_filter.trim().to_lowercase();
    let active_local = state.active().map(|t| t.local.is_some()).unwrap_or(false);
    let mut lines = Vec::new();
    for (g, (title, hint)) in localq::LOCAL_GROUPS.iter().enumerate() {
        let rows: Vec<usize> = (0..tables.len())
            .filter(|&i| localq::local_group(&tables[i]) == g)
            .filter(|&i| filter.is_empty() || tables[i].name.to_lowercase().contains(&filter) || tables[i].columns.iter().any(|c| c.name.to_lowercase().contains(&filter)))
            .collect();
        if rows.is_empty() {
            continue;
        }
        lines.push(Line::Section { text: title.to_uppercase(), count: Some(rows.len().to_string()), tip: Some(hint.to_string()) });
        for i in rows {
            let t = &tables[i];
            let name = t.name.clone();
            let expanded = state.local_expanded.contains(&name);
            let is_result = matches!(t.source, TableSource::Result { .. });
            let is_scratch = matches!(t.source, TableSource::Scratch { .. });
            let forget = localq::local_forget_label(t);
            let n = || name.clone();
            let mut menu = vec![Menu::item("Query (new Local tab)", act({ let n = n(); move || LocalAction::Query(Some(n.clone())) }))];
            if active_local {
                menu.push(Menu::item("Insert name into editor", act({ let n = n(); move || LocalAction::InsertName(n.clone()) })));
            }
            menu.push(Menu::item("Explore (pivot builder, no SQL)", act({ let n = n(); move || LocalAction::Explore(n.clone()) })));
            menu.push(Menu::item("Diff with…", act({ let n = n(); move || LocalAction::Diff(n.clone()) })));
            menu.push(Menu::Sep);
            if !is_scratch {
                menu.push(Menu::item("Save as scratch table… (kept across sessions)", act({ let n = n(); move || LocalAction::SaveScratch(n.clone()) })));
                menu.push(Menu::item("Rename…", act({ let n = n(); move || LocalAction::Rename(n.clone()) })));
            }
            if is_result {
                menu.push(Menu::item("Reveal the tab", act({ let n = n(); move || LocalAction::Reveal(n.clone()) })));
            }
            menu.push(Menu::item("Copy name", act({ let n = n(); move || LocalAction::CopyName(n.clone()) })));
            menu.push(Menu::Sep);
            menu.push(Menu::danger(forget, act({ let n = n(); move || LocalAction::Forget(n.clone()) })));
            lines.push(Line::Row(Row {
                chevron: Some(expanded),
                icon: Some(icon_of(t)),
                icon_color: if t.live { Some(theme.primary) } else { Some(theme.muted_foreground) },
                detail: Some(localq::local_detail(t)),
                spinner: t.live,
                tip: Some(format!("{}\nDouble-click: a Local query tab over it. Drag a column name into the editor from the Servers tree's Local root.", localq::local_source_text(t))),
                click: Some(act({ let n = n(); move || LocalAction::Toggle(n.clone()) })),
                dbl: Some(act({ let n = n(); move || LocalAction::Query(Some(n.clone())) })),
                menu,
                ..Row::tree(0, "local table", name.clone())
            }));
            if expanded {
                for c in &t.columns {
                    if !filter.is_empty() && !t.name.to_lowercase().contains(&filter) && !c.name.to_lowercase().contains(&filter) {
                        continue;
                    }
                    let cn = c.name.clone();
                    let mut menu = vec![Menu::item("Copy name", act({ let cn = cn.clone(); move || LocalAction::CopyName(cn.clone()) }))];
                    if active_local {
                        menu.push(Menu::item("Insert name into editor", act({ let cn = cn.clone(); move || LocalAction::InsertName(cn.clone()) })));
                    }
                    lines.push(Line::Row(Row { icon: Some(ph::COLUMNS), icon_color: Some(theme.muted_foreground), detail: Some(c.sql_type.to_string()), menu, ..Row::tree(1, "column", cn) }));
                }
            }
        }
    }
    out.push(list("local-tables", lines, cx));
    pane(out)
}
