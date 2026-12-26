title: Dacpac and bacpac files
tile: package
summary: Extract and publish a schema, export and import a whole database, and query a bacpac without importing it.

---

A **dacpac** has a database's schema: tables, views, procedures, and the rest. A **bacpac** has the schema and the rows. Both are Microsoft's formats. Microsoft's SqlPackage reads the files that Cobalt writes, and Cobalt reads SqlPackage's.

These commands work on SQL Server, Azure SQL, and SQL database in Fabric. SQL Server has to be 2016 or later.

## Extract a dacpac

Right-click a database, and choose **Extract dacpac**.

![Extracting a dacpac](dacpac-extract.webp "The result says what the file leaves out, if anything.")

## Publish a dacpac

Publishing makes a database's schema like the file's.

1. Right-click the database, and choose **Publish dacpac**. Choose the file.
2. Read the steps. Each has its SQL and a label: safe, can fail, drops, or loses data.
3. Choose **Publish**, or choose **Open script** to read or run the SQL yourself.

![The steps of a publish, with their SQL and risks](dacpac-publish.webp "Nothing changes until you choose Publish.")

What exists only in the database stays there, unless you turn on **Drop what only the database has**. If a step fails, Cobalt undoes the publish, except for new filegroups and database options. Changes to memory-optimized tables can't be undone, and the list says so.

> **Before you publish to production,** publish to a copy, and have a backup. Cobalt's labels help you find risky steps, and they don't replace a test.

## Export a bacpac

Right-click a database, and choose **Export bacpac**.

![Exporting a bacpac](bacpac-export.webp "You can hide this and go on working. The status bar shows how far it is.")

- On Azure SQL, the rows are all from the same moment. On SQL Server, that needs `ALLOW_SNAPSHOT_ISOLATION`. Without it, tables are read one after the other, and Cobalt says so.
- If a table has a type that Cobalt can't write, Cobalt exports nothing rather than leave out the table.

## Import a bacpac

1. Right-click the server, and choose **Import bacpac**. Choose the file.
2. Name the database. On Azure SQL, also choose its service objective. Azure charges for the database from then on.
3. Choose **Import**.

Cobalt makes the database. If you stop the import, or it fails, Cobalt removes the database again. You can also name an empty database that you made. In Fabric, you have to.

Rows go in first, then indexes, keys, and code. If the server refuses one of those, the import goes on and lists it at the end. **Open their SQL** gives you the statements to correct.

## Query a bacpac

You don't have to import a bacpac to look at its data. Open the file with {key:file.open}, or drop it on the window. It becomes a read-only connection, and queries read the rows from the file.

- The SQL is that of [local queries](local-queries#the-sql), with common T-SQL. Comparing text is case-sensitive.
- You can read views and procedures, and not run them.
- To see whether a file is whole, right-click its connection and choose **Check file**. The report has sizes and counts, and no names or data.

This is a way to find one lost row in a backup file without a server.
