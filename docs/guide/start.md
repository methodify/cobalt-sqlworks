title: Your first query
tile: start
summary: Connect to a server, run a query, and find your way around Cobalt in about ten minutes.

---

Cobalt SQL Works is a desktop client for SQL Server, Azure SQL, and Microsoft Fabric. It also connects to PostgreSQL, SQLite, DuckDB, and Kusto. This page takes you from a new installation to a result you can save.

If you haven't installed Cobalt yet, start with [Install Cobalt](install). If you have connections in Azure Data Studio, you can [bring them with you](azure-data-studio).

## Connect to a server

1. Press {key:connection.new}, or choose **+** at the top of the **Servers** sidebar.
2. Under **Engine**, keep **SQL Server, Azure SQL, Fabric**, or choose another one.
3. Enter the server. Under **Authentication**, choose how you sign in.
4. To check what you entered, choose **Test connection**.
5. Choose **Save & Connect**.

![The New connection dialog, with fields for the engine, server, authentication, and database](connection-new.webp "The connection dialog. You can also paste a connection string, and choose Apply to fill in the fields.")

The connection is now in the **Servers** sidebar, and a query tab is open on it. [Connections](connections) explains every field.

## Run a query

Type a query in the tab. After `FROM`, Cobalt suggests your tables. To accept a suggestion, press **Tab** or **Enter**.

- To run the whole script, press {key:query.run}.
- To run only the statement at the cursor, press {key:query.run_current}.
- To run only part of a script, select it, and press either key.

The rows appear under the editor as they arrive. Cobalt stops at 10,000 rows per result and offers to fetch more, so a `SELECT *` on a large table doesn't fill your computer.

![A query on WideWorldImporters with its results under it, and the Servers sidebar on the left](overview.webp "A query tab: the toolbar, the editor, the results, and the tools under them.")

## Look at the result

- Click a column's name to sort by it. To filter, choose the funnel next to the name.
- Double-click a cell to see its whole value. JSON and XML are formatted.
- Right-click the grid for copying, charts of single columns, and formats.
- The tools under the grid turn the result into a [chart, pivot, map, or graph](charts).

To keep the result, right-click the grid and choose **Save results as**. You can write Excel, CSV, Parquet, and [several other formats](export).

## Find your way around

The strip on the left opens the sidebars:

| Sidebar | What it has |
|---|---|
| **Servers** | [Your connections](servers), and the databases and objects in them |
| **Local tables** | [Results and files that you can query on your own computer](local-queries) |
| **Fabric** | [Your Fabric workspaces and their items](fabric) |
| **Lakehouse** | [The tables and files of the lakehouse you're working with](lakehouses) |
| **Files** | A folder of queries, notebooks, and data files |
| **History** | [Every query you ran](history) |

The gear at the bottom opens [Settings](settings).

You can reach every command by name. Press {key:view.palette}, and type a few letters of what you want to do.

![The command palette, filtered to the commands that match what was typed](palette.webp "The command palette also shows each command's shortcut.")

> **Tip:** To jump to a table, view, or procedure without opening the tree, press {key:connection.find_object} and type part of its name.

## Where to go next

- [Write queries faster](completion) with joins from foreign keys and values as you type.
- [Read a query plan](plans) that says what is wrong and how to fix it.
- [Work in Fabric](fabric): warehouses, lakehouses, semantic models, and Eventhouses.
- [Edit rows in a grid](edit-data), and see the SQL before anything is written.
