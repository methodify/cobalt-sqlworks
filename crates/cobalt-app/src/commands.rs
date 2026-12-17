//! Every user-invocable action, its palette label, category and default shortcut.
//!
//! ADS/SSMS muscle memory is preserved: F5 runs, Ctrl+L estimated plan, Ctrl+M actual plan,
//! Ctrl+Shift+C copy with headers, Ctrl+N new query, F1 / Ctrl+Shift+P palette.

use egui::{Key, KeyboardShortcut, Modifiers};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Command {
    // file
    NewQuery,
    /// A query tab on the local Spark session (Spark SQL against a lakehouse).
    NewSparkQuery,
    /// A DAX query tab on a semantic model (inherits the active tab's model, else a chooser).
    NewDaxQuery,
    /// A Local query tab: SQL over the local tables (results of open tabs, files).
    NewLocalQuery,
    NewNotebook,
    NewDashboard,
    OpenFile,
    SaveFile,
    SaveFileAs,
    CloseTab,
    ReopenClosedTab,
    NextTab,
    PrevTab,
    // editor groups
    MoveTabLeft,
    MoveTabRight,
    SplitRight,
    SplitDown,
    MoveTabGroupLeft,
    MoveTabGroupRight,
    MoveTabGroupUp,
    MoveTabGroupDown,
    FocusGroup1,
    FocusGroup2,
    FocusGroup3,
    MaximizeGroup,
    CloseGroup,
    EqualizeGroups,
    Tab1,
    Tab2,
    Tab3,
    Tab4,
    Tab5,
    Tab6,
    Tab7,
    Tab8,
    Tab9,
    ImportAdsSettings,
    ImportConnections,
    ExportConnections,
    ImportFile,
    ExportNotebookHtml,
    ExportNotebookMarkdown,
    RunAllCells,
    RunCellsAbove,
    RunCellsBelow,
    RunCellSelection,
    AddCodeCell,
    AddMarkdownCell,
    SparkRuntime,
    /// Start the local Spark session (with the active Spark tab's or notebook's lakehouse).
    KernelStart,
    /// Interrupt whatever statement or cell the session is running.
    KernelInterrupt,
    KernelRestart,
    KernelStop,
    KernelLog,
    Shadows,
    Quit,
    // connections
    NewConnection,
    ConnectTab,
    DisconnectTab,
    ChangeConnection,
    RefreshTree,
    RefreshDatabases,
    RefreshIntelliSense,
    FindObject,
    // query
    RunQuery,
    RunCurrentStatement,
    RunToFile,
    CancelQuery,
    EstimatedPlan,
    ToggleActualPlan,
    ToggleStatistics,
    ParseQuery,
    FormatDocument,
    ExecutionOptions,
    // editor
    Find,
    Replace,
    GoToLine,
    ToggleLineComment,
    ToggleBlockComment,
    TriggerCompletion,
    UppercaseKeywords,
    // results
    ToggleResults,
    FocusEditorOrResults,
    CopySelection,
    CopyWithHeaders,
    CopyHeaders,
    CopyAsMarkdown,
    CopyAsJson,
    CopyAsCsv,
    CopyAsInsert,
    CopyAsInList,
    SelectAllCells,
    FindInResults,
    SaveResultsCsv,
    SaveResultsExcel,
    OpenInExcel,
    SaveAsTable,
    ProfileColumns,
    SaveResultsJson,
    SaveResultsXml,
    SaveResultsMarkdown,
    SaveResultsParquet,
    SaveResultsArrow,
    SaveResultsDelta,
    MaximizeResultSet,
    OpenCellViewer,
    ClearFilters,
    // plan
    OpenPlanFile,
    OpenSqliteDatabase,
    NewSqliteDatabase,
    NewDuckDbDatabase,
    SavePlanFile,
    ShowPlanXml,
    PlanZoomIn,
    PlanZoomOut,
    PlanZoomFit,
    // view
    Palette,
    ToggleSidebar,
    ShowServers,
    ShowLocal,
    ShowHistory,
    ShowFiles,
    Welcome,
    ShowFabric,
    ShowLakehouse,
    ShowSettings,
    ToggleTheme,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    // help
    About,
    /// Help → What's new: the changelog in a window.
    Changelog,
    CheckForUpdates,
    KeyboardShortcuts,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    File,
    Connection,
    Query,
    Editor,
    Results,
    Plan,
    View,
    Help,
}

impl Category {
    pub fn label(&self) -> &'static str {
        match self {
            Category::File => "File",
            Category::Connection => "Connection",
            Category::Query => "Query",
            Category::Editor => "Editor",
            Category::Results => "Results",
            Category::Plan => "Plan",
            Category::View => "View",
            Category::Help => "Help",
        }
    }
}

pub struct CommandInfo {
    pub cmd: Command,
    pub id: &'static str,
    pub label: &'static str,
    pub category: Category,
    pub default_key: Option<KeyboardShortcut>,
}

const fn sc(mods: Modifiers, key: Key) -> Option<KeyboardShortcut> {
    Some(KeyboardShortcut::new(mods, key))
}
const CTRL: Modifiers = Modifiers::COMMAND;
const CTRL_SHIFT: Modifiers = Modifiers { alt: false, ctrl: false, shift: true, mac_cmd: false, command: true };
const SHIFT_ALT: Modifiers = Modifiers { alt: true, ctrl: false, shift: true, mac_cmd: false, command: false };
const ALT: Modifiers = Modifiers::ALT;
const CTRL_ALT: Modifiers = Modifiers { alt: true, ctrl: false, shift: false, mac_cmd: false, command: true };
const NONE: Modifiers = Modifiers::NONE;

pub static COMMANDS: &[CommandInfo] = &[
    CommandInfo { cmd: Command::NewQuery, id: "file.new_query", label: "New Query", category: Category::File, default_key: sc(CTRL, Key::N) },
    CommandInfo { cmd: Command::NewSparkQuery, id: "file.new_spark_query", label: "New Spark SQL Query", category: Category::File, default_key: None },
    CommandInfo { cmd: Command::NewDaxQuery, id: "file.new_dax_query", label: "New DAX Query", category: Category::File, default_key: None },
    CommandInfo { cmd: Command::NewLocalQuery, id: "file.new_local_query", label: "New Local Query", category: Category::File, default_key: None },
    CommandInfo { cmd: Command::NewNotebook, id: "file.new_notebook", label: "New Notebook", category: Category::File, default_key: sc(CTRL_SHIFT, Key::N) },
    CommandInfo { cmd: Command::NewDashboard, id: "file.new_dashboard", label: "New Dashboard", category: Category::File, default_key: None },
    CommandInfo { cmd: Command::OpenFile, id: "file.open", label: "Open File…", category: Category::File, default_key: sc(CTRL, Key::O) },
    CommandInfo { cmd: Command::ExportNotebookHtml, id: "notebook.export_html", label: "Export Notebook as HTML…", category: Category::File, default_key: None },
    CommandInfo { cmd: Command::ExportNotebookMarkdown, id: "notebook.export_markdown", label: "Export Notebook as Markdown…", category: Category::File, default_key: None },
    CommandInfo { cmd: Command::RunAllCells, id: "notebook.run_all", label: "Run All Cells", category: Category::Query, default_key: None },
    CommandInfo { cmd: Command::RunCellsAbove, id: "notebook.run_above", label: "Run Cells Above", category: Category::Query, default_key: None },
    CommandInfo { cmd: Command::RunCellsBelow, id: "notebook.run_below", label: "Run This Cell and All Below", category: Category::Query, default_key: None },
    CommandInfo { cmd: Command::RunCellSelection, id: "notebook.run_selection", label: "Run Selected Code in Cell", category: Category::Query, default_key: sc(CTRL_SHIFT, Key::Enter) },
    CommandInfo { cmd: Command::AddCodeCell, id: "notebook.add_code", label: "Add Code Cell", category: Category::Editor, default_key: None },
    CommandInfo { cmd: Command::AddMarkdownCell, id: "notebook.add_markdown", label: "Add Markdown Cell", category: Category::Editor, default_key: None },
    CommandInfo { cmd: Command::SparkRuntime, id: "view.spark_runtime", label: "Spark Runtime…", category: Category::View, default_key: None },
    CommandInfo { cmd: Command::KernelStart, id: "spark.session_start", label: "Start Spark Session", category: Category::Query, default_key: None },
    CommandInfo { cmd: Command::KernelInterrupt, id: "spark.interrupt", label: "Interrupt the Running Spark Statement", category: Category::Query, default_key: None },
    CommandInfo { cmd: Command::KernelRestart, id: "notebook.kernel_restart", label: "Restart Spark Session", category: Category::Query, default_key: None },
    CommandInfo { cmd: Command::KernelStop, id: "notebook.kernel_stop", label: "Stop Spark Session", category: Category::Query, default_key: None },
    CommandInfo { cmd: Command::KernelLog, id: "notebook.kernel_log", label: "Spark Session Log", category: Category::View, default_key: None },
    CommandInfo { cmd: Command::Shadows, id: "notebook.shadows", label: "Lakehouse Shadows…", category: Category::View, default_key: None },
    CommandInfo { cmd: Command::SaveFile, id: "file.save", label: "Save", category: Category::File, default_key: sc(CTRL, Key::S) },
    CommandInfo { cmd: Command::SaveFileAs, id: "file.save_as", label: "Save As…", category: Category::File, default_key: sc(CTRL_SHIFT, Key::S) },
    CommandInfo { cmd: Command::CloseTab, id: "file.close_tab", label: "Close Tab", category: Category::File, default_key: sc(CTRL, Key::W) },
    CommandInfo { cmd: Command::ReopenClosedTab, id: "file.reopen_closed", label: "Reopen Closed Tab", category: Category::File, default_key: sc(CTRL_SHIFT, Key::T) },
    CommandInfo { cmd: Command::NextTab, id: "file.next_tab", label: "Next Tab", category: Category::File, default_key: sc(CTRL, Key::Tab) },
    CommandInfo { cmd: Command::PrevTab, id: "file.prev_tab", label: "Previous Tab", category: Category::File, default_key: sc(CTRL_SHIFT, Key::Tab) },
    CommandInfo { cmd: Command::MoveTabLeft, id: "file.move_tab_left", label: "Move Tab Left", category: Category::File, default_key: sc(CTRL_SHIFT, Key::PageUp) },
    CommandInfo { cmd: Command::MoveTabRight, id: "file.move_tab_right", label: "Move Tab Right", category: Category::File, default_key: sc(CTRL_SHIFT, Key::PageDown) },
    CommandInfo { cmd: Command::Tab1, id: "file.tab_1", label: "Go to Tab 1", category: Category::File, default_key: sc(ALT, Key::Num1) },
    CommandInfo { cmd: Command::Tab2, id: "file.tab_2", label: "Go to Tab 2", category: Category::File, default_key: sc(ALT, Key::Num2) },
    CommandInfo { cmd: Command::Tab3, id: "file.tab_3", label: "Go to Tab 3", category: Category::File, default_key: sc(ALT, Key::Num3) },
    CommandInfo { cmd: Command::Tab4, id: "file.tab_4", label: "Go to Tab 4", category: Category::File, default_key: sc(ALT, Key::Num4) },
    CommandInfo { cmd: Command::Tab5, id: "file.tab_5", label: "Go to Tab 5", category: Category::File, default_key: sc(ALT, Key::Num5) },
    CommandInfo { cmd: Command::Tab6, id: "file.tab_6", label: "Go to Tab 6", category: Category::File, default_key: sc(ALT, Key::Num6) },
    CommandInfo { cmd: Command::Tab7, id: "file.tab_7", label: "Go to Tab 7", category: Category::File, default_key: sc(ALT, Key::Num7) },
    CommandInfo { cmd: Command::Tab8, id: "file.tab_8", label: "Go to Tab 8", category: Category::File, default_key: sc(ALT, Key::Num8) },
    CommandInfo { cmd: Command::Tab9, id: "file.tab_9", label: "Go to Tab 9", category: Category::File, default_key: sc(ALT, Key::Num9) },
    CommandInfo { cmd: Command::SplitRight, id: "view.split_right", label: "Split Editor Right", category: Category::View, default_key: sc(CTRL, Key::Backslash) },
    CommandInfo { cmd: Command::SplitDown, id: "view.split_down", label: "Split Editor Down", category: Category::View, default_key: sc(CTRL_SHIFT, Key::Backslash) },
    CommandInfo { cmd: Command::MoveTabGroupLeft, id: "view.move_tab_group_left", label: "Move Tab to Group Left", category: Category::View, default_key: sc(CTRL_ALT, Key::ArrowLeft) },
    CommandInfo { cmd: Command::MoveTabGroupRight, id: "view.move_tab_group_right", label: "Move Tab to Group Right", category: Category::View, default_key: sc(CTRL_ALT, Key::ArrowRight) },
    CommandInfo { cmd: Command::MoveTabGroupUp, id: "view.move_tab_group_up", label: "Move Tab to Group Above", category: Category::View, default_key: sc(CTRL_ALT, Key::ArrowUp) },
    CommandInfo { cmd: Command::MoveTabGroupDown, id: "view.move_tab_group_down", label: "Move Tab to Group Below", category: Category::View, default_key: sc(CTRL_ALT, Key::ArrowDown) },
    CommandInfo { cmd: Command::FocusGroup1, id: "view.focus_group_1", label: "Focus Group 1", category: Category::View, default_key: sc(CTRL, Key::Num1) },
    CommandInfo { cmd: Command::FocusGroup2, id: "view.focus_group_2", label: "Focus Group 2", category: Category::View, default_key: sc(CTRL, Key::Num2) },
    CommandInfo { cmd: Command::FocusGroup3, id: "view.focus_group_3", label: "Focus Group 3", category: Category::View, default_key: sc(CTRL, Key::Num3) },
    CommandInfo { cmd: Command::MaximizeGroup, id: "view.maximize_group", label: "Maximize / Restore Group", category: Category::View, default_key: sc(CTRL_SHIFT, Key::M) },
    CommandInfo { cmd: Command::CloseGroup, id: "view.close_group", label: "Close Group", category: Category::View, default_key: None },
    CommandInfo { cmd: Command::EqualizeGroups, id: "view.equalize_groups", label: "Equalize Group Sizes", category: Category::View, default_key: None },
    CommandInfo { cmd: Command::ImportAdsSettings, id: "file.import_ads", label: "Import Azure Data Studio Connections…", category: Category::File, default_key: None },
    CommandInfo { cmd: Command::ImportConnections, id: "file.import_connections", label: "Import Connections…", category: Category::File, default_key: None },
    CommandInfo { cmd: Command::ExportConnections, id: "file.export_connections", label: "Export Connections…", category: Category::File, default_key: None },
    CommandInfo { cmd: Command::ImportFile, id: "file.import_data", label: "Import Data from File…", category: Category::File, default_key: None },
    CommandInfo { cmd: Command::Quit, id: "file.quit", label: "Quit", category: Category::File, default_key: sc(CTRL, Key::Q) },
    CommandInfo { cmd: Command::NewConnection, id: "connection.new", label: "New Connection…", category: Category::Connection, default_key: sc(CTRL_SHIFT, Key::N) },
    CommandInfo { cmd: Command::ConnectTab, id: "connection.connect", label: "Connect", category: Category::Connection, default_key: None },
    CommandInfo { cmd: Command::DisconnectTab, id: "connection.disconnect", label: "Disconnect", category: Category::Connection, default_key: None },
    CommandInfo { cmd: Command::ChangeConnection, id: "connection.change", label: "Change Connection…", category: Category::Connection, default_key: None },
    CommandInfo { cmd: Command::RefreshTree, id: "connection.refresh_tree", label: "Refresh Object Explorer", category: Category::Connection, default_key: None },
    CommandInfo { cmd: Command::RefreshDatabases, id: "connection.refresh_databases", label: "Refresh Database List", category: Category::Connection, default_key: None },
    CommandInfo { cmd: Command::FindObject, id: "connection.find_object", label: "Go to Object…", category: Category::Connection, default_key: sc(CTRL_SHIFT, Key::O) },
    CommandInfo { cmd: Command::RefreshIntelliSense, id: "connection.refresh_intellisense", label: "Refresh IntelliSense Cache", category: Category::Connection, default_key: sc(NONE, Key::F7) },
    CommandInfo { cmd: Command::RunQuery, id: "query.run", label: "Run Query", category: Category::Query, default_key: sc(NONE, Key::F5) },
    CommandInfo { cmd: Command::RunCurrentStatement, id: "query.run_current", label: "Run Current Statement", category: Category::Query, default_key: sc(CTRL, Key::Enter) },
    CommandInfo { cmd: Command::RunToFile, id: "query.run_to_file", label: "Run to File…", category: Category::Query, default_key: sc(CTRL_SHIFT, Key::F5) },
    CommandInfo { cmd: Command::CancelQuery, id: "query.cancel", label: "Cancel Query", category: Category::Query, default_key: sc(ALT, Key::C) },
    CommandInfo { cmd: Command::EstimatedPlan, id: "query.estimated_plan", label: "Display Estimated Execution Plan", category: Category::Query, default_key: sc(CTRL, Key::L) },
    CommandInfo { cmd: Command::ToggleStatistics, id: "query.statistics", label: "Include IO and Time Statistics", category: Category::Query, default_key: None },
    CommandInfo { cmd: Command::ToggleActualPlan, id: "query.actual_plan", label: "Include Actual Execution Plan", category: Category::Query, default_key: sc(CTRL, Key::M) },
    CommandInfo { cmd: Command::ParseQuery, id: "query.parse", label: "Parse Query", category: Category::Query, default_key: sc(SHIFT_ALT, Key::P) },
    CommandInfo { cmd: Command::FormatDocument, id: "query.format", label: "Format Document", category: Category::Query, default_key: sc(SHIFT_ALT, Key::F) },
    CommandInfo { cmd: Command::ExecutionOptions, id: "query.options", label: "Execution Options…", category: Category::Query, default_key: None },
    CommandInfo { cmd: Command::Find, id: "editor.find", label: "Find", category: Category::Editor, default_key: sc(CTRL, Key::F) },
    CommandInfo { cmd: Command::Replace, id: "editor.replace", label: "Replace", category: Category::Editor, default_key: sc(CTRL, Key::H) },
    CommandInfo { cmd: Command::GoToLine, id: "editor.goto_line", label: "Go to Line…", category: Category::Editor, default_key: sc(CTRL, Key::G) },
    CommandInfo { cmd: Command::ToggleLineComment, id: "editor.toggle_comment", label: "Toggle Line Comment", category: Category::Editor, default_key: sc(CTRL, Key::Slash) },
    CommandInfo { cmd: Command::ToggleBlockComment, id: "editor.toggle_block_comment", label: "Toggle Block Comment", category: Category::Editor, default_key: sc(SHIFT_ALT, Key::A) },
    CommandInfo { cmd: Command::TriggerCompletion, id: "editor.complete", label: "Trigger Suggest", category: Category::Editor, default_key: sc(CTRL, Key::Space) },
    CommandInfo { cmd: Command::UppercaseKeywords, id: "editor.uppercase_keywords", label: "Uppercase Keywords", category: Category::Editor, default_key: None },
    CommandInfo { cmd: Command::ToggleResults, id: "results.toggle", label: "Toggle Query Results", category: Category::Results, default_key: sc(CTRL_SHIFT, Key::R) },
    CommandInfo { cmd: Command::FocusEditorOrResults, id: "results.focus_toggle", label: "Toggle Focus Between Query and Results", category: Category::Results, default_key: sc(CTRL_SHIFT, Key::F) },
    CommandInfo { cmd: Command::CopySelection, id: "results.copy", label: "Copy", category: Category::Results, default_key: None },
    CommandInfo { cmd: Command::CopyWithHeaders, id: "results.copy_with_headers", label: "Copy With Headers", category: Category::Results, default_key: sc(CTRL_SHIFT, Key::C) },
    CommandInfo { cmd: Command::CopyHeaders, id: "results.copy_headers", label: "Copy Headers", category: Category::Results, default_key: sc(CTRL_SHIFT, Key::H) },
    CommandInfo { cmd: Command::CopyAsMarkdown, id: "results.copy_markdown", label: "Copy as Markdown Table", category: Category::Results, default_key: None },
    CommandInfo { cmd: Command::CopyAsJson, id: "results.copy_json", label: "Copy as JSON", category: Category::Results, default_key: None },
    CommandInfo { cmd: Command::CopyAsCsv, id: "results.copy_csv", label: "Copy as CSV", category: Category::Results, default_key: None },
    CommandInfo { cmd: Command::CopyAsInsert, id: "results.copy_insert", label: "Copy as INSERT Statements", category: Category::Results, default_key: None },
    CommandInfo { cmd: Command::CopyAsInList, id: "results.copy_in_list", label: "Copy as IN List", category: Category::Results, default_key: None },
    CommandInfo { cmd: Command::SelectAllCells, id: "results.select_all", label: "Select All Cells", category: Category::Results, default_key: None },
    CommandInfo { cmd: Command::FindInResults, id: "results.find", label: "Find in Results", category: Category::Results, default_key: None },
    CommandInfo { cmd: Command::SaveResultsCsv, id: "results.save_csv", label: "Save Results as CSV…", category: Category::Results, default_key: None },
    CommandInfo { cmd: Command::SaveResultsExcel, id: "results.save_excel", label: "Save Results as Excel…", category: Category::Results, default_key: None },
    CommandInfo { cmd: Command::OpenInExcel, id: "results.open_in_excel", label: "Open Results in Excel", category: Category::Results, default_key: None },
    CommandInfo { cmd: Command::SaveAsTable, id: "results.save_as_table", label: "Save Results as Table…", category: Category::Results, default_key: None },
    CommandInfo { cmd: Command::ProfileColumns, id: "results.profile", label: "Profile Result Columns…", category: Category::Results, default_key: None },
    CommandInfo { cmd: Command::SaveResultsJson, id: "results.save_json", label: "Save Results as JSON…", category: Category::Results, default_key: None },
    CommandInfo { cmd: Command::SaveResultsXml, id: "results.save_xml", label: "Save Results as XML…", category: Category::Results, default_key: None },
    CommandInfo { cmd: Command::SaveResultsMarkdown, id: "results.save_markdown", label: "Save Results as Markdown…", category: Category::Results, default_key: None },
    CommandInfo { cmd: Command::SaveResultsParquet, id: "results.save_parquet", label: "Save Results as Parquet…", category: Category::Results, default_key: None },
    CommandInfo { cmd: Command::SaveResultsArrow, id: "results.save_arrow", label: "Save Results as Arrow…", category: Category::Results, default_key: None },
    CommandInfo { cmd: Command::SaveResultsDelta, id: "results.save_delta", label: "Save Results as Delta Table…", category: Category::Results, default_key: None },
    CommandInfo { cmd: Command::MaximizeResultSet, id: "results.maximize", label: "Maximize / Restore Result Set", category: Category::Results, default_key: None },
    CommandInfo { cmd: Command::OpenCellViewer, id: "results.cell_viewer", label: "Open Cell in Viewer", category: Category::Results, default_key: None },
    CommandInfo { cmd: Command::ClearFilters, id: "results.clear_filters", label: "Clear All Filters and Sorts", category: Category::Results, default_key: None },
    CommandInfo { cmd: Command::OpenPlanFile, id: "plan.open", label: "Open Execution Plan File…", category: Category::Plan, default_key: None },
    CommandInfo { cmd: Command::OpenSqliteDatabase, id: "file.open_sqlite", label: "Open Database File… (SQLite, DuckDB)", category: Category::File, default_key: None },
    CommandInfo { cmd: Command::NewSqliteDatabase, id: "file.new_sqlite", label: "New SQLite Database…", category: Category::File, default_key: None },
    CommandInfo { cmd: Command::NewDuckDbDatabase, id: "file.new_duckdb", label: "New DuckDB Database…", category: Category::File, default_key: None },
    CommandInfo { cmd: Command::SavePlanFile, id: "plan.save", label: "Save Execution Plan As…", category: Category::Plan, default_key: None },
    CommandInfo { cmd: Command::ShowPlanXml, id: "plan.show_xml", label: "Show Plan XML", category: Category::Plan, default_key: None },
    CommandInfo { cmd: Command::PlanZoomIn, id: "plan.zoom_in", label: "Plan: Zoom In", category: Category::Plan, default_key: None },
    CommandInfo { cmd: Command::PlanZoomOut, id: "plan.zoom_out", label: "Plan: Zoom Out", category: Category::Plan, default_key: None },
    CommandInfo { cmd: Command::PlanZoomFit, id: "plan.zoom_fit", label: "Plan: Zoom to Fit", category: Category::Plan, default_key: None },
    CommandInfo { cmd: Command::Palette, id: "view.palette", label: "Command Palette…", category: Category::View, default_key: sc(CTRL_SHIFT, Key::P) },
    CommandInfo { cmd: Command::ToggleSidebar, id: "view.toggle_sidebar", label: "Toggle Sidebar", category: Category::View, default_key: sc(CTRL, Key::B) },
    CommandInfo { cmd: Command::ShowServers, id: "view.servers", label: "Show Servers", category: Category::View, default_key: sc(CTRL_SHIFT, Key::E) },
    CommandInfo { cmd: Command::ShowHistory, id: "view.history", label: "Show Query History", category: Category::View, default_key: sc(CTRL_SHIFT, Key::Y) },
    CommandInfo { cmd: Command::ShowLocal, id: "view.local", label: "Show Local Tables", category: Category::View, default_key: sc(CTRL_SHIFT, Key::L) },
    CommandInfo { cmd: Command::ShowFiles, id: "view.files", label: "Show Files", category: Category::View, default_key: None },
    CommandInfo { cmd: Command::Welcome, id: "help.welcome", label: "Welcome / Getting Started", category: Category::Help, default_key: None },
    CommandInfo { cmd: Command::ShowFabric, id: "view.fabric", label: "Show Fabric Explorer", category: Category::View, default_key: sc(CTRL_SHIFT, Key::B) },
    CommandInfo { cmd: Command::ShowLakehouse, id: "view.lakehouse", label: "Show Lakehouse Pane", category: Category::View, default_key: None },
    CommandInfo { cmd: Command::ShowSettings, id: "view.settings", label: "Settings", category: Category::View, default_key: sc(CTRL, Key::Comma) },
    CommandInfo { cmd: Command::ToggleTheme, id: "view.toggle_theme", label: "Toggle Light / Dark Theme", category: Category::View, default_key: None },
    CommandInfo { cmd: Command::ZoomIn, id: "view.zoom_in", label: "Zoom In", category: Category::View, default_key: sc(CTRL, Key::Equals) },
    CommandInfo { cmd: Command::ZoomOut, id: "view.zoom_out", label: "Zoom Out", category: Category::View, default_key: sc(CTRL, Key::Minus) },
    CommandInfo { cmd: Command::ZoomReset, id: "view.zoom_reset", label: "Reset Zoom", category: Category::View, default_key: sc(CTRL, Key::Num0) },
    CommandInfo { cmd: Command::CheckForUpdates, id: "help.check_updates", label: "Check for Updates…", category: Category::Help, default_key: None },
    CommandInfo { cmd: Command::About, id: "help.about", label: "About Cobalt SQL Works", category: Category::Help, default_key: None },
    CommandInfo { cmd: Command::Changelog, id: "help.changelog", label: "What's New (Changelog)", category: Category::Help, default_key: None },
    CommandInfo { cmd: Command::KeyboardShortcuts, id: "help.shortcuts", label: "Keyboard Shortcuts", category: Category::Help, default_key: None },
];

pub fn info(cmd: Command) -> &'static CommandInfo {
    COMMANDS.iter().find(|c| c.cmd == cmd).expect("every Command has a CommandInfo")
}

/// Active key bindings (defaults + user overrides).
pub struct Keymap {
    bindings: HashMap<Command, KeyboardShortcut>,
}

impl Default for Keymap {
    fn default() -> Self {
        let mut bindings = HashMap::new();
        for c in COMMANDS {
            if let Some(k) = c.default_key {
                bindings.insert(c.cmd, k);
            }
        }
        // F1 also opens the palette; Ctrl+E runs (SSMS habit); Ctrl+F5 runs current statement (ADS habit).
        Self { bindings }
    }
}

impl Keymap {
    /// Defaults plus the user's overrides (`settings.keybindings`: command id → "Ctrl+Shift+P",
    /// empty = unbound). Unparseable entries are ignored with a warning.
    pub fn from_settings(settings: &cobalt_core::Settings) -> Self {
        let mut km = Self::default();
        for (id, keys) in &settings.keybindings {
            let Some(c) = COMMANDS.iter().find(|c| c.id == id) else { continue };
            if keys.trim().is_empty() {
                km.bindings.remove(&c.cmd);
            } else if let Some(sc) = parse_shortcut(keys) {
                km.bindings.insert(c.cmd, sc);
            } else {
                tracing::warn!(command = id, keys, "keybinding ignored: cannot parse");
            }
        }
        km
    }
}

/// "Ctrl+Shift+P", "Alt+F1", "F5", "Ctrl+," → a shortcut. Modifier names: Ctrl (or Cmd/Command),
/// Shift, Alt (or Option); the key uses egui's names (A, F5, Enter, ArrowUp, Slash, Comma…) or
/// the symbol itself for punctuation.
pub fn parse_shortcut(s: &str) -> Option<KeyboardShortcut> {
    let mut mods = Modifiers::NONE;
    let mut key: Option<Key> = None;
    let parts: Vec<&str> = s.split('+').map(str::trim).filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        return None;
    }
    for (i, p) in parts.iter().enumerate() {
        let last = i + 1 == parts.len();
        match p.to_ascii_lowercase().as_str() {
            "ctrl" | "control" | "cmd" | "command" if !last => mods |= Modifiers::COMMAND,
            "shift" if !last => mods |= Modifiers::SHIFT,
            "alt" | "option" if !last => mods |= Modifiers::ALT,
            _ => {
                if !last {
                    return None;
                }
                key = Key::from_name(p).or_else(|| {
                    let name = match *p {
                        "," => "Comma",
                        "." => "Period",
                        "/" => "Slash",
                        "-" => "Minus",
                        "=" => "Equals",
                        "+" => "Plus",
                        ";" => "Semicolon",
                        "'" => "Quote",
                        "[" => "OpenBracket",
                        "]" => "CloseBracket",
                        "\\" => "Backslash",
                        "`" => "Backtick",
                        "0" => "Num0",
                        "1" => "Num1",
                        "2" => "Num2",
                        "3" => "Num3",
                        "4" => "Num4",
                        "5" => "Num5",
                        "6" => "Num6",
                        "7" => "Num7",
                        "8" => "Num8",
                        "9" => "Num9",
                        other => other,
                    };
                    Key::from_name(name).or_else(|| Key::from_name(&name.to_ascii_uppercase()))
                });
            }
        }
    }
    key.map(|k| KeyboardShortcut::new(mods, k))
}

/// The editable text form of a shortcut ("Ctrl+Shift+P").
pub fn shortcut_label(sc: KeyboardShortcut) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if sc.modifiers.command || sc.modifiers.ctrl {
        parts.push("Ctrl");
    }
    if sc.modifiers.shift {
        parts.push("Shift");
    }
    if sc.modifiers.alt {
        parts.push("Alt");
    }
    let key = sc.logical_key.name();
    parts.push(key);
    parts.join("+")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortcut_round_trip() {
        for s in ["Ctrl+Shift+P", "Alt+F1", "F5", "Ctrl+1", "Ctrl+Enter", "Shift+Alt+F", "Ctrl+/", "Ctrl+,"] {
            let sc = parse_shortcut(s).unwrap_or_else(|| panic!("parse {s}"));
            let back = shortcut_label(sc);
            assert_eq!(parse_shortcut(&back), Some(sc), "{s} › {back}");
        }
        assert!(parse_shortcut("").is_none());
        assert!(parse_shortcut("Ctrl+").is_none());
        assert!(parse_shortcut("Bogus+A").is_none());
    }
}

impl Keymap {
    pub fn shortcut(&self, cmd: Command) -> Option<KeyboardShortcut> {
        self.bindings.get(&cmd).copied()
    }

    pub fn shortcut_text(&self, ctx: &egui::Context, cmd: Command) -> String {
        self.shortcut(cmd).map(|s| ctx.format_shortcut(&s)).unwrap_or_default()
    }

    /// Extra aliases that map to the same command as a primary binding.
    fn aliases() -> &'static [(KeyboardShortcut, Command)] {
        static ALIASES: &[(KeyboardShortcut, Command)] = &[
            (KeyboardShortcut::new(NONE, Key::F1), Command::Palette),
            (KeyboardShortcut::new(CTRL, Key::E), Command::RunQuery),
            (KeyboardShortcut::new(CTRL, Key::F5), Command::RunCurrentStatement),
            (KeyboardShortcut::new(CTRL, Key::P), Command::Palette),
            (KeyboardShortcut::new(CTRL, Key::Plus), Command::ZoomIn),
        ];
        ALIASES
    }

    /// Consume pressed shortcuts this frame. `editor_focused` suppresses bindings that would fight
    /// plain typing (none of ours do, but Ctrl+Space etc. are only meaningful there).
    /// [`consume`] with the editor's own keys left alone while a text editor has the keyboard:
    /// Ctrl+Alt+Up/Down add cursors, Alt+Up/Down duplicate lines, Ctrl+Shift+Alt+arrows grow a
    /// column selection. A command bound to one of them works from anywhere else (the grid, the
    /// tree) and from the palette.
    pub fn consume_scoped(&self, ctx: &egui::Context, editor_focused: bool) -> Vec<Command> {
        let mut out = Vec::new();
        ctx.input_mut(|i| {
            for (cmd, sc) in &self.bindings {
                if editor_focused && editor_keys().iter().any(|k| k.logical_key == sc.logical_key && k.modifiers.matches_exact(sc.modifiers)) {
                    continue;
                }
                if consume_exact(i, sc) {
                    out.push(*cmd);
                }
            }
            for (sc, cmd) in Self::aliases() {
                if consume_exact(i, sc) {
                    out.push(*cmd);
                }
            }
        });
        out
    }
}

/// Like `InputState::consume_shortcut`, but the modifiers must match exactly: egui's own version
/// accepts extra Shift/Alt, so Ctrl+Shift+L would fire the Ctrl+L binding and steal the editor's
/// multi-cursor keys.
/// Keys the query editor handles itself (multi-cursor, line moves, column selection).
pub fn editor_keys() -> [KeyboardShortcut; 10] {
    let cas = Modifiers { alt: true, ctrl: false, shift: true, mac_cmd: false, command: true };
    [
        KeyboardShortcut::new(CTRL_ALT, Key::ArrowUp),
        KeyboardShortcut::new(CTRL_ALT, Key::ArrowDown),
        KeyboardShortcut::new(Modifiers::ALT, Key::ArrowUp),
        KeyboardShortcut::new(Modifiers::ALT, Key::ArrowDown),
        KeyboardShortcut::new(cas, Key::ArrowUp),
        KeyboardShortcut::new(cas, Key::ArrowDown),
        KeyboardShortcut::new(cas, Key::ArrowLeft),
        KeyboardShortcut::new(cas, Key::ArrowRight),
        KeyboardShortcut::new(Modifiers::COMMAND, Key::D),
        KeyboardShortcut::new(Modifiers { alt: false, ctrl: false, shift: true, mac_cmd: false, command: true }, Key::L),
    ]
}

pub fn consume_exact(i: &mut egui::InputState, sc: &KeyboardShortcut) -> bool {
    let mut hit = false;
    i.events.retain(|e| match e {
        egui::Event::Key { key, pressed: true, modifiers, .. } if *key == sc.logical_key && modifiers.matches_exact(sc.modifiers) => {
            hit = true;
            false
        }
        _ => true,
    });
    // A shortcut without Ctrl (Alt+Shift+F, Alt+C) is also a keystroke the platform turns into
    // text ("F"), which would land in whatever editor has focus: the consumed shortcut takes its
    // text with it.
    if hit && !sc.modifiers.ctrl && !sc.modifiers.command {
        i.events.retain(|e| !matches!(e, egui::Event::Text(_)));
    }
    hit
}
