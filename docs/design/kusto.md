# Kusto connections: Azure Data Explorer and Fabric Eventhouse

**Status:** built 2026-12-25 (Slate 7, w-bb5f). Decision: [D018](../decisions/D018_kusto_rest_native_kql.md).

A connection of its own kind, beside SQL Server, PostgreSQL, and the file databases. You browse a
cluster's databases and write and run KQL. The REST API is the only way in, so there is no driver to
install.

## Connecting

Choose **Kusto (Azure Data Explorer, Eventhouse)** as the engine and enter the cluster's address.
For an Eventhouse, that is the **Query URI** on its page in Fabric. `https://cluster/database`, the
form other tools show, fills in both fields. Without a database, the tab opens the first one the
account can see.

- **Sign-in** is Microsoft Entra's: browser, device code, Azure CLI, service principal, or managed
  identity. The token is for `https://kusto.kusto.windows.net`, which clusters in the public
  cloud accept, Fabric's included.
- **A token goes only to a Kusto host.** `address.rs` has the list: Azure Data Explorer, Fabric,
  Synapse. An address that is mistyped, or that arrives in a shared connection file, could belong to
  anyone.
- **An emulator on this computer** has no accounts, so `http://localhost:8080` connects without a
  sign-in. No other address can use `http`.
- **There is no session.** Each request carries its token. When a token is about to end, or the
  cluster refuses it, the session actor replaces the connection before the next run
  (`Connection::needs_reconnect`). Nothing is lost, because nothing lives in the connection.

The app registration needs the delegated permission **Azure Data Explorer > user_impersonation**.

## Running

Blank lines separate the parts of a script, as they do in Microsoft's own tools. **Ctrl+Enter** runs
the part at the caret, and **F5** runs them all, one after the other, up to the first that fails.
A part that starts with a dot is a command. `cobalt_sql::kql::blocks` does the splitting; blank lines
inside a string or a bracket don't count.

- **Queries** go to `/v2/rest/query`. The answer arrives as frames, one per line, so rows show while
  the rest is on its way.
- **Commands** go to `/v1/rest/mgmt`, the only endpoint that takes them, and arrive whole.
- **Cancel** stops reading, and sends `.cancel query` with the request's id so that the cluster stops
  too.
- **The service's limit** of 500,000 rows or 64 MB ends a query with an error after the rows it did
  send. Those stay in the grid, and the message says how to lift the limit (`set notruncation;`).
  Exporting a whole table does that for you.
- **Read-only** in the connection sends `request_readonly`, so the cluster refuses the change, not
  Cobalt. A coding agent's session also sends `request_readonly_hardline`.

| KQL type | In the grid |
|---|---|
| `bool`, `int`, `long`, `real`, `guid` | the same type |
| `datetime` | date and time to the microsecond (UTC); Kusto keeps one more digit |
| `decimal`, `timespan` | text, with every digit the cluster sent |
| `dynamic` | JSON |
| `string` | text |

## Browsing

`.show database ["name"] schema as json` gives tables, materialized views, external tables, and
functions with their columns and parameters in one request. The catalog has no kinds for these of its
own, so views hold the materialized views, synonyms the external tables, and table functions the
functions; the front end shows Kusto's names. Double-click a table for `take 1000`. The script menu
gives a create command for each kind.

## Writing

`cobalt_sql::kql` has a lexer and a completer for KQL, in place of Microsoft's parser, which is .NET.
It offers tables and functions at the start, operators after a pipe, and columns after an operator. It
follows columns through `project`, `extend`, `summarize`, `join`, `let`, and the other common
operators; where it can't tell, it offers the table's columns. The same lexer colours the text
(`cobalt-gpui/src/highlight.rs`), since the editor has no grammar for KQL.

## What a Kusto connection doesn't do

- **Edit Data, Import, and Explore over a table** are off. Kusto has no row updates, and Explore's
  queries are SQL. Explore works over a result, as for any connection.
- **Format and Uppercase keywords** leave KQL alone.
- **`render`** runs, and the rows show in the grid, but the chart isn't drawn from it.
- **Plans and Parse** are off: the buttons are dimmed, and the driver refuses a plan request. A script
  sent to be checked must never run.

To hide the engine, turn off **Settings > Advanced > Features > Kusto connections**. A connection you
already have keeps working.

## Checks

- `cargo test -p cobalt-driver --test kusto` runs against a stand-in written in Rust. Set
  `COBALT_TEST_KUSTO` to `https://cluster/database` and `COBALT_TEST_KUSTO_TOKEN` to a file with a
  token, and it also tests the real service. That part creates and drops `cobalt_test_*` objects.
- `scripts/gpui-kusto.sh` checks the app against `tests/kusto_stand_in.py`. Neither signs in.
- `python tests/kusto_stand_in.py PORT CLUSTER TOKEN_FILE` passes requests on to a real cluster, so a
  test copy of the app can use one without a sign-in prompt.
