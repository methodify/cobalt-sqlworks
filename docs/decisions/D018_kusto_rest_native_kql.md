# D018: Kusto over its REST API, with KQL support of our own

**Status:** decided by Claude while building the Kusto connection (w-bb5f), 2026-12-25 ·
**Revisit when:** Microsoft ships a KQL parser that runs without .NET, or KQL users ask for checks
that need one

## Context

Two things were open: how to talk to a cluster, and where KQL highlighting and completion come from.
There is a Rust SDK for Kusto, but it brings its own sign-in and its own model of a result.
Microsoft's language service (`Kusto.Language`) is a .NET library, also compiled to JavaScript. It
knows the whole language, and it would bring a runtime into an app that has none.

## Decision

- **The driver speaks the REST API directly** with `reqwest`, which Cobalt already has: v2 frames for
  queries, v1 for commands. Tokens come from `cobalt-auth`, like every other Entra sign-in, and go
  only to known Kusto hosts.
- **The lexer and the completer for KQL are ours**, in `cobalt_sql::kql`, as D005 decided for T-SQL.
- **The driver splits a script** at blank lines, so the session actor treats a KQL script like any
  other.
- **Kusto's objects use the catalog's own kinds** (materialized views as views, external tables as
  synonyms, functions as table functions), with Kusto's names in the front end. No other code needs
  to learn new kinds.

## Consequences

- Nothing to install, and no new sign-in.
- Completion doesn't know every operator's result. Where it loses track of the columns, it offers the
  source table's.
- There are no error marks in the editor before a run. The cluster reports errors.
