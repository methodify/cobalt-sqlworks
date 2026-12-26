title: Eventhouse and KQL
short: Eventhouse and KQL
tile: grid
summary: Connect to Azure Data Explorer or a Fabric Eventhouse, write KQL with suggestions, and see render as a chart.

---

An Eventhouse holds events, logs, and measurements, and you query it with Kusto Query Language (KQL). Cobalt also connects to Azure Data Explorer, which uses the same language.

## Connect

- **From Fabric:** double-click an Eventhouse or KQL database in the [Fabric sidebar](fabric).
- **As a connection:** press {key:connection.new}, choose **Kusto (Azure Data Explorer, Eventhouse)**, and enter the cluster's address. For an Eventhouse, that is the **Query URI** on its page in Fabric.

You sign in with [Microsoft Entra](sign-in#sign-in-with-microsoft-entra). To make sure that nothing changes, turn on **Read-only** under **Advanced**. The cluster then refuses changes.

## Write and run

```kusto
Visits
| where at > ago(3d)
| summarize visitors = sum(visitors) by bin(at, 1h), store
| render timechart
```

![A KQL query with render timechart, shown as a line chart with one line for each store](kusto.webp "A query that ends in render opens as its chart.")

- Suggestions follow the query: after a pipe, operators, and after an operator, the columns at that point.
- {key:query.run_current} runs the query at the cursor. A blank line ends a query.
- {key:query.run} runs them all, one after the other, and stops at the first error.
- A line that starts with a dot is a command, such as `.show tables`.

To see the rows of a chart, close the chart. To always see rows, turn off **Draw the chart that KQL's render asks for** in **Settings > Editor**.

You can also [keep a view](view-directives) with a line that starts with `// cobalt`.

## Large results

The service stops a query at 500,000 rows or 64 MB. Cobalt keeps the rows that arrived and shows the message. If you need more, put `set notruncation;` before the query, or summarize first.

## Load a file

**Import data from file** and **Save as table** work here too. They are for small files: the service means this way of loading for trying things out. If a load fails part way, the rows that went in stay, and the message says how many.

## What doesn't work

Kusto has no row updates and no plans that Cobalt can show, so **Edit Data**, **Est. plan**, **Actual plan**, and **Parse** are off.
