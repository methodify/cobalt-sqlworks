title: PostgreSQL, SQLite, DuckDB, and others
short: Other databases
tile: connect
summary: Connect to PostgreSQL, open SQLite and DuckDB files, use a DuckDB server, and query a bacpac.

---

Cobalt is made for SQL Server, Azure SQL, and Fabric, and it works with other databases in the same way. The tree, the editor, the grid, history, and exports are the same. The SQL is the database's own, and suggestions follow its dialect.

## PostgreSQL

Choose **PostgreSQL** as the engine, and enter the server, database, user name, and password. The port is 5432 unless you enter another.

![A query on a PostgreSQL database, with its schemas in the tree](postgres.webp "A PostgreSQL connection has its own keywords, functions, and quoting.")

- **Est. plan** and **Actual plan** show `EXPLAIN` as a graph, with [findings](plans).
- `RAISE NOTICE` output is on the **Messages** tab.
- You can [edit data](edit-data) in tables that have a primary key.
- You can connect [through an SSH server](connections#connect-through-an-ssh-server).

## SQLite files

Choose **File > Open Database File**, or drop the file on the window. It becomes a connection in the **Servers** sidebar. Cobalt looks at the content of a file, not at its extension.

To start a new file, choose **File > New SQLite Database**. To protect one, turn on **Read-only** in its connection.

SQLite doesn't hold a column to one type. When a value doesn't fit the type its column declares, Cobalt shows `NULL` and counts those values on the **Messages** tab.

## DuckDB files

Open a `.duckdb` file in the same way, or choose **File > New DuckDB Database**.

![A DuckDB file open as a connection, with a query on it](duckdb.webp "DuckDB runs analytical queries on your own computer.")

DuckDB isn't part of Cobalt's installer. The first time you open a DuckDB file, Cobalt downloads the official library from DuckDB (20 to 40 MB), checks it, and keeps it in its data folder.

To take a server table with you, right-click it and choose **Copy to DuckDB file**.

## DuckDB servers

A DuckDB process can share its databases with `quack_serve`. To connect to one:

1. Choose **DuckDB server (Quack)** as the engine.
2. Enter the server and its token. The port is 9494 unless you change it.
3. If the server made its own certificate, enter its fingerprint under **Advanced > Certificate fingerprint**.

The server needs DuckDB 2.0 or later. **Edit Data** and file import don't work on a DuckDB server.

## Azure Data Explorer and Eventhouse

Choose **Kusto (Azure Data Explorer, Eventhouse)** as the engine, and write KQL. See [Eventhouse and KQL](eventhouse).

## Bacpac files

Open or drop a `.bacpac` file to query its rows without importing it. See [Dacpac and bacpac files](dacpac-bacpac#query-a-bacpac).

## What works where

| | SQL Server, Azure SQL | Fabric Warehouse | PostgreSQL | SQLite | DuckDB | Kusto |
|---|---|---|---|---|---|---|
| Suggestions for tables and columns | Yes | Yes | Yes | Yes | Yes | Yes |
| Joins from foreign keys | Yes | If keys are declared | Yes | Yes | Yes | No |
| Plan as a graph | Yes | Estimated | Yes | Text | Yes | No |
| Edit data | Yes | No | Yes | Yes | Files | No |
| Import a file | Yes | Yes | Yes | Yes | Files | Yes |
| Dacpac and bacpac | Yes | No | No | No | No | No |
| Query Store | Yes | No | No | No | No | No |

SQL database in Fabric works as Azure SQL does. A lakehouse's SQL analytics endpoint works as a warehouse does, and is read-only.
