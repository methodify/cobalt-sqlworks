//! The command dispatcher both front ends share: a [`Command`] (menu, palette, shortcut,
//! toolbar) becomes state changes and `ops` calls. Commands about the front end's own editor model,
//! focus or window come back as [`Dispatched::Front`] for the front end to do.

use crate::commands::Command;
use crate::copy::CopyKind;
use crate::ops::{self, Ctx};
use crate::state::*;
use cobalt_core::*;

/// The user guide (site/docs).
const DOCS_URL: &str = "https://cobaltsql.org/docs/";

/// What [`dispatch`] did with a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dispatched {
    Done,
    /// The front end does this one (the editor, focus, or the window).
    Front(Command),
}

/// Run `cmd`. `dark` is whether the theme shown now is dark (for Toggle theme).
pub fn dispatch(state: &mut AppState, cx: &Ctx, cmd: Command, dark: bool) -> Dispatched {
    let idx = state.active_tab;
    match cmd {
        Command::NewQuery => {
            // inherit the active tab's connection
            let (profile, db) = state.active().map(|t| (t.profile.as_ref().map(|p| p.id), t.conn.database().map(str::to_string))).unwrap_or((None, None));
            ops::new_query_tab(state, cx, profile, db, None, false);
        }
        Command::NewSparkQuery => {
            let (binding, names) = crate::sparkq::inherited_binding(state);
            let ask = binding.is_none();
            let i = crate::sparkq::new_tab(state, cx, binding, names, None);
            if ask && state.fabric.slot.is_some() {
                state.dialog = Dialog::SparkLakehouse { tab_index: Some(i), workspace: None };
            }
        }
        Command::NewLocalQuery => {
            crate::localq::new_tab(state, cx, None);
        }
        Command::NewDaxQuery => {
            // inherit the active tab's model, else ask
            let inherited = state.active().and_then(|t| t.tabular.as_ref()).map(|tt| (tt.target.clone(), tt.profile));
            match inherited {
                Some((target, profile)) => {
                    crate::tabularq::choose(state, cx, None, false, target, profile);
                }
                None => crate::tabularq::open_chooser(state, cx, None, false),
            }
        }
        Command::NewDashboard => {
            crate::dashboard::new_tab(state, cx, cobalt_core::DashboardFile::default(), None, None);
        }
        Command::NewNotebook => {
            let lang = if cx.settings.notebooks.default_language.eq_ignore_ascii_case("pyspark") { cobalt_notebook::CellLanguage::Python } else { cobalt_notebook::CellLanguage::Sql };
            crate::notebook::new_tab(state, cx, lang);
        }
        Command::ExportNotebookHtml => {
            if let Some(i) = idx {
                if state.tabs[i].is_notebook() {
                    crate::notebook::export(state, cx, i, crate::notebook::ExportKind::Html, None);
                } else {
                    cx.toast(ToastKind::Info, "Open a notebook tab to export it.");
                }
            }
        }
        Command::ExportNotebookMarkdown => {
            if let Some(i) = idx {
                if state.tabs[i].is_notebook() {
                    crate::notebook::export(state, cx, i, crate::notebook::ExportKind::Markdown, None);
                } else {
                    cx.toast(ToastKind::Info, "Open a notebook tab to export it.");
                }
            }
        }
        Command::RunAllCells => {
            if let Some(i) = idx {
                if state.tabs[i].is_notebook() {
                    ops::run(state, cx, i, RunMode::All);
                }
            }
        }
        Command::RunCellsAbove => {
            if let Some(i) = idx {
                if let Some(sel) = state.tabs[i].notebook.as_deref().map(|nb| nb.selected) {
                    crate::notebook::run_cells(state, cx, i, (0..sel).collect());
                }
            }
        }
        Command::RunCellsBelow => {
            if let Some(i) = idx {
                if let Some((sel, n)) = state.tabs[i].notebook.as_deref().map(|nb| (nb.selected, nb.cells.len())) {
                    crate::notebook::run_cells(state, cx, i, (sel..n).collect());
                }
            }
        }
        Command::RunCellSelection => {
            if let Some(i) = idx {
                match state.tabs[i].notebook.as_deref().map(|nb| nb.selected) {
                    Some(sel) => crate::notebook::run_selection(state, cx, i, sel),
                    // in a query tab: the selection, as F5 does
                    None => ops::run(state, cx, i, RunMode::Selection),
                }
            }
        }
        Command::AddCodeCell | Command::AddMarkdownCell => {
            if let Some(i) = idx {
                if let Some(sel) = state.tabs[i].notebook.as_deref().map(|nb| nb.selected) {
                    let kind = if cmd == Command::AddCodeCell { cobalt_notebook::CellKind::Code } else { cobalt_notebook::CellKind::Markdown };
                    crate::notebook::insert_cell(state, i, sel + 1, kind, true);
                }
            }
        }
        Command::SparkRuntime => {
            state.settings_open = true;
            state.settings_scroll_to = Some("Spark runtime");
        }
        Command::KernelRestart => {
            crate::kernel::stop(&mut state.kernel);
            state.kernel_restart_pending = true;
        }
        Command::Shadows => {
            state.shadows.open = !state.shadows.open;
            if state.shadows.open {
                crate::notebook::refresh_shadows(state);
            }
        }
        Command::KernelStop => crate::kernel::stop(&mut state.kernel),
        Command::KernelStart => ops::tree_action(state, cx, crate::actions::TreeAction::SparkSession(true)),
        Command::KernelInterrupt => match crate::kernel::interrupt(&mut state.kernel) {
            crate::kernel::InterruptAction::Sent => cx.toast(ToastKind::Info, "Interrupting — Spark jobs are being cancelled. Interrupt again to end the session."),
            crate::kernel::InterruptAction::Killed => cx.toast(ToastKind::Info, "Stopping the Spark session; the next run starts a new one."),
            crate::kernel::InterruptAction::Nothing => cx.toast(ToastKind::Info, "Nothing is running on the Spark session."),
        },
        Command::KernelLog => state.kernel.log_open = !state.kernel.log_open,
        Command::OpenFile => ops::open_file(state, cx, None),
        Command::OpenPlanFile => {
            if let Some(p) = rfd::FileDialog::new().add_filter("Execution plan", &["sqlplan", "xml"]).pick_file() {
                ops::open_plan_file(state, cx, p);
            }
        }
        Command::SaveFile => {
            if let Some(i) = idx {
                ops::save_file(state, cx, i, false);
            }
        }
        Command::SaveFileAs => {
            if let Some(i) = idx {
                ops::save_file(state, cx, i, true);
            }
        }
        Command::CloseTab => {
            if let Some(i) = idx {
                ops::close_tab(state, cx, i, false);
            }
        }
        Command::ReopenClosedTab => ops::reopen_closed_tab(state, cx),
        Command::NextTab | Command::PrevTab => {
            if let Some(i) = idx {
                let id = state.tabs[i].id;
                let gid = state.layout.group_of(id).unwrap_or(state.layout.active_group());
                let tabs = state.layout.group_tabs(gid);
                if let Some(p) = tabs.iter().position(|t| *t == id) {
                    let n = tabs.len();
                    let next = tabs[if cmd == Command::NextTab { (p + 1) % n } else { (p + n - 1) % n }];
                    state.active_tab = state.tab_index(next);
                }
            }
        }
        Command::MoveTabLeft | Command::MoveTabRight => {
            if let Some(i) = idx {
                let id = state.tabs[i].id;
                if let Some(gid) = state.layout.group_of(id) {
                    let tabs = state.layout.group_tabs(gid);
                    if let Some(p) = tabs.iter().position(|t| *t == id) {
                        let index = if cmd == Command::MoveTabLeft { p.saturating_sub(1) } else { p + 1 };
                        ops::move_tab(state, id, crate::layout::Target::Strip { group: gid, index });
                    }
                }
            }
        }
        Command::SplitRight | Command::SplitDown => {
            if let Some(i) = idx {
                let id = state.tabs[i].id;
                if let Some(gid) = state.layout.group_of(id) {
                    let side = if cmd == Command::SplitRight { crate::layout::Side::Right } else { crate::layout::Side::Down };
                    ops::move_tab(state, id, crate::layout::Target::Split { group: gid, side });
                }
            }
        }
        Command::MoveTabGroupLeft | Command::MoveTabGroupRight | Command::MoveTabGroupUp | Command::MoveTabGroupDown => {
            if let Some(i) = idx {
                let id = state.tabs[i].id;
                if let Some(gid) = state.layout.group_of(id) {
                    let side = match cmd {
                        Command::MoveTabGroupLeft => crate::layout::Side::Left,
                        Command::MoveTabGroupRight => crate::layout::Side::Right,
                        Command::MoveTabGroupUp => crate::layout::Side::Up,
                        _ => crate::layout::Side::Down,
                    };
                    match state.layout.neighbour(gid, side, &state.group_rects) {
                        Some(n) => ops::move_tab(state, id, crate::layout::Target::Strip { group: n, index: usize::MAX }),
                        None => ops::move_tab(state, id, crate::layout::Target::Split { group: gid, side }),
                    }
                }
            }
        }
        Command::FocusGroup1 | Command::FocusGroup2 | Command::FocusGroup3 => {
            let n = match cmd {
                Command::FocusGroup1 => 0,
                Command::FocusGroup2 => 1,
                _ => 2,
            };
            if let Some(g) = state.layout.groups_in_order().get(n).copied() {
                state.layout.set_active_group(g);
                state.active_tab = state.layout.active_tab().and_then(|id| state.tab_index(id));
                state.focus = Focus::Editor;
                if let Some(i) = state.active_tab {
                    state.tabs[i].editor.request_focus = true;
                }
            }
        }
        Command::Tab1 | Command::Tab2 | Command::Tab3 | Command::Tab4 | Command::Tab5 | Command::Tab6 | Command::Tab7 | Command::Tab8 | Command::Tab9 => {
            let n = match cmd {
                Command::Tab1 => 0,
                Command::Tab2 => 1,
                Command::Tab3 => 2,
                Command::Tab4 => 3,
                Command::Tab5 => 4,
                Command::Tab6 => 5,
                Command::Tab7 => 6,
                Command::Tab8 => 7,
                _ => 8,
            };
            let tabs = state.layout.group_tabs(state.layout.active_group());
            if let Some(t) = tabs.get(n) {
                state.active_tab = state.tab_index(*t);
            }
        }
        Command::MaximizeGroup => {
            let g = state.layout.active_group();
            state.layout.toggle_maximize(g);
        }
        Command::CloseGroup => {
            let g = state.layout.active_group();
            ops::close_group(state, cx, g);
        }
        Command::EqualizeGroups => state.layout.equalize(),
        Command::ImportAdsSettings => {
            let path = cobalt_store::default_ads_settings_path().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
            state.dialog = Dialog::AdsImport { path, summary: None, error: None };
        }
        Command::ExportConnections => {
            if let Some(p) = rfd::FileDialog::new().add_filter("JSON", &["json"]).set_file_name("cobalt-connections.json").save_file() {
                ops::export_connections(state, cx, &p);
            }
        }
        Command::ImportConnections => {
            if let Some(p) = rfd::FileDialog::new().add_filter("JSON", &["json"]).pick_file() {
                ops::import_connections(state, cx, &p);
            }
        }
        Command::ImportLocalFile => match idx.filter(|i| state.tabs[*i].local.as_ref().is_some_and(|l| l.file.is_some())) {
            Some(i) => crate::localq::import_file_into_connection(state, cx, i),
            None => cx.toast(ToastKind::Info, "Open a data file as a local table first: this imports that tab's file."),
        },
        Command::ImportFile => {
            if let Some(i) = idx {
                ops::open_import_dialog(state, cx, i, None);
            }
        }
        Command::NewConnection => ops::open_connection_dialog(state, cx, None, None, None),
        Command::BrowseAzure => {
            if cx.settings.features.azure_discovery {
                crate::azure::browse(state, cx);
            } else {
                cx.toast(ToastKind::Info, "Browsing Azure is turned off (Settings › Advanced › Features).");
            }
        }
        Command::OpenSqliteDatabase => ops::pick_file_database(state, cx, false, None),
        Command::NewSqliteDatabase => ops::pick_file_database(state, cx, true, Some(cobalt_core::EngineFamily::Sqlite)),
        Command::NewDuckDbDatabase => ops::pick_file_database(state, cx, true, Some(cobalt_core::EngineFamily::DuckDb)),
        Command::ConnectTab => {
            if let Some(i) = idx {
                let t = &state.tabs[i];
                if t.tabular.is_some() {
                    crate::tabularq::open_chooser(state, cx, Some(i), t.explore.is_some());
                    return Dispatched::Done;
                }
                if t.local.is_some() {
                    cx.toast(ToastKind::Info, "A Local tab queries the local tables (results of open tabs); it has no connection.");
                    return Dispatched::Done;
                }
                if t.spark.is_some() {
                    let ws = t.spark.as_ref().and_then(|s| s.binding.as_ref()).map(|b| b.workspace_id.clone());
                    state.dialog = Dialog::SparkLakehouse { tab_index: Some(i), workspace: ws };
                    return Dispatched::Done;
                }
                match t.profile.clone() {
                    Some(p) => {
                        let tab = t.id;
                        let db = t.reconnect_database();
                        ops::begin_connect(state, cx, p, ConnectPurpose::Tab { tab, database: db });
                    }
                    None => state.dialog = Dialog::ChangeConnection { tab_index: i },
                }
            }
        }
        Command::DisconnectTab => {
            if let Some(i) = idx {
                ops::disconnect_tab(state, cx, i);
            }
        }
        Command::ChangeConnection => {
            if let Some(i) = idx {
                if state.tabs[i].tabular.is_some() {
                    let explore = state.tabs[i].explore.is_some();
                    crate::tabularq::open_chooser(state, cx, Some(i), explore);
                    return Dispatched::Done;
                }
                if state.tabs[i].local.is_some() {
                    cx.toast(ToastKind::Info, "A Local tab queries the local tables (results of open tabs); it has no connection.");
                    return Dispatched::Done;
                }
                if state.tabs[i].spark.is_some() {
                    let ws = state.tabs[i].spark.as_ref().and_then(|s| s.binding.as_ref()).map(|b| b.workspace_id.clone());
                    state.dialog = Dialog::SparkLakehouse { tab_index: Some(i), workspace: ws };
                    return Dispatched::Done;
                }
                state.dialog = Dialog::ChangeConnection { tab_index: i };
            } else {
                ops::open_connection_dialog(state, cx, None, None, None);
            }
        }
        Command::RefreshTree => {
            let ids: Vec<ProfileId> = state.library.servers.iter().filter(|(_, s)| s.creds.is_some()).map(|(id, _)| *id).collect();
            for id in ids {
                ops::tree_action(state, cx, crate::actions::TreeAction::RefreshServer(id));
            }
        }
        Command::RefreshIntelliSense => {
            if let Some(t) = state.active() {
                if let (Some(p), Some(db)) = (t.profile.clone(), t.conn.database().map(str::to_string)) {
                    let tab = t.id;
                    let _ = cx.store.invalidate_catalog(p.id, Some(&db));
                    ops::request_meta(state, cx, p.id, crate::session::MetadataRequest::LoadCatalog { database: db.clone(), foreign_keys: cx.settings.features.catalog_foreign_keys }, MetaPurpose::Catalog { tab, database: db });
                    state.flash("Refreshing IntelliSense…");
                }
            }
        }
        Command::RunQuery => {
            if let Some(i) = idx {
                ops::run(state, cx, i, RunMode::All);
            }
        }
        Command::RunCurrentStatement => {
            if let Some(i) = idx {
                ops::run(state, cx, i, RunMode::Current);
            }
        }
        Command::RunToFile => {
            if let Some(i) = idx {
                ops::open_run_to_file(state, cx, i, RunMode::All);
            }
        }
        Command::CancelQuery => {
            if let Some(i) = idx {
                ops::cancel(state, cx, i);
            }
        }
        Command::EstimatedPlan => {
            if let Some(i) = idx {
                ops::run(state, cx, i, RunMode::EstimatedPlan);
            }
        }
        Command::ToggleActualPlan => {
            if let Some(t) = state.active_mut() {
                t.actual_plan = !t.actual_plan;
            }
        }
        Command::ToggleStatistics => {
            if let Some(t) = state.active_mut() {
                let on = !(t.exec.statistics_io && t.exec.statistics_time);
                t.exec.statistics_io = on;
                t.exec.statistics_time = on;
                state.flash(if on { "IO and time statistics on: the Messages tab shows them as a table" } else { "IO and time statistics off" });
            }
        }
        Command::ParseQuery => {
            if let Some(i) = idx {
                let t = &state.tabs[i];
                if t.spark.is_some() {
                    crate::sparkq::parse(state, cx, i);
                    return Dispatched::Done;
                }
                if !t.can_parse() {
                    cx.toast(ToastKind::Info, "Parse works on SQL Server connections.");
                    return Dispatched::Done;
                }
                let script = format!("SET PARSEONLY ON;\n{}\nSET PARSEONLY OFF;", t.text);
                if t.conn.is_connected() {
                    let opts = t.exec.clone();
                    ops::execute(state, cx, i, script, opts, 1);
                    state.tabs[i].results_tab = ResultsTab::Messages;
                } else {
                    cx.toast(ToastKind::Warning, "Connect first to parse against the server.");
                }
            }
        }
        Command::ExecutionOptions => {
            if let Some(i) = idx {
                state.dialog = Dialog::ExecOptions { tab_index: i, opts: state.tabs[i].exec.clone() };
            }
        }
        Command::ToggleResults => {
            if let Some(t) = state.active_mut() {
                t.results_visible = !t.results_visible;
            }
        }
        Command::CopySelection | Command::CopyWithHeaders | Command::CopyHeaders | Command::CopyAsMarkdown | Command::CopyAsJson | Command::CopyAsCsv | Command::CopyAsInsert | Command::CopyAsInList => {
            if let Some(i) = idx {
                if let Some(set) = focused_set(state, i) {
                    let kind = match cmd {
                        Command::CopySelection => CopyKind::Tsv,
                        Command::CopyWithHeaders => CopyKind::TsvWithHeaders,
                        Command::CopyHeaders => CopyKind::HeadersOnly,
                        Command::CopyAsMarkdown => CopyKind::Markdown,
                        Command::CopyAsJson => CopyKind::Json,
                        Command::CopyAsCsv => CopyKind::Csv,
                        Command::CopyAsInsert => CopyKind::Insert,
                        _ => CopyKind::InList,
                    };
                    ops::copy_cells(state, cx, i, set, kind);
                }
            }
        }
        Command::SelectAllCells => {
            if let Some(i) = idx {
                if let Some(set) = focused_set(state, i) {
                    state.tabs[i].run.as_mut().unwrap().result_sets[set].grid.selection = Selection::All;
                }
            }
        }
        Command::FindInResults => {
            if let Some(i) = idx {
                if let Some(set) = focused_set(state, i) {
                    let g = &mut state.tabs[i].run.as_mut().unwrap().result_sets[set].grid;
                    if g.find.is_none() {
                        g.find = Some(GridFind::default());
                    }
                }
            }
        }
        Command::ProfileColumns => {
            if let Some(i) = idx {
                if let Some(set) = focused_set(state, i) {
                    ops::results_action(state, cx, i, crate::actions::ResultsAction::Profile { set });
                }
            }
        }
        Command::OpenInExcel => {
            if let Some(i) = idx {
                if let Some(set) = focused_set(state, i) {
                    ops::open_in_excel(state, cx, i, set, false);
                }
            }
        }
        Command::SaveAsTable => {
            if let Some(i) = idx {
                if let Some(set) = focused_set(state, i) {
                    ops::open_results_to_table(state, cx, i, set, false);
                }
            }
        }
        Command::SaveResultsCsv | Command::SaveResultsExcel | Command::SaveResultsJson | Command::SaveResultsXml | Command::SaveResultsMarkdown | Command::SaveResultsParquet | Command::SaveResultsArrow | Command::SaveResultsDelta => {
            if let Some(i) = idx {
                if let Some(set) = focused_set(state, i) {
                    ops::open_export_dialog(state, cx, i, set, false);
                    let fi = match cmd {
                        Command::SaveResultsCsv => 0,
                        Command::SaveResultsExcel => 2,
                        Command::SaveResultsJson => 3,
                        Command::SaveResultsXml => 5,
                        Command::SaveResultsMarkdown => 6,
                        Command::SaveResultsParquet => 7,
                        Command::SaveResultsArrow => 8,
                        _ => 9,
                    };
                    if let Dialog::Export(d) = &mut state.dialog {
                        d.format_index = fi;
                        let ext = ops::FORMAT_LABELS[fi].1;
                        d.path = std::path::Path::new(&d.path).with_extension(if ext == "delta" { "" } else { ext }).to_string_lossy().to_string();
                    }
                }
            }
        }
        Command::MaximizeResultSet => {
            if let Some(i) = idx {
                if let Some(set) = focused_set(state, i) {
                    let r = state.tabs[i].run.as_mut().unwrap();
                    r.maximized = if r.maximized == Some(set) { None } else { Some(set) };
                }
            }
        }
        Command::OpenCellViewer => {
            if let Some(i) = idx {
                if let Some(set) = focused_set(state, i) {
                    let g = &mut state.tabs[i].run.as_mut().unwrap().result_sets[set].grid;
                    if let Some(a) = g.anchor {
                        g.viewer = Some(a);
                    }
                }
            }
        }
        Command::ClearFilters => {
            if let Some(i) = idx {
                if let Some(set) = focused_set(state, i) {
                    ops::apply_view(state, cx, i, set, cobalt_results::ViewSpec::default());
                }
            }
        }
        Command::SavePlanFile => {
            if let Some(t) = state.active() {
                if let Some(pv) = t.run.as_ref().and_then(|r| r.plan_in_view()) {
                    match crate::plan::save_as(pv) {
                        Some(Ok(path)) => state.flash(format!("Saved {path}")),
                        Some(Err(e)) => cx.toast(ToastKind::Error, e),
                        None => {}
                    }
                } else {
                    cx.toast(ToastKind::Warning, "No execution plan in this tab.");
                }
            }
        }
        Command::ShowPlanXml => {
            if let Some(t) = state.active() {
                if let Some(pv) = t.run.as_ref().and_then(|r| r.plan_in_view()) {
                    let xml = pv.xml.clone();
                    let title = if pv.source == cobalt_plan::PlanSource::SqlServer { "Plan XML" } else { "EXPLAIN JSON" };
                    let idx = state.new_tab();
                    state.tabs[idx].title = title.into();
                    state.tabs[idx].custom_title = true;
                    state.tabs[idx].text = xml;
                    state.tabs[idx].mark_saved();
                }
            }
        }
        Command::PlanZoomIn | Command::PlanZoomOut | Command::PlanZoomFit => {
            if let Some(t) = state.active_mut() {
                if let Some(pv) = t.run.as_mut().and_then(|r| r.plan_in_view_mut()) {
                    match cmd {
                        Command::PlanZoomIn => pv.zoom = (pv.zoom * 1.2).min(4.0),
                        Command::PlanZoomOut => pv.zoom = (pv.zoom / 1.2).max(0.2),
                        _ => {
                            pv.zoom = 0.0;
                        }
                    }
                }
            }
        }
        Command::Palette => {
            state.palette_open = !state.palette_open;
            state.palette_query.clear();
            state.palette_selected = 0;
        }
        Command::FindObject => {
            state.palette_open = true;
            state.palette_query = "#".into();
            state.palette_selected = 0;
        }
        Command::ToggleSidebar => state.sidebar_visible = !state.sidebar_visible,
        Command::ShowServers => {
            state.sidebar_visible = true;
            state.sidebar_view = SidebarView::Servers;
        }
        Command::ShowLocal => {
            state.sidebar_visible = true;
            state.sidebar_view = SidebarView::Local;
        }
        Command::ShowFabric => {
            state.sidebar_visible = true;
            state.sidebar_view = SidebarView::Fabric;
        }
        Command::ShowLakehouse => {
            state.sidebar_visible = true;
            state.sidebar_view = SidebarView::Lakehouse;
        }
        Command::ShowHistory => {
            state.sidebar_visible = true;
            state.sidebar_view = SidebarView::History;
            state.history.loaded = false;
        }
        Command::ShowFiles => {
            state.sidebar_visible = true;
            state.sidebar_view = SidebarView::Files;
        }
        Command::Welcome => {
            state.settings_patch.push(SettingsPatch::ShowWelcome(true));
            ops::new_query_tab(state, cx, None, None, None, false);
        }
        Command::ShowSettings => state.settings_open = true,
        Command::ToggleTheme => {
            let next = cx.settings.appearance.theme.toggled(dark);
            state.settings_patch.push(SettingsPatch::Theme(next));
        }
        Command::ZoomIn => state.settings_patch.push(SettingsPatch::UiScale((cx.settings.appearance.ui_scale + 0.1).min(2.5))),
        Command::ZoomOut => state.settings_patch.push(SettingsPatch::UiScale((cx.settings.appearance.ui_scale - 0.1).max(0.6))),
        Command::ZoomReset => state.settings_patch.push(SettingsPatch::UiScale(1.0)),
        Command::About => state.about_open = true,
        Command::Documentation => {
            if let Err(e) = open::that(DOCS_URL) {
                cx.toast(ToastKind::Error, format!("Could not open {DOCS_URL}: {e}"));
            }
        }
        Command::Changelog => {
            state.changelog.open = true;
            crate::update::fetch_changelog(state, cx);
        }
        Command::RefreshDatabases => {
            if let Some(i) = idx {
                let tab = state.tabs[i].id;
                ops::handle_followups(state, cx, vec![Followup::LoadTabDatabases(tab)]);
            }
        }
        Command::CheckForUpdates => state.update_check_requested = true,
        Command::KeyboardShortcuts => state.shortcuts_open = true,
        Command::Diagnostics => state.dialog = Dialog::Diagnostics,
        Command::QueryStoreTop => crate::querystore::from_tab(state, cx, idx, crate::querystore::View::Top),
        Command::QueryStoreRegressed => crate::querystore::from_tab(state, cx, idx, crate::querystore::View::Regressed),
        Command::Quit
        | Command::Find
        | Command::Replace
        | Command::GoToLine
        | Command::ToggleLineComment
        | Command::ToggleBlockComment
        | Command::TriggerCompletion
        | Command::SaveCompletionReport
        | Command::UppercaseKeywords
        | Command::FocusEditorOrResults
        | Command::FormatDocument
        | Command::SendFeedback
        | Command::PopOutPlan
        | Command::PopOutCell
        | Command::PopOutResults
        | Command::PopOutDashboard => return Dispatched::Front(cmd),
    }
    Dispatched::Done
}

pub fn focused_set(state: &AppState, idx: usize) -> Option<usize> {
    let r = state.tabs.get(idx)?.run.as_ref()?;
    r.result_sets.iter().position(|s| s.grid.focused && !s.is_plan).or_else(|| r.result_sets.iter().position(|s| !s.is_plan))
}
