# Decisions

Resolved design decisions, one file each, numbered. These are the institutional memory of the
project — when a question comes up that a decision already answers, point at the file rather
than re-litigating.

| # | Decision | Date |
|---|---|---|
| [D001](D001_ui_stack_egui.md) | Pure Rust + egui/eframe 0.36; Tauri rejected | 2026-09-16 |
| [D002](D002_scope_v1_v2.md) | V1 / V2 / Later / Out scope | 2026-09-16 |
| [D003](D003_tds_driver.md) | TDS driver: tiberius-ng behind a Driver trait | 2026-09-16 |
| [D004](D004_entra_auth.md) | Entra ID interactive auth: own PKCE loopback, project-owned app registration | 2026-09-16 |
| [D005](D005_intellisense_pure_rust.md) | IntelliSense: pure Rust, no SqlToolsService | 2026-09-16 |
| [D006](D006_result_model_arrow.md) | Result model: Arrow RecordBatches, disk spill; Delta via delta-rs | 2026-09-16 |
| [D007](D007_egui_agent.md) | egui_agent v0.3.0 integrated from first commit | 2026-09-16 |
| [D008](D008_license.md) | License: MIT OR Apache-2.0 | 2026-09-16 |
| [D009](D009_notebooks_and_local_spark.md) | Notebooks: .ipynb with SQL + Markdown + PySpark cells; PySpark on a Cobalt-managed local Spark (local-spark-mcp worker, no Jupyter) | 2026-10-05 |
| [D010](D010_egui_037_deferred.md) | egui 0.37 evaluated for the editor-groups slate and deferred: egui-notify, egui-phosphor and egui_agent are not on it; revisit as its own iteration | 2026-10-27 |
| [D011](D011_duckdb_runtime_library.md) | DuckDB: the official library downloaded on first use and loaded at run time through its C API; version pinned; not linked into the binary | 2026-10-30 |
| [D012](D012_egui_037_taken_up.md) | egui 0.37 taken up (supersedes D010): system font provider ends the tofu, egui-phosphor vendored, egui_agent 0.4.0 ported | 2026-10-30 |
| [D013](D013_postgres_simple_protocol.md) | PostgreSQL: scripts run statement by statement over the simple query protocol, each row-returning statement described first; text to Arrow for the types the grid shows as themselves, the rest text with the PostgreSQL type name | 2026-10-30 |
| [D014](D014_scope_additions_roadmap.md) | Schema compare, source control and SQL Agent move into scope (reversing D002's outs); roadmap order, MCP server off by default, Kusto and Quack next, directives as SQL comments | 2026-12-16 |
| [D015](D015_roadmap_triage.md) | Roadmap triage: Slates 7 and 8, the leftovers and part of the gap table stay; the backlog is declined (amends D014); rejected scope kept in `docs/rejected_scope.md` | 2026-12-22 |
| [D016](D016_ssh_tunnels.md) | SSH tunnels: in-process with russh and no local port, a session per connection, the host key pinned to the connection | 2026-12-23 |
| [D017](D017_azure_resource_manager.md) | Azure Resource Manager: browse subscriptions to add a connection; the one write is a firewall rule for one address, after a click | 2026-12-23 |
| [D018](D018_kusto_rest_native_kql.md) | Kusto over its REST API with our own KQL lexer and completer; tokens go only to Kusto hosts | 2026-12-25 |
| [D019](D019_uipilot.md) | The dev agent channel is uipilot, behind the `agent` feature; screenshots apart in `agent-shots`; `cobalt-uia` stays for what Windows exposes | 2026-12-27 |
