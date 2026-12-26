# DuckDB servers: a remote DuckDB over the Quack protocol

**Status:** built 2026-12-25 (w-c858), on the DuckDB that D011 pins (1.5.6). Settings switch:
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
- **TLS.** DuckDB uses HTTP for a server on this computer, and HTTPS for any other. To reach a server that
  has no TLS, turn on **Advanced > Connect without TLS**. The token then travels as plain text. DuckDB
  1.5.6 can't accept a self-signed certificate by its fingerprint, so a server elsewhere needs a
  certificate that this computer trusts.

## Running

There are two ways to send a statement in 1.5.6, and neither does everything:

| | `quack_query(uri, sql)` | `quack_query_by_name(name, sql)` |
|---|---|---|
| Needs `ATTACH` | no | yes |
| Session | a new one for each statement | one, kept |
| Transactions, temporary tables, `SET`, `USE` | no | yes |
| Cancel before the first row | the client waits until the server answers | the client never returns |
| Cancel while rows arrive | stops the client and the server | stops the client and the server |

`ATTACH` fails if any table on the server has a foreign key. So a connection tries to attach. If that
works, the tab has a session. If it doesn't, each statement runs in a session of its own, and one that
needs a session is refused with the reason.

- **A script runs statement by statement**, because a request returns one result. An error stops it. The
  error's line is the line in your script, not in the statement Cobalt sends.
- **Cancel** interrupts the client. If nothing has stopped after two seconds, Cobalt opens a new client
  and says that the server may go on with the query. The tab's session is lost in that case.
- **The catalog** comes from the server's own `duckdb_tables()` and its companions, through `quack_query`.
  An attached server lists nothing in them on this side.

## Left out

- **Edit Data and file import.** They need an open transaction or a bulk path that the protocol doesn't
  give on every server.
- **Coding agents.** Nothing in the protocol keeps a session read-only.
- **Other databases on the server.** The tree shows the one the server opened.

DuckDB's documentation for 2.0 describes `CONNECT`, `quack_cancel`, and `SSL_FINGERPRINT`. They could
remove the two ways of running, the wait on cancel, and the certificate limit. That needs a newer pinned
version (D011), so it is a separate step.

## Checks

`cargo test -p cobalt-driver --test quack` starts servers on localhost, with and without a foreign key;
set `COBALT_TEST_DUCKDB` to the app's data folder. `scripts/gpui-quack.sh` does the same through the app,
with `crates/cobalt-duckdb/examples/serve.rs` as the server. Neither has been tried against a server on
another computer, or over TLS.
