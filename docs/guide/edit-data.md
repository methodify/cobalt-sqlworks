title: Edit data
tile: edit
summary: Change, add, and delete rows in a grid, and see the SQL before you save.

---

In the **Servers** sidebar, right-click a table and choose **Edit Data**. Or, on the result of your own query, choose the pencil under the grid.

![A table in Edit Data, with changed cells, a new row, and the statements that Save will run](edit-data.webp "Changes have a color, and SQL shows the statements.")

## Change rows

- **Change a cell:** double-click it, or press **F2**. **Tab** goes to the next cell, and **Escape** cancels.
- **Add a row:** choose **+ Row**, and fill in its cells.
- **Delete rows:** select them, and press **Delete**. Press it again to keep them.
- **Change many cells:** select them, right-click, and choose **Transform cells**. You can change the case, trim spaces, set `NULL`, and more.
- **Work in a form:** right-click a row, and choose **Edit row**.

## Save or discard

Nothing goes to the database while you type. The bar above the grid counts your changes.

- **SQL** shows the statements.
- **Save** runs them in one transaction, then runs the query again.
- **Discard** drops them.

If the database refuses one change, it keeps none of them. Your changes stay in the grid, and the error is on the **Messages** tab.

## What you can edit

If you start from your own query, it must be a simple `SELECT` from one table, without joins, grouping, or an alias. The result must have the table's primary key, so that Cobalt changes the right row. In a SQLite or DuckDB file, the `rowid` works too. Identity and computed columns belong to the server, and you can't change them.

This works on SQL Server, Azure SQL, SQL database in Fabric, PostgreSQL, SQLite, and DuckDB files. It doesn't work on Fabric warehouses, whose keys aren't enforced, or on SQL analytics endpoints, Kusto, DuckDB servers, and read-only connections.

While you have unsaved changes, you can't sort or filter.

> **Tip:** Give production connections the [read-only guard](connections#guard-a-production-server), so that nobody changes a row there without a second look.
