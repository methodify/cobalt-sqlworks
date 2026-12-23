# The schema model

*Built 2026-12-23 (w-d7e1), for Slate 8: dacpac and bacpac.*

`crates/cobalt-schema` holds one model of a SQL Server database's schema, `Schema`, and two readers
that fill it:

- `dac` reads the `model.xml` in a dacpac or a bacpac.
- `catalog` reads the catalog views of a live database: SQL Server 2016 or later, Azure SQL
  Database, and SQL database in Fabric. In the driver, that is `Connection::read_schema`.

Reading one database both ways gives equal models. `Schema::differences` lists where two models
differ, one line each. The crate has no UI and no driver.

## What a reader could not place

The format of `model.xml` has no public description. The reader was written from files that
Microsoft's tools wrote. Each reader returns a `Reading`: the model, and `unread`, a count of what it
met and has no place for, such as `SqlTable.SomethingNew` or `encrypted module`. Anything that
writes or publishes a schema must show `unread` to the user first, because a dacpac made from that
reading would lose those things.

Objects that the model knows only by name (assemblies, keys, security policies, CLR modules) are in
`Schema::others`.

## Choices

- **Names the server made up are left out.** A key or constraint without a name of its own has
  `None`, so two databases made by one script are equal.
- **Expressions lose the parentheses around the whole.** The server stores `((0))`, and DacFx writes
  some of these without the outer pair.
- **A module is its text.** Parameters and columns follow from it. Line ends are `\n`, because XML
  cannot tell `\r\n` from `\n`.
- **Types are written out in full.** `char` is `char(1)`, and `datetime2` is `datetime2(7)`.
- **Settings that mean nothing are cleared.** These are row and page locks on a memory-optimized
  table or a columnstore index. The two sources fill them in differently.
- **Database options are few.** Recovery, Query Store, and the ANSI defaults are how a server runs a
  database, not its schema.

## What was checked, and what was not

| Checked against | How |
|---|---|
| WideWorldImporters and WideWorldImportersDW (77 tables) | Microsoft's `.bacpac` against the matching `.bak`, restored to SQL Server 2022. The models are equal, with nothing unread. |
| AdventureWorksLT | A project-compiled `model.xml` against the `.bak`. The differences left are real ones between the project and the database. |
| The less common parts | `features.sql` against the catalog reader only. |

The backup of WideWorldImporters has a security policy and its function that Microsoft's package
does not. They were dropped from the restored copy before the comparison.

The names DacFx gives these properties are assumed, because no file at hand had them. If a name is
wrong, the property shows up in `unread` and the model has the default. The package writer uses the
same names, so Microsoft's tools could refuse or ignore them:

- an index's `IsPadded`, `DoIgnoreDuplicateKey`, and `DoRecomputeStatistics`
- a column's `IsSparse` and `IsHidden`
- a sequence's `MinValue`, `MaxValue`, `IsCycling`, `IsCached`, and `CacheSize`
- `IsDisabled` on a trigger or a check
- a user's `DefaultSchema`
- `XmlStyle`, for `xml(DOCUMENT …)`
- the class names of some things that extended properties are on
- the schema provider of a Fabric package, `SqlDbFabric`, with format version 3.5

Public packages that other people's builds made confirmed `FillFactor`, `BucketCount`,
`IsFileStream`, `IsDisabled` on a foreign key, and the names for secondary XML indexes.

SqlPackage 170.6 settled most of these on 2026-12-23: the `sqlpackage_…` tests in
`crates/cobalt-driver/tests/publish.rs` extract `cobalt_features` with it and compare. The names for a
Fabric package still wait for a live test.

## Run the live comparison

1. Download the `.bacpac` and the `.bak` of `WideWorldImporters-Full` and `WideWorldImportersDW-Full`
   from the `wide-world-importers-v1.0` release of `microsoft/sql-server-samples` to
   `target/dac-samples`.
2. Restore them in the `cobalt-mssql` container as `cobalt_wwi` and `cobalt_wwidw`.
3. In `cobalt_wwi`, drop the security policy `Application.FilterCustomersBySalesTerritoryRole`, then
   the function `Application.DetermineCustomerAccess`.
4. Run `COBALT_TEST_SCHEMA=1 cargo test -p cobalt-driver --test schema`. To save the catalog's answers
   for the fixtures, also set `COBALT_SCHEMA_ANSWERS` to a folder.

To compare any other pair, set `COBALT_SCHEMA_PAIR=<database>=<model.xml>` and add
`a_pair -- --nocapture`.
