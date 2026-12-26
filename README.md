# Cobalt SQL Works

A free, open-source, cross-platform desktop SQL client for SQL Server, Azure SQL, and Microsoft
Fabric, and the spiritual successor to Azure Data Studio. It also connects to PostgreSQL, SQLite, DuckDB, and Kusto.

![A query with its results in Cobalt SQL Works](site/img/overview.webp)

- **[Download](https://cobaltsql.org/#download)** for Windows, Linux, or macOS.
- **[User guide](https://cobaltsql.org/docs/)**, from your first query to query plans and Fabric.
- **[Changelog](CHANGELOG.md)**, with what each version brings.

It is written in Rust with GPUI. `docs/product_design.md` says what it is for, and `docs/architecture.md` how it is built.
The guide's pages are in `docs/guide`.

## Build

The app needs Rust 1.100 or later (GPUI requires it; the library crates build with 1.85). On Windows, you also
need Visual Studio Build Tools. On Linux, install
`pkg-config libssl-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-dev libxcb1-dev libgl1-mesa-dev libfontconfig1-dev libdbus-1-dev cmake clang`.

```
cargo +1.100.0 run -p cobalt-gpui --features agent                  # dev build with the agent control channel
COBALT_AGENT=1 cargo +1.100.0 run -p cobalt-gpui --features agent   # ...and serving it (Windows: named pipe `cobalt.agent`)
cargo +1.100.0 build --release -p cobalt-gpui                       # release, without the agent channel
```

The binary is `cobalt` (`target/release/cobalt.exe` on Windows).

A Linux binary can be produced from any machine with Docker (see `CLAUDE.md`). The SQL Server
driver is vendored under `vendor/tiberius-ng` with a small documented patch.

## Testing

Unit tests run with `cargo +1.100.0 test --workspace`. Driver integration tests need a SQL Server; you
can run one in Docker: `docker run -d --name cobalt-mssql -e ACCEPT_EULA=Y -e MSSQL_SA_PASSWORD='Cobalt!Dev2026pw'
-p 1433:1433 mcr.microsoft.com/mssql/server:2022-latest`, seed it with `tests/seed.sql`, then
`COBALT_TEST_MSSQL=1 cargo test -p cobalt-driver -- --test-threads=1`.

An agent or a script can drive the dev build over the [egui_agent](https://github.com/methodify/egui_agent) wire protocol:
`bash scripts/launch.sh` then `egui-agent-cli --pipe cobalt.agent invoke state --quiet`.

## License

MIT OR Apache-2.0.
