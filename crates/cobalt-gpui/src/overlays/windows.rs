//! The small windows: About, Keyboard shortcuts, What's new (the changelog), the Spark session
//! log, Lakehouse shadows, and the font suggestion card. Ported from `cobalt-app/src/ui/dialogs.rs`
//! (About, Keyboard shortcuts) and `ui/shell.rs` (`font_suggestion`, `shadows_window`,
//! `changelog_window`, `kernel_log_window`).

use super::{floating, handle, note, track_open};
use crate::app::CobaltView;
use crate::kit::{icon, ph};
use cobalt_workbench::commands::COMMANDS;
use cobalt_workbench::kernel::KernelState;
use cobalt_workbench::state::{FontAction, SettingsPatch};
use cobalt_workbench::update;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::text::TextView;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct State {
    about: Win,
    shortcuts: Win,
    changelog: Win,
    kernel_log: Win,
    shadows: Win,
    agents: Win,
    /// The log length last shown (the view follows the end while lines arrive).
    log_len: usize,
    log_scroll: ScrollHandle,
    /// When the shadows window last asked the session for preload progress.
    preload_polled: Option<Instant>,
}

#[derive(Default)]
struct Win {
    focus: Option<FocusHandle>,
    was_open: bool,
}

/// Every open small window, bottom to top.
pub fn render(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) -> Vec<AnyElement> {
    let mut out = Vec::new();
    let mut slot = 0;
    let s = &v.wb.state;
    let flags = [s.about_open, s.shortcuts_open, s.changelog.open, s.kernel.log_open, s.shadows.open, s.agents_open];
    // focus follows each window as it opens and goes back to the editor as it closes
    for (i, open) in flags.into_iter().enumerate() {
        let mut w = std::mem::take(win(&mut v.overlays_ui.windows, i));
        let h = handle(&mut w.focus, cx);
        track_open(v, open, &mut w.was_open, &h, window, cx);
        *win(&mut v.overlays_ui.windows, i) = w;
    }
    if v.wb.state.agents_open {
        out.push(agents(v, slot, cx));
        slot += 1;
    }
    if v.wb.state.shadows.open {
        out.push(shadows(v, slot, cx));
        slot += 1;
    }
    if v.wb.state.kernel.log_open {
        out.push(kernel_log(v, slot, cx));
        slot += 1;
    }
    if v.wb.state.changelog.open {
        out.push(changelog(v, slot, cx));
        slot += 1;
    }
    if v.wb.state.shortcuts_open {
        out.push(shortcuts(v, slot, cx));
        slot += 1;
    }
    if v.wb.state.about_open {
        out.push(about(v, slot, cx));
    }
    out.extend(font_suggestion(v, cx));
    out
}

fn win(st: &mut State, i: usize) -> &mut Win {
    match i {
        0 => &mut st.about,
        1 => &mut st.shortcuts,
        2 => &mut st.changelog,
        3 => &mut st.kernel_log,
        4 => &mut st.shadows,
        _ => &mut st.agents,
    }
}

fn focus_of(w: &Win) -> FocusHandle {
    w.focus.clone().expect("created in render")
}

/// The status bar's **Agent connected**: who is there, what they did, and Stop.
fn agents(v: &mut CobaltView, slot: usize, cx: &mut Context<CobaltView>) -> AnyElement {
    use cobalt_workbench::agents::Outcome;
    let theme = cx.theme().clone();
    let present = v.wb.agents.present();
    let who = if present.is_empty() { "No agent is connected.".to_string() } else { format!("Connected: {}", present.join(", ")) };
    let on = v.wb.settings.agents.enabled;
    let mut list = v_flex().id("agents-list").flex_1().min_h_0().overflow_y_scroll().gap_1().pr_2();
    let done = v.wb.agents.activity();
    if done.is_empty() {
        list = list.child(note("Nothing yet.", cx));
    }
    for (i, a) in done.iter().enumerate() {
        let (glyph, color, text) = match &a.outcome {
            Outcome::Running => (ph::CIRCLE_NOTCH, theme.primary, "running".to_string()),
            Outcome::Done(t) => (ph::CHECK_CIRCLE, theme.success, t.clone()),
            Outcome::Refused(t) => (ph::PROHIBIT, theme.warning, format!("Refused: {t}")),
            Outcome::Failed(t) => (ph::X_CIRCLE, theme.danger, t.clone()),
        };
        let mut head = format!("{} {} · {}", a.at.format("%H:%M:%S"), a.agent, a.tool);
        if !a.connection.is_empty() {
            head.push_str(&format!(" · {}", a.connection));
        }
        if !text.is_empty() {
            head.push_str(&format!(" · {text}"));
        }
        list = list.child(
            v_flex()
                .id(("agent-activity", i))
                .role(Role::ListItem)
                .aria_label(format!("{head} {}", a.what))
                .test_support()
                .text_xs()
                .child(h_flex().gap_1().items_start().child(icon(glyph).text_color(color)).child(div().min_w_0().child(head)))
                .when(!a.what.is_empty(), |d| d.child(div().pl_5().font_family(theme.mono_font_family.clone()).text_color(theme.muted_foreground).child(a.what.clone()))),
        );
    }
    let body = v_flex()
        .flex_1()
        .min_h_0()
        .gap_2()
        .child(
            h_flex().gap_2().child(div().flex_1().text_sm().child(who)).child(Button::new("agents-stop").small().danger().label("Stop").accessibility_label("Stop agents").disabled(!on).tooltip("Disconnect agents and cancel what they run. To let them back in, turn on Settings › Agents › Let coding agents use Cobalt.").on_click(cx.listener(|v, _, _, cx| {
                let mut s = v.wb.settings.clone();
                s.agents.enabled = false;
                v.wb.apply_settings(s);
                cx.notify();
            }))),
        )
        .child(list);
    let focus = focus_of(&v.overlays_ui.windows.agents);
    floating(true, "agents-window", "Coding agents", (620., 420.), slot, &focus, |v| v.wb.state.agents_open = false, body, cx)
}

/// Help › About.
fn about(v: &mut CobaltView, slot: usize, cx: &mut Context<CobaltView>) -> AnyElement {
    let theme = cx.theme().clone();
    let body = v_flex()
        .gap_2()
        .child(h_flex().gap_2().text_xl().text_color(theme.primary).child(icon(ph::DATABASE)).child("Cobalt SQL Works"))
        .child(div().child(format!("Version {}", update::CURRENT_VERSION)))
        .child(div().child("A fast, focused SQL client for SQL Server, Azure SQL and Microsoft Fabric."))
        .child(note("MIT OR Apache-2.0 · Rust + GPUI", cx))
        .child(
            div()
                .id("about-link")
                .role(Role::Link)
                .aria_label("https://github.com/methodify/cobalt-sqlworks")
                .test_support()
                .text_sm()
                .text_color(theme.link)
                .cursor_pointer()
                .hover(|s| s.underline())
                .child("https://github.com/methodify/cobalt-sqlworks")
                .on_click(|_, _, cx| cx.open_url("https://github.com/methodify/cobalt-sqlworks")),
        );
    let focus = focus_of(&v.overlays_ui.windows.about);
    floating(true, "about-window", "About Cobalt SQL Works", (440., 270.), slot, &focus, |v| v.wb.state.about_open = false, body, cx)
}

/// Help › Keyboard shortcuts: every command by category, with its current keys.
fn shortcuts(v: &mut CobaltView, slot: usize, cx: &mut Context<CobaltView>) -> AnyElement {
    let theme = cx.theme().clone();
    let settings = &v.wb.settings;
    let mut list = v_flex().id("shortcuts-list").flex_1().min_h_0().overflow_y_scroll().pr_2();
    let mut cat = None;
    for (i, c) in COMMANDS.iter().enumerate() {
        if cat != Some(c.category.label()) {
            cat = Some(c.category.label());
            list = list.child(div().mt_2().mb_1().font_weight(FontWeight::SEMIBOLD).text_color(theme.primary).child(c.category.label()));
        }
        let keys = crate::keymap::shortcut_text(settings, c.cmd);
        list = list.child(
            h_flex()
                .id(("shortcut", i))
                .role(Role::ListItem)
                .aria_label(if keys.is_empty() { c.label.to_string() } else { format!("{} {keys}", c.label) })
                .test_support()
                .h(px(24.))
                .justify_between()
                .text_sm()
                .child(c.label)
                .when(!keys.is_empty(), |d| d.child(Kbd::label(keys))),
        );
    }
    let focus = focus_of(&v.overlays_ui.windows.shortcuts);
    floating(true, "shortcuts-window", "Keyboard shortcuts", (520., 520.), slot, &focus, |v| v.wb.state.shortcuts_open = false, list, cx)
}

/// Help › What's new: the changelog, the bundled copy first, GitHub's when it arrives.
fn changelog(v: &mut CobaltView, slot: usize, cx: &mut Context<CobaltView>) -> AnyElement {
    // a finished fetch lands in `fetched`
    let done = v.wb.state.changelog.pending.as_ref().and_then(|slot| slot.lock().take());
    if let Some(r) = done {
        v.wb.state.changelog.pending = None;
        v.wb.state.changelog.fetched = Some(r);
    }
    let theme = cx.theme().clone();
    let cl = &v.wb.state.changelog;
    let pending = cl.pending.is_some();
    let (text, note_text, is_error) = match (&cl.fetched, pending) {
        (Some(Ok(t)), _) => (SharedString::from(t.clone()), "latest from GitHub".to_string(), false),
        (Some(Err(e)), _) => (SharedString::new_static(update::BUNDLED_CHANGELOG), format!("the copy bundled with this build — GitHub could not be reached ({e})"), true),
        (None, true) => (SharedString::new_static(update::BUNDLED_CHANGELOG), "the copy bundled with this build — fetching the latest from GitHub…".to_string(), false),
        (None, false) => (SharedString::new_static(update::BUNDLED_CHANGELOG), "the copy bundled with this build".to_string(), false),
    };
    let header = h_flex()
        .gap_2()
        .flex_shrink_0()
        .child(div().font_weight(FontWeight::SEMIBOLD).child(format!("You are on {}", update::CURRENT_VERSION)))
        .child(div().flex_1().text_xs().text_color(if is_error { theme.warning } else { theme.muted_foreground }).child(format!("· {note_text}")))
        .when(pending, |d| d.child(Spinner::new().small()))
        .child(Button::new("changelog-refresh").xsmall().label("Refresh").disabled(pending).on_click(cx.listener(|v, _, _, cx| {
            v.wb.state.changelog.fetched = None;
            v.op(update::fetch_changelog, cx);
        })))
        .child(Button::new("changelog-github").xsmall().label("Open on GitHub").on_click(|_, _, cx| cx.open_url(update::CHANGELOG_PAGE)));
    let body = v_flex()
        .size_full()
        .gap_2()
        .child(header)
        .child(div().id("changelog-scroll").flex_1().min_h_0().overflow_y_scroll().pr_2().child(TextView::markdown("changelog-text", text).selectable(true)));
    let focus = focus_of(&v.overlays_ui.windows.changelog);
    floating(true, "changelog-window", "What's new", (760., 560.), slot, &focus, |v| v.wb.state.changelog.open = false, body, cx)
}

/// The Spark session's console (worker stderr: Spark, py4j, Ivy, tracebacks).
fn kernel_log(v: &mut CobaltView, slot: usize, cx: &mut Context<CobaltView>) -> AnyElement {
    let theme = cx.theme().clone();
    let k = &v.wb.state.kernel;
    let title = format!("{} session", k.engine_label(&v.wb.settings.spark));
    let mut header = h_flex().gap_2().flex_shrink_0().flex_wrap().child(div().font_weight(FontWeight::SEMIBOLD).child(k.state_label()));
    if let KernelState::Ready { info, .. } = &k.state {
        header = header.child(note(format!("{} · {}", info.get("profile").and_then(|v| v.as_str()).unwrap_or(""), info.get("master").and_then(|v| v.as_str()).unwrap_or("")), cx));
    }
    if let Some(cat) = &k.sail_catalog {
        // the lakehouse catalog Cobalt serves to Sail: what it answered, what it asked Fabric
        let (served, upstream) = (cat.requests.load(std::sync::atomic::Ordering::Relaxed), cat.upstream_calls.load(std::sync::atomic::Ordering::Relaxed));
        let lakehouses = cat.lakehouses().iter().map(|l| l.name.clone()).collect::<Vec<_>>().join(", ");
        let tip = format!("Cobalt serves Sail a Unity-compatible catalog over Fabric's OneLake table API for {lakehouses}; listings and columns are cached for the session (the Lakehouse pane's Refresh forgets one lakehouse).\n{}", cat.url);
        header = header.child(
            div()
                .id("sail-catalog")
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(format!("catalog · {served} answered · {upstream} Fabric calls"))
                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)),
        );
        if let Some(e) = cat.last_error.lock().clone() {
            header = header.child(div().text_xs().text_color(theme.danger).child(e));
        }
    }
    if let KernelState::Failed(e) = &k.state {
        header = header.child(div().text_xs().text_color(theme.danger).child(e.clone()));
    }
    header = header
        .child(div().flex_1())
        .child(Button::new("kernel-log-copy").xsmall().label("Copy").on_click(cx.listener(|v, _, _, cx| {
            let text = v.wb.state.kernel.log.iter().cloned().collect::<Vec<_>>().join("\n");
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        })))
        .child(Button::new("kernel-log-clear").xsmall().label("Clear").on_click(cx.listener(|v, _, _, cx| {
            v.wb.state.kernel.log.clear();
            cx.notify();
        })));
    let lines: Vec<String> = k.log.iter().rev().take(600).cloned().collect::<Vec<_>>().into_iter().rev().collect();
    let empty = k.log.is_empty();
    // follow the end while lines arrive
    let st = &mut v.overlays_ui.windows;
    if k.log.len() != st.log_len {
        st.log_len = k.log.len();
        st.log_scroll.scroll_to_bottom();
    }
    let log = v_flex()
        .id("kernel-log-lines")
        .role(Role::Log)
        .aria_label("session log")
        .test_support()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .track_scroll(&st.log_scroll)
        .p_2()
        .rounded_md()
        .bg(theme.muted)
        .font_family(theme.mono_font_family.clone())
        .text_xs()
        .children(lines.into_iter().map(|l| {
            let color = if l.contains(" ERROR ") || l.contains("Traceback") || l.contains("Error:") {
                theme.danger
            } else if l.contains(" WARN ") {
                theme.warning
            } else {
                theme.muted_foreground
            };
            div().text_color(color).child(l)
        }))
        .when(empty, |d| d.child(div().text_color(theme.muted_foreground).child("Nothing yet.")));
    let body = v_flex().size_full().gap_2().child(header).child(log);
    let focus = focus_of(&v.overlays_ui.windows.kernel_log);
    floating(false, "kernel-log-window", title, (760., 380.), slot, &focus, |v| v.wb.state.kernel.log_open = false, body, cx)
}

/// Sandbox clones of OneLake tables in the running session: inspect, discard, rewind.
fn shadows(v: &mut CobaltView, slot: usize, cx: &mut Context<CobaltView>) -> AnyElement {
    // preload progress: ask the worker (control socket) every 3 s while a preload runs
    if v.wb.state.kernel.state.is_ready() {
        let running = v.wb.state.shadows.preload.as_ref().map(|p| p.get("state").and_then(|s| s.as_str()) == Some("running")).unwrap_or(true);
        let due = v.overlays_ui.windows.preload_polled.is_none_or(|t| t.elapsed() > Duration::from_secs(3));
        if running && due {
            v.overlays_ui.windows.preload_polled = Some(Instant::now());
            cobalt_workbench::notebook::shadows_action(&mut v.wb.state, "preload_status", serde_json::json!({}));
            v.schedule_wake(Duration::from_secs(3), cx);
        }
    }
    let theme = cx.theme().clone();
    let sh = &v.wb.state.shadows;
    let k = &v.wb.state.kernel;
    let mut body = v_flex().id("shadows-body").size_full().gap_2().overflow_y_scroll();
    match &k.fabric {
        Some(fb) => {
            let mut row = h_flex().gap_2().child(div().font_weight(FontWeight::SEMIBOLD).child(format!("{} · workspace {}", fb.label(), fb.workspace_name)));
            if let Some(n) = k.token_requests() {
                row = row.child(note(format!("· {n} OneLake token request{}", if n == 1 { "" } else { "s" }), cx));
            }
            body = body.child(row);
            if let Some(e) = k.token_error() {
                body = body.child(div().text_xs().text_color(theme.danger).child(format!("OneLake token endpoint: {e}")));
            }
        }
        None => {
            body = body.child(div().text_sm().text_color(theme.muted_foreground).child("The running session has no lakehouse binding (or is not running). Bind a notebook with the lakehouse button and restart the session."));
        }
    }
    body = body.child(note("In sandbox mode the first touch of a lakehouse table makes a Delta shallow clone here; reads and writes hit the clone, OneLake stays untouched. Discard to re-clone from OneLake next time; rewind to the clone's first version to drop local writes.", cx));
    let has = sh.status.as_ref().and_then(|s| s.get("tables")).and_then(|t| t.as_array()).map(|a| !a.is_empty()).unwrap_or(false);
    let loading = sh.loading;
    body = body.child(
        h_flex()
            .gap_2()
            .child(Button::new("shadows-refresh").small().label("Refresh").disabled(loading).on_click(cx.listener(|v, _, _, cx| {
                cobalt_workbench::notebook::refresh_shadows(&mut v.wb.state);
                cx.notify();
            })))
            .child(Button::new("shadows-discard-all").small().label("Discard all").tooltip("Drop every clone; OneLake is not affected").disabled(loading || !has).on_click(cx.listener(|v, _, _, cx| {
                cobalt_workbench::notebook::shadows_action(&mut v.wb.state, "discard_shadow", serde_json::json!({}));
                cx.notify();
            })))
            .child(Button::new("shadows-discard-written").small().label("Discard written").tooltip("Drop only the clones that local writes changed").disabled(loading || !has).on_click(cx.listener(|v, _, _, cx| {
                cobalt_workbench::notebook::shadows_action(&mut v.wb.state, "discard_shadow", serde_json::json!({"only": "written"}));
                cx.notify();
            })))
            .when(loading, |d| d.child(Spinner::new().small())),
    );
    if let Some(e) = &sh.error {
        body = body.child(div().text_sm().text_color(theme.danger).child(e.clone()));
    }
    if let Some(n) = &sh.note {
        body = body.child(note(n.clone(), cx));
    }
    if let Some(p) = &sh.preload {
        let state_s = p.get("state").and_then(|v| v.as_str()).unwrap_or("idle");
        if state_s != "idle" {
            let num = |k: &str| p.get(k).and_then(|v| v.as_u64()).unwrap_or(0);
            let (total, done, failed) = (num("tables_total"), num("tables_done"), num("tables_failed"));
            body = body.child(
                h_flex()
                    .gap_2()
                    .when(state_s == "running", |d| d.child(Spinner::new().small()))
                    .child(div().text_sm().when(state_s == "failed", |d| d.text_color(theme.danger)).child(format!("Preload {state_s}: {done} of {total} tables cloned{}", if failed > 0 { format!(", {failed} failed") } else { String::new() }))),
            );
            if total > 0 {
                body = body.child(div().w(px(320.)).child(Progress::new("preload-progress").value(100. * done as f32 / total as f32)));
            }
            for e in p.get("errors").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str()).take(3).collect::<Vec<_>>()).unwrap_or_default() {
                body = body.child(div().text_xs().text_color(theme.danger).child(e.to_string()));
            }
            if let Some(n) = p.get("note").and_then(|v| v.as_str()) {
                body = body.child(note(n.to_string(), cx));
            }
        }
    }
    if let Some(st) = &sh.status {
        body = body.child(note(format!("write mode {} · shadow root {}", st.get("write_mode").and_then(|v| v.as_str()).unwrap_or("?"), st.get("shadow_root").and_then(|v| v.as_str()).unwrap_or("?")), cx));
        let tables = st.get("tables").and_then(|t| t.as_array()).cloned().unwrap_or_default();
        if tables.is_empty() {
            body = body.child(div().text_sm().text_color(theme.muted_foreground).child("No clones yet — nothing has touched a lakehouse table this session."));
        } else {
            let cell = |w: f32| div().w(px(w)).flex_shrink_0().overflow_x_hidden();
            let mut grid = v_flex().text_sm().child(
                h_flex()
                    .gap_3()
                    .font_weight(FontWeight::SEMIBOLD)
                    .border_b_1()
                    .border_color(theme.border)
                    .child(cell(150.).child("Lakehouse"))
                    .child(cell(170.).child("Table"))
                    .child(cell(80.).child("State"))
                    .child(cell(60.).child("Version")),
            );
            for (i, t) in tables.iter().enumerate() {
                let lh = t.get("lakehouse").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let tb = t.get("table").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let state_s = t.get("state").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let written = state_s == "written";
                let full = format!("{lh}.{tb}");
                let (discard, rewind) = (full.clone(), full.clone());
                grid = grid.child(
                    h_flex()
                        .id(("shadow-row", i))
                        .gap_3()
                        .py_0p5()
                        .when(i % 2 == 1, |d| d.bg(theme.table_even))
                        .child(cell(150.).child(lh))
                        .child(cell(170.).child(tb))
                        .child(cell(80.).text_color(if written { theme.warning } else { theme.muted_foreground }).child(state_s))
                        .child(cell(60.).child(t.get("version").map(|v| v.to_string()).unwrap_or_default()))
                        .child(Button::new(("shadow-discard", i)).xsmall().label("Discard").accessibility_label(format!("discard {full}")).on_click(cx.listener(move |v, _, _, cx| {
                            cobalt_workbench::notebook::shadows_action(&mut v.wb.state, "discard_shadow", serde_json::json!({"table": discard}));
                            cx.notify();
                        })))
                        .when(written, |d| {
                            d.child(Button::new(("shadow-rewind", i)).xsmall().label("Rewind").accessibility_label(format!("rewind {full}")).tooltip("Back to the clone's first version (drops local writes)").on_click(cx.listener(move |v, _, _, cx| {
                                cobalt_workbench::notebook::shadows_action(&mut v.wb.state, "restore_shadow", serde_json::json!({"table": rewind, "version": 0}));
                                cx.notify();
                            })))
                        }),
                );
            }
            body = body.child(grid);
        }
        let dv = st.get("deletion_vector_tables").and_then(|t| t.as_array()).map(|a| a.len()).unwrap_or(0);
        if dv > 0 {
            body = body.child(note(format!("{dv} table{} with deletion vectors are live read-only views", if dv == 1 { "" } else { "s" }), cx));
        }
    }
    let focus = focus_of(&v.overlays_ui.windows.shadows);
    floating(false, "shadows-window", "Lakehouse shadows", (640., 360.), slot, &focus, |v| v.wb.state.shadows.open = false, body, cx)
}

/// A card at the bottom right: text used scripts no font on this computer draws; offer the pack
/// that covers them (download, open Settings › Fonts, not now, never).
fn font_suggestion(v: &mut CobaltView, cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    let s = v.wb.state.fonts.suggest.clone()?;
    let reg = cobalt_workbench::font_packs::registry();
    let Some(e) = reg.entries.iter().find(|e| e.id == s.entry_id) else {
        v.wb.state.fonts.suggest = None;
        return None;
    };
    let theme = cx.theme().clone();
    let scripts: Vec<&str> = s.packs.iter().map(|p| p.name()).collect();
    let about = format!("{} ({}, Noto project, OFL licence) covers it. Download it into Cobalt's data folder?", e.name, cobalt_workbench::font_packs::human_size(e.total_size()));
    let card = v_flex()
        .id("font-suggestion")
        .role(Role::Dialog)
        .aria_label("font suggestion")
        .test_support()
        .occlude()
        .max_w(px(420.))
        .px_3()
        .py_2()
        .gap_1()
        .rounded_lg()
        .bg(theme.popover)
        .border_1()
        .border_color(theme.border)
        .shadow_lg()
        .child(h_flex().gap_2().font_weight(FontWeight::SEMIBOLD).child(icon(ph::TEXT_AA)).child(format!("Some text uses {} and no font on this computer draws it", scripts.join(", "))))
        .child(div().text_xs().text_color(theme.muted_foreground).child(about))
        .child(
            h_flex()
                .gap_2()
                .pt_1()
                .child(Button::new("font-suggest-download").small().primary().accessibility_label("font suggestion download").child(h_flex().gap_1().child(icon(ph::DOWNLOAD_SIMPLE)).child("Download")).on_click(cx.listener(|v, _, _, cx| {
                    if let Some(s) = v.wb.state.fonts.suggest.take() {
                        v.wb.state.fonts.actions.push(FontAction::Download(s.entry_id));
                    }
                    cx.notify();
                })))
                .child(Button::new("font-suggest-settings").small().label("Settings › Fonts…").on_click(cx.listener(|v, _, _, cx| {
                    v.wb.state.settings_open = true;
                    v.wb.state.settings_scroll_to = Some("Fonts");
                    v.wb.state.fonts.suggest = None;
                    cx.notify();
                })))
                .child(Button::new("font-suggest-later").small().label("Not now").accessibility_label("font suggestion later").on_click(cx.listener(|v, _, _, cx| {
                    if let Some(s) = v.wb.state.fonts.suggest.take() {
                        v.wb.state.fonts.declined.insert(s.entry_id);
                    }
                    cx.notify();
                })))
                .child(Button::new("font-suggest-never").xsmall().ghost().label("Don't suggest again").on_click(cx.listener(|v, _, _, cx| {
                    v.wb.state.settings_patch.push(SettingsPatch::SuggestFonts(false));
                    v.wb.state.fonts.suggest = None;
                    cx.notify();
                }))),
        );
    Some(div().absolute().bottom(px(96.)).right(px(16.)).child(card).into_any_element())
}
