//! The extras around a query tab's editor: the getting-started pane beside a fresh tab (query,
//! Spark SQL, DAX and Local variants), the Spark session and lakehouse chips on the toolbar and
//! the parameter strip under it.

use crate::app::CobaltView;
use crate::kit::{icon, ph};
use cobalt_core::TabId;
use cobalt_workbench::commands::Command;
use cobalt_workbench::state::{ConnectPurpose, Dialog, Loadable, NotebookFabric, SettingsPatch};
use cobalt_workbench::{fabric, localq, notebook, ops, sparkq, tabularq};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
    tooltip::Tooltip,
    v_flex, ActiveTheme as _, Disableable as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::HashMap;

type Cx<'a> = Context<'a, CobaltView>;

/// Widget state kept between frames (parameter inputs, per tab and name).
#[derive(Default)]
pub struct State {
    /// One input per (tab, lowercase parameter name), with the value last copied either way.
    params: HashMap<(TabId, String), (Entity<InputState>, String)>,
}

/// Whether tab `i` is fresh and empty, so the getting-started pane shows beside its editor.
pub fn pristine(v: &CobaltView, i: usize) -> bool {
    let t = &v.wb.state.tabs[i];
    v.wb.settings.appearance.show_welcome && t.text.is_empty() && t.profile.is_none() && t.run.is_none() && !t.custom_title && t.file_path.is_none() && !t.conn.is_connected()
}

/// The current index of the tab with this id (indices shift as tabs open and close).
fn index_of(v: &CobaltView, id: TabId) -> Option<usize> {
    v.wb.state.tabs.iter().position(|t| t.id == id)
}

// ---------------------------------------------------------------------------------------------
// Building blocks of the getting-started panes
// ---------------------------------------------------------------------------------------------

/// The pane's frame: sidebar background, padded, scrolling vertically.
fn pane(id: &'static str, cx: &Cx) -> Stateful<Div> {
    let theme = cx.theme();
    v_flex().id(id).size_full().overflow_y_scroll().bg(theme.sidebar).text_color(theme.foreground).px(px(18.)).py(px(14.)).gap_1()
}

fn title(text: &'static str, cx: &Cx) -> Div {
    div().text_lg().text_color(cx.theme().primary).child(text)
}

fn heading(text: impl Into<SharedString>, cx: &Cx) -> Div {
    div().mt_3().text_sm().text_color(cx.theme().muted_foreground).child(text.into())
}

fn para(text: impl Into<SharedString>) -> Div {
    div().text_sm().child(text.into())
}

fn tip(text: &str) -> Div {
    div().text_sm().child(format!("•  {text}"))
}

/// A wide button with a glyph (the pane's main actions).
fn big_button(id: impl Into<ElementId>, glyph: &'static str, label: impl Into<SharedString>) -> Button {
    let label: SharedString = label.into();
    // as wide as the pane allows, up to 300 px; a long label ends in an ellipsis
    Button::new(id).small().outline().w_full().max_w(px(300.)).accessibility_label(label.clone()).tooltip(label.clone()).child(h_flex().w_full().min_w_0().gap_2().child(icon(glyph)).child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(label)))
}

/// A frameless list entry with a glyph (recent connections, tables, starting points).
fn link_button(id: impl Into<ElementId>, glyph: &'static str, label: impl Into<SharedString>, a11y: impl Into<SharedString>) -> Button {
    let label: SharedString = label.into();
    // left-aligned like a list entry (a button centres its content)
    Button::new(id).small().ghost().accessibility_label(a11y.into()).child(h_flex().w_full().min_w_0().gap_2().child(icon(glyph)).child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(label)))
}

fn big_command(id: &'static str, glyph: &'static str, label: &'static str, cmd: Command, cx: &mut Cx) -> Button {
    big_button(id, glyph, label).on_click(cx.listener(move |v, _, window, cx| v.command(cmd, window, cx)))
}

/// "Hide this pane": turns the pane off in the settings.
fn hide_button(tip: &'static str, cx: &mut Cx) -> AnyElement {
    div()
        .mt_3()
        .child(
            Button::new("welcome-hide").xsmall().ghost().label("Hide this pane").accessibility_label("Hide this pane").tooltip(tip).on_click(cx.listener(|v, _, _, cx| {
                v.wb.state.settings_patch.push(SettingsPatch::ShowWelcome(false));
                cx.notify();
            })),
        )
        .into_any_element()
}

/// Insert text at the editor's caret (on lines of its own), through the editor so it stays on
/// the undo stack; the state's text follows.
pub(crate) fn insert_at_caret(v: &mut CobaltView, tab: TabId, code: String, window: &mut Window, cx: &mut Cx) {
    let Some(editor) = v.tabs.get(&tab).map(|u| u.editor.clone()) else { return };
    editor.update(cx, |e, cx| {
        let text = e.value().to_string();
        let mut cur = e.cursor().min(text.len());
        while !text.is_char_boundary(cur) {
            cur -= 1;
        }
        let mut s = String::new();
        if cur > 0 && !text[..cur].ends_with('\n') {
            s.push('\n');
        }
        s.push_str(&code);
        let rest = &text[cur..];
        if !rest.is_empty() && !rest.starts_with(['\n', '\r']) {
            s.push('\n');
        }
        e.insert(s, window, cx);
        e.focus(window, cx);
    });
    v.pull_editors(cx);
    cx.notify();
}

/// A starting-point entry: inserts its text at the caret.
fn starting_point(id: (&'static str, usize), tab: TabId, label: &str, text: String, cx: &mut Cx) -> Button {
    link_button(id, ph::CODE, label.to_string(), label.to_string()).tooltip(text.clone()).on_click(cx.listener(move |v, _, window, cx| insert_at_caret(v, tab, text.clone(), window, cx)))
}

// ---------------------------------------------------------------------------------------------
// The getting-started panes
// ---------------------------------------------------------------------------------------------

/// The getting-started pane for tab `i` (only called when `pristine` holds).
pub fn welcome_pane(v: &mut CobaltView, i: usize, window: &mut Window, cx: &mut Cx) -> AnyElement {
    let t = &v.wb.state.tabs[i];
    if t.spark.is_some() {
        return spark_welcome_pane(v, i, window, cx);
    }
    if t.tabular.is_some() {
        return dax_welcome_pane(v, i, window, cx);
    }
    if t.local.is_some() {
        return local_welcome_pane(v, i, window, cx);
    }
    let tab_id = t.id;
    let mut body = pane("welcome-pane", cx)
        .child(title("Getting started", cx))
        .child(div().h(px(6.)))
        .child(big_command("welcome-connect", ph::PLUG, "Connect this tab…", Command::ConnectTab, cx))
        .child(big_command("welcome-open", ph::FOLDER_OPEN, "Open a .sql file or notebook…", Command::OpenFile, cx))
        .child(big_command("welcome-notebook", ph::NOTEBOOK, "New notebook (SQL cells + Markdown)", Command::NewNotebook, cx))
        .child(big_command("welcome-import", ph::UPLOAD_SIMPLE, "Import data from a file…", Command::ImportFile, cx))
        .child(big_command("welcome-fabric", ph::CUBE, "Browse Fabric workspaces", Command::ShowFabric, cx))
        .child(big_command("welcome-keys", ph::KEYBOARD, "Keyboard shortcuts", Command::KeyboardShortcuts, cx));
    let recent = v.wb.store.recent_profiles(6).unwrap_or_default();
    if !recent.is_empty() {
        body = body.child(heading("Recent connections", cx));
        for (n, p) in recent.into_iter().enumerate() {
            let label = format!("{}   {}", p.display_name(), p.database.clone().unwrap_or_default());
            body = body.child(link_button(("welcome-recent", n), ph::HARD_DRIVES, label.clone(), label).on_click(cx.listener(move |v, _, window, cx| {
                let p = p.clone();
                v.op(|s, c| ops::begin_connect(s, c, p, ConnectPurpose::Tab { tab: tab_id, database: None }), cx);
                v.sync_tabs(window, cx);
            })));
        }
    }
    body = body.child(heading("Tips", cx));
    for t in [
        "F5 runs the script, Ctrl+Enter the statement under the caret; a selection runs only the selection.",
        "Ctrl+Shift+O jumps to any table, view or procedure the app knows about.",
        "Alt+Click adds or removes a cursor; Ctrl+D selects the next occurrence; Ctrl+Shift+Alt+arrows select a column.",
        "Right-click a result grid: Save as table (any connected tab), Open in Excel, Profile columns, Totals row.",
        "Run to File streams a query straight into Parquet, Delta, CSV… or a OneLake lakehouse.",
        "Hover a table in Servers for its columns, row count and size; drag its name into the editor.",
    ] {
        body = body.child(tip(t));
    }
    body.child(hide_button("Settings › Appearance brings it back; Help › Welcome opens a tab with it", cx)).into_any_element()
}

/// The getting-started pane of a fresh Spark SQL tab: pick a lakehouse, see the session.
fn spark_welcome_pane(v: &mut CobaltView, i: usize, _window: &mut Window, cx: &mut Cx) -> AnyElement {
    let t = &v.wb.state.tabs[i];
    let tab_id = t.id;
    let s = t.spark.as_ref().expect("a Spark tab");
    let (binding, lh_name, ws_name) = (s.binding.clone(), s.lakehouse_name.clone(), s.workspace_name.clone());
    let signed_in = v.wb.state.fabric.slot.is_some();
    let (session, ready) = sparkq::session_label(&v.wb.state, &v.wb.settings.spark);
    let (root, toasts) = v.wb.with_cx(|s, c| sparkq::root(s, c));
    v.add_toasts(toasts);
    let intro = match (&binding, &lh_name) {
        (Some(_), Some(lh)) => format!("This tab runs against {lh}{}. Type a query and press F5.", if ws_name.is_empty() { String::new() } else { format!(" in {ws_name}") }),
        (Some(_), None) => format!(
            "This tab sees the lakehouses of {} but has no default one: name tables as lakehouse.schema.table, or pick a default.",
            if ws_name.is_empty() { "its workspace".to_string() } else { ws_name.clone() }
        ),
        (None, _) => "Pick the lakehouse this tab queries; its tables then resolve by name and complete as you type. Without one the tab is plain local Spark: temp views, paths, the session catalog.".to_string(),
    };
    let ws = binding.as_ref().map(|b| b.workspace_id.clone());
    let mut body = pane("spark-welcome-pane", cx).child(title("Spark SQL on a lakehouse", cx)).child(para(intro)).child(div().h(px(6.))).child(
        big_button("spark-welcome-choose", ph::DROP, if binding.is_some() { "Change the lakehouse…" } else { "Choose a lakehouse…" }).on_click(cx.listener(move |v, _, _, cx| {
            if let Some(idx) = index_of(v, tab_id) {
                v.wb.state.dialog = Dialog::SparkLakehouse { tab_index: Some(idx), workspace: ws.clone() };
                cx.notify();
            }
        })),
    );
    if !signed_in {
        body = body.child(big_command("spark-welcome-signin", ph::CUBE, "Sign in to Fabric for lakehouses", Command::ShowFabric, cx));
    }
    if !ready {
        body = body.child(big_button("spark-welcome-start", ph::PLAY, "Start the Spark session now").on_click(cx.listener(move |v, _, _, cx| {
            if let Some(idx) = index_of(v, tab_id) {
                let _ = v.op(|s, c| notebook::ensure_session(s, c, idx), cx);
            }
        })));
    }
    body = body
        .child(big_command("spark-welcome-servers", ph::HARD_DRIVES, "Servers › Local Spark (all lakehouses)", Command::ShowServers, cx))
        .child(big_command("spark-welcome-keys", ph::KEYBOARD, "Keyboard shortcuts", Command::KeyboardShortcuts, cx));
    let bound = binding.as_ref().and_then(|b| b.lakehouse_id.clone());
    let lakehouses: Vec<sparkq::SparkEntry> = root.entries.into_iter().filter(|e| bound.as_deref() != Some(e.lakehouse_id.as_str())).take(6).collect();
    if !lakehouses.is_empty() {
        body = body.child(heading("Lakehouses", cx));
        for (n, e) in lakehouses.into_iter().enumerate() {
            let label = format!("{}   {}", e.lakehouse_name, e.workspace_name);
            body = body.child(link_button(("spark-welcome-lakehouse", n), ph::DROP, label.clone(), label).tooltip("Bind this tab to it").on_click(cx.listener(move |v, _, _, cx| {
                if let Some(idx) = index_of(v, tab_id) {
                    let b = sparkq::binding_for(&e);
                    v.op(|s, c| sparkq::set_binding(s, c, idx, Some(b)), cx);
                }
            })));
        }
    }
    body = body.child(heading(format!("Session · {session}"), cx)).child(heading("Tips", cx));
    for t in [
        "F5 runs every statement; each one that returns rows is its own grid, DML says how many rows it touched.",
        "Names resolve against the default lakehouse: publicholidays, dbo.publicholidays or test.dbo.publicholidays.",
        "Est. plan (Ctrl+L) shows Spark's plan; Parse (Shift+Alt+P) checks every statement without running anything.",
        "The Lakehouse pane (sidebar) lists the tables and Files; double-click a table for a SELECT.",
        "Run to File streams every row into Parquet, Delta, CSV… or back into a lakehouse.",
        "The session is shared with Spark notebooks; the chip on the toolbar starts, stops and restarts it.",
    ] {
        body = body.child(tip(t));
    }
    body.child(hide_button("Settings › Appearance brings it back", cx)).into_any_element()
}

/// The getting-started pane of an empty Local tab: the tables in scope, starting points, dialect notes.
fn local_welcome_pane(v: &mut CobaltView, i: usize, _window: &mut Window, cx: &mut Cx) -> AnyElement {
    let tab_id = v.wb.state.tabs[i].id;
    let tables = v.wb.local.tables();
    let mut body = pane("local-welcome-pane", cx)
        .child(title("SQL over your results, locally", cx))
        .child(para("Every result set of every open tab is a table here, the moment it arrives; so is every file you drop on the window (soon). Join a production result to a development one, aggregate, diff, pivot: nothing goes back to a server."))
        .child(heading("Local tables", cx));
    if tables.is_empty() {
        body = body.child(div().text_sm().text_color(cx.theme().muted_foreground).child("None yet. Run a query in any tab and come back; its result will be listed here by the tab's name."));
    }
    for (n, t) in tables.iter().enumerate() {
        let label = localq::local_welcome_line(t);
        let text = format!("SELECT *\nFROM {}\nLIMIT 100", localq::quote(&t.name));
        body = body.child(
            link_button(("local-welcome-table", n), ph::TABLE, label, format!("local welcome table {}", t.name))
                .tooltip("Insert a SELECT over this table")
                .on_click(cx.listener(move |v, _, window, cx| insert_at_caret(v, tab_id, text.clone(), window, cx))),
        );
    }
    body = body.child(heading("Starting points", cx));
    let latest = v.wb.local.latest().unwrap_or_else(|| "_".into());
    for (n, (label, text)) in [
        ("The latest result", format!("SELECT *\nFROM {}\nLIMIT 100", localq::quote(&latest))),
        ("Join two results", "SELECT a.*, b.*\nFROM first_table a\nJOIN second_table b ON a.id = b.id".to_string()),
        ("Rows in one result and not the other", "SELECT a.*\nFROM first_table a\nLEFT JOIN second_table b ON a.id = b.id\nWHERE b.id IS NULL".to_string()),
        ("Group and count", "SELECT col, count(*) AS n\nFROM _\nGROUP BY col\nORDER BY n DESC".to_string()),
    ]
    .into_iter()
    .enumerate()
    {
        body = body.child(starting_point(("local-welcome-start", n), tab_id, label, text, cx));
    }
    body = body.child(heading("Good to know", cx));
    for t in [
        "The dialect is DataFusion's (PostgreSQL-flavoured): LIMIT not TOP, \"quoted\" or `quoted` names not [brackets], || concatenates, ILIKE, date_trunc(), arrow_typeof(). The usual T-SQL habits are rewritten for you and noted in Messages.",
        "_ (underscore) is always the most recent result; a tab's result is named after the tab (sqlquery_1, sqlquery_1_2 for a second set); rename it in the Servers tree under Local.",
        "Tables live only while their tab is open and are replaced when it runs again; nothing is copied or written to disk.",
        "Ctrl+Space completes table names, columns and the engine's functions; Est. plan shows the plan.",
        "Every result of a Local tab is a table too, so queries chain.",
    ] {
        body = body.child(tip(t));
    }
    body.child(div().h(px(6.)))
        .child(big_command("local-welcome-servers", ph::HARD_DRIVES, "Open the Servers tree (Local root)", Command::ShowServers, cx))
        .child(hide_button("Settings › Appearance brings it back", cx))
        .into_any_element()
}

/// The getting-started pane of an empty DAX tab: the model, how to change it, what to type.
fn dax_welcome_pane(v: &mut CobaltView, i: usize, _window: &mut Window, cx: &mut Cx) -> AnyElement {
    let theme = cx.theme().clone();
    let t = &v.wb.state.tabs[i];
    let tab_id = t.id;
    let tt = t.tabular.as_ref().expect("a DAX tab");
    let (model, host, saved) = (tt.target.model().to_string(), tt.target.host_label(), tt.profile.is_some());
    let may_xmla = tt.may_use_xmla(&v.wb.settings);
    let status: Option<(String, Hsla)> = match v.wb.state.model_catalogs.get(&tt.model_key()) {
        Some(Loadable::Loaded(c)) => Some((format!("{} tables · {} measures · {} columns", c.tables.len(), c.measure_count(), c.column_count()), theme.muted_foreground)),
        Some(Loadable::Loading) => Some(("Loading the model's tables and measures…".to_string(), theme.muted_foreground)),
        Some(Loadable::Failed(e)) => Some((format!("The model did not load: {e}"), theme.warning)),
        _ => None,
    };
    let (recent, toasts) = v.wb.with_cx(|_, c| tabularq::recent_models(c));
    v.add_toasts(toasts);
    let mut body = pane("dax-welcome-pane", cx)
        .child(title("DAX on a semantic model", cx))
        .child(para(format!("This tab queries {model} in {host}{}. Type a DAX query and press F5.", if saved { " (a saved Analysis Services endpoint)" } else { "" })));
    if let Some((text, color)) = status {
        let warn = color == theme.warning;
        body = body.child(h_flex().gap_1().text_xs().text_color(color).when(warn, |d| d.child(icon(ph::WARNING))).child(text));
    }
    body = body
        .child(div().h(px(6.)))
        .child(big_button("dax-welcome-choose", ph::CUBE, "Choose another semantic model…").on_click(cx.listener(move |v, _, window, cx| {
            if let Some(idx) = index_of(v, tab_id) {
                v.op(|s, c| tabularq::open_chooser(s, c, Some(idx), false), cx);
                v.sync_tabs(window, cx);
            }
        })))
        .child(big_button("dax-welcome-explore", ph::TABLE, "Explore this model (pivot)").on_click(cx.listener(move |v, _, window, cx| {
            let Some(idx) = index_of(v, tab_id) else { return };
            if let Some((target, profile)) = v.wb.state.tabs[idx].tabular.as_ref().map(|tt| (tt.target.clone(), tt.profile)) {
                let n = v.op(|s, c| tabularq::choose(s, c, None, true, target, profile), cx);
                v.wb.state.active_tab = Some(n);
                v.sync_tabs(window, cx);
            }
        })))
        .child(big_command("dax-welcome-fabric", ph::CUBE, "Browse Fabric workspaces", Command::ShowFabric, cx))
        .child(big_command("dax-welcome-keys", ph::KEYBOARD, "Keyboard shortcuts", Command::KeyboardShortcuts, cx))
        .child(heading("Starting points", cx));
    for (n, (label, text)) in [
        ("The model's tables", "EVALUATE INFO.VIEW.TABLES()"),
        ("Its measures with their expressions", "EVALUATE INFO.VIEW.MEASURES()"),
        ("The first 100 rows of a table", "EVALUATE TOPN(100, 'Table')"),
        ("A grouped total", "EVALUATE SUMMARIZECOLUMNS('Table'[Column], \"Total\", [Measure])"),
    ]
    .into_iter()
    .enumerate()
    {
        body = body.child(starting_point(("dax-welcome-start", n), tab_id, label, text.to_string(), cx));
    }
    if !recent.is_empty() {
        body = body.child(heading("Recent models", cx));
        for (n, r) in recent.into_iter().enumerate() {
            let label = format!("{}   {}", r.target.model(), r.target.host_label());
            let a11y = format!("recent model {}", r.target.model());
            body = body.child(link_button(("dax-welcome-recent", n), ph::CUBE, label, a11y).on_click(cx.listener(move |v, _, window, cx| {
                if let Some(idx) = index_of(v, tab_id) {
                    let (target, profile) = (r.target.clone(), r.profile);
                    v.op(|s, c| tabularq::set_target(s, c, idx, target, profile), cx);
                    v.sync_tabs(window, cx);
                }
            })));
        }
    }
    body = body.child(heading("Tips", cx));
    let mut tips = vec![
        "F5 runs the script, Ctrl+Enter the query under the caret; every EVALUATE returns its own result set.",
        "Ctrl+Space completes tables, columns, measures and DAX functions from the model; hover a function for its signature.",
        "The model explorer under the model's row (Fabric panel or Servers › Analysis Services) inserts names and shows measure expressions.",
        "Run to File streams a result straight into Parquet, Delta, CSV… or a lakehouse table.",
    ];
    if may_xmla {
        tips.push("MDX and $SYSTEM DMV queries (SELECT * FROM $SYSTEM.TMSCHEMA_MEASURES) run through the XMLA endpoint; Settings › Connections › Semantic models picks the transport.");
    } else {
        tips.push("Settings › Connections › Semantic models is set to the Arrow query API only; switch it to Auto for MDX and $SYSTEM DMV queries.");
    }
    for t in tips {
        body = body.child(tip(t));
    }
    body.child(hide_button("Settings › Appearance brings it back", cx)).into_any_element()
}

// ---------------------------------------------------------------------------------------------
// The Spark SQL toolbar segment
// ---------------------------------------------------------------------------------------------

/// A toolbar button that runs a command (the same look as the toolbar's own buttons).
fn tool(id: &'static str, glyph: &'static str, label: &'static str, tip: &'static str, enabled: bool, cmd: Command, cx: &mut Cx) -> AnyElement {
    Button::new(id)
        .small()
        .ghost()
        .accessibility_label(label)
        .tooltip(tip)
        .disabled(!enabled)
        .child(h_flex().gap_1().child(icon(glyph)).child(label))
        .on_click(cx.listener(move |v, _, window, cx| v.command(cmd, window, cx)))
        .into_any_element()
}

fn separator(cx: &Cx) -> AnyElement {
    div().w(px(1.)).h(px(18.)).bg(cx.theme().border).into_any_element()
}

/// Run a command from a menu item.
fn menu_command(w: &WeakEntity<CobaltView>, cmd: Command) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let w = w.clone();
    move |_, window, cx| {
        let _ = w.update(cx, |v, cx| v.command(cmd, window, cx));
    }
}

/// Set the Spark binding of the tab with this id (and load the workspace's lakehouses if picked).
fn bind(w: &WeakEntity<CobaltView>, tab: TabId, b: Option<NotebookFabric>) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let w = w.clone();
    move |_, _, cx| {
        let b = b.clone();
        let _ = w.update(cx, |v, cx| {
            let Some(idx) = index_of(v, tab) else { return };
            v.op(
                |s, c| {
                    if let Some(ws) = b.as_ref().map(|b| b.workspace_id.clone()) {
                        if s.fabric.lakehouses(&ws).is_none() && !s.fabric.items.get(&ws).map(|l| l.is_loading()).unwrap_or(false) {
                            fabric::load_items(s, c, &ws);
                        }
                    }
                    sparkq::set_binding(s, c, idx, b)
                },
                cx,
            );
        });
    }
}

/// The Spark SQL tab's toolbar segment: session chip, lakehouse chip, Est. plan and Parse.
pub fn spark_chips(v: &mut CobaltView, i: usize, _window: &mut Window, cx: &mut Cx) -> Vec<AnyElement> {
    let theme = cx.theme().clone();
    let w = cx.entity().downgrade();
    sparkq::refresh_names(&mut v.wb.state, i);
    let t = &v.wb.state.tabs[i];
    let tab_id = t.id;
    let running_here = t.is_running();
    let s = t.spark.as_ref().expect("a Spark tab");
    let (binding, ws_name, lh_name) = (s.binding.clone(), s.workspace_name.clone(), s.lakehouse_name.clone());
    let st = &v.wb.state;
    let (label, ready) = sparkq::session_label(st, &v.wb.settings.spark);
    let sail = cobalt_workbench::runtime::engine(&v.wb.settings).is_sail();
    let k = &st.kernel.state;
    let (k_running, k_starting) = (k.is_ready() || k.is_starting(), k.is_starting());
    let busy_any = st.kernel.busy.is_some();
    let busy_here = st.kernel.busy.as_ref().map(|(t, _)| *t == tab_id).unwrap_or(false);
    let state_label = st.kernel.state_label();
    let color = if busy_here {
        theme.primary
    } else if ready {
        theme.success
    } else if k_starting {
        theme.warning
    } else {
        theme.muted_foreground
    };
    let mut out = Vec::new();

    // the session chip
    let w1 = w.clone();
    out.push(
        Button::new("spark-session")
            .small()
            .ghost()
            .accessibility_label("spark session")
            .tooltip("The local Spark session this tab runs on (shared with Spark notebooks; one context per tab).")
            .child(h_flex().gap_1().text_color(color).child(icon(ph::FIRE)).child(label))
            .on_click(crate::kit::invoke_opens).dropdown_menu(move |mut m, _, _| {
                let w = w1.clone();
                m = m.min_w(px(240.)).label(format!("Session · {state_label}"));
                if !k_running {
                    let w = w.clone();
                    m = m.item(PopupMenuItem::new("Start session").icon(crate::kit::menu_icon(ph::PLAY)).on_click(move |_, _, cx| {
                        // through the tab's binding (lakehouse, OneLake token), not a plain session
                        let _ = w.update(cx, |v, cx| {
                            if let Some(idx) = index_of(v, tab_id) {
                                let _ = v.op(|s, c| notebook::ensure_session(s, c, idx), cx);
                            }
                        });
                    }));
                } else {
                    m = m.item(PopupMenuItem::new("Restart session").icon(crate::kit::menu_icon(ph::ARROWS_CLOCKWISE)).disabled(k_starting).on_click(menu_command(&w, Command::KernelRestart)));
                }
                m = m.item(PopupMenuItem::new("Stop session").icon(crate::kit::menu_icon(ph::STOP)).disabled(!k_running).on_click(menu_command(&w, Command::KernelStop)));
                if busy_any {
                    m = m.item(PopupMenuItem::new("Interrupt the running statement").icon(crate::kit::menu_icon(ph::HAND_PALM)).on_click(menu_command(&w, Command::CancelQuery)));
                }
                m = m.separator();
                let w2 = w.clone();
                m = m.item(PopupMenuItem::new("Session log").on_click(move |_, _, cx| {
                    let _ = w2.update(cx, |v, cx| {
                        v.wb.state.kernel.log_open = true;
                        cx.notify();
                    });
                }));
                if !sail {
                    m = m.item(PopupMenuItem::new("Lakehouse shadows…").on_click(menu_command(&w, Command::Shadows)));
                }
                m
            })
            .into_any_element(),
    );

    // the lakehouse chip
    let signed_in = st.fabric.slot.is_some();
    let (chip, chip_color) = match &binding {
        Some(_) => (
            format!("{}{}", lh_name.clone().unwrap_or_else(|| "no default lakehouse".into()), if ws_name.is_empty() { String::new() } else { format!(" ({ws_name})") }),
            theme.foreground,
        ),
        None => ("no lakehouse".to_string(), theme.muted_foreground),
    };
    let workspaces: Vec<(String, String)> = st.fabric.workspaces.get().map(|v| v.iter().map(|w| (w.id.clone(), w.display_name.clone())).collect()).unwrap_or_default();
    let ws_lakehouses: Option<Vec<(String, String)>> = binding.as_ref().and_then(|b| st.fabric.lakehouses(&b.workspace_id));
    let (w1, w2) = (w.clone(), w.clone());
    out.push(
        Button::new("spark-lakehouse")
            .small()
            .ghost()
            .accessibility_label("spark lakehouse")
            .tooltip("Which workspace's lakehouses the session sees, the default lakehouse for unqualified names, and the write mode. Takes effect at the next run.")
            .child(h_flex().gap_1().text_color(chip_color).child(icon(ph::DROP)).child(chip))
            .on_click(crate::kit::invoke_opens).dropdown_menu(move |mut m, _, _| {
                let w = w1.clone();
                m = m.min_w(px(320.)).max_h(px(560.)).scrollable(true);
                if !signed_in {
                    m = m.label("Sign in on the Fabric panel to bind a lakehouse.").item(PopupMenuItem::new("Open the Fabric panel").on_click(menu_command(&w, Command::ShowFabric)));
                }
                let cur_ws = binding.as_ref().map(|b| b.workspace_id.clone());
                m = m.label("Workspace").item(PopupMenuItem::new("None — plain local Spark").checked(cur_ws.is_none()).on_click(bind(&w, tab_id, None)));
                let mode = binding.as_ref().map(|b| b.write_mode.clone()).unwrap_or_else(|| "sandbox".into());
                for (id, name) in &workspaces {
                    let b = NotebookFabric { workspace_id: id.clone(), lakehouse_id: None, write_mode: mode.clone(), preload: false };
                    m = m.item(PopupMenuItem::new(name.clone()).checked(cur_ws.as_deref() == Some(id.as_str())).on_click(bind(&w, tab_id, Some(b))));
                }
                if workspaces.is_empty() && signed_in {
                    m = m.label("Loading workspaces…");
                }
                if let Some(b) = &binding {
                    m = m.separator().label("Default lakehouse");
                    match &ws_lakehouses {
                        Some(lhs) => {
                            m = m.item(PopupMenuItem::new("None").checked(b.lakehouse_id.is_none()).on_click(bind(&w, tab_id, Some(NotebookFabric { lakehouse_id: None, ..b.clone() }))));
                            for (name, id) in lhs {
                                let nb = NotebookFabric { lakehouse_id: Some(id.clone()), ..b.clone() };
                                m = m.item(PopupMenuItem::new(name.clone()).checked(b.lakehouse_id.as_deref() == Some(id.as_str())).on_click(bind(&w, tab_id, Some(nb))));
                            }
                            if lhs.is_empty() {
                                m = m.label("No lakehouses in this workspace");
                            }
                        }
                        None => m = m.label("Loading lakehouses…"),
                    }
                    m = m.separator().label("Write mode");
                    for (mode, label) in [
                        ("sandbox", "Sandbox — writes go to local shallow clones"),
                        ("readonly", "Read only — writes fail"),
                        ("writethrough", "Write through — writes go to OneLake"),
                    ] {
                        if sail && mode == "sandbox" {
                            continue;
                        }
                        let nb = NotebookFabric { write_mode: mode.into(), ..b.clone() };
                        m = m.item(crate::kit::tip_item(label, crate::pages::write_mode_tip(mode), false).checked(b.write_mode == mode).on_click(bind(&w, tab_id, Some(nb))));
                    }
                    m = m.separator().item(crate::kit::tip_item("Lakehouse pane", crate::pages::LAKEHOUSE_PANE_TIP, false).on_click(menu_command(&w, Command::ShowLakehouse)));
                }
                let (w3, ws) = (w.clone(), cur_ws.clone());
                m.separator().item(crate::kit::tip_item("Choose a lakehouse…", "Workspace and lakehouse side by side", false).on_click(move |_, _, cx| {
                    let ws = ws.clone();
                    let _ = w3.update(cx, |v, cx| {
                        if let Some(idx) = index_of(v, tab_id) {
                            v.wb.state.dialog = Dialog::SparkLakehouse { tab_index: Some(idx), workspace: ws };
                            cx.notify();
                        }
                    });
                }))
            })
            // what the menu lists is loaded when it opens (workspaces, the bound workspace's items)
            .on_open_change(move |open, _, cx| {
                if !*open {
                    return;
                }
                let _ = w2.update(cx, |v, cx| {
                    v.op(
                        |s, c| {
                            if s.fabric.slot.is_some() && s.fabric.workspaces.get().is_none() && !s.fabric.workspaces.is_loading() {
                                fabric::load_workspaces(s, c);
                            }
                            let ws = s.tabs.iter().find(|t| t.id == tab_id).and_then(|t| t.spark.as_ref()).and_then(|sp| sp.binding.as_ref()).map(|b| b.workspace_id.clone());
                            if let Some(ws) = ws {
                                if s.fabric.lakehouses(&ws).is_none() && !s.fabric.items.get(&ws).map(|l| l.is_loading()).unwrap_or(false) {
                                    fabric::load_items(s, c, &ws);
                                }
                            }
                        },
                        cx,
                    );
                });
            })
            .into_any_element(),
    );
    out.push(separator(cx));
    out.push(tool("spark-est-plan", ph::TREE_STRUCTURE, "Est. plan", "Spark plan of the selection or the statement under the caret (EXPLAIN EXTENDED, Ctrl+L)", !running_here, Command::EstimatedPlan, cx));
    out.push(tool("spark-parse", ph::CHECK, "Parse", "Check every statement without running it (EXPLAIN, Shift+Alt+P)", !running_here, Command::ParseQuery, cx));
    out.push(separator(cx));
    out
}

// ---------------------------------------------------------------------------------------------
// The parameter strip
// ---------------------------------------------------------------------------------------------

const PARAMS_TIP: &str = "Values for the parameters this script uses but doesn't define. In T-SQL each batch that uses them gets a DECLARE on its first line; elsewhere the value replaces the placeholder. Empty means NULL. Turn this off in Settings › Editor.";

/// One input per parameter the script uses but doesn't define; `None` when there are none.
pub fn param_strip(v: &mut CobaltView, i: usize, window: &mut Window, cx: &mut Cx) -> Option<AnyElement> {
    let theme = cx.theme().clone();
    let open: Vec<TabId> = v.wb.state.tabs.iter().map(|t| t.id).collect();
    v.tabbody_ui.params.retain(|(id, _), _| open.contains(id));
    let t = &mut v.wb.state.tabs[i];
    if t.spark.is_some() || t.tabular.is_some() || t.explore.is_some() || t.notebook.is_some() || t.dashboard.is_some() {
        return None;
    }
    let tab_id = t.id;
    let dialect = t.syntax().dialect();
    let names = t.editor.refresh_params(&t.text, dialect).to_vec();
    if names.is_empty() {
        return None;
    }
    let mut row = h_flex()
        .id("param-strip")
        .flex_wrap()
        .gap_2()
        .px_2()
        .py_0p5()
        .bg(theme.sidebar)
        .border_b_1()
        .border_color(theme.border)
        .text_sm()
        .child(
            h_flex()
                .id("param-strip-header")
                .gap_1()
                .text_color(theme.muted_foreground)
                .child(icon(ph::SLIDERS_HORIZONTAL))
                .child("Parameters")
                .tooltip(|window, cx| Tooltip::new(PARAMS_TIP).build(window, cx)),
        );
    for (n, name) in names.iter().enumerate() {
        let key = name.to_lowercase();
        let state_val = t.editor.param_values.get(&key).cloned().unwrap_or_default();
        let (input, last) = v.tabbody_ui.params.entry((tab_id, key.clone())).or_insert_with(|| {
            let val = state_val.clone();
            let e = cx.new(|cx| InputState::new(window, cx).placeholder("NULL").default_value(val));
            cx.subscribe(&e, |_, _, _: &InputEvent, cx| cx.notify()).detach();
            (e, state_val.clone())
        });
        if state_val != *last {
            // the state changed elsewhere (a restored tab): the input follows
            *last = state_val.clone();
            let val = state_val.clone();
            input.update(cx, |e, cx| e.set_value(val, window, cx));
        } else {
            let typed = input.read(cx).value().to_string();
            if typed != *last {
                *last = typed.clone();
                t.editor.param_values.insert(key.clone(), typed);
            }
        }
        row = row.child(
            h_flex()
                .gap_1()
                .child(div().font_family(theme.mono_font_family.clone()).child(name.clone()))
                .child(div().id(("param-input", n)).w(px(110.)).child(Input::new(input).xsmall().aria_label(format!("parameter {name}")))),
        );
    }
    Some(row.into_any_element())
}

/// Above the editor of a script that a coding agent proposed: who, why, and the decision.
pub(crate) fn proposal_bar(v: &mut CobaltView, i: usize, cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    use cobalt_workbench::agents::ProposalState;
    let theme = cx.theme().clone();
    let t = &v.wb.state.tabs[i];
    let tab = t.id;
    let p = v.wb.agents.proposal(t.proposal?)?;
    let running = p.state == ProposalState::Running || matches!(t.conn, cobalt_workbench::state::ConnState::Connecting);
    let text = format!("{} proposes this script for {}: {}", p.agent, p.connection_name, p.reason);
    Some(
        h_flex()
            .id("proposal-bar")
            .role(Role::Group)
            .aria_label(text.clone())
            .test_support()
            .w_full()
            .px_2()
            .py_1()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.primary.opacity(0.12))
            .text_sm()
            .child(crate::kit::icon(ph::ROBOT).text_color(theme.primary))
            .child(div().flex_1().min_w_0().child(text))
            .child(Button::new("proposal-run").small().primary().label("Run").accessibility_label("Run the proposed script").disabled(running).on_click(cx.listener(move |v, _, _, cx| {
                v.pull_editors(cx);
                let ((), toasts) = v.wb.with_cx(|state, c| cobalt_workbench::agents::run_proposal(state, c, tab));
                v.add_toasts(toasts);
                cx.notify();
            })))
            .child(Button::new("proposal-dismiss").small().outline().label("Dismiss").accessibility_label("Dismiss the proposed script").disabled(running).on_click(cx.listener(move |v, _, _, cx| {
                v.pull_editors(cx);
                let toasts = cobalt_workbench::workbench::Toasts::default();
                {
                    // the proposals and the state, borrowed at once
                    let agents = v.wb.agents.clone();
                    let (state, c) = v.wb.split(&toasts);
                    cobalt_workbench::agents::dismiss(&agents, state, &c, tab);
                }
                v.add_toasts(toasts.into_inner());
                cx.notify();
            })))
            .into_any_element(),
    )
}
