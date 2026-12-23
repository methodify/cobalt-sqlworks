# D015 — Roadmap triage: what is left of the SQLly review

**Status:** decided by the founder, 2026-12-22 · **Amends:** D014 (schema compare, source control
and SQL Agent leave scope again; dacpac and bacpac, the MCP server, Kusto and Quack stay)

## Decision

- **Slate 7 (Reach)**: all of it, including LocalDB over named pipes, account-scoped Entra tokens,
  and the MCP server. The exception is importing connections from other tools, which waits for
  someone to test it. The founder helps set up an Eventhouse when Kusto starts.
- **Slate 8 (dacpac and bacpac)**: all of it, including the spike on mounting a bacpac.
- **Leftovers of the built slates**: all of them (Query Store insights, Fabric capacity usage, a
  graph view for lineage, and the editor gaps left by the GPUI port).
- **From the gap table, kept**: a time flame chart for plans; procedure deploy mode; foreign-key
  names for id columns; Fabric snapshots; graph view, donut, SVG export and a chart library;
  translations; pop-out dialogs; feedback with an annotated screenshot.
- **Declined**: the whole backlog (environments and safety, DBA basics, notebooks part 2, AI,
  schema compare, source control, SQL Agent, WebAssembly), and the gap-table items listed in
  `docs/rejected_scope.md`.

## Consequences

- With environment tags declined, the MCP server's write rules rest on the connection: read-only by
  default, the existing read-only guard, and the user's confirmation of each proposed write.
- The work ledger of the Aspen project "CSW" tracks the items. The roadmap keeps the reasoning.
