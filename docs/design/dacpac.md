# Dacpac: extract and publish

*Built 2026-12-23 (w-4d69), for Slate 8. The model under it is in [The schema model](schema_model.md).*

In the **Servers** tree, right-click a database on SQL Server 2016 or later, Azure SQL, or SQL
database in Fabric:

- **Extract dacpac…** writes the database's schema to a `.dacpac` file.
- **Publish dacpac…** compares a `.dacpac` with the database, lists the steps, and runs them when you
  choose **Publish**.

To hide both, clear **Dacpacs** in **Settings > Advanced > Features**.

## Where the code is

| Part | File |
|---|---|
| Writes the package | `crates/cobalt-schema/src/pack.rs` |
| Plans a publish | `crates/cobalt-schema/src/publish.rs` |
| Writes the SQL of each object | `crates/cobalt-schema/src/sql.rs` |
| Finds what a module's text names | `crates/cobalt-schema/src/refs.rs` |
| Connects both to the app | `crates/cobalt-workbench/src/dacpac.rs` |
| Draws the dialogs | `crates/cobalt-gpui/src/dialogs/forms/dacpac.rs` |

## Extract

The package holds what the schema model holds. When the model has no place for something, or the
file format has no shape that anybody has seen, the dialog names it and says how often it was met.
Nothing is left out in silence.

## Publish

The plan adds and changes by default. These three switches are off until you turn them on:

- **Drop what only the database has**
- **Users and permissions**
- **Database options**

Every step has a label:

| Label | Meaning |
|---|---|
| Safe | It works whatever the rows are, and loses nothing. |
| Can fail | It depends on the rows or the server, such as a unique index over rows that repeat. |
| Drops | Something goes, but no rows. |
| Loses data | Rows or values can go. |

The plan never does these things, and says so in its notes:

- It doesn't rebuild a table. An identity, a filegroup, a partition scheme, or a memory-optimized
  table that differs stays as it is.
- It doesn't rename. If two names differ only in case, there is no plan.
- It doesn't change an existing user, or a type that tables can be using.

### How the script runs

**Publish** opens the script in a query tab on the database and runs it there. Cancel, the messages,
the history, and the read-only guard work as they do for any run.

The steps are in one transaction. After each batch, the script looks for an error. If there is one,
it undoes the transaction and turns on `NOEXEC`, so the rest does nothing. Two kinds of step can't
be in a transaction: database options and filegroups, which run first, and memory-optimized
objects. If a plan has memory-optimized objects, none of it is in a transaction, and the first note
says so.

This needs the batches after a failed one to run, and Cobalt normally stops there. The publish tab
has **Continue after an error** on, which is a new execution option for any tab. SSMS and `sqlcmd`
go on by themselves.

## What was checked

| Check | Where |
|---|---|
| A package that Cobalt writes reads back as the same schema. | `crates/cobalt-schema/tests/pack.rs` |
| For the two WideWorldImporters databases, the package has the same elements as Microsoft's own file. | Compared by hand, 2026-12-23 |
| Four sample databases, each extracted and published to an empty database, give equal schemas. A second publish has nothing to do. | `crates/cobalt-driver/tests/publish.rs` |
| A database with rows changes and keeps its rows, with drops on and off. | The same file |
| SqlPackage 170.6 opens the packages of the four samples. Compared with the databases they came from, it finds only what the extraction says it leaves out. | The same file, the `sqlpackage_…` tests |
| Cobalt reads SqlPackage's packages of the same databases, and reports the one setting it has no place for, lock escalation. | The same tests |
| A package from a database whose default filegroup is not `PRIMARY` reads with the places the catalog gives, and SqlPackage reads Cobalt's package the same way. | `sqlpackage_another_default_filegroup`, and `filegroups.zip` in `crates/cobalt-schema/tests/fixtures` |
| A publish that fails leaves the database as it was. | The same file, and `scripts/gpui-dacpac.sh` |

A file names no filegroup for a table on the default one, or for an index that is where its table is.
The model has every place, and `None` is `PRIMARY`: `places` in `dac.rs` fills in the rest, and the
writer names `PRIMARY` for an index whose table is elsewhere. When the target has filegroups of its
own, one of them can be its default, so the publish script names `PRIMARY` everywhere.

Not checked yet:

- SQL database in Fabric. The code for it has run only in unit tests.

On Azure SQL, the publish tests passed on 2026-12-26 (S0 databases, w-4d69). AdventureWorksLT came back
equal after a round trip, and SqlPackage found no difference between Cobalt's package of it and the
database.

To run the checks on the Docker server:

- `COBALT_TEST_MSSQL=1 COBALT_TEST_SCHEMA=1 cargo test -p cobalt-driver --test publish`. Without
  `COBALT_TEST_SCHEMA`, it leaves out the four samples. To keep the scripts, set
  `COBALT_PUBLISH_SCRIPTS` to a folder.
- To include the SqlPackage checks, set `COBALT_SQLPACKAGE` to the path of `sqlpackage.exe`.
- `COBALT_PASSWORD=… bash scripts/gpui-dacpac.sh`, on a fresh test copy.
