# Cobalt SQL Works

A free, open-source, cross-platform desktop SQL client — the spiritual successor to
Azure Data Studio (retired by Microsoft, Feb 2026). Pure Rust + GPUI (Slate 6 moved it off egui 0.37).

Primary audience: people who do everyday query work against SQL Server, Azure SQL, and
Microsoft Fabric (Data Warehouse / SQL analytics endpoint), and who want something fast
and light — not SSMS, not a VS Code extension.

## Status

**Phase: V1 (2026-09-17).** The app runs end to end on Windows against SQL Server (Docker),
Fabric Warehouse and SQL database in Fabric (Entra sign-in, routing redirects, TRACEID — see
`vendor/tiberius-ng/COBALT-PATCH.md`), and builds for Linux in Docker. Design corpus in `docs/` — start with `docs/reading_guide.md`; the spec is
`docs/product_design.md`, the build shape is `docs/architecture.md`, decisions in `docs/decisions/`,
the user guide in `docs/guide/` (cobaltsql.org/docs).

## Workspace map

```
crates/cobalt-core      shared types (profiles, engines, SqlType<->Arrow, catalog, settings)
crates/cobalt-driver    Driver/Connection traits; mssql impl over vendor/tiberius-ng (patched, see D003); sqlite impl over rusqlite; duckdb impl over cobalt-duckdb, also for a DuckDB server (Quack, docs/design/duckdb_server.md); postgres impl over tokio-postgres (D013); kusto impl over its REST API (D018, docs/design/kusto.md)
crates/cobalt-sqlite    shared SQLite plumbing (rusqlite): declared types, Arrow rows into inserts, file writer, affinity reading
crates/cobalt-duckdb    DuckDB through its C API loaded at run time (libloading; the official library downloaded on first use, D011)
crates/cobalt-results   Arrow chunk store: spill, display cache, sort/filter views, summaries
crates/cobalt-sql       T-SQL lexer, batches/statements, completion, format, snippets; kql.rs does KQL
crates/cobalt-plan      showplan XML -> model, layout, icons (fixtures from real SQL Server)
crates/cobalt-schema    one model of a SQL Server schema, read from a dacpac's model.xml or from the catalog; writes dacpacs and plans a publish (docs/design/dacpac.md)
crates/cobalt-bacpac    reads the rows of a bacpac into Arrow, and writes bacpacs (docs/research/bacpac_spike.md); the connection over it is in cobalt-local (docs/design/bacpac.md)
crates/cobalt-store     SQLite: connection library, history (FTS5), tab snapshots, settings TOML, ADS import
crates/cobalt-auth      Entra PKCE loopback / device code / az CLI / service principal, keyring
crates/cobalt-export    CSV/TSV/JSON/JSONL/XML/Markdown/Excel/Parquet/Arrow; cobalt-export-delta = delta-rs
crates/cobalt-workbench the UI-free core: state, ops, session actors (tokio), Fabric, Spark, notebooks; the front end reaches it through host::Host
crates/cobalt-mcp       `cobalt mcp`: the MCP server a coding agent starts, and the private pipe to the running app (docs/design/mcp_server.md); the rules are in cobalt_workbench::agents
crates/cobalt-gpui      the app (binary `cobalt`, GPUI; Slate 6, docs/design/gpui_port.md): app.rs (window), one module per area, front-end agent verbs; builds with Rust 1.100
tools/cobalt-uia        drives any AccessKit app through Windows UI Automation (Slate 6 parity checks); scripts/uia/
vendor/tiberius-ng      vendored TDS driver + COBALT-PATCH.md
vendor/egui-phosphor    egui-phosphor 0.14 (D012); no crate depends on it any more, but cobalt-gpui reads its font files and codepoints
vendor/gpui_platform_web gpui's web platform crate with its unicode-properties pin relaxed (COBALT-PATCH.md)
assets/world.bin        outlines under the map view (scripts/make-world.py, from Natural Earth)
assets/                 icon.svg / logo.svg (source of truth) + rendered PNGs and icon.ico (resvg + Pillow)
site/                   cobaltsql.org: styles, script, fonts, pictures; index.html and docs/ are built, not checked in
docs/guide/             the user guide (Markdown, one page per topic; nav.txt has the order; _home.html is the homepage)
scripts/docs/           build.py builds the site and stops on a broken link, picture, or shortcut; demo.py and shots.py take the pictures
.github/workflows/      ci.yml (tests), release.yml (tag v* -> installers + GitHub release), pages.yml (site)
scripts/                launch.sh, agent-*.sh (uipilot drivers); gpui-keys/pointer/dialogs/editor/notebook/local/guard/results/plan/messages/settings/feedback/themes/imports/dacpac/bacpac/transfer/agents/kusto/quack/querystore/popout/popresults/popdash/screenreader.sh (checks on a test copy); lib.sh and ui.py are what those share
tests/seed.sql          test database for the Docker SQL Server
tests/seed_postgres.sql test database for the Docker PostgreSQL
```

## Build, run, test

- `cargo +1.100.0 build -p cobalt-gpui --features agent` (dev, with the agent channel; gpui needs Rust 1.100) ·
  `cargo +1.100.0 build --release -p cobalt-gpui` (release: no agent feature, ever) · full cold build ≈ 10 min.
- Dev binary: `target/debug/cobalt.exe`. Launch for agent driving: `bash scripts/launch.sh`
  (stops any running Cobalt, builds, starts with `COBALT_AGENT=1`, pipe `cobalt.agent`). Then
  `uipilot --pipe cobalt.agent invoke state --quiet`, `... invoke connect --args '{"profile":"local"}'`, etc.
  The channel is uipilot (D019, https://ui-pilot.dev; `cargo install uipilot --version 0.6.0`): `query`, `set-value`,
  `wait-for`, and `invoke click --target '{"label":"…"}'` act on elements by label or role. Cobalt's own verbs are listed at the top of
  `crates/cobalt-workbench/src/agent.rs`; the front-end input verbs are in `crates/cobalt-gpui/src/agent.rs`.
  `--features agent-shots` adds `uipilot … screenshot`, which works while the session is locked; the checks run on plain `agent`.
- Run a test copy beside a working Cobalt with `bash scripts/uia/fresh.sh` (default `target/debug/cobalt.exe`; pipe
  `cobalt.test`, data in `target/uia-home`); drive it with `COBALT_PIPE=cobalt.test bash scripts/agent-smoke.sh` or
  `cobalt-uia`.
- All the GPUI check scripts: `COBALT_PASSWORD=… bash scripts/gpui-all.sh` (three test copies at a time, about five
  minutes; logs in `target/gpui-checks`). One script on its own needs a fresh copy first.
- UI checks without a display (Linux only): `COBALT_PASSWORD=… bash scripts/headless.sh uipilot notebook settings themes dialogs pointer keys editor results local` on a dev
  build with `--features agent`. CI's `ui` job runs these on every push. A script can join when it uses uipilot alone
  (no `cobalt-uia`, PowerShell, or `cygpath`); `COBALT_HEADLESS=1` is what starts the app this way.
- A check script sources `scripts/lib.sh` and finds elements by label with uipilot (`click "name=Run;role=button"`; the
  selectors are in `scripts/ui.py`). Wait with `seen`, `gone`, or `until_`, not a long `sleep`. `cobalt-uia` is only for
  `gpui-screenreader.sh`, which checks what Windows tells a screen reader.
- Test DB: Docker `cobalt-mssql` (SQL Server 2022, localhost:1433, sa / `Cobalt!Dev2026pw`,
  db `cobalt_test` from `tests/seed.sql`). Driver integration tests:
  `COBALT_TEST_MSSQL=1 cargo test -p cobalt-driver -- --test-threads=1`.
- PostgreSQL test DB: Docker `cobalt-postgres` (postgres:16-alpine, localhost:5433, postgres / `Cobalt!Dev2026pw`,
  db `cobalt_test` from `tests/seed_postgres.sql`; `docker run -d --name cobalt-postgres -p 5433:5432 -e POSTGRES_PASSWORD=… -e POSTGRES_DB=cobalt_test postgres:16-alpine`
  then `docker exec -i cobalt-postgres psql -U postgres -d cobalt_test < tests/seed_postgres.sql`).
  Driver tests: `COBALT_TEST_POSTGRES=1 cargo test -p cobalt-driver --test postgres -- --test-threads=1`.
- SSH tunnels: `bash scripts/test-sshd.sh` starts Docker `cobalt-sshd` (localhost:2262, user `cobalt`; keys in
  `target/sshd`), then `COBALT_TEST_SSH=1 cargo test -p cobalt-driver --test ssh`. `scripts/gpui-ssh.sh` checks the dialog.
- Azure browsing and firewall rules: `scripts/gpui-azure.sh` runs against `tests/azure_stand_in.py`, a stand-in for
  Azure; it never signs in.
- Kusto: `cargo test -p cobalt-driver --test kusto` and `scripts/gpui-kusto.sh` use stand-ins and never sign in; the
  live part needs a token file (docs/design/kusto.md).
- DuckDB servers (Quack): `cargo test -p cobalt-driver --test quack` (set `COBALT_TEST_DUCKDB`) and `scripts/gpui-quack.sh`
  start servers on localhost (docs/design/duckdb_server.md).
- Dacpac publish: `COBALT_TEST_MSSQL=1 cargo test -p cobalt-driver --test publish`; add `COBALT_TEST_SCHEMA=1` for the four
  sample databases (docs/design/schema_model.md). `scripts/gpui-dacpac.sh` checks the dialogs.
- Bacpac export and import: `COBALT_TEST_MSSQL=1 cargo test -p cobalt-driver --test transfer`; `COBALT_TEST_SCHEMA=1` adds the
  samples and `COBALT_SQLPACKAGE` Microsoft's tool (docs/design/bacpac.md). `scripts/gpui-transfer.sh` checks the dialogs.
- Coding agents: `cargo test -p cobalt-workbench --test agents` (with the same variables for SQL Server, PostgreSQL, and
  DuckDB); `scripts/gpui-agents.sh` drives `cobalt mcp` as an agent would.
- File databases: `cargo test -p cobalt-driver --test files`; set `COBALT_TEST_DUCKDB` to the app's data folder
  (it holds the DuckDB library) to include DuckDB.
- Linux: `docker run --rm -v "$PWD:/src" -w /src -e CARGO_TARGET_DIR=/src/target-linux rust:1.100-bookworm
  bash -c "apt-get update && apt-get install -y pkg-config libssl-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev
  libx11-dev libxcb1-dev libgl1-mesa-dev libfontconfig1-dev libdbus-1-dev cmake clang && cargo build --release -p cobalt-gpui"`.
- User guide: `pip install markdown pygments pillow`, then `python scripts/docs/build.py --serve`. After a change to the interface,
  change the page too; `scripts/docs/demo.py` makes the demo databases and `scripts/docs/shots.py <set>` retakes its pictures
  (`demo.py remove` cleans up). Only demo data in pictures. Pages follow the house writing style.
- Windows rendering: GPUI draws with Direct3D 11, so no Mesa software-rendering DLL ships any more.
- Lockfile pin: `buoyant_kernel_derive` must stay at 1.1.0 (1.2.0 breaks the delta kernel build). Never run
  `cargo generate-lockfile`; after any `cargo update`, re-pin with
  `cargo update -p buoyant_kernel_derive --precise 1.1.0` and confirm `cargo metadata --locked` passes.

## Conventions

- Keep `cobalt-core` free of UI/tokio/driver types. UI never touches driver types; results travel as
  `Arc<ResultSet>` (created by the session actor), never as events.
- UI modules return actions or call `ops::*` with `(&mut AppState, &Ctx)`; effects live in `ops.rs`.
- Every interactive custom element gets an accessible label so agents can drive it by label
  (`"server: local"`, `"tab SQLQuery_1"`, `"column id"`, `"filter id"`).
- Decisions D001–D008 are settled; don't re-litigate. Founder's scope answers are in D002, amended by D014 and D015.

## Scope framing (from the founder, 2026-09-16)

- V1: connection library, object explorer, editor, streaming grid, exports incl. Parquet/Arrow/Delta,
  plan viewer, history, light/dark, the agent channel. V2: SQL-only notebooks, dashboards, Edit Data, column
  profiler, DataFusion local re-query, BYO-model AI, DuckDB/SQLite/PostgreSQL. Out: extension marketplace,
  Jupyter kernels, telemetry. (dacpac/bacpac came in with D014. D015 declined AI, schema compare,
  source control and SQL Agent: `docs/rejected_scope.md`.)
- Roadmap: `docs/design/roadmap_sqlly.md` §4 is the slate order; the Aspen project "CSW" work ledger tracks the items.
- Platform priority: Windows > Linux > macOS. macOS tuning later via an Aspen-bussed agent on a MacBook.
- Entra: founder registers the app; **stop and coordinate with him before live Fabric/Entra testing.**
