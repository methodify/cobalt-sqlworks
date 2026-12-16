# D014 — Scope additions from the SQLly review: schema compare, source control, SQL Agent, dacpac

**Status:** decided by the founder, 2026-12-16 · **Supersedes:** the "out" entries for source
control and SQL Agent in D002, and schema compare as a product-design non-goal

## Context

A review of SQLly (`docs/design/roadmap_sqlly.md`) showed a schema compare with risk labels and
rollback scripts, a git-backed query library, and SQL Agent management in a modern SQL client.
D002 had put source control and SQL Agent out of scope, and the product design had made schema
compare a non-goal.

## Decision

All three are in scope as Slate 10, and dacpac / bacpac support follows as Slate 11. A WebAssembly
build is backlogged for future consideration, not ruled out. The rest of D002 stands (no extension
marketplace, no Jupyter/Python/PowerShell kernels, no telemetry).

Also decided with the roadmap: an MCP server ships in release builds, off by default and enabled
by the user; Kusto is the next new engine, with DuckDB over the Quack protocol; result-view
directives live as comments in the SQL; AI direction is deferred to the founder; environments
and safety move to the backlog.
