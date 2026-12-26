# Rejected scope

Ideas that were considered and declined. They are off the roadmap, and kept here so that they can
be found again. To bring one back, record it as a decision in `docs/decisions/`, and move it to
the roadmap and the work ledger.

Everything below was declined by the founder on 2026-12-22 (D015). The source is the SQLly review
in `design/roadmap_sqlly.md`.

## Waiting for a tester

- **Import connections from other tools**: DataGrip, DBeaver, pgAdmin, and SSMS registered
  servers. It is hard to test without people who use those tools. *Bring it back when* someone
  volunteers to test it with their own connection files.

## Whole areas

- **Environments and safety.** A Dev, Test, Prod, or custom tag on server groups and connections,
  inherited down the tree. It would drive the tab colour, a status-bar chip, confirmation before a
  write on Prod, refusal of UPDATE and DELETE without WHERE (overridable), an optional
  auto-rollback wrap, and read-only enforced by the server (ApplicationIntent, `SET TRANSACTION
  READ ONLY`, read-only opens of SQLite and DuckDB files). The read-only guard on a connection
  exists already and stays.
- **DBA basics for SQL Server.** An activity monitor (sessions, blocking chains, waits, expensive
  queries, kill as a script), a built-in server dashboard template, and a deploy cart that
  collects objects across connections into one ordered script.
- **Notebooks, part 2.** Named cells that reference each other (`{{orders}}`) through the local
  engine, with staleness and run-what-changed; KPI cells; cross-filtering between chart cells; a
  present mode; banners on capped results.
- **AI inside Cobalt.** Bring your own model (Ollama first), validated error fixes, natural
  language to SQL, and per-connection instructions. The MCP server is separate, and stays on the
  roadmap.
- **Schema compare.** Two databases, a database and a snapshot, or two snapshots; a change list
  with object, kind, and risk; drops opt-in; deployment and rollback scripts. The dacpac work
  builds the schema model that this would need.
- **Source control.** A query library in a git folder, with changed files, diffs, and commit.
- **SQL Agent.** Jobs, steps, schedules, history, start and stop, alerts, and operators.
- **A WebAssembly build.** A browser build, as a demo or inside other web apps.

## Single features

- **Grid**: computed columns; more cell decoders.
- **DBA**: table and object designers; Extended Events.
- **Connections**: JDBC connection strings; MySQL; ClickHouse.
- **Procedure mode**: deploy a stored procedure and run it with values from a strip, in one step
  (declined 2026-12-25; the proposal is `docs/design/procedure_mode.md`).
- **Fabric workspace snapshots**: save a workspace's items and definitions, and compare two
  (declined 2026-12-25; the design is `docs/design/workspace_snapshots.md`).

## Declined earlier

See D002 and section 6 of the roadmap: an extension marketplace; Jupyter, Python, and PowerShell
kernels; telemetry; an integrated terminal; database projects; Redis, Lance, and graph-database
tooling; paid tiers.
