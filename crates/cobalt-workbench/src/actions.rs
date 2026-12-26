//! What the UI asks the workbench to do: each panel's actions, handled in `ops`, `fabric` and
//! `notebook`. Both front ends produce these; neither handles them itself.


use crate::copy::CopyKind;
use crate::drop::DropAction;
use crate::icons;
use crate::results::rowform;
use crate::state::*;
use cobalt_core::tabular::TabularTarget;
use cobalt_core::*;
use cobalt_driver::ScriptKind;
use std::path::{Path, PathBuf};

/// Requests bubbled up to the app layer.
#[derive(Debug, Clone)]
pub enum ResultsAction {
    FetchMore { rows: Option<u64> },
    /// Edit Data: transform the selected cells.
    TransformCells { set: usize, transform: crate::editq::Transform },
    /// Load the result's table links (foreign keys both ways) if not loaded yet.
    LoadLinks { set: usize },
    /// Open a referenced or related row in a new tab.
    OpenLink { set: usize, row: usize, link: rowform::LinkKind },
    /// A Query Store row's plan in a new tab, beside its other one or alone.
    OpenStoredPlan { set: usize, row: usize, compare: bool },
    /// Top values: keep only (or hide) rows with this display value in `column`.
    TopValueFilter { set: usize, column: usize, value: String, exclude: bool },
    /// The filter builder: filter the grid, or write the conditions into the query and run it.
    ApplyBuilder { set: usize, to_query: bool },
    /// The run history strip: show an earlier run, star or forget one (`None` = the current run).
    ShowPastRun(usize),
    StarRun(Option<usize>),
    ForgetPastRun(usize),
    /// Forget every earlier run except the starred ones (the run in view stays).
    ClearPastRuns,
    /// The number format of columns (by name) of a result set; `None` = the engine's text.
    SetFormat { set: usize, columns: Vec<String>, format: Option<cobalt_core::NumberFormat> },
    /// A capped Spark result: run the same text again without the row cap.
    RerunUncapped,
    Cancel,
    Copy { set: usize, kind: CopyKind },
    Export { set: usize, selection_only: bool },
    ApplyView { set: usize, spec: cobalt_results::ViewSpec },
    OpenViewer { set: usize, row: usize, col: usize },
    /// The viewer in record mode for one row (every column, one per line).
    OpenRecord { set: usize, row: usize, col: usize },
    JumpToLine(u32),
    PopOut { set: usize },
    /// Totals row under the headers (None removes it).
    SetTotals { set: usize, kind: Option<crate::state::TotalKind> },
    /// Column profile window for the set.
    Profile { set: usize },
    /// Read the chart's pixels on the next frame: to the clipboard, a PNG file, or a cell's outputs.
    CaptureChart { set: usize, purpose: crate::state::CapturePurpose },
    /// Pin the result set (its query, connection and chart) as a dashboard tile.
    PinToDashboard { set: usize },
    /// Write the set (or selection) to a temporary .xlsx and open it with the system's app.
    OpenInExcel { set: usize, selection_only: bool },
    /// Load the set (or selection) into a table on a connected tab's database.
    SaveAsTable { set: usize, selection_only: bool },
    /// Open a Local query tab over this result set (`SELECT * FROM <its table> LIMIT 100`).
    QueryLocally { set: usize },
    /// The Explore builder over this result set's local table.
    ExploreLocally { set: usize },
    /// The Diff setup with this result set's table as A.
    DiffLocally { set: usize },
    /// Edit Data on the set (a single-table SELECT on a file connection).
    EditBegin { set: usize },
    EditSave { set: usize },
    /// Drop the staged changes; `off` also leaves Edit Data.
    EditDiscard { set: usize, off: bool },
    /// Persist this result set as `scratch.<name>` (back next session).
    SaveLocally { set: usize },
    /// A text cell (a query's command text) in a new query tab on the same connection.
    OpenCellAsQuery { set: usize, row: usize, col: usize },
}

#[derive(Debug, Clone)]
pub enum TreeAction {
    /// Local root (the engine's tables): a query tab (over one table, or empty), reveal the
    /// producing tab, rename a table, open / close the root or a table's columns.
    LocalQuery(Option<String>),
    LocalReveal(String),
    LocalRename(String),
    LocalExplore(String),
    LocalDiff(String),
    LocalDeleteScratch(String),
    LocalToggleRoot,
    LocalToggle(String),
    /// Analysis Services root: add / edit / remove a saved endpoint, open its catalogs, a model.
    TabularAdd,
    TabularEdit(uuid::Uuid),
    TabularRemove(uuid::Uuid),
    TabularToggleRoot,
    TabularToggle(uuid::Uuid),
    TabularRefresh(uuid::Uuid),
    TabularToggleModel(uuid::Uuid, String),
    TabularQuery(uuid::Uuid, String),
    TabularExplore(uuid::Uuid, String),
    /// A model explorer row under an Analysis Services model.
    Model(crate::actions::ModelAction),
    NewConnection { group: Option<GroupId> },
    /// Open a SQLite database file as a connection (a file picker).
    OpenSqlite,
    NewGroup,
    EditGroup(GroupId),
    /// The server's dashboard (home page of tiles).
    Dashboard(ProfileId),
    DeleteGroup(GroupId),
    EditProfile(ProfileId),
    DeleteProfile(ProfileId),
    ConnectServer(ProfileId),
    DisconnectServer(ProfileId),
    RefreshServer(ProfileId),
    ExpandDatabase { profile: ProfileId, database: String },
    RefreshDatabase { profile: ProfileId, database: String },
    LoadObjectChildren { profile: ProfileId, obj: ObjectRef, sub: SubFolder },
    NewQuery { profile: ProfileId, database: Option<String> },
    SelectTop { profile: ProfileId, obj: ObjectRef },
    /// The pivot builder over a table or view (T-SQL generated and run on the connection).
    Explore { profile: ProfileId, obj: ObjectRef },
    /// A server table into a SQLite file (Run to File with the SQLite format).
    CopyToSqlite { profile: ProfileId, obj: ObjectRef },
    /// A server table into a DuckDB file.
    CopyToDuckDb { profile: ProfileId, obj: ObjectRef },
    /// A table of a SQLite file connection as a local table, with a Local tab over it.
    LocalQuerySqlite { profile: ProfileId, obj: ObjectRef },
    /// Read every row of a bacpac, for a report.
    CheckBacpac(ProfileId),
    /// Edit Data: a query over the table with its key, the grid editable.
    EditData { profile: ProfileId, obj: ObjectRef },
    /// Delete and recreate the built-in scratch database.
    EmptyScratch,
    Script { profile: ProfileId, obj: ObjectRef, kind: ScriptKind },
    CopyText(String),
    InsertIntoEditor(String),
    MoveProfile { profile: ProfileId, group: Option<GroupId> },
    /// Drag and drop: the profile lands just before `before` (its group and its place in it).
    PlaceProfile { profile: ProfileId, before: ProfileId },
    /// Drag and drop: the group lands just before `before` among that group's siblings.
    PlaceGroup { group: GroupId, before: GroupId },
    ToggleSystemDbs(ProfileId),
    ToggleGroupBySchema(ProfileId),
    /// Row count and size for the Describe hover.
    LoadTableStats { profile: ProfileId, obj: ObjectRef },
    /// Import a flat file into a new or existing table of this database.
    ImportFile { profile: ProfileId, database: String },
    ExtractDacpac { profile: ProfileId, database: String },
    PublishDacpac { profile: ProfileId, database: String },
    ExportBacpac { profile: ProfileId, database: String },
    /// `database`: the name to begin with.
    ImportBacpac { profile: ProfileId, database: Option<String> },
    /// A query tab over the database's Query Store, run at once.
    QueryStore { profile: ProfileId, database: String, view: crate::querystore::View },
    /// A Spark SQL query tab on this lakehouse (None = plain local Spark, no lakehouse).
    SparkQuery(Option<crate::sparkq::SparkEntry>),
    /// A Spark SQL tab whose lakehouse is picked from its toolbar.
    SparkChoose,
    /// Start (true) or stop (false) the local Spark session.
    SparkSession(bool),
}

pub enum LocalAction {
    /// A Local query tab (over one table, or empty).
    Query(Option<String>),
    Explore(String),
    Diff(String),
    /// Reveal the tab a result table comes from.
    Reveal(String),
    Rename(String),
    /// Forget a table (a scratch table's file is deleted; asks first).
    Forget(String),
    /// Keep a table as `scratch.<name>`.
    SaveScratch(String),
    /// Pick a file (Parquet, CSV, JSON lines, Arrow) to register.
    RegisterFile,
    /// Pick a Delta folder to register.
    RegisterDelta,
    Refresh,
    Toggle(String),
    InsertName(String),
    CopyName(String),
}

/// What the History pane asks for (handled by `ops::history_action`).
#[derive(Debug, Clone)]
pub enum HistoryAction {
    Refresh,
    OpenInTab(i64),
    Run(i64),
    Star(i64, bool),
    Delete(i64),
    ClearAll,
    Copy(String),
}

pub enum LakehouseAction {
    /// Show another lakehouse of the notebook's workspace in the pane.
    Select(String),
    /// Make the shown lakehouse the active notebook's default.
    MakeDefault(String),
    Refresh,
    ExpandFiles(String),
    /// `(lakehouse name, table entry `t` or `schema/t`)`
    Mount(String, String),
    /// The table read from OneLake by the local engine (no Spark): `(lakehouse name, entry)`.
    QueryLocally(String, String),
    /// Session-catalog spelling of the shadow (`lh.t` or `lh__schema.t`).
    Discard(String),
    Restore(String),
    /// `sync_files(paths=[rel])` on the shown lakehouse.
    Pull(String),
    /// `clear_mirror(paths=[rel])` on the shown lakehouse.
    RemoveLocal(String),
    /// A new code cell with this source in the active notebook.
    InsertCell(String),
}

pub enum FilesAction {
    PickRoot,
    /// This folder becomes the root (a subfolder, or the parent through the Up button).
    SetRoot(PathBuf),
    /// Forget the root: back to the empty sidebar with Open folder….
    CloseRoot,
    Refresh,
    /// Open the file as what it is; `preview` = reuse / mark a preview tab (a single click).
    Open(PathBuf, bool),
    /// Open the file's text in a query tab whatever its kind.
    OpenText(PathBuf),
    NewFile(PathBuf),
    NewNotebook(PathBuf),
    Reveal(PathBuf),
    /// A data file or a Delta folder as a local table (a Local tab over it).
    Query(PathBuf),
    /// The import dialog on the active connection with this file.
    Import(PathBuf),
}

/// What a row is, from its name, extension and (database files) header: the kind the drop
/// path would act on, plus the text kinds the sidebar opens as plain text.
#[derive(Clone, Debug, PartialEq)]
pub enum FileKind {
    Folder,
    Drop(DropAction),
    /// `.md`, `.toml`, `.xml` and the like: opened as text.
    Text,
    /// Listed only with "every file" on; opens as text.
    Other,
}

/// What a model tree row asks for.
#[derive(Clone, Debug)]
pub enum ModelAction {
    /// Open (or reuse) a DAX tab with this text; run it when `run`.
    Query { target: TabularTarget, text: String, run: bool },
    /// Insert at the caret of the active DAX tab on the model, else open one.
    Insert { target: TabularTarget, text: String },
    Copy(String),
    Refresh { target: TabularTarget },
    ToggleHidden,
    /// Open or close a tree node (`<key>/tables`, `<key>/t/<table>` …).
    ToggleNode(String),
    /// An Explore tab, seeded with a spec (a measure in Values, a column in Rows…).
    Explore { target: TabularTarget, spec: Option<Box<cobalt_core::explore::ExploreSpec>> },
}

impl FileKind {
    pub fn of(path: &Path, is_dir: bool) -> FileKind {
        if is_dir {
            return if path.join("_delta_log").is_dir() { FileKind::Drop(DropAction::DeltaFolder) } else { FileKind::Folder };
        }
        match crate::drop::classify_shallow(path) {
            DropAction::Unsupported => {
                let ext = path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).unwrap_or_default();
                if TEXT_EXTENSIONS.contains(&ext.as_str()) { FileKind::Text } else { FileKind::Other }
            }
            other => FileKind::Drop(other),
        }
    }

    /// The row's detail text.
    pub fn label(&self, path: &Path) -> &'static str {
        let ext = path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).unwrap_or_default();
        match self {
            FileKind::Folder => "",
            FileKind::Text => "text",
            FileKind::Other => "",
            FileKind::Drop(d) => match d {
                DropAction::Query { kind, .. } => match kind {
                    crate::drop::QueryKind::Spark => "Spark SQL",
                    crate::drop::QueryKind::Dax => "DAX",
                    crate::drop::QueryKind::Local => "local SQL",
                    _ => if ext == "txt" { "text" } else { "SQL" },
                },
                DropAction::Plan => "plan",
                DropAction::Notebook => "notebook",
                DropAction::PythonNotebook => "Python",
                DropAction::Dashboard => "dashboard",
                DropAction::Explore => "Explore",
                DropAction::Import => "Excel",
                DropAction::LocalTable => crate::drop::data_label(&ext),
                DropAction::SqliteDb => "SQLite database",
                DropAction::DuckDb => "DuckDB database",
                DropAction::Bacpac => "bacpac",
                DropAction::Connections => "connections",
                DropAction::AdsSettings => "ADS settings",
                DropAction::DeltaFolder => "Delta table",
                DropAction::Folder => "",
                DropAction::Unsupported => "",
            },
        }
    }

    pub fn icon(&self) -> &'static str {
        match self {
            FileKind::Folder => icons::FOLDER_SIMPLE,
            FileKind::Text | FileKind::Other => icons::FILE_TEXT,
            FileKind::Drop(d) => match d {
                DropAction::Query { .. } => icons::FILE_SQL,
                DropAction::Plan => icons::TREE_STRUCTURE,
                DropAction::Notebook => icons::NOTEBOOK,
                DropAction::PythonNotebook => icons::FILE_PY,
                DropAction::Dashboard => icons::SQUARES_FOUR,
                DropAction::Explore => icons::ROWS,
                DropAction::Import => icons::MICROSOFT_EXCEL_LOGO,
                DropAction::LocalTable => icons::TABLE,
                DropAction::SqliteDb | DropAction::DuckDb | DropAction::Bacpac => icons::DATABASE,
                DropAction::Connections | DropAction::AdsSettings => icons::PLUGS,
                DropAction::DeltaFolder => icons::FOLDER_OPEN,
                DropAction::Folder => icons::FOLDER_SIMPLE,
                DropAction::Unsupported => icons::FILE,
            },
        }
    }

    pub fn is_data(&self) -> bool {
        matches!(self, FileKind::Drop(DropAction::LocalTable | DropAction::DeltaFolder))
    }
    pub fn is_text(&self) -> bool {
        matches!(self, FileKind::Text | FileKind::Other | FileKind::Drop(DropAction::Query { .. }))
    }
}

pub const TEXT_EXTENSIONS: &[&str] = &["md", "toml", "xml", "yaml", "yml", "ini", "log", "cfg"];

