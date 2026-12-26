//! Every command the app has, by name. Each front end binds keys and menus to these.

use serde::{Deserialize, Serialize};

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
    ImportLocalFile,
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
    BrowseAzure,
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
    SaveCompletionReport,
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
    PopOutCell,
    PopOutResults,
    PopOutDashboard,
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
    PopOutPlan,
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
    Documentation,
    CheckForUpdates,
    KeyboardShortcuts,
    /// Help → Send feedback: a picture of the window to mark up, and a note.
    QueryStoreTop,
    QueryStoreRegressed,
    SendFeedback,
    Diagnostics,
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

/// A command's palette entry: its stable id (settings keybindings, the agent's `command` verb),
/// label, category and default shortcut. The shortcut is text ("Ctrl+Shift+P": modifiers Ctrl,
/// Shift, Alt in that order, then the key by egui's name or a digit), which each front end
/// parses into its own key type.
pub struct CommandInfo {
    pub cmd: Command,
    pub id: &'static str,
    pub label: &'static str,
    pub category: Category,
    pub default_key: Option<&'static str>,
}

pub static COMMANDS: &[CommandInfo] = &[
    CommandInfo { cmd: Command::NewQuery, id: "file.new_query", label: "New Query", category: Category::File, default_key: Some("Ctrl+N") },
    CommandInfo { cmd: Command::NewSparkQuery, id: "file.new_spark_query", label: "New Spark SQL Query", category: Category::File, default_key: None },
    CommandInfo { cmd: Command::NewDaxQuery, id: "file.new_dax_query", label: "New DAX Query", category: Category::File, default_key: None },
    CommandInfo { cmd: Command::NewLocalQuery, id: "file.new_local_query", label: "New Local Query", category: Category::File, default_key: None },
    CommandInfo { cmd: Command::NewNotebook, id: "file.new_notebook", label: "New Notebook", category: Category::File, default_key: None },
    CommandInfo { cmd: Command::NewDashboard, id: "file.new_dashboard", label: "New Dashboard", category: Category::File, default_key: None },
    CommandInfo { cmd: Command::OpenFile, id: "file.open", label: "Open File…", category: Category::File, default_key: Some("Ctrl+O") },
    CommandInfo { cmd: Command::ExportNotebookHtml, id: "notebook.export_html", label: "Export Notebook as HTML…", category: Category::File, default_key: None },
    CommandInfo { cmd: Command::ExportNotebookMarkdown, id: "notebook.export_markdown", label: "Export Notebook as Markdown…", category: Category::File, default_key: None },
    CommandInfo { cmd: Command::RunAllCells, id: "notebook.run_all", label: "Run All Cells", category: Category::Query, default_key: None },
    CommandInfo { cmd: Command::RunCellsAbove, id: "notebook.run_above", label: "Run Cells Above", category: Category::Query, default_key: None },
    CommandInfo { cmd: Command::RunCellsBelow, id: "notebook.run_below", label: "Run This Cell and All Below", category: Category::Query, default_key: None },
    CommandInfo { cmd: Command::RunCellSelection, id: "notebook.run_selection", label: "Run Selected Code in Cell", category: Category::Query, default_key: Some("Ctrl+Shift+Enter") },
    CommandInfo { cmd: Command::AddCodeCell, id: "notebook.add_code", label: "Add Code Cell", category: Category::Editor, default_key: None },
    CommandInfo { cmd: Command::AddMarkdownCell, id: "notebook.add_markdown", label: "Add Markdown Cell", category: Category::Editor, default_key: None },
    CommandInfo { cmd: Command::SparkRuntime, id: "view.spark_runtime", label: "Spark Runtime…", category: Category::View, default_key: None },
    CommandInfo { cmd: Command::KernelStart, id: "spark.session_start", label: "Start Spark Session", category: Category::Query, default_key: None },
    CommandInfo { cmd: Command::KernelInterrupt, id: "spark.interrupt", label: "Interrupt the Running Spark Statement", category: Category::Query, default_key: None },
    CommandInfo { cmd: Command::KernelRestart, id: "notebook.kernel_restart", label: "Restart Spark Session", category: Category::Query, default_key: None },
    CommandInfo { cmd: Command::KernelStop, id: "notebook.kernel_stop", label: "Stop Spark Session", category: Category::Query, default_key: None },
    CommandInfo { cmd: Command::KernelLog, id: "notebook.kernel_log", label: "Spark Session Log", category: Category::View, default_key: None },
    CommandInfo { cmd: Command::Shadows, id: "notebook.shadows", label: "Lakehouse Shadows…", category: Category::View, default_key: None },
    CommandInfo { cmd: Command::SaveFile, id: "file.save", label: "Save", category: Category::File, default_key: Some("Ctrl+S") },
    CommandInfo { cmd: Command::SaveFileAs, id: "file.save_as", label: "Save As…", category: Category::File, default_key: Some("Ctrl+Shift+S") },
    CommandInfo { cmd: Command::CloseTab, id: "file.close_tab", label: "Close Tab", category: Category::File, default_key: Some("Ctrl+W") },
    CommandInfo { cmd: Command::ReopenClosedTab, id: "file.reopen_closed", label: "Reopen Closed Tab", category: Category::File, default_key: Some("Ctrl+Shift+T") },
    CommandInfo { cmd: Command::NextTab, id: "file.next_tab", label: "Next Tab", category: Category::File, default_key: Some("Ctrl+Tab") },
    CommandInfo { cmd: Command::PrevTab, id: "file.prev_tab", label: "Previous Tab", category: Category::File, default_key: Some("Ctrl+Shift+Tab") },
    CommandInfo { cmd: Command::MoveTabLeft, id: "file.move_tab_left", label: "Move Tab Left", category: Category::File, default_key: Some("Ctrl+Shift+PageUp") },
    CommandInfo { cmd: Command::MoveTabRight, id: "file.move_tab_right", label: "Move Tab Right", category: Category::File, default_key: Some("Ctrl+Shift+PageDown") },
    CommandInfo { cmd: Command::Tab1, id: "file.tab_1", label: "Go to Tab 1", category: Category::File, default_key: Some("Alt+1") },
    CommandInfo { cmd: Command::Tab2, id: "file.tab_2", label: "Go to Tab 2", category: Category::File, default_key: Some("Alt+2") },
    CommandInfo { cmd: Command::Tab3, id: "file.tab_3", label: "Go to Tab 3", category: Category::File, default_key: Some("Alt+3") },
    CommandInfo { cmd: Command::Tab4, id: "file.tab_4", label: "Go to Tab 4", category: Category::File, default_key: Some("Alt+4") },
    CommandInfo { cmd: Command::Tab5, id: "file.tab_5", label: "Go to Tab 5", category: Category::File, default_key: Some("Alt+5") },
    CommandInfo { cmd: Command::Tab6, id: "file.tab_6", label: "Go to Tab 6", category: Category::File, default_key: Some("Alt+6") },
    CommandInfo { cmd: Command::Tab7, id: "file.tab_7", label: "Go to Tab 7", category: Category::File, default_key: Some("Alt+7") },
    CommandInfo { cmd: Command::Tab8, id: "file.tab_8", label: "Go to Tab 8", category: Category::File, default_key: Some("Alt+8") },
    CommandInfo { cmd: Command::Tab9, id: "file.tab_9", label: "Go to Tab 9", category: Category::File, default_key: Some("Alt+9") },
    CommandInfo { cmd: Command::SplitRight, id: "view.split_right", label: "Split Editor Right", category: Category::View, default_key: Some("Ctrl+Backslash") },
    CommandInfo { cmd: Command::SplitDown, id: "view.split_down", label: "Split Editor Down", category: Category::View, default_key: Some("Ctrl+Shift+Backslash") },
    CommandInfo { cmd: Command::MoveTabGroupLeft, id: "view.move_tab_group_left", label: "Move Tab to Group Left", category: Category::View, default_key: Some("Ctrl+Alt+ArrowLeft") },
    CommandInfo { cmd: Command::MoveTabGroupRight, id: "view.move_tab_group_right", label: "Move Tab to Group Right", category: Category::View, default_key: Some("Ctrl+Alt+ArrowRight") },
    CommandInfo { cmd: Command::MoveTabGroupUp, id: "view.move_tab_group_up", label: "Move Tab to Group Above", category: Category::View, default_key: Some("Ctrl+Alt+ArrowUp") },
    CommandInfo { cmd: Command::MoveTabGroupDown, id: "view.move_tab_group_down", label: "Move Tab to Group Below", category: Category::View, default_key: Some("Ctrl+Alt+ArrowDown") },
    CommandInfo { cmd: Command::FocusGroup1, id: "view.focus_group_1", label: "Focus Group 1", category: Category::View, default_key: Some("Ctrl+1") },
    CommandInfo { cmd: Command::FocusGroup2, id: "view.focus_group_2", label: "Focus Group 2", category: Category::View, default_key: Some("Ctrl+2") },
    CommandInfo { cmd: Command::FocusGroup3, id: "view.focus_group_3", label: "Focus Group 3", category: Category::View, default_key: Some("Ctrl+3") },
    CommandInfo { cmd: Command::MaximizeGroup, id: "view.maximize_group", label: "Maximize / Restore Group", category: Category::View, default_key: Some("Ctrl+Shift+M") },
    CommandInfo { cmd: Command::CloseGroup, id: "view.close_group", label: "Close Group", category: Category::View, default_key: None },
    CommandInfo { cmd: Command::EqualizeGroups, id: "view.equalize_groups", label: "Equalize Group Sizes", category: Category::View, default_key: None },
    CommandInfo { cmd: Command::ImportAdsSettings, id: "file.import_ads", label: "Import Azure Data Studio Connections…", category: Category::File, default_key: None },
    CommandInfo { cmd: Command::ImportConnections, id: "file.import_connections", label: "Import Connections…", category: Category::File, default_key: None },
    CommandInfo { cmd: Command::ExportConnections, id: "file.export_connections", label: "Export Connections…", category: Category::File, default_key: None },
    CommandInfo { cmd: Command::ImportFile, id: "file.import_data", label: "Import Data from File…", category: Category::File, default_key: None },
    CommandInfo { cmd: Command::ImportLocalFile, id: "file.import_local_file", label: "Import This Local Tab's File into a Connection…", category: Category::File, default_key: None },
    CommandInfo { cmd: Command::Quit, id: "file.quit", label: "Quit", category: Category::File, default_key: Some("Ctrl+Q") },
    CommandInfo { cmd: Command::NewConnection, id: "connection.new", label: "New Connection…", category: Category::Connection, default_key: Some("Ctrl+Shift+N") },
    CommandInfo { cmd: Command::BrowseAzure, id: "connection.browse_azure", label: "Browse Azure SQL…", category: Category::Connection, default_key: None },
    CommandInfo { cmd: Command::ConnectTab, id: "connection.connect", label: "Connect", category: Category::Connection, default_key: None },
    CommandInfo { cmd: Command::DisconnectTab, id: "connection.disconnect", label: "Disconnect", category: Category::Connection, default_key: None },
    CommandInfo { cmd: Command::ChangeConnection, id: "connection.change", label: "Change Connection…", category: Category::Connection, default_key: None },
    CommandInfo { cmd: Command::RefreshTree, id: "connection.refresh_tree", label: "Refresh Object Explorer", category: Category::Connection, default_key: None },
    CommandInfo { cmd: Command::RefreshDatabases, id: "connection.refresh_databases", label: "Refresh Database List", category: Category::Connection, default_key: None },
    CommandInfo { cmd: Command::FindObject, id: "connection.find_object", label: "Go to Object…", category: Category::Connection, default_key: Some("Ctrl+Shift+O") },
    CommandInfo { cmd: Command::RefreshIntelliSense, id: "connection.refresh_intellisense", label: "Refresh IntelliSense Cache", category: Category::Connection, default_key: Some("F7") },
    CommandInfo { cmd: Command::RunQuery, id: "query.run", label: "Run Query", category: Category::Query, default_key: Some("F5") },
    CommandInfo { cmd: Command::RunCurrentStatement, id: "query.run_current", label: "Run Current Statement", category: Category::Query, default_key: Some("Ctrl+Enter") },
    CommandInfo { cmd: Command::RunToFile, id: "query.run_to_file", label: "Run to File…", category: Category::Query, default_key: Some("Ctrl+Shift+F5") },
    CommandInfo { cmd: Command::CancelQuery, id: "query.cancel", label: "Cancel Query", category: Category::Query, default_key: Some("Alt+C") },
    CommandInfo { cmd: Command::EstimatedPlan, id: "query.estimated_plan", label: "Display Estimated Execution Plan", category: Category::Query, default_key: Some("Ctrl+L") },
    CommandInfo { cmd: Command::ToggleStatistics, id: "query.statistics", label: "Include IO and Time Statistics", category: Category::Query, default_key: None },
    CommandInfo { cmd: Command::ToggleActualPlan, id: "query.actual_plan", label: "Include Actual Execution Plan", category: Category::Query, default_key: Some("Ctrl+M") },
    CommandInfo { cmd: Command::ParseQuery, id: "query.parse", label: "Parse Query", category: Category::Query, default_key: Some("Shift+Alt+P") },
    CommandInfo { cmd: Command::FormatDocument, id: "query.format", label: "Format Document", category: Category::Query, default_key: Some("Shift+Alt+F") },
    CommandInfo { cmd: Command::ExecutionOptions, id: "query.options", label: "Execution Options…", category: Category::Query, default_key: None },
    CommandInfo { cmd: Command::Find, id: "editor.find", label: "Find", category: Category::Editor, default_key: Some("Ctrl+F") },
    CommandInfo { cmd: Command::Replace, id: "editor.replace", label: "Replace", category: Category::Editor, default_key: Some("Ctrl+H") },
    CommandInfo { cmd: Command::GoToLine, id: "editor.goto_line", label: "Go to Line…", category: Category::Editor, default_key: Some("Ctrl+G") },
    CommandInfo { cmd: Command::ToggleLineComment, id: "editor.toggle_comment", label: "Toggle Line Comment", category: Category::Editor, default_key: Some("Ctrl+Slash") },
    CommandInfo { cmd: Command::ToggleBlockComment, id: "editor.toggle_block_comment", label: "Toggle Block Comment", category: Category::Editor, default_key: Some("Shift+Alt+A") },
    CommandInfo { cmd: Command::TriggerCompletion, id: "editor.complete", label: "Trigger Suggest", category: Category::Editor, default_key: Some("Ctrl+Space") },
    CommandInfo { cmd: Command::SaveCompletionReport, id: "editor.save_completion_report", label: "Wrong Suggestions? Save a Test Case", category: Category::Editor, default_key: None },
    CommandInfo { cmd: Command::UppercaseKeywords, id: "editor.uppercase_keywords", label: "Uppercase Keywords", category: Category::Editor, default_key: None },
    CommandInfo { cmd: Command::ToggleResults, id: "results.toggle", label: "Toggle Query Results", category: Category::Results, default_key: Some("Ctrl+Shift+R") },
    CommandInfo { cmd: Command::FocusEditorOrResults, id: "results.focus_toggle", label: "Toggle Focus Between Query and Results", category: Category::Results, default_key: Some("Ctrl+Shift+F") },
    CommandInfo { cmd: Command::CopySelection, id: "results.copy", label: "Copy", category: Category::Results, default_key: None },
    CommandInfo { cmd: Command::CopyWithHeaders, id: "results.copy_with_headers", label: "Copy With Headers", category: Category::Results, default_key: Some("Ctrl+Shift+C") },
    CommandInfo { cmd: Command::CopyHeaders, id: "results.copy_headers", label: "Copy Headers", category: Category::Results, default_key: Some("Ctrl+Shift+H") },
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
    CommandInfo { cmd: Command::PopOutResults, id: "results.pop_out", label: "Open Results in Their Own Window", category: Category::Results, default_key: None },
    CommandInfo { cmd: Command::PopOutCell, id: "results.pop_out_cell", label: "Open Cell in Its Own Window", category: Category::Results, default_key: None },
    CommandInfo { cmd: Command::ClearFilters, id: "results.clear_filters", label: "Clear All Filters and Sorts", category: Category::Results, default_key: None },
    CommandInfo { cmd: Command::OpenPlanFile, id: "plan.open", label: "Open Execution Plan File…", category: Category::Plan, default_key: None },
    CommandInfo { cmd: Command::OpenSqliteDatabase, id: "file.open_sqlite", label: "Open Database File… (SQLite, DuckDB, Bacpac)", category: Category::File, default_key: None },
    CommandInfo { cmd: Command::NewSqliteDatabase, id: "file.new_sqlite", label: "New SQLite Database…", category: Category::File, default_key: None },
    CommandInfo { cmd: Command::NewDuckDbDatabase, id: "file.new_duckdb", label: "New DuckDB Database…", category: Category::File, default_key: None },
    CommandInfo { cmd: Command::SavePlanFile, id: "plan.save", label: "Save Execution Plan As…", category: Category::Plan, default_key: None },
    CommandInfo { cmd: Command::ShowPlanXml, id: "plan.show_xml", label: "Show Plan XML", category: Category::Plan, default_key: None },
    CommandInfo { cmd: Command::PlanZoomIn, id: "plan.zoom_in", label: "Zoom In", category: Category::Plan, default_key: None },
    CommandInfo { cmd: Command::PlanZoomOut, id: "plan.zoom_out", label: "Zoom Out", category: Category::Plan, default_key: None },
    CommandInfo { cmd: Command::PlanZoomFit, id: "plan.zoom_fit", label: "Zoom to Fit", category: Category::Plan, default_key: None },
    CommandInfo { cmd: Command::PopOutPlan, id: "plan.pop_out", label: "Open in Its Own Window", category: Category::Plan, default_key: None },
    CommandInfo { cmd: Command::PopOutDashboard, id: "view.pop_out_dashboard", label: "Open Dashboard in Its Own Window", category: Category::View, default_key: None },
    CommandInfo { cmd: Command::Palette, id: "view.palette", label: "Command Palette…", category: Category::View, default_key: Some("Ctrl+Shift+P") },
    CommandInfo { cmd: Command::ToggleSidebar, id: "view.toggle_sidebar", label: "Toggle Sidebar", category: Category::View, default_key: Some("Ctrl+B") },
    CommandInfo { cmd: Command::ShowServers, id: "view.servers", label: "Show Servers", category: Category::View, default_key: Some("Ctrl+Shift+E") },
    CommandInfo { cmd: Command::ShowHistory, id: "view.history", label: "Show Query History", category: Category::View, default_key: Some("Ctrl+Shift+Y") },
    CommandInfo { cmd: Command::ShowLocal, id: "view.local", label: "Show Local Tables", category: Category::View, default_key: Some("Ctrl+Shift+L") },
    CommandInfo { cmd: Command::ShowFiles, id: "view.files", label: "Show Files", category: Category::View, default_key: None },
    CommandInfo { cmd: Command::Welcome, id: "help.welcome", label: "Welcome / Getting Started", category: Category::Help, default_key: None },
    CommandInfo { cmd: Command::ShowFabric, id: "view.fabric", label: "Show Fabric Explorer", category: Category::View, default_key: Some("Ctrl+Shift+B") },
    CommandInfo { cmd: Command::ShowLakehouse, id: "view.lakehouse", label: "Show Lakehouse Pane", category: Category::View, default_key: None },
    CommandInfo { cmd: Command::ShowSettings, id: "view.settings", label: "Settings", category: Category::View, default_key: Some("Ctrl+Comma") },
    CommandInfo { cmd: Command::ToggleTheme, id: "view.toggle_theme", label: "Toggle Light / Dark Theme", category: Category::View, default_key: None },
    CommandInfo { cmd: Command::ZoomIn, id: "view.zoom_in", label: "Zoom In", category: Category::View, default_key: Some("Ctrl+Equals") },
    CommandInfo { cmd: Command::ZoomOut, id: "view.zoom_out", label: "Zoom Out", category: Category::View, default_key: Some("Ctrl+Minus") },
    CommandInfo { cmd: Command::QueryStoreTop, id: "query.query_store_top", label: "Query Store: Top Queries", category: Category::Query, default_key: None },
    CommandInfo { cmd: Command::QueryStoreRegressed, id: "query.query_store_regressed", label: "Query Store: Regressed Queries", category: Category::Query, default_key: None },
    CommandInfo { cmd: Command::ZoomReset, id: "view.zoom_reset", label: "Reset Zoom", category: Category::View, default_key: Some("Ctrl+0") },
    CommandInfo { cmd: Command::CheckForUpdates, id: "help.check_updates", label: "Check for Updates…", category: Category::Help, default_key: None },
    CommandInfo { cmd: Command::About, id: "help.about", label: "About Cobalt SQL Works", category: Category::Help, default_key: None },
    CommandInfo { cmd: Command::Documentation, id: "help.docs", label: "Documentation", category: Category::Help, default_key: None },
    CommandInfo { cmd: Command::Changelog, id: "help.changelog", label: "What's New (Changelog)", category: Category::Help, default_key: None },
    CommandInfo { cmd: Command::KeyboardShortcuts, id: "help.shortcuts", label: "Keyboard Shortcuts", category: Category::Help, default_key: None },
    CommandInfo { cmd: Command::SendFeedback, id: "help.feedback", label: "Send Feedback…", category: Category::Help, default_key: None },
    CommandInfo { cmd: Command::Diagnostics, id: "help.diagnostics", label: "Collect Diagnostics…", category: Category::Help, default_key: None },
];

pub fn info(cmd: Command) -> &'static CommandInfo {
    COMMANDS.iter().find(|c| c.cmd == cmd).expect("every Command has a CommandInfo")
}

// ---- palette search (shared by both front ends) ----

/// Every object the app currently knows about: catalogs loaded for completion on connected tabs,
/// plus whatever the Servers tree has expanded. De-duplicated per (connection, database, object).
pub fn known_objects(state: &crate::state::AppState) -> Vec<(cobalt_core::ProfileId, cobalt_core::ObjectRef)> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    let mut push = |pid: cobalt_core::ProfileId, o: &cobalt_core::ObjectRef| {
        let key = (pid, o.database.to_ascii_lowercase(), o.schema.to_ascii_lowercase(), o.name.to_ascii_lowercase());
        if seen.insert(key) {
            out.push((pid, o.clone()));
        }
    };
    for t in &state.tabs {
        if let (Some(p), Some(cat)) = (&t.profile, &t.catalog) {
            for o in &cat.objects {
                push(p.id, o);
            }
        }
    }
    for (pid, node) in &state.library.servers {
        for dbn in node.db_nodes.values() {
            if let Some(objs) = dbn.objects.get() {
                for o in objs {
                    push(*pid, o);
                }
            }
            if let Some(cat) = dbn.catalog.get() {
                for o in &cat.objects {
                    push(*pid, o);
                }
            }
        }
    }
    out
}

/// A palette match score: query characters in order, with bonuses for runs, word starts,
/// a substring and a prefix; `None` when the query does not match.
pub fn fuzzy_score(query: &str, text: &str) -> Option<i32> {
    if query.is_empty() {
        return Some(0);
    }
    let q: Vec<char> = query.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let mut score = 0i32;
    let mut qi = 0;
    let mut last = usize::MAX;
    for (i, c) in t.iter().enumerate() {
        if qi < q.len() && *c == q[qi] {
            score += if last != usize::MAX && i == last + 1 { 5 } else if i == 0 || !t[i - 1].is_alphanumeric() { 4 } else { 1 };
            last = i;
            qi += 1;
        }
    }
    if qi == q.len() {
        if text.to_lowercase().contains(&query.to_lowercase()) {
            score += 20;
        }
        if text.to_lowercase().starts_with(&query.to_lowercase()) {
            score += 30;
        }
        Some(score)
    } else {
        None
    }
}
