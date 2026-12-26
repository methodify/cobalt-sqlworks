# DuckDB servers: a remote DuckDB over the Quack protocol

**Status:** built 2026-12-25 (w-c858), and moved to DuckDB 2.0.1 on 2026-12-26 (w-2169, D011). The
server needs DuckDB 2.0 or later: 2.0 and 1.5 don't understand each other's Quack. Settings switch:
**Settings > Advanced > Features > DuckDB server connections**.

A DuckDB process can serve its databases to others with `quack_serve`. Cobalt connects to one, and you
browse and query it as you do a DuckDB file.

## Connecting

Choose **DuckDB server (Quack)** as the engine, then enter the server and its token. `quack:host:port`
works as the server too. The port is 9494 unless you change it.

- **The client is DuckDB itself.** Cobalt opens a private in-memory DuckDB for each connection and loads
  DuckDB's `quack` and `httpfs` extensions into it. The first connection downloads the library and both
  extensions from DuckDB, into the app's data folder. Together they take 84 MB on disk.
- **The token is kept as a password is**, in the system's keychain if you choose **Remember**. The client
  holds it as a DuckDB secret for that one server, so it never appears in a statement.
- **TLS.** DuckDB uses HTTP for a server on this computer, and HTTPS for any other. A DuckDB server makes
  its own certificate unless it is given one. To accept that kind, enter its SHA-256 fingerprint under
  **Advanced > Certificate fingerprint**. `quack_generate_keys` shows it on the server. To reach a server
  that has no TLS, turn on **Advanced > Connect without TLS**. The token then travels as plain text.

## Running

A tab attaches the server and sends each statement with
`quack_query_by_name(name, sql, use_transaction = false)`. That keeps one session on the server, so
transactions, temporary tables, `SET`, and `USE` work. Without `use_transaction = false`, DuckDB puts
its own transaction around each statement, and `BEGIN` fails.

- **A script runs statement by statement**, because a request returns one result. An error stops it. The
  error's line is the line in your script, not in the statement Cobalt sends.
- **Cancel** calls `quack_cancel` from a second connection of the same client. The server stops the query
  within milliseconds, also before the first row, and the session stays. Cobalt asks again each second.
  If nothing has stopped after ten seconds, it opens a new client and says that the server may go on
  with the query. The session is lost in that case.
  - DuckDB's server can keep a cancel that came too late, and stop the session's next statement with it.
    So Cobalt sends `SELECT 1` after each cancel, before anything of yours.
  - With its usual number of requests at once, the 2.0.1 client overflows a stack and ends the process
    when a cancel comes while rows arrive. Cobalt sets `quack_fetch_read_ahead = 1`, which avoids it.
    A large result then reads about 40% slower on localhost. Try the default again with the next version.
- **The catalog** comes from the server's own `duckdb_tables()` and its companions, through
  `quack_query`, which needs no attached server. Each request is a session of its own.
- **If the server can't be attached,** the tab uses `quack_query` too, and refuses a statement that needs
  a session. In 1.5, any foreign key on the server caused this.

`CONNECT` also sends every statement to the server. Cobalt doesn't use it, because it gives nothing that
`quack_query_by_name` lacks, and the client could no longer run a statement of its own.

Rows from a table arrive as they are read. A source that DuckDB reads in one piece, such as `range()`,
sends its first row only when it is done.

**A large result can take the server's memory.** For a join that produces rows without end, a 2.0.1
server used 8 GB in three seconds before it sent a row, with `memory_limit` at 4 GB, and failed when the
computer ran out. **Cancel** stops it. On the server, `SET GLOBAL quack_target_batch_bytes = 1000000`
makes the rows of that query arrive after a quarter of a second. Cobalt doesn't change a server's
settings, so that is the owner's choice.

## Left out

- **Edit Data and file import.** They weren't possible without a session. Now that every tab has one, they
  could be built.
- **Coding agents.** Nothing in the protocol keeps a session read-only.
- **Other databases on the server.** The tree shows the one the server opened.

## Checks

`cargo test -p cobalt-driver --test quack` starts servers on localhost, with and without a foreign key;
set `COBALT_TEST_DUCKDB` to the app's data folder. `scripts/gpui-quack.sh` does the same through the app,
with `crates/cobalt-duckdb/examples/serve.rs` as the server. To test
a server on another computer over TLS, set `COBALT_TEST_QUACK_SERVER`, `COBALT_TEST_QUACK_TOKEN`, and
`COBALT_TEST_QUACK_FINGERPRINT`, and run the first one. That was run against DuckDB 2.0.1 on Linux (WSL).
