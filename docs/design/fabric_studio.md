# Fabric Studio for Cobalt (Slate 5)

Status: designed and built 2026-12-17, unreleased. Checked read-only on the founder's work tenant
(38 workspaces): inventory, lineage over 175 definitions, drift on a 66-table lakehouse, and all
three Query Insights views.

The Fabric panel today finds SQL items, notebooks, and semantic models and opens them. Fabric
Studio answers the questions people ask about a workspace as a whole: what is in it, what feeds
what, whether a lakehouse's SQL endpoint matches its tables, and which queries cost the most. Every
answer is a result set in a tab, so the grid, filters, exports, **Copy as Markdown**, charts, and
pivot work on it without new UI.

Everything in this slate reads. Nothing creates, changes, or deletes a Fabric item, and the
verification runs against a real work tenant on that basis.

## 1. Workspace inventory (slice A)

**Where:** a workspace's menu in the Fabric panel, **Inventory**; the panel's menu, **Inventory of
every workspace**.

**What:** one row per item (`GET /workspaces/{id}/items`, every type, paged):

| Column | From |
|---|---|
| Workspace | the workspace's name |
| Folder | the folder path (`/Finance/Daily`), from the folders listing |
| Item | display name |
| Type | Fabric's item type (`Lakehouse`, `DataPipeline`, `Report`…) |
| In Cobalt | what Cobalt does with the type: Query (SQL items), Spark SQL (lakehouses), Notebook, DAX and Explore (semantic models), or nothing |
| Description | the item's description |
| Id | the item id |

The tab's title is `Inventory · <workspace>`. A failed workspace (no access, throttled) becomes a
row with the error in **Description**, so a tenant-wide inventory never stops halfway.

## 2. Lineage (slice B)

**Where:** the workspace menu, **Lineage**.

**How:** Fabric has no public lineage API for every item type, but most items' definitions name
what they use. For each item whose type has a definition (Notebook, DataPipeline, Report,
SemanticModel, SparkJobDefinition, Dataflow, CopyJob, and others), Cobalt calls `getDefinition`.
This is a read, even though the API uses POST. Four calls run at a time. Cobalt decodes each part
and looks for:

- **Item ids.** Any GUID in the text that is the id of an item in a loaded workspace. A SQL
  analytics endpoint's id counts as its lakehouse. This covers a notebook's default and known
  lakehouses, a pipeline's activities (`notebookId`, `artifactId`, `pipelineId`), a report's
  `pbiModelDatabaseName`, and a Direct Lake model's OneLake path.
- **Paths by name.** A report's `datasetReference.byPath` (`../Sales.SemanticModel`) names a model
  in the same workspace.

The result has one row per edge: **From**, **From type**, **To**, **To type**, **To workspace**
(empty for an item in the same workspace), and **Found in** (the definition part). Items whose definition can't be read (no permission, a
protected label, an unsupported type) are listed once with the reason.

When there are references, the report opens as a graph. To see what uses an item, select it: the
graph then shows the item, what uses it, and what uses those. **Show all**, a second click on the
item, or a click beside the nodes brings the rest back. For the table, close the graph. An item
whose definition Cobalt couldn't read may still use the one you selected, so the report's text gives
the number of those.

It's the graph every result has (`cobalt-results/src/graph.rs` lays it out, `cobalt-gpui/src/graph.rs`
draws it). A result with the lineage columns (`studio::lineage_spec`) gets the "what uses it" filter,
which reads every row (`graph::leading_to`), including those past the 300-node limit. The type and
workspace columns tell items with the same name apart.

## 3. SQL endpoint drift (slice C)

**Where:** a lakehouse's menu, **Check SQL endpoint drift**.

**How:** two catalogs of the same lakehouse:

- The Delta side: the tables and columns from Fabric's table API, or from each table's Delta log
  on OneLake. This is the reader the Spark SQL completion catalog already uses.
- The SQL side: the SQL analytics endpoint's catalog, loaded over the item's metadata connection
  (the inline object explorer's connection).

The result has one row per difference: **Schema**, **Table**, **Column**, **Delta type**, **SQL
type**, and **Finding**:

- `table missing in SQL endpoint` (not synced yet, or a type the endpoint can't show)
- `table only in SQL endpoint` (dropped from the lakehouse; the endpoint hasn't caught up)
- `column missing in SQL endpoint` or `column only in SQL endpoint`
- `type differs`, only when the SQL type isn't the documented mapping of the Delta type
  (`string` → `varchar(8000)`, `long` → `bigint`, `timestamp` → `datetime2(6)`, and so on)

A clean lakehouse shows one row, "No drift in N tables." Cobalt doesn't trigger the endpoint's
metadata sync, because that API writes.

## 4. Query Insights (slice D)

**Where:** a warehouse's, lakehouse's, or SQL database's menu, **Recent queries**, **Long-running
queries**, and **Frequent queries**.

**How:** a query tab on the item with SQL over `queryinsights.exec_requests_history`,
`long_running_queries`, or `frequently_run_queries`, run at once. The query is ordinary SQL you can
change. The recent queries show the last 24 hours, slowest first: start time, duration, status,
rows, the login, the label, and the command text. A cell's command text opens in a new query tab on
the same item through the grid's context menu (**Open cell as query**). Query Insights stores
`command` with each `'` doubled, so for the `command` and `last_run_command` columns the doubling is
undone when every quote in the text is paired. The new tab isn't run.

## 5. Capacity

A workspace row already shows its capacity's SKU when `Capacity.Read.All` is granted. Studio adds
the capacity's state (Active, Paused) to the inventory's header text when it is known.

### Capacity usage in CU (built 2026-12-25, w-4a40)

**Where:** a workspace's menu, **Capacity usage**. The code is `cobalt_workbench::capacity`; the tests
are `crates/cobalt-workbench/tests/capacity.rs`, against a stand-in.

**The problem with the source.** Fabric has no REST API that I found for past CU use. The figures are
in the semantic model of the Fabric Capacity Metrics app, and Microsoft's page on the app says that
"any consumption from, usage of, or modification of the semantic model isn't supported"
([What is the Microsoft Fabric Capacity Metrics app?](https://learn.microsoft.com/en-us/fabric/enterprise/metrics-app),
read 2026-12-23). A query can work today and stop at the next app update. The capacity events in
Real-Time hub are the other source, but reading them means creating an item, so they are out.

**How:**

1. Find the app's model: semantic models whose name contains `Capacity Metrics`, first in workspaces
   with that in their name, then in the others, eight at a time.
2. Read the model's columns (`INFO.VIEW.COLUMNS()`) and compare them with the ones the queries need.
3. Look for the workspace's capacity in the model's `Capacities` table. If a copy of the app covers
   another capacity, go on to the next copy.
4. Query, and show two result sets:
   - Each day of the last 14: CU seconds of the capacity, of this workspace, and the average and peak
     percentage of the capacity.
   - The 50 items that used the most, from every workspace on the capacity.

**Read-only.** The capacity goes in with the query (`DEFINE MPARAMETER CapacitiesList = {"…"}`).
Published scripts update the model's parameter instead, which changes content.

**What a live check showed** (2026-12-25, two installs of the app):

- `MPARAMETER` works, and is needed: one install had no rows without it.
- Neither app workspace was on a capacity. So the queries go through Power BI's older JSON call,
  `executeQueries` (`PowerBiClient::execute_json`), which works with or without one. It takes one
  `EVALUATE` per call.
- `Usage Summary (Last 14 days)[CU (s)]` adds up to about ten times the use, so Cobalt doesn't show it.
  That table's percentages agree with the CU seconds in `Metrics By Item And Day`.
- Joined through the model's `Items` table, some CU went missing in one install: items the
  app hasn't listed yet disappear. Cobalt groups by id and matches the names itself, and such an item
  shows as "(not in the app's list yet)" with its id.
- The report took 17 seconds.

**When it can't answer**, the tab says which of these it is:

| Case | Message |
|---|---|
| The workspace isn't on a capacity | It has no CU use to show |
| No copy of the app in any workspace the user can open | Ask a capacity administrator for access, or to install it |
| The model refuses the query | Names Build permission and the tenant setting |
| No copy has figures for this capacity | The app shows the capacities its owner administers |
| Columns are missing | The app changed; names what is missing |

## 6. Switch

*Settings › Advanced › Features › Fabric Studio* (default on) hides the Studio entries from the
menus. Each report is on demand, so the switch is for when a Fabric API change breaks one.

## 7. Agent

`fabric {action: inventory|lineage|capacity_usage|drift|insights, workspace?, item?, kind?}` starts a report;
the tab's result sets come back through `state` and `views`.

## 8. Slices

A inventory, B lineage, C drift, D Query Insights and the switch. Each slice is checked against the
founder's work tenant, read-only, after they have signed in.

Notes from the live check:

- Lineage reads definitions eight at a time with a 90-second limit per item; 175 definitions took
  about eight minutes. Items whose definition can't be read are listed with the reason.
- Drift found no differences on the lakehouse it ran against. The cases it reports (column missing,
  type family differs, table on one side only) are covered by unit tests.
- Capacity state appears only when `Capacity.Read.All` lists capacities, which the work tenant
  doesn't grant.
