# Spike: read and mount a bacpac

*Measured 2026-12-23 (w-24a1), for Slate 8. The code is `crates/cobalt-bacpac`. The app uses it since w-ff11: see `docs/design/bacpac.md`.*

## Answer

Yes. Cobalt can query a `.bacpac` in place, without importing it. Every row of Microsoft's four Wide World Importers files reads back equal to the same database in SQL Server, apart from two values that differ in Microsoft's own files. A query over 44 million rows (2.5 GB of row data) takes about half a second.

**Recommendation: build it (w-ff11)** as a read-only file database over the local engine. Transactional and data warehouse files need the same code, so both are supported from the start. Leave the Parquet cache out of the first version. Before you rely on it for a large business file, test one: the largest file measured here is 0.73 GB, and it is a small file with its data repeated.

## What is in the file

A bacpac is a zip. `model.xml` describes the schema, and `Data/<schema.table>/TableData-NNN-NNNNN.BCP` holds the rows in SQL Server's native BCP format, compressed with DEFLATE. Folder names are percent-encoded (`Integration.ETL%20Cutoff`). Computed columns are in the model but not in the data.

Every part starts at the start of a row, so parts decode in parallel. Inside a part there is no index and no row count.

| File | Row data | Zipped | Tables with rows | Parts | Largest part |
|---|---|---|---|---|---|
| WideWorldImporters-Full | 427 MB | 61 MB | 46 | 477 | 30.6 MB |
| WideWorldImporters-Standard | 427 MB | 60.7 MB | 46 | 382 | 4.2 MB or less |
| WideWorldImportersDW-Full | 171 MB | 20.4 MB | 16 | 304 | 61.8 MB |
| WideWorldImportersDW-Standard | 171 MB | 22.2 MB | 16 | 550 | 4.2 MB or less |

Columnstore indexes, partitions, and memory-optimized tables appear only in `model.xml`. The rows look the same with or without them, which is why the warehouse files need nothing extra.

## Encoding

Taken from the format files that `bcp` writes for a table of every type, then checked against the bacpacs. The rows are "Unicode native" (`bcp -N`): all text is UTF-16, including `char` and `varchar`, so code pages don't matter.

| Type | Length before the value | Value |
|---|---|---|
| Integers, `float`, `real`, `money`, dates and times, `NOT NULL` | none | fixed size |
| The same, nullable | 1 byte, `0xFF` is NULL | fixed size |
| `bit`, `decimal`, `numeric`, `uniqueidentifier` | 1 byte, always | `decimal` is 19 bytes: precision, scale, sign, 16 bytes little-endian |
| `char(n) NOT NULL` | none | n characters, 2n bytes |
| `char(n)` nullable, `varchar(n)`, `nchar`, `nvarchar(n)`, `binary`, `varbinary(n)`, `rowversion` | 2 bytes | |
| `text`, `ntext`, `image` | 4 bytes | |
| `(max)` types, `xml`, `geography`, `geometry`, `hierarchyid` | 8 bytes | spatial values are SQL Server's own bytes |
| `sql_variant` | 4 bytes, 0 is NULL | type, properties, value |

- `date` is 3 bytes, `time` 5, `datetime2` 8, and `datetimeoffset` 10 (UTC and an offset in minutes). Times are always in units of 100 ns, whatever the column's scale.
- `money` has its high half first.
- Text inside a `sql_variant` is an exception: `varchar` there keeps its code page.
- `bcp` gives the wrong length for a `time`, `datetime2`, or `datetimeoffset` inside a `sql_variant` when the scale is below 7. The reader uses the real size.

## Is it correct?

`crates/cobalt-driver/tests/bacpac.rs` compares hashes of every column of every row with the databases restored from the matching `.bak` files:

- The two warehouse files: 923,643 rows in 29 tables, all equal.
- The two transactional files: 4,713,833 rows in 48 tables, all equal except one row each in `Application.Countries.ValidFrom` and `Application.Countries_Archive.ValidTo`. That timestamp also differs between Microsoft's Full and Standard files, so it isn't a reading error.

`crates/cobalt-bacpac/tests/types.rs` covers every type in the table above, with values and with NULLs, from files that `bcp` wrote.

## Speed

Release build, 16 logical processors, files already in the operating system's cache, best of three. MB/s counts uncompressed row data.

| Table | Threads | Decompress only | Find the rows, no columns | One column | All columns |
|---|---|---|---|---|---|
| `ColdRoomTemperatures_Archive`: 6 columns, 49 parts, 205 MB | 1 | 1,713 | 1,152 | 1,035 | 532 |
| | 16 | 12,513 | 8,075 | 7,037 | 4,846 |
| The same, 12 times over: 588 parts, 2,456 MB, 44 M rows | 1 | 1,413 | 948 | 1,108 | 556 |
| | 16 | 13,580 | 9,554 | 8,671 | 5,986 |
| `Sales.Invoices`: 23 columns, 53 parts, 61 MB | 1 | 1,935 | 1,683 | 1,706 | 576 |
| | 16 | 12,862 | 11,698 | 12,005 | 3,910 |
| `Fact.Sale`: 21 columns, 1 part, 62 MB | 1 | 3,218 | 2,177 | 2,173 | 697 |
| | 16 | 3,149 | 2,236 | 2,100 | 740 |
| Made up: 200 columns, 32 parts, 1,816 MB, 1 M rows | 1 | 1,717 | 1,172 | 926 | 333 |
| | 16 | 8,844 | 7,387 | 6,157 | 3,237 |

The made-up table imitates a business system: three values in four are empty or zero. The first 100 rows of any table arrive in about 1 ms.

`Fact.Sale` shows the limit of parallel reading: a table in one part uses one thread.

### Through the local engine

A prototype `TableProvider` hands DataFusion the parts as streams. The large file is the Standard file with its data repeated 12 times (0.73 GB zipped, 4,584 parts). Times are the better of two runs.

| Query | Time | Peak memory |
|---|---|---|
| Large file, 44 M rows: `count(*)` | 0.34 s | 30 MB |
| `GROUP BY` with an average and a maximum | 0.41 s | 42 MB |
| Filter on one id | 0.43 s | 47 MB |
| `ORDER BY … LIMIT 1000` | 0.45 s | 58 MB |
| `SELECT * … LIMIT 1000` | 5 ms | 33 MB |
| Join `InvoiceLines`, `Invoices`, and `Customers`, then group (33 M rows out of the join) | 1.42 s | 1.5 GB |
| Original file: the same join | 25 ms | 47 MB |
| 200-column table: filter one column, add up another | 0.18 s | 29 MB |
| 200-column table: `SELECT *`, with a filter that matches nothing | 0.62 s | 286 MB |

The join is larger than a real one would be, because repeating the data repeats its keys.

## What can a query skip?

- **Other tables**: entirely. The zip's directory gives the position of each part.
- **Columns**: their decoding, but not their decompression. One column of the 200-column table costs about half as much as all of them on 16 threads, and a third on one.
- **Rows, with a filter**: nothing in the prototype. There are no statistics to skip a part by. A reader could decode the filter's columns first and the rest only for the rows that match, which would help the last query above.
- **Rows, with a `LIMIT`**: everything after the last row needed.

Decompression is the floor for any query that reads a whole table.

## Memory

Reading streams, so memory follows the number of threads and the width of a row, not the size of the file: 26 MB for the 2.5 GB table and 245 MB for the 200-column table, with 16 threads. Batches of a fixed number of rows cause the second figure; sizing batches by bytes would lower it. Joins and sorts hold their own data, so the engine needs a memory limit and room to spill.

## Opening a file

Opening reads the zip's directory and all of `model.xml`. The Wide World Importers files take 14 to 85 ms. A made-up model of 8,000 tables with 45 columns each (194 MB of XML) takes 2 s and 243 MB, so open it in the background and show progress. A real model of that size also has indexes, views, and procedures; that wasn't measured.

## A Parquet cache

| | Bacpac | Parquet (ZSTD) |
|---|---|---|
| `ColdRoomTemperatures_Archive`: size | 35 MB | 43 MB, written in 0.34 s |
| Group by | 61 ms | 34 ms |
| Filter on one id | 68 ms | 9 ms |
| 200-column table: size | 265 MB | 239 MB, written in 10 s |
| Filter one column, add up another | 182 ms | 22 ms |

A cache makes narrow queries 2 to 8 times faster and takes about as much disk space as the bacpac. Because the bacpac is already fast, the first version doesn't need it. Add it later as an action on one table, for a table that is read again and again.

## A file of 25 GB

This is an extrapolation, not a measurement. At the 200-column table's rates and on this computer:

- Reading one column of every table would take about 30 s, and all columns about 55 s. An import takes 12 to 18 hours.
- A table that is a tenth of the file would take 3 to 6 s.
- The first read is limited by the disk. At 2 GB/s, 25 GB takes about 13 s; a slower disk would set the pace instead of the processor.
- One very large part would read on one thread, at 0.3 to 1 GB of row data a second. Whether a real file of this size has such parts isn't known.

## Found out since

SqlPackage 170.6 exported a database of every type, and the bytes were compared with what the server
holds (2026-12-26, w-496c, `crates/cobalt-driver/tests/transfer.rs`):

- `char NOT NULL` has no length. It is n UTF-16 units, padded with spaces where a character takes two
  or more bytes in the column's code page. Nullable `char` has the 2-byte length.
- `json` and `vector` are text with an 8-byte length, like `nvarchar(max)`. SqlPackage writes a vector
  as `[0.5,-1,4]`. The server's own text for it has 8 digits (`5.0000000e-001`), one too few to give
  every number back exactly. Cobalt writes that text, and its export says so.
- `rowversion` columns are in the data, with a 2-byte length. An import can't load them: the server
  gives each row a new value.
- An alias type is written as the type it stands for.
- In a `sql_variant`, a `decimal` always has 17 bytes, and a time always has 5 bytes in units of
  100 ns. Its properties hold the original scale. A length there is that of the value, not the
  declared one.
- A part of a table has at most about 4.19 MB, before compression.
- `Origin.xml` says that there is data (`ContainsExportedData`) and how many rows.
  `_rels/.rels` has two relationships for each part, one names the table and one the schema.
- `model.xml` holds how far the numbers have come, in `OnlinePropertyAnnotation`: `LastValue` on an
  identity column (`0` where the table never had a row, and left out when it is 1), and
  `CurrentValue` and `LastUsedValue` on a sequence.
- SqlPackage itself changes types inside a `sql_variant` when it imports: `date` becomes `datetime`,
  `varchar` becomes `nvarchar`, and `decimal` becomes `numeric`. It does so with its own files too.
- SqlPackage doesn't export a database that has encrypted code, or synonyms for objects on another
  server.

## Not known

- Sparse columns, column sets, and other CLR types.
- A real D365 file: its parts, its model, and its total size.

If a column's type isn't known, the reader can't find the next row. It must refuse that table with a clear message and still open the others.

## For the next items

**Mounting (w-ff11)**: use `cobalt-bacpac` as it is, and move the provider out of `examples/measure.rs`.

1. Open in the background, and list tables from `model.xml` with their sizes. Row counts need a full read, so show them only after one.
2. Spread parts over threads by size, as the prototype does.
3. Size batches by bytes, and give the engine a memory limit.
4. Decode the filter's columns first.
5. Put it behind a Settings switch, like other optional features.
6. Queries use the local engine's SQL, not T-SQL. Say so where the file opens. Views and procedures in the file can be read but not run.

**Export and import (w-496c)**: the encoding above is what a writer needs. Because every part starts at a row, an import can load parts in parallel, or load only chosen tables.

## Run it again

Put the four files in `target/dac-samples` and restore the databases as `docs/design/schema_model.md` describes.

```
COBALT_TEST_MSSQL=1 COBALT_TEST_SCHEMA=1 cargo +1.100.0 test -p cobalt-driver --test bacpac
cargo +1.100.0 build --release -p cobalt-bacpac --example measure
target/release/examples/measure read <file> Sales.Invoices InvoiceID
```

The top of `crates/cobalt-bacpac/examples/measure.rs` lists the other measurements.
