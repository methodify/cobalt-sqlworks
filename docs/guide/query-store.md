title: Query Store
tile: dial
summary: Find the queries that cost the most and the ones that got slower, and compare their plans.

---

Query Store is SQL Server's own record of which queries ran, how long they took, and which plans they used. Cobalt reads it to answer two questions: what costs the most, and what got slower?

In the **Servers** sidebar, right-click a database, choose **Query Store**, and then one of:

- **Top queries**: the 50 queries that took the most time in the last 24 hours.
- **Regressed queries**: the 50 queries that got at least 25% slower, compared with the 7 days before.

![Top queries of a database, with their times and text](query-store.webp "The view is a query tab, so you can sort, filter, chart, and change it.")

## Change the time

Each view is ordinary SQL in a tab. The hours, days, and percentage are in the lines at the top. Change them, and press {key:query.run}. Times are in UTC.

**Regressed queries** puts the most extra time first. A query that lost 10 milliseconds and ran 100,000 times comes before one that lost 2 seconds once.

## Look at the plans

Right-click a row:

- **Open plan** opens the plan that took the most time, with [Cobalt's findings](plans).
- **Compare plans** shows two plans side by side. For a regressed query, they are the plans that took the most time before and now. If the query has only one plan, the menu doesn't have this.

Query Store keeps estimated plans, so they have no actual row counts.

## What you need

- SQL Server 2016 or later, Azure SQL, or SQL database in Fabric.
- Permission to see the database's state: `VIEW DATABASE STATE`, or `VIEW DATABASE PERFORMANCE STATE` on SQL Server 2022.
- Query Store turned on. If it's off, Cobalt shows the statement that turns it on, and doesn't run it.

Cobalt only reads. It doesn't turn Query Store on, force plans, or clear anything.

For a Fabric warehouse, right-click it in the [Fabric sidebar](fabric) and choose **Query Insights**.
