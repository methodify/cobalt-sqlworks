# Bacpac files

*Built 2026-12-23 (w-ff11). The measurements and the file format are in `docs/research/bacpac_spike.md`.*

Open or drop a `.bacpac`, and it becomes a read-only connection in the **Servers** tree. Queries read the rows from the file. Nothing is imported, and nothing is copied.

## Where the code is

| Part | Place |
|---|---|
| Reads rows into Arrow | `crates/cobalt-bacpac` |
| Where each part is in the zip, in two reads (`docs/design/diagnostics.md`) | `crates/cobalt-bacpac/src/directory.rs` |
| An open file, its tables for DataFusion, and the connection | `crates/cobalt-local/src/bacpac/` |
| `CHECK FILE` and its report | `crates/cobalt-local/src/bacpac/check.rs` |
| A made-up file of any size | `crates/cobalt-bacpac/examples/make.rs` |

## How it behaves

- **It is a connection**, as a SQLite or DuckDB file is, so the tree, completion, history, exports, and Explore work on it. The database is named after the file.
- **Tabs share an open file.** Each tab has its own session, but the model of a large database takes seconds and hundreds of megabytes to read, so it is read once and kept while a connection uses it. A file that changed on disk is read again.
- **The SQL is the local engine's**, with the habits it already accepts from T-SQL: `TOP`, `[brackets]`, `ISNULL`, `LEN`, `GETDATE`, and also `N'text'` and `WITH (NOLOCK)`. Names work in any case. When two columns differ only in case, write the name exactly. `NULL` sorts first, as on SQL Server.
- **It differs from SQL Server** in comparing text: `'oslo'` isn't `'Oslo'` here, whatever the column's collation. Use `ILIKE` or `lower()`. To join text, use `||` or `concat`, not `+`.
- **Views and code can be read, not run.** **Script as CREATE** gives their SQL. A query on a view says so. Computed columns are listed, but a bacpac has no values for them.
- **A type Cobalt can't read closes only its own table.** The others open.

## Memory

Queries share the memory budget in **Settings > Advanced**. Reading streams, so only sorts, groups, and joins hold rows. Two things keep a join inside the budget:

- Each scan estimates its rows from the size of its parts. Without that, the engine can put the larger side in memory.
- A query that runs out of memory before it gives a row runs again with joins that sort on disk, fewer threads, and a limit on what each sort holds, so that the merge after it fits (`SplitPool`). A message says so. If it still doesn't fit, the error names the setting.

Every query has threads of its own. A heavy join can keep a thread busy for a long time, and neither the app, nor a cancel, nor the next query waits for it. After a cancel, such a join can use the processor until its current step ends.

Measured on this computer with a made-up file of 1.08 GB (40 million orders, 3.1 GB of row data, 200 parts):

| Query | Time | Peak memory of the app |
|---|---|---|
| `SELECT TOP 100 *` | 5 ms | |
| `count(*)` and a sum | 0.5 s | 130 MB |
| Join to 1,000 customers and group | 0.9 s | 160 MB |
| Join the table to itself on its key and sort, 1 GB budget | 17 s | 1.2 GB |
| `CHECK FILE` | 1.1 s | |

## Check file

**Check file** in the connection's menu runs `CHECK FILE`: every column of every row of every table. The grid lists each table with its rows, size, time, and problem. The report on the **Messages** tab has only counts, sizes, times, and data types, so you can share it when you can't share the file. It says:

- How large the file is, how long it took to open, and how fast it read.
- Whether `rowversion` columns are in the data, and whether `char NOT NULL` has a length before it. The reader works out both from the first rows.
- What couldn't be read, by data type and without names.

## Rows without a map

A bacpac doesn't say how its rows are laid out. The reader knows each type's layout, and checks lengths as it goes, so a wrong guess almost always gives an error rather than wrong values. Where two layouts are known to exist, it tries them on the first 1,000 rows and keeps the one that fits.

## Export and import

*Built 2026-12-26 (w-496c), for SQL Server, Azure SQL, and SQL database in Fabric.*

**Export bacpac…** is in a database's menu, and **Import bacpac…** in a server's. Either runs on a connection of its own. Hide its dialog and go on working: the status bar shows how far it is, and brings the result back. There is one at a time, and Cobalt doesn't quit while it runs.

| Part | Place |
|---|---|
| Reads and loads the rows | `crates/cobalt-driver/src/mssql/bacpac.rs` |
| A value from TDS to the file's format, and back | `crates/cobalt-driver/src/mssql/native.rs` |
| Writes the file | `crates/cobalt-bacpac/src/write.rs`, `crates/cobalt-schema/src/pack.rs` |
| What to make before the rows and after them | `crates/cobalt-schema/src/import.rs` |
| The job and its dialog | `crates/cobalt-workbench/src/bacpac.rs`, `crates/cobalt-gpui/src/dialogs/forms/bacpac.rs` |

### Export

- **It never leaves out a table.** If one has a type that Cobalt can't write, nothing is exported.
- **The rows are of one moment where the database allows snapshots.** Azure SQL does. SQL Server does after `ALTER DATABASE … SET ALLOW_SNAPSHOT_ISOLATION ON`. Otherwise the tables are read one after the other, and the result says so. Memory-optimized tables are always read after the others.
- **It refuses masked values.** Without the `UNMASK` permission, the file would hold the masks as if they were the data. Where a security policy filters a table, the result names the table.
- **The file appears when it is whole.** Until then it is `….bacpac.part`, and a cancel removes it.

### Import

- **It makes the database**, with the collation of the file. On Azure SQL, you choose the service objective. Fabric makes its databases itself, so there you name an empty one.
- **It refuses a database that isn't empty.** If it made the database, it removes it again after an error or a cancel.
- **Tables come first, then rows, then everything else**: indexes, foreign keys, checks, code, and permissions. Clustered indexes and columnstores are part of the first step. If the server refuses something after the rows, the import goes on, and the result lists it. **Open their SQL** puts it in a query tab.
- **Numbers go on where they were**, for identity columns and for sequences.
- **`rowversion` values are new**, as with SqlPackage.

### Is it correct?

`crates/cobalt-driver/tests/transfer.rs` compares the rows as the bytes that the file has for them:

| Check | Databases |
|---|---|
| Cobalt's export, imported by Cobalt, gives an equal schema, equal rows, and the same next numbers. | Every type (`tests/bacpac/types.sql`), WideWorldImporters, WideWorldImportersDW, AdventureWorksLT |
| SqlPackage's export has the same rows as Cobalt's. | The same four |
| SqlPackage imports Cobalt's file, and the rows are equal. In a `sql_variant`, only the number of rows is compared, because SqlPackage changes the types. | The same four |
| Cobalt imports SqlPackage's file, and the rows are equal. | The same four |

WideWorldImporters has 4.7 million rows (427 MB). On this computer, Cobalt exported it in about 20 s and imported it in about 45 s, with other tests running.

The same checks passed on Azure SQL on 2026-12-26 (S0 databases) for every type, with `json` and `vector` too, and for AdventureWorksLT.

SQL database in Fabric has not been tried against a real server.

To run the checks, set `COBALT_TEST_MSSQL=1`, `COBALT_TEST_SCHEMA=1` for the samples, and `COBALT_SQLPACKAGE` to the path of `sqlpackage.exe`, then run `cargo test -p cobalt-driver --test transfer`. To check the dialogs, run `COBALT_PASSWORD=… bash scripts/gpui-transfer.sh` on a fresh test copy.

## Not done

- **A Parquet cache.** The file is fast enough without one (see the spike). It could come later as an action on one table.
- **Skipping parts by a filter.** The file has no statistics.
- **A real D365 file.** The operator tests one after a release, on a work computer, and shares the report.
