//! The Messages pane: what the server said, selectable, with a jump to the line a message is
//! about, the folder of an exported file, and `SET STATISTICS IO/TIME` output as tables.

use crate::app::CobaltView;
use crate::kit::{icon, ph};
use cobalt_core::{RunId, TabId};
use cobalt_plan::{Statistics, TableIo};
use cobalt_workbench::actions::ResultsAction;
use cobalt_workbench::ops;
use cobalt_workbench::state::fmt_count;
use gpui_kit::base::{SelectableText, TextSelection};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Selectable as _, Sizable as _, Theme};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::HashMap;
use std::sync::Arc;

/// Each message is an element of its own, so a script that prints without end shows its last ones,
/// after the first errors before them (Copy all has every message).
const SHOWN: usize = 1_000;
const EARLIER_ERRORS: usize = 200;

#[derive(Default)]
pub struct State {
    panes: HashMap<TabId, Pane>,
}

struct Pane {
    scroll: ScrollHandle,
    focus: FocusHandle,
    /// The run drawn last time, its messages, and whether it was live then.
    run: Option<RunId>,
    seen: usize,
    live: bool,
}

/// Every message, as text.
fn all_text(v: &CobaltView, tab: TabId) -> String {
    let run = v.wb.state.tab_index(tab).and_then(|i| v.wb.state.tabs[i].run.as_ref());
    run.map(|r| r.messages.iter().map(|m| m.text.as_str()).collect::<Vec<_>>().join("\n")).unwrap_or_default()
}

fn copy_all(v: &mut CobaltView, tab: TabId, cx: &mut Context<CobaltView>) {
    let text = all_text(v, tab);
    cx.write_to_clipboard(ClipboardItem::new_string(text));
    v.wb.state.flash("Copied all messages");
    cx.notify();
}

/// The pane for tab `i`. `jump`: the tab has an editor, so a message can go to its line.
pub fn render(v: &mut CobaltView, i: usize, jump: bool, cx: &mut Context<CobaltView>) -> AnyElement {
    let theme = cx.theme().clone();
    let open: Vec<TabId> = v.wb.state.tabs.iter().map(|t| t.id).collect();
    v.messages_ui.panes.retain(|t, _| open.contains(t));
    let t = &mut v.wb.state.tabs[i];
    let tab = t.id;
    let Some(run) = t.run.as_mut() else { return div().into_any_element() };
    // the statistics are parsed again only when messages arrive
    let n = run.messages.len();
    if run.stats.as_ref().is_none_or(|(seen, _)| *seen != n) {
        run.stats = Some((n, Arc::new(cobalt_plan::parse_statistics(run.messages.iter().filter(|m| !m.is_error).map(|m| m.text.as_str())))));
    }
    let stats = run.stats.as_ref().map(|(_, s)| s.clone()).filter(|s| !s.is_empty());
    let table = run.show_stats && stats.is_some();
    let (run_id, live) = (run.id, run.is_live());
    let errors = run.messages.iter().filter(|m| m.is_error).count();

    let pane = v.messages_ui.panes.entry(tab).or_insert_with(|| Pane { scroll: ScrollHandle::new(), focus: cx.focus_handle(), run: None, seen: 0, live: false });
    // follow a live run's messages, unless you scrolled up to read
    let at_end = pane.scroll.offset().y <= -pane.scroll.max_offset().y + px(8.);
    if pane.run != Some(run_id) {
        pane.scroll.set_offset(point(px(0.), px(0.)));
        if live {
            pane.scroll.scroll_to_bottom();
        }
    } else if n > pane.seen && (live || pane.live) && at_end && !table {
        pane.scroll.scroll_to_bottom();
    }
    (pane.run, pane.seen, pane.live) = (Some(run_id), n, live);
    let (scroll, focus) = (pane.scroll.clone(), pane.focus.clone());

    let mut bar = h_flex().h(px(26.)).px_2().gap_1().flex_shrink_0().text_xs();
    if stats.is_some() {
        let choose = |id: &'static str, label: String, on: bool, cx: &mut Context<CobaltView>| {
            Button::new(id).xsmall().ghost().selected(table == on).label(label).on_click(cx.listener(move |v, _, _, cx| {
                if let Some(r) = v.wb.state.tab_index(tab).and_then(|i| v.wb.state.tabs[i].run.as_mut()) {
                    r.show_stats = on;
                }
                cx.notify();
            }))
        };
        // an error is not in the table, so say that there is one
        let text = if errors > 0 { format!("Text ({errors} error{})", if errors == 1 { "" } else { "s" }) } else { "Text".into() };
        bar = bar.child(choose("messages-text", text, false, cx).accessibility_label("messages as text")).child(choose("messages-stats", "Statistics".into(), true, cx).accessibility_label("statistics table"));
    }
    bar = bar.child(div().flex_1()).when(n > 0, |b| {
        b.child(Button::new("messages-copy").xsmall().ghost().accessibility_label("copy all messages").child(icon(ph::COPY)).child("Copy all").on_click(cx.listener(move |v, _, _, cx| copy_all(v, tab, cx))))
    });

    let body = match stats.filter(|_| table) {
        Some(st) => statistics(&st, &theme),
        None => lines(v, i, jump, scroll, focus, &theme, cx),
    };
    v_flex().flex_1().min_h_0().min_w_0().child(bar).child(body).into_any_element()
}

fn lines(v: &CobaltView, i: usize, jump: bool, scroll: ScrollHandle, focus: FocusHandle, theme: &Theme, cx: &mut Context<CobaltView>) -> AnyElement {
    let t = &v.wb.state.tabs[i];
    let tab = t.id;
    let msgs = t.run.as_ref().map(|r| r.messages.as_slice()).unwrap_or_default();
    // an Explore tab wrote its own query: the batches in it say nothing to you
    let all: Vec<_> = msgs.iter().enumerate().filter(|(_, m)| jump || !m.is_batch_header).collect();
    let (earlier, last) = all.split_at(all.len().saturating_sub(SHOWN));
    let shown: Vec<_> = earlier.iter().filter(|(_, m)| m.is_error).take(EARLIER_ERRORS).chain(last).copied().collect();
    let skipped = all.len() - shown.len();
    let rows: Vec<AnyElement> = shown
        .into_iter()
        .map(|(k, m)| {
            let color = if m.is_error { theme.danger } else if m.is_batch_header { theme.muted_foreground } else { theme.foreground };
            let line = m.line.filter(|_| jump);
            let label = match line {
                Some(l) => format!("message, line {l}: {}", m.text),
                None => format!("message: {}", m.text),
            };
            let text = SelectableText::new(("message-text", k), m.text.clone()).document_order(k as u64).selection_color(theme.selection);
            div()
                .id(("message", k))
                .role(if line.is_some() { Role::Button } else { Role::ListItem })
                .aria_label(label)
                .test_support()
                .flex_shrink_0()
                .text_color(color)
                .when_some(line, |d, l| {
                    d.cursor_pointer()
                        .when(m.is_error, |d| d.underline())
                        .hover(|s| s.bg(theme.list_hover))
                        .tooltip(move |w, cx| Tooltip::new(format!("Go to line {l}")).build(w, cx))
                        .on_click(cx.listener(move |v, _, window, cx| {
                            // the end of a drag that selected text is not a click
                            if TextSelection::has_selection(window, cx) {
                                return;
                            }
                            if let Some(i) = v.wb.state.tab_index(tab) {
                                v.op(|s, c| ops::results_action(s, c, i, ResultsAction::JumpToLine(l)), cx);
                            }
                        }))
                })
                .child(text)
                .when_some(m.path.clone(), |d, path| {
                    d.child(
                        h_flex().child(Button::new(("message-folder", k)).xsmall().outline().accessibility_label("open export folder").child(icon(ph::FOLDER_OPEN)).child("Open folder").on_click(cx.listener(move |v, _, _, cx| {
                            // the file is selected in its folder; once it is gone, the folder opens
                            if path.exists() {
                                cx.reveal_path(&path);
                            } else if let Some(dir) = path.parent().filter(|d| d.exists()) {
                                cx.open_with_system(dir);
                            } else {
                                v.wb.state.flash("That folder is gone");
                                cx.notify();
                            }
                        }))),
                    )
                })
                .into_any_element()
        })
        .collect();
    let empty = rows.is_empty();
    let live = t.is_running();
    let (host, on_down) = (cx.weak_entity(), focus.clone());
    v_flex()
        .id("messages")
        .role(Role::List)
        .aria_label("messages")
        .test_support()
        // Ctrl+C copies the selection when the keyboard is here, not in the editor
        .track_focus(&focus)
        .on_mouse_down(MouseButton::Left, move |_, window, cx| window.focus(&on_down, cx))
        .flex_1()
        .min_h_0()
        .px_2()
        .pb_2()
        .gap_1()
        .overflow_y_scroll()
        .track_scroll(&scroll)
        .text_size(px(v.wb.settings.appearance.grid_font_size))
        .font_family(crate::fonts::mono())
        .when(skipped > 0, |d| d.child(div().flex_shrink_0().text_color(theme.muted_foreground).child(format!("{} earlier messages are not shown. Copy all includes them.", fmt_count(skipped as u64)))))
        .children(rows)
        .when(empty && !live, |d| d.child(div().text_color(theme.muted_foreground).child("No messages.")))
        .context_menu(move |menu, window, cx| {
            let selected = TextSelection::selected_text(window, cx);
            let host = host.clone();
            menu.when(!selected.is_empty(), |m| m.item(PopupMenuItem::new("Copy").on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(selected.clone())))))
                .item(PopupMenuItem::new("Copy all").on_click(move |_, _, cx| {
                    let _ = host.update(cx, |v, cx| copy_all(v, tab, cx));
                }))
        })
        .into_any_element()
}

const COLUMNS: [&str; 7] = ["Table", "Scans", "Logical reads", "Physical reads", "Read-ahead", "LOB logical", "LOB physical"];
const NAME_W: f32 = 240.;
const NUM_W: f32 = 105.;

/// `SET STATISTICS IO/TIME`: the totals, all statements by table, then each statement.
fn statistics(st: &Statistics, theme: &Theme) -> AnyElement {
    let ms = |v: Option<u64>| v.map(|v| format!("{} ms", fmt_count(v))).unwrap_or_else(|| "–".into());
    let count = st.statements.len();
    let title = |text: String, muted: bool| {
        let label = SharedString::from(text.clone());
        div().id(label.clone()).role(Role::ListItem).aria_label(label).test_support().flex_shrink_0().when(muted, |d| d.text_color(theme.muted_foreground)).child(text)
    };
    let mut col = v_flex()
        .id("statistics")
        .role(Role::Table)
        .aria_label("statistics")
        .test_support()
        .flex_1()
        .min_h_0()
        .overflow_scroll()
        .px_2()
        .pb_2()
        .gap_2()
        .text_xs()
        .child(title(format!("{count} statement{} · CPU {} · elapsed {}", if count == 1 { "" } else { "s" }, ms(Some(st.total_cpu_ms())), ms(Some(st.total_elapsed_ms()))), false).font_weight(FontWeight::SEMIBOLD));
    if count > 1 {
        let all = st.by_table();
        if !all.is_empty() {
            col = col.child(title("All statements, by table".into(), true)).child(table(0, &all, theme));
        }
    }
    for (i, s) in st.statements.iter().enumerate() {
        let compile = s.compile_elapsed_ms.filter(|v| *v > 0).map(|v| format!(" · compile {}", ms(Some(v)))).unwrap_or_default();
        col = col.child(title(format!("Statement {} · CPU {} · elapsed {}{compile} · {} logical reads", i + 1, ms(s.cpu_ms), ms(s.elapsed_ms), fmt_count(s.logical_reads())), false));
        if !s.tables.is_empty() {
            col = col.child(table(i + 1, &s.tables, theme));
        }
    }
    col.into_any_element()
}

fn table(id: usize, tables: &[TableIo], theme: &Theme) -> impl IntoElement {
    let row = |cells: Vec<String>| {
        h_flex().h(px(20.)).flex_shrink_0().children(cells.into_iter().enumerate().map(|(c, text)| {
            div().px_1().flex_shrink_0().whitespace_nowrap().overflow_hidden().text_ellipsis().w(px(if c == 0 { NAME_W } else { NUM_W })).when(c > 0, |d| d.text_right()).child(text)
        }))
    };
    let width = NAME_W + NUM_W * 6.;
    v_flex()
        .id(("stats-table", id))
        .w(px(width))
        .flex_shrink_0()
        .child(row(COLUMNS.iter().map(|c| c.to_string()).collect()).border_b_1().border_color(theme.border).text_color(theme.muted_foreground).font_weight(FontWeight::SEMIBOLD))
        .children(tables.iter().enumerate().map(|(i, t)| {
            let nums = [t.scan_count, t.logical_reads, t.physical_reads, t.read_ahead_reads, t.lob_logical_reads, t.lob_physical_reads];
            row(std::iter::once(t.table.clone()).chain(nums.iter().map(|v| fmt_count(*v))).collect())
                .id(("stats-row", i))
                .role(Role::Row)
                .aria_label(format!("statistics {}: {} scans, {} logical reads", t.table, t.scan_count, t.logical_reads))
                .test_support()
                .font_family(crate::fonts::mono())
                .when(i % 2 == 1, |d| d.bg(theme.table_even))
        }))
}
