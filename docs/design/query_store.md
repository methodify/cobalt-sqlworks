# Query Store insights

*Built 2026-12-25 (w-f0b9), as proposed on 2026-12-23. The code is `crates/cobalt-workbench/src/querystore.rs` and the SQL beside it.*

Query Store is SQL Server's own record of which queries ran, how long they took, and which plans
they used. Two questions matter most in everyday work: what costs the most, and what got slower.
This design answers both and opens the plans in Cobalt's plan viewer.

It reads only. Cobalt doesn't turn Query Store on, force a plan, or clear anything.

## 1. Where it opens

A database's menu in the Servers tree gets a **Query Store** submenu, and the command palette gets
the same two entries for the active tab's database:

- **Top queries**
- **Regressed queries**

Each opens a query tab on that database with the SQL in it, and runs it. This is how Fabric Studio's
Query Insights works. The grid, filters, charts, and exports apply, and you can edit the SQL to
change the time window or the ordering. There is no new kind of tab.

## 2. The two views

| View | Rows | Order |
|---|---|---|
| **Top queries** | 50 queries from the last 24 hours: total, average, and worst duration, CPU, logical reads, runs, number of plans, last run | Total duration |
| **Regressed queries** | 50 queries that ran in the last 24 hours and in the 7 days before, and whose average duration rose by at least 25%: before, after, runs in each period, number of plans | Extra time: the rise in the average × the recent runs |

Extra time puts a query that lost 10 ms over 100,000 runs above one that lost 2 s once.

Both views show the query text, the procedure it belongs to, and `query_id`. Averages are weighted by
runs, because Query Store keeps one average per plan and interval.

**Parameter-sensitive plans.** SQL Server 2022 can split one procedure statement into variants. Each
variant has its own `query_id` and no object name. The views add the variants up under their parent
(`sys.query_store_query_variant`), so the procedure appears once, by name. Older servers don't have
that view, so Cobalt picks the SQL by server version.

## 3. Opening a plan

A row's context menu gets:

- **Open plan**: the plan with the most total time in the window (`plan_id`).
- **Compare plans**, when the query has more than one: for a regressed query, the plan it used most
  before (`plan_id_before`) beside the one it uses most now. In **Top queries** the second one is the
  plan with the second most time (`other_plan_id`).

The menu looks for these columns and `query_id`, so it also works after you edit the SQL.

The plan opens in a new tab. Query Store keeps **estimated** plans, so the viewer has no actual row
counts, and findings carry the *estimated* label they already have. The tab's text gives the
averages that Query Store measured over all the history it keeps, and the query.

## 4. What it costs the server

- Nothing runs until you choose a view. There is no polling.
- Each view is one read of the runtime statistics for the window. Plan XML can be large, so the
  views never fetch it; **Open plan** reads one plan by its id.
- On the Docker test server, with 20,000 plans and 30,000 rows of statistics, **Top queries** took
  145 ms and **Regressed queries** 114 ms. All of that history was from a few minutes, so a store
  with a week of hourly statistics for as many plans will take longer. **Cancel** stops a view like
  any other query.

## 5. When it can't answer

| Case | What Cobalt does |
|---|---|
| Query Store is off | The script stops with an error that has the `ALTER DATABASE` statement to turn it on. Cobalt doesn't run it. |
| Query Store is read-only (often because it is full) | Shows the views, with a message that recent queries may be missing |
| No permission (`VIEW DATABASE STATE`, or `VIEW DATABASE PERFORMANCE STATE` on SQL Server 2022) | Shows the server's error, which names the permission |
| Before SQL Server 2016, Fabric Warehouse, SQL analytics endpoints, and other engines | No menu entry. Warehouses and endpoints have Query Insights. |

## 6. Switch and checks

*Settings › Advanced › Features › Query Store insights* (default on) hides the entries.

`tests/seed_query_store.sql` creates a database with a query that regresses: a procedure over a skewed table, run
for a rare value, recompiled for the common one, then run for the rare value again. In a trial on
2026-12-23, its average went from 0.03 ms to 12.9 ms and its plan changed. The trial needed
`PARAMETER_SENSITIVE_PLAN_OPTIMIZATION = OFF`; with it on, SQL Server 2022 avoided the regression.
`scripts/gpui-querystore.sh` opens both views and both plans, and tests the switch and the Query
Store off case.

## 7. Decided by the founder on 2026-12-25

1. **Query tabs**, not a page of its own.
2. **24 hours against the previous 7 days, and a 25% rise.** They are lines at the top of the SQL.
3. **No forcing of plans.** It changes how a server runs a query.
