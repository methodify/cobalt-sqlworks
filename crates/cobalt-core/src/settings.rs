use serde::{Deserialize, Serialize};

/// User settings, persisted as TOML. Every field has a default so partial files load.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Settings {
    pub appearance: Appearance,
    pub editor: EditorSettings,
    pub execution: ExecutionSettings,
    pub results: ResultsSettings,
    pub export: ExportSettings,
    pub connections: ConnectionSettings,
    pub history: HistorySettings,
    pub updates: UpdateSettings,
    pub advanced: AdvancedSettings,
    pub notebooks: NotebookSettings,
    pub spark: SparkSettings,
    pub semantic: SemanticSettings,
    pub fonts: FontSettings,
    pub local: LocalSettings,
    pub features: FeatureSettings,
    pub agents: AgentSettings,
    /// Keyboard shortcut overrides: command id → "Ctrl+Shift+P" (empty = unbound).
    pub keybindings: std::collections::BTreeMap<String, String>,
}

/// Coding agents that query through Cobalt (`docs/design/mcp_server.md`). The limits are per query.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentSettings {
    /// Off unless the user turns it on: the exception to features being on by default.
    pub enabled: bool,
    /// Rows when the agent doesn't say how many.
    pub rows: u32,
    /// The most rows an agent can ask for.
    pub max_rows: u32,
    /// Characters in one answer.
    pub max_chars: u32,
    /// Characters in one cell.
    pub max_cell_chars: u32,
    pub timeout_secs: u32,
    /// Also give the agent the rows that a script it proposed returns.
    pub proposal_rows: bool,
}

impl Default for AgentSettings {
    fn default() -> Self {
        Self { enabled: false, rows: 200, max_rows: 1000, max_chars: 40_000, max_cell_chars: 1000, timeout_secs: 30, proposal_rows: false }
    }
}

/// Switches for features that work on their own and depend on something outside Cobalt's
/// control (a plan format, a catalog query): if one misbehaves, turn it off and keep working.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FeatureSettings {
    /// The plan viewer's verdict and findings (an analysis of every plan).
    pub plan_findings: bool,
    /// The plan viewer's minimap when the plan doesn't fit.
    pub plan_minimap: bool,
    /// The plan viewer's flame chart of operator times.
    pub plan_flame_chart: bool,
    /// PostgreSQL and DuckDB plans as graphs (`EXPLAIN (FORMAT JSON)`); off = plain `EXPLAIN` text.
    pub engine_plan_graphs: bool,
    /// Load every foreign key with the catalog (needed for join suggestions).
    pub catalog_foreign_keys: bool,
    /// Fabric Studio's reports in the Fabric panel's menus (inventory, lineage, drift, Query
    /// Insights).
    pub fabric_studio: bool,
    /// The Graph button above a result: rows with a from and a to column as nodes and edges.
    pub result_graph: bool,
    /// The Map button above a result with a latitude and a longitude, or with shapes.
    pub result_map: bool,
    /// The SSH tunnel section in the connection dialog. Connections that already have one keep it.
    pub ssh_tunnels: bool,
    /// Browse Azure for a SQL database, and offer a firewall rule when a server refuses this
    /// computer's address.
    pub azure_discovery: bool,
    /// Help → Send feedback: a picture of the window to mark up, and a note.
    pub feedback: bool,
    /// Extract a dacpac from a database, and publish one to a database.
    pub dacpac: bool,
    /// Open a bacpac file as a read-only database. Connections that exist keep working.
    pub bacpac: bool,
    /// Export a database with its rows to a bacpac, and import one as a database.
    pub bacpac_transfer: bool,
    /// Move a plan or the cell viewer to a window of its own.
    pub pop_out_windows: bool,
    /// Kusto (Azure Data Explorer, Fabric Eventhouse) in the connection dialog. Connections that
    /// exist keep working.
    pub kusto: bool,
    /// DuckDB servers (the Quack protocol) in the connection dialog. Connections that exist keep
    /// working.
    pub duckdb_servers: bool,
    /// Top and regressed queries from a SQL Server database's Query Store.
    pub query_store: bool,
}

impl Default for FeatureSettings {
    fn default() -> Self {
        Self { plan_findings: true, plan_minimap: true, plan_flame_chart: true, engine_plan_graphs: true, catalog_foreign_keys: true, fabric_studio: true, result_graph: true, result_map: true, ssh_tunnels: true, azure_discovery: true, feedback: true, dacpac: true, bacpac: true, bacpac_transfer: true, pop_out_windows: true, kusto: true, duckdb_servers: true, query_store: true }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemeChoice {
    #[default]
    System,
    Light,
    Dark,
    HighContrastDark,
    HighContrastLight,
    SolarizedDark,
    SolarizedLight,
    Nord,
    Dracula,
    Gruvbox,
    Latte,
}

impl ThemeChoice {
    /// In the order Settings lists them.
    pub const ALL: [ThemeChoice; 11] = [
        ThemeChoice::System,
        ThemeChoice::Light,
        ThemeChoice::Dark,
        ThemeChoice::HighContrastLight,
        ThemeChoice::HighContrastDark,
        ThemeChoice::Latte,
        ThemeChoice::SolarizedLight,
        ThemeChoice::SolarizedDark,
        ThemeChoice::Dracula,
        ThemeChoice::Gruvbox,
        ThemeChoice::Nord,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ThemeChoice::System => "Follow system",
            ThemeChoice::Light => "Cobalt Light",
            ThemeChoice::Dark => "Cobalt Dark",
            ThemeChoice::HighContrastDark => "High Contrast Dark",
            ThemeChoice::HighContrastLight => "High Contrast Light",
            ThemeChoice::SolarizedDark => "Solarized Dark",
            ThemeChoice::SolarizedLight => "Solarized Light",
            ThemeChoice::Nord => "Nord",
            ThemeChoice::Dracula => "Dracula",
            ThemeChoice::Gruvbox => "Gruvbox Dark",
            ThemeChoice::Latte => "Catppuccin Latte",
        }
    }

    /// Whether it is dark; `None` when the system decides.
    pub fn dark(self) -> Option<bool> {
        match self {
            ThemeChoice::System => None,
            ThemeChoice::Light | ThemeChoice::HighContrastLight | ThemeChoice::SolarizedLight | ThemeChoice::Latte => Some(false),
            ThemeChoice::Dark | ThemeChoice::HighContrastDark | ThemeChoice::SolarizedDark | ThemeChoice::Nord | ThemeChoice::Dracula | ThemeChoice::Gruvbox => Some(true),
        }
    }

    /// What **Toggle Light / Dark Theme** goes to: the same theme's other side where it has one.
    /// `dark` is what the window shows now.
    pub fn toggled(self, dark: bool) -> ThemeChoice {
        match self {
            ThemeChoice::HighContrastDark => ThemeChoice::HighContrastLight,
            ThemeChoice::HighContrastLight => ThemeChoice::HighContrastDark,
            ThemeChoice::SolarizedDark => ThemeChoice::SolarizedLight,
            ThemeChoice::SolarizedLight => ThemeChoice::SolarizedDark,
            _ if dark => ThemeChoice::Light,
            _ => ThemeChoice::Dark,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub theme: ThemeChoice,
    pub ui_scale: f32,
    pub editor_font_size: f32,
    pub grid_font_size: f32,
    /// Append the connection's SPID to tab titles.
    pub spid_in_tab_title: bool,
    /// Show the getting-started pane next to a fresh, empty query tab.
    pub show_welcome: bool,
    /// New tabs open at the end of their strip; otherwise right of the active tab.
    #[serde(default)]
    pub new_tab_at_end: bool,
    /// New tabs show their results beside the editor rather than under it.
    #[serde(default)]
    pub results_side: bool,
    /// A single click in the Files sidebar opens a preview tab that the next single click
    /// reuses; editing, running, pinning or a double-click keeps it.
    #[serde(default = "default_true")]
    pub preview_tabs: bool,
    /// What the + on the tab strip opens: `query`, `spark` or `notebook`.
    pub new_tab_kind: String,
}
impl Default for Appearance {
    fn default() -> Self {
        Self { theme: ThemeChoice::System, ui_scale: 1.0, editor_font_size: 14.0, grid_font_size: 13.0, spid_in_tab_title: false, show_welcome: true, new_tab_at_end: false, results_side: false, preview_tabs: true, new_tab_kind: "query".into() }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EditorSettings {
    pub tab_size: u8,
    pub insert_spaces: bool,
    pub word_wrap: bool,
    /// Typing an opening bracket or a quote inserts its partner and keeps the caret between
    /// them; typing the closer over an auto-inserted one steps past it; Backspace inside an
    /// empty pair removes both.
    pub auto_close_brackets: bool,
    /// Typing an opening bracket or a quote with text selected wraps the selection instead of
    /// replacing it (every cursor; the selection stays on the wrapped text).
    pub auto_surround: bool,
    pub highlight_current_statement: bool,
    pub completion_enabled: bool,
    pub completion_on_type: bool,
    /// Suggest whole joins after JOIN and conditions after ON from foreign keys.
    pub completion_joins: bool,
    /// Suggest a column's values after `col =` / `col IN (` (reads a sample of the table).
    pub completion_values: bool,
    /// Show the referenced row's name beside each value of a foreign-key column (reads the
    /// referenced table by its key).
    pub completion_fk_names: bool,
    /// How suggested joins alias tables: `initials`, `first_letter` or `none`.
    pub alias_style: String,
    /// A table picked from the suggestions after FROM / JOIN gets an alias too.
    pub alias_on_table_insert: bool,
    /// Show an input for each parameter the script uses but doesn't define (`@name` in T-SQL,
    /// `:name` / `?` elsewhere) and put the values in when it runs.
    pub parameter_strip: bool,
    /// Apply `-- cobalt` view directives (chart, pivot, format, layout) when the script runs.
    pub view_directives_apply: bool,
    /// Write view changes made in the results (chart, pivot, formats, layout) back into the
    /// script as `-- cobalt` lines.
    pub view_directives_write: bool,
    /// Also write into a script that has no `-- cobalt` line yet.
    pub view_directives_add: bool,
    /// Draw the chart that a KQL query's `render` asks for.
    pub kql_render: bool,
    /// SQL keywords, functions and types from the suggestions go in as upper case; off = lower.
    pub uppercase_keywords_on_complete: bool,
    /// Format document: keyword case, indent width, blank lines between statements.
    pub format_uppercase_keywords: bool,
    pub format_indent: u8,
    pub format_blank_lines: u8,
}
impl Default for EditorSettings {
    fn default() -> Self {
        Self {
            tab_size: 4,
            insert_spaces: true,
            word_wrap: false,
            auto_close_brackets: true,
            auto_surround: true,
            highlight_current_statement: true,
            completion_enabled: true,
            completion_on_type: true,
            completion_joins: true,
            completion_values: true,
            completion_fk_names: true,
            alias_style: "initials".into(),
            alias_on_table_insert: false,
            parameter_strip: true,
            view_directives_apply: true,
            view_directives_write: true,
            view_directives_add: true,
            kql_render: true,
            uppercase_keywords_on_complete: true,
            format_uppercase_keywords: true,
            format_indent: 4,
            format_blank_lines: 1,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExecutionSettings {
    pub row_cap: u64,
    pub command_timeout_secs: u32,
    pub select_top_n: u32,
    /// Session SET defaults for every new tab (each tab can override in Execution options).
    pub session: crate::ExecOptions,
    /// Keyboard shortcuts that run a procedure on the selected text (SSMS's Alt+F1 = sp_help).
    pub query_shortcuts: Vec<QueryShortcut>,
}
impl Default for ExecutionSettings {
    fn default() -> Self {
        Self { row_cap: 10_000, command_timeout_secs: 0, select_top_n: 1000, session: crate::ExecOptions::default(), query_shortcuts: QueryShortcut::defaults() }
    }
}

/// A key combination that runs `sql` with `{sel}` replaced by the editor's selection (or the word
/// at the caret), single quotes doubled.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct QueryShortcut {
    /// e.g. "Alt+F1", "Ctrl+1".
    pub keys: String,
    pub sql: String,
}
impl QueryShortcut {
    pub fn defaults() -> Vec<QueryShortcut> {
        vec![
            QueryShortcut { keys: "Alt+F1".into(), sql: "EXEC sp_help N'{sel}'".into() },
            QueryShortcut { keys: "Ctrl+1".into(), sql: "EXEC sp_who".into() },
            QueryShortcut { keys: "Ctrl+2".into(), sql: "EXEC sp_lock".into() },
            QueryShortcut { keys: "Ctrl+3".into(), sql: "EXEC sp_helptext N'{sel}'".into() },
        ]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ResultLayout {
    #[default]
    Stacked,
    Tabs,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ResultsSettings {
    pub layout: ResultLayout,
    pub null_text: String,
    pub bit_as_number: bool,
    pub max_column_width: f32,
    pub auto_size_sample_rows: usize,
    pub datetime_format: String,
    pub show_row_numbers: bool,
    pub copy_null_as: String,
}
impl Default for ResultsSettings {
    fn default() -> Self {
        Self {
            layout: ResultLayout::Stacked,
            null_text: "NULL".into(),
            bit_as_number: true,
            max_column_width: 400.0,
            auto_size_sample_rows: 200,
            datetime_format: "%Y-%m-%d %H:%M:%S%.f".into(),
            show_row_numbers: true,
            copy_null_as: "NULL".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExportSettings {
    pub csv_delimiter: String,
    pub csv_include_headers: bool,
    pub csv_quote_all: bool,
    pub csv_line_ending: String,
    pub csv_bom: bool,
    pub csv_null_as: String,
    pub json_lines: bool,
    pub json_pretty: bool,
    pub xml_row_element: String,
    pub xml_attribute_style: bool,
    pub parquet_compression: String,
    pub parquet_row_group_rows: usize,
    pub excel_freeze_header: bool,
    pub excel_autofilter: bool,
    pub excel_bold_header: bool,
    pub delta_mode: String,
    /// Open an exported file with the program for its type (a Delta table: its folder).
    pub open_after_save: bool,
    pub last_dir: Option<String>,
    /// Extension of the format chosen last time (`csv`, `parquet`, `delta`…).
    #[serde(default)]
    pub last_format: Option<String>,
}
impl Default for ExportSettings {
    fn default() -> Self {
        Self {
            csv_delimiter: ",".into(),
            csv_include_headers: true,
            csv_quote_all: false,
            csv_line_ending: "\r\n".into(),
            csv_bom: false,
            csv_null_as: String::new(),
            json_lines: false,
            json_pretty: true,
            xml_row_element: "row".into(),
            xml_attribute_style: false,
            parquet_compression: "zstd".into(),
            parquet_row_group_rows: 131_072,
            excel_freeze_header: true,
            excel_autofilter: true,
            excel_bold_header: true,
            delta_mode: "create".into(),
            open_after_save: false,
            last_dir: None,
            last_format: None,
        }
    }
}

/// Cobalt SQL Works public-client app registration (multi-tenant, personal accounts allowed).
pub const DEFAULT_ENTRA_CLIENT_ID: &str = "ecec63e7-6f92-470c-be3e-0fccff2e8c34";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnectionSettings {
    /// Entra public-client app id used for interactive/device-code auth. Overridable per user.
    pub entra_client_id: String,
    pub entra_default_tenant: Option<String>,
    pub entra_redirect_port: Option<u16>,
    /// When a run finds that its idle session was closed, open a new one and run. Off: the run
    /// stops and says so (temporary tables and SET options went with the session).
    pub reconnect_on_run: bool,
}
impl ConnectionSettings {
    /// The configured client id, or Cobalt's default when the setting is blank.
    pub fn effective_entra_client_id(&self) -> &str {
        let t = self.entra_client_id.trim();
        if t.is_empty() { DEFAULT_ENTRA_CLIENT_ID } else { t }
    }
}

impl Default for ConnectionSettings {
    fn default() -> Self {
        Self {
            // Cobalt SQL Works public-client registration (multi-tenant). Users can override.
            entra_client_id: DEFAULT_ENTRA_CLIENT_ID.into(),
            entra_default_tenant: None,
            entra_redirect_port: None,
            reconnect_on_run: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HistorySettings {
    pub capture: bool,
    pub retention_days: u32,
    pub max_entries: u32,
}
impl Default for HistorySettings {
    fn default() -> Self {
        Self { capture: true, retention_days: 90, max_entries: 10_000 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateSettings {
    /// Ask GitHub for the latest release shortly after start-up (one small anonymous request).
    pub check_on_startup: bool,
    /// A version the user chose to skip; the start-up check stays quiet about it.
    pub skipped_version: Option<String>,
}
impl Default for UpdateSettings {
    fn default() -> Self {
        Self { check_on_startup: true, skipped_version: None }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotebookSettings {
    /// Rows of each result set kept in the notebook file as an Arrow payload (0 = none).
    pub max_output_rows: u64,
    /// `sql` or `pyspark`: what New Notebook creates.
    pub default_language: String,
    /// Height of a result grid under a cell, in rows.
    pub grid_rows: u32,
    /// Rows a bare DataFrame expression or a `%%sql` cell brings back from local Spark
    /// (`display(df)` uses Fabric's 1,000 unless given `limit=`).
    pub spark_row_limit: u64,
}
impl Default for NotebookSettings {
    fn default() -> Self {
        Self { max_output_rows: 1000, default_language: "sql".into(), grid_rows: 12, spark_row_limit: 10_000 }
    }
}

/// The local query engine (DataFusion over results and files).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalSettings {
    /// Rewrite T-SQL habits before the engine sees a statement: `[name]` → `"name"`, `TOP n` →
    /// `LIMIT n`, `ISNULL` → `COALESCE`, `GETDATE()` → `now()`, `LEN` → `length` (reported in Messages).
    pub tsql_sugar: bool,
}
impl Default for LocalSettings {
    fn default() -> Self {
        Self { tsql_sugar: true }
    }
}

/// Fonts: the chosen UI and editor fonts, and whether to suggest downloadable packs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FontSettings {
    /// Empty = the bundled default (Ubuntu Light); else a registry entry id (`noto-sans`) or a font file path.
    pub ui_font: String,
    /// Empty = the bundled default (Hack); else a registry entry id (`jetbrains-mono`) or a font file path.
    pub mono_font: String,
    /// Offer a downloadable pack when text uses a script no font on this computer covers.
    pub suggest_downloads: bool,
}
impl Default for FontSettings {
    fn default() -> Self {
        Self { ui_font: String::new(), mono_font: String::new(), suggest_downloads: true }
    }
}

/// Semantic models (Power BI / Fabric, Analysis Services): the transport their queries use.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SemanticSettings {
    /// `auto` (the Arrow query API for DAX, XMLA for MDX and DMV queries), `arrow` (the Arrow
    /// query API only), or `xmla` (everything through the XMLA endpoint). Azure Analysis
    /// Services and HTTP endpoints always use XMLA; this applies to Power BI / Fabric models.
    pub transport: String,
}
impl Default for SemanticSettings {
    fn default() -> Self {
        Self { transport: "auto".into() }
    }
}

impl SemanticSettings {
    pub const TRANSPORTS: [(&'static str, &'static str, &'static str); 3] = [
        ("auto", "Auto", "The Arrow query API for DAX (fastest, lossless Arrow), the XMLA endpoint when the query is MDX or a $SYSTEM DMV"),
        ("arrow", "Arrow query API", "Always the Power BI Arrow query API; MDX and DMV queries are refused"),
        ("xmla", "XMLA", "Always the XMLA endpoint (the same path SSMS, DAX Studio and Excel use)"),
    ];
    pub fn label(&self) -> &'static str {
        Self::TRANSPORTS.iter().find(|(k, _, _)| *k == self.transport).map(|(_, l, _)| *l).unwrap_or("Auto")
    }
}

/// The Cobalt-managed local Spark runtime (Settings → Spark runtime).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SparkSettings {
    /// The engine a session runs on: `pyspark` (local-spark-mcp, a JVM Spark matching a Fabric
    /// runtime profile) or `sail` (LakeSail's Sail, a Rust Spark Connect server; experimental).
    pub engine: String,
    /// LakeSail only: `none`, or a Fabric runtime whose Python package roster is installed into
    /// the LakeSail environment (`fabric-2.0`). Java, Spark and Delta are Sail's own.
    pub sail_profile: String,
    /// Runtime profile: `fabric-2.0` or `fabric-1.3`.
    pub profile: String,
    /// Local Spark only: also install the profile's Fabric Python package roster (pandas,
    /// scikit-learn, plotly, the azure-* clients… at Fabric's versions) into its environment.
    pub profile_packages: bool,
    /// `microsoft` (Microsoft Build of OpenJDK) or `temurin`.
    pub jdk_vendor: String,
    /// A JDK home to use instead of a managed one ("Use what I have").
    pub java_home: Option<String>,
    /// Spark driver memory, e.g. `4g`.
    pub driver_memory: String,
    /// Where the runtime lives; default is the app's local data folder.
    pub runtime_dir: Option<String>,
    /// Python packages for the environment: PyPI requirement specs or wheel/sdist paths.
    pub python_packages: Vec<String>,
    /// Jar files put on the Spark classpath at session start.
    pub jars: Vec<String>,
    /// Maven coordinates (`group:artifact:version`) fetched into the runtime and put on the classpath.
    pub maven: Vec<String>,
    /// When the session ends on its own: `keep` (only when stopped), `idle` (after `idle_minutes`
    /// with no cell or preload), `last_notebook` (when the last Spark notebook closes).
    pub lifecycle: String,
    pub idle_minutes: u32,
    /// When the session starts ahead of the first cell: `notebook_open` (a Spark notebook is
    /// opened or created), `app_start`, or `first_cell`.
    pub early_start: String,
    /// Lakehouse `Files/`: `lazy` (Spark streams from OneLake; Python fetches single files on
    /// first open) or `mirror` (folders are pulled locally with sync_files).
    pub files_mode: String,
}
impl Default for SparkSettings {
    fn default() -> Self {
        Self { engine: "pyspark".into(), sail_profile: "none".into(), profile: "fabric-2.0".into(), profile_packages: false, jdk_vendor: "microsoft".into(), java_home: None, driver_memory: "4g".into(), runtime_dir: None, python_packages: Vec::new(), jars: Vec::new(), maven: Vec::new(), lifecycle: "idle".into(), idle_minutes: 60, early_start: "notebook_open".into(), files_mode: "lazy".into() }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AdvancedSettings {
    /// Bytes of result data held in RAM before spilling to disk.
    pub memory_budget_bytes: u64,
    /// `off`, `error`, `warn`, `info`, `debug` or `trace`; the `COBALT_LOG` variable wins.
    pub log_level: String,
}
impl Default for AdvancedSettings {
    fn default() -> Self {
        Self { memory_budget_bytes: 1024 * 1024 * 1024, log_level: "info".into() }
    }
}

fn default_true() -> bool {
    true
}
