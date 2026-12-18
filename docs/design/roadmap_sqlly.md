# Feature roadmap, informed by SQLly

*Status: approved by the founder on 2026-12-16 with the changes recorded in §5 (decision D014).
Compares Cobalt 0.16.0 with SQLly 1.58.4 (https://sqlly.app, 709 pages and about 35 screenshots
reviewed) and sets the order of the feature slates to work through next.*

## 1. What SQLly is

A native, GPU-rendered SQL workbench in Rust (the GPUI framework, not egui), built by one
person since May 2026 and released almost daily (271 versions). It began as an SSMS
replacement for the Mac and courts former Azure Data Studio users. It is paid ($100 one-time,
$200 lifetime, a capped free tier), source-available rather than open source, and broad: 13
drivers (SQL Server, PostgreSQL, MySQL, MariaDB, SQLite, DuckDB, ClickHouse, Oracle, libSQL,
Redis, Lance, Kusto in progress), macOS first, Windows and Linux in beta.

Its signature ideas, in order of how much they matter to Cobalt:

1. **Plans explained in plain language**: a one-sentence verdict, then ranked findings with a
   share of runtime, a confidence level and a fix.
2. **Result arrangement kept in the SQL**: `-- sqlly chart / pivot / format / layout` comments,
   rewritten when the view changes, so a `.sql` file reopens exactly as it was left.
3. **Data-aware IntelliSense**: distinct values after `WHERE col =`, names instead of ids on
   foreign keys, whole JOIN conditions from foreign keys.
4. **Environments**: client → project → environment, which drives colours, status-bar chips,
   read-only, confirm-before-write and what an AI agent may touch.
5. **Honest labels**: "First 100,000 of 157,910 rows", observed fact vs hypothesis, declared vs
   observed lineage.
6. **A grid with many small conveniences**: run history per tab, Top values, a filter builder
   that writes the WHERE clause, open the referenced row, an Edit Row form with foreign-key
   lookups and related rows, conditional formatting, cell transforms.
7. **AI, off by default**: local models first, error explain-and-fix validated by a parser, and
   an MCP server for coding agents that is read-only and refuses production.
8. **Fabric Studio**: workspace inventory, Delta-vs-SQL-endpoint schema drift, lineage with
   evidence.
9. **Reactive notebooks**: named cells referencing each other, cross-filtering, present mode.

The screenshots are in the session scratchpad (`sqlly\img\`); they are worth a look for the
plan summary, the Edit Row form, conditional formatting and the notebook shell.

## 2. Where Cobalt already leads

- **Microsoft's data platform, end to end**: Fabric workspaces, OneLake export, Spark and
  LakeSail notebooks bound to lakehouses, Fabric notebook items, Power BI semantic models over
  the Arrow API and XMLA, Analysis Services. SQLly has a Fabric Studio for inspection but no
  Spark, no notebooks on lakehouses and no DAX.
- **The local engine**: every result is a DataFusion table; files, Delta, SQLite and DuckDB tables
  join with it; Diff; scratch tables. SQLly has a DuckDB per notebook and result diff, no more.
- **Explore**: a pivot builder that writes DAX, T-SQL, SQLite or DataFusion SQL against the
  source. SQLly pivots only results already fetched.
- **Free and open source** (MIT OR Apache-2.0), no telemetry, no nag.
- **Windows first** with a signed, attested installer; SQLly's Windows build is an unsigned beta.

## 3. Gaps, by area

| Area | SQLly has, Cobalt lacks | Fit for Cobalt |
|---|---|---|
| Plans | Summary and ranked findings; colour by estimate error; heaviest path; minimap; operators table; time flame chart; side-by-side compare; import of other engines' EXPLAIN; Query Store insights; statistics IO/TIME | High: SQL Server is the core audience |
| Grid | Run history strip; Top values with click-to-filter; filter builder with Apply to Query; open referenced row; Edit Row form; conditional formatting; cell transforms; result layouts (tabs, canvas); computed columns; extra cell decoders | High: daily use |
| Edit Data | On SQL Server (Cobalt refuses today) | High: planned already |
| Persistence | Chart, pivot, format and layout stored as comments in the `.sql` | High: builds on charts, Explore, number formats |
| IntelliSense | Distinct values in WHERE; FK join completion; FK names for ids; alias styles; parameter strip for `@p` / `:p` / `?`; procedure deploy mode | High |
| Safety | Environments (Dev / Test / Prod) driving colour, chips and confirmations; refuse UPDATE/DELETE without WHERE; auto-rollback wrap; read-only enforced by the server | High: cheap, prevents real harm |
| AI | Local-model assistant; validated error fix; NL→SQL; MCP server with limits | High: V2 scope already |
| Fabric | Inventory with capabilities; schema drift; lineage; snapshots | Very high: Cobalt's home ground |
| DBA tools | Activity monitor (sessions, blocking, waits, expensive queries); server dashboard metrics; schema compare; deploy cart; designers; XEvents | Medium: some declared non-goals |
| Notebooks | Named cells with `{{ref}}`; staleness; cross-filter; KPI cells; present mode; honesty banners | Medium |
| Visuals | Map (lat/long, WKT); graph view; donut; SVG export; chart library | Low to medium |
| Connections | Import from DataGrip, DBeaver, pgAdmin and others; Azure discovery with firewall rule; SSH tunnels; JDBC strings; MySQL, ClickHouse, Kusto | Medium: Kusto (Eventhouse) is high |
| Polish | 12 themes plus high contrast; 10 languages; pop-out dialogs; feedback with annotated screenshot | Low to medium |

## 4. The slates, in order

Each slate is about one to two weeks of the pace so far.

**Slate 1 — The grid, part 2.** *(Built 2026-12-17, unreleased: Edit Data on SQL Server, run history, Top values, the filter builder with Apply to Query, the Edit Row form with referenced and related rows, conditional formatting, cell transforms.)* Run history strip per tab (current and earlier runs, star,
reopen). Top values with click-to-filter (from the profile we already compute). Filter builder
with AND/OR groups and *Apply to Query*. Open referenced row through a foreign key. Edit Row
form with FK lookups and related rows. Conditional formatting (rules, colour scales, data bars)
beside number formats. Cell transforms in Edit Data. Edit Data on SQL Server, Azure SQL and
Fabric SQL database. *Why first:* every query touches the grid, and half of this builds on code
that exists.

**Slate 2 — Plans that explain themselves.** *(Built 2026-12-16, unreleased: findings with a verdict, estimate-error colouring, heaviest path, minimap, compare, STATISTICS IO/TIME table, PostgreSQL and DuckDB EXPLAIN in the viewer; see `plan_insights.md`. Query Store insights remain for later.)* A plain-language summary and ranked findings over
the showplan model (scans of large tables, key lookups, spills, implicit conversions, estimate
errors, missing indexes, parallelism skew), each with its share of cost and a fix. Colour by
estimate error; heaviest path; minimap; operators table; side-by-side compare of two plans.
Parse SET STATISTICS IO/TIME output into a table. Import PostgreSQL and DuckDB EXPLAIN into the
same view. *Later:* Query Store insights.

**Slate 3 — IntelliSense that knows the data.** *Built 2026-12-16; see `intellisense_data.md`.* Distinct values after `col =` / `IN (`, cached per
column. Whole JOIN conditions from foreign keys. Alias generation styles. A parameter strip for
`@name` / `:name` / `?` placeholders (the planned `@param` prompt). Optionally, a "this suggestion
is wrong" report that files a test case.

**Slate 4 — Queries that remember their view.** *Built 2026-12-16; see `view_directives.md`.* `-- cobalt chart …`, `-- cobalt pivot …`,
`-- cobalt format …`, `-- cobalt layout …` comments: written when the view changes, applied when
the file runs, completed as you type `-- cobalt`. Result layouts: stacked (today), tabs, canvas.
This is the place where charts, Explore and number formats become portable. The syntax is decided: comments in the SQL (`-- cobalt …`), not a sidecar file.

**Slate 5 — Fabric Studio for Cobalt.** *Built 2026-12-17, unreleased; see `fabric_studio.md`.* A workspace inventory (items, what Cobalt can do with
each, copy as CSV / Markdown). Schema drift between a lakehouse's Delta tables and its SQL
analytics endpoint. Lineage between items from their definitions. Query Insights and capacity
usage (already designed in `fabric_explorer.md` §7). *Why it ranks this high:* it is the area
where Cobalt should be the best tool there is.

**Slate 6 — Move to GPUI.** A port of the UI layer from egui to GPUI, moved up to follow Fabric Studio on 2026-12-17; the evaluation, port estimate and revisit criteria are in `docs/research/gpui_evaluation.md`. *Spike run 2026-12-17; results and a staged plan in `docs/research/gpui_spike.md`, awaiting the founder's decision.*

**Slate 7 — Reach.** Import connections from DataGrip, DBeaver, pgAdmin and SSMS registered
servers. Azure SQL discovery by subscription with the firewall-rule prompt. SSH tunnels. **Kusto** for Fabric Eventhouse (first of the new engines). **DuckDB over the Quack protocol** (remote DuckDB). LocalDB over named pipes and account-scoped Entra tokens (both already
pending). Map view for lat/long and WKT results. More themes, including high contrast.

**The MCP server** ships in this slate too, in release builds, off by default with a Settings switch: coding agents query through Cobalt, read-only by default, row caps, writes come back to the app as proposals for the user to confirm.

**Slate 8 — dacpac and bacpac.** Extract a database's schema as a dacpac and publish a dacpac to a database (with a script preview and risk labels); export and import bacpac (schema plus data) for SQL Server, Azure SQL and Fabric SQL database. With schema compare in the backlog, this slate builds the schema model itself (from `model.xml` and from the catalog), and schema compare reuses it later.

*Mount a bacpac (exploration first).* Open or drop a `.bacpac` and query it in place, as a read-only file database, without importing it. The motivation: a D365 backup of about 25 GB of bacpac takes 12 to 18 hours to import into a database of about 300 GB. Why this looks possible: a bacpac is a zip (OPC) package. `model.xml` describes every table and column, and each table's rows sit in `Data/<schema>.<table>/` as one or more files in SQL Server's native BCP format. The zip's central directory lets Cobalt open one table's entries without reading the rest. A reader would decode native BCP rows into Arrow batches, typed from `model.xml`, and register each table with the local engine (DataFusion), loaded only when a query touches it. A table read often could be cached as Parquet beside the file. The questions for the spike: the exact native-format encoding of each SQL type (variable-length prefixes, LOBs, `sql_variant`, `hierarchyid`, spatial types), how fast DEFLATE-compressed entries stream (an index, or filters pushed down to row groups, is not available, so a full table read is the floor), memory for wide D365 tables, and whether filters and projections can skip work while decoding. The spike gets a small bacpac from the Docker SQL Server and a large real one from the founder.

**Backlog — Environments and safety.** An environment tag (Dev, Test, Prod, or custom) on server
groups and connections, inherited down the tree. It drives the tab colour, a status-bar chip,
confirm-before-write on Prod, refusal of UPDATE/DELETE without WHERE (overridable), an optional
auto-rollback wrap, and server-enforced read-only (ApplicationIntent, `SET TRANSACTION READ
ONLY`, SQLite and DuckDB read-only opens). *Why early:* small, and the AI slate needs it.

**Backlog — DBA basics for SQL Server.** Activity monitor (sessions, blocking chains, waits,
expensive queries, kill as script). A built-in server dashboard template on the existing
dashboards (sessions, blocking, throughput, cache hit, page life). Deploy cart (collect objects
across connections, one ordered script).

**Backlog — Notebooks, part 2.** Named cells that reference each other (`{{orders}}`) through
the local engine, with staleness and run-what-changed. KPI cells. Cross-filtering between chart
cells. A present mode over a notebook or a dashboard. Honest banners on capped results.

**Backlog — AI.** Direction to be reset by the founder, who has work on other projects that may be adopted here; the earlier bring-your-own-model sketch (Ollama first, validated error fixes, NL→SQL, per-connection instructions) is kept only as a starting point. Off by default whatever the shape.

**Backlog — Schema compare, source control and SQL Agent.** These were non-goals (D002, product design) and are now in scope (D014). Schema compare: two databases, a database and a snapshot, or two snapshots; a change list with kind, object and risk (breaking or not); drops opt-in; deployment and rollback scripts. Source control: a query library in a folder that is a git repository, with the changed-file list, diffs and commit from inside Cobalt. SQL Agent: jobs, steps, schedules, history, start and stop, alerts and operators on SQL Server and Azure SQL Managed Instance.

**Backlog — A WebAssembly build.** Not planned, not ruled out: a browser build of Cobalt (a try-before-download demo, or Cobalt inside other web apps) is kept for future consideration.

## 5. The founder's calls (2026-12-16)

- **Order**: as proposed, except Environments and safety goes to the backlog and AI moves after
  Reach. Schema compare, source control and SQL Agent are added as the last slate.
- **Non-goals reversed**: schema compare, source control and SQL Agent are in scope (D014).
- **AI**: direction deferred; the founder will bring ideas from other projects.
- **MCP server**: yes, in the released product, off by default, switched on by the user.
- **New engines**: Kusto first; also DuckDB over the Quack protocol.
- **Directive syntax**: comments in the SQL.
- **Added 2026-12-16**: dacpac and bacpac as Slate 11; a WebAssembly build to the backlog for future consideration; a move to GPUI as Slate 12, revisited as we go.

- **Reordered 2026-12-17** (after Slates 1–4 were built): 5 Fabric Studio, 6 GPUI, 7 Reach, 8 dacpac and bacpac with an exploration of mounting a bacpac as a file database. DBA basics, Notebooks part 2, AI, and Schema compare / source control / SQL Agent go to the backlog; the items already in the backlog stay there.

## 6. Not taking

Paid tiers and licence nags; an integrated terminal; database projects; Python and PowerShell
kernels; Redis, Lance and graph-database tooling. Each is either out of scope per D002 or far
from Cobalt's audience.
