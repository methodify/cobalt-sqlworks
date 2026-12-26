title: Query plans
tile: plan
summary: See why a query is slow. Cobalt ranks the problems in a plan, shows its evidence, and suggests a fix.

---

A query plan shows how the database finds your rows. Cobalt reads it with you: it says what matters most, and where.

## Get a plan

- **Estimated plan:** press {key:query.estimated_plan}. The query doesn't run.
- **Actual plan:** turn on **Actual plan** on the toolbar, or press {key:query.actual_plan}, then run the query. You get the real row counts and times.
- **A saved plan:** open a `.sqlplan` file.
- **From Query Store:** right-click a row, and choose **Open plan**. See [Query Store](query-store).

![A plan graph with its verdict, one finding, and the properties of the statement](plan.webp "The verdict comes first, then the findings, then the graph.")

Prefer an actual plan. An estimated plan shows what the database expects, and the expectation is often what is wrong.

## Read the findings

The line above the graph says what matters most. Under it, the findings are in order of importance. Each one has:

- Its share of the time, or of the estimated cost.
- **Observed** or **estimated**: whether Cobalt saw it happen, or only expects it.
- A fix. If the fix is a statement, such as `CREATE INDEX`, you can copy it or insert it into the editor.

Click a finding to go to its operator.

| Cobalt looks for | What it means |
|---|---|
| Reading many rows to keep few | An index could find the rows directly |
| Key lookups | The index lacks columns that the query needs |
| Estimates that are far off | The database planned for a different amount of data, often because of old statistics |
| Spills to disk | A sort or join got too little memory |
| Implicit conversions | Types don't match, which can keep an index from being used |
| Missing indexes | The server's own suggestion. Compare it with the indexes you have before you create it. |
| Uneven parallel work | One thread did most of it |

## Look around in the graph

Data flows from right to left, and thicker arrows carry more rows. Hold **Ctrl** and turn the mouse wheel to zoom. Drag to move.

- **Colour by** colors the operators by cost, rows, time, reads, or estimate error.
- **Heaviest path** shows where most of the work is.
- **Find an operator** searches by name or table.
- **Properties** has everything about the selected operator.
- **Top operations** is a table that you can sort.
- **Tree** shows the plan as text.

## See where the time went

On an actual plan, choose **Flame chart**. Each bar is as wide as the time that the operator and everything under it took. Look for a wide bar with nothing wide under it.

![A flame chart of a plan](plan-flame.webp "Click a bar to select its operator.")

## Compare two plans

Choose **Compare**, and pick an earlier run of this tab, a plan in another tab, or a `.sqlplan` file.

![Two plans side by side with their differences](plan-compare.webp "The table shows how the second plan differs in cost, time, reads, and memory.")

Use this after you change a query or add an index. The table shows whether the change helped, and which operators are only in one of the plans.

## Keep or share a plan

The toolbar saves a SQL Server plan as a `.sqlplan` file, which SQL Server Management Studio also opens, and copies its XML. A PostgreSQL or DuckDB plan is saved as JSON, and Cobalt can't open that file again. **Pop out** gives the plan a window of its own.

> **A plan has parts of your data in it:** names of tables and columns, the query's text, and its parameters. Look at it before you post it in public.

## Which databases

| Database | Plans |
|---|---|
| SQL Server, Azure SQL, SQL database in Fabric | Estimated and actual, as a graph |
| Fabric Warehouse, SQL analytics endpoint | Estimated, as a graph |
| PostgreSQL, DuckDB | Estimated and actual, as a graph |
| SQLite, bacpac files, local queries, Spark SQL | Estimated, as text |
| Kusto | None |

Every graph has findings.

On PostgreSQL and DuckDB, **Actual plan** runs the statement with `EXPLAIN ANALYZE`. You get the plan and not the rows. An `INSERT`, `UPDATE`, or `DELETE` does change the data.
