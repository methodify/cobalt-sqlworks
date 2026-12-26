title: Query results and files
short: Local queries
tile: local
summary: Write SQL over results, CSV, Parquet, and Delta tables on your own computer, compare two results, and build pivots.

---

Cobalt has a database engine inside. Every result you see is a table for it, and so is any data file. You can join a result from production with one from development, or with a spreadsheet that someone saved as CSV. Nothing goes back to a server.

![A local query over a CSV file, and the Local tables sidebar](local-query.webp "A CSV file, queried where it is.")

## Query a result

1. Run a query in any tab.
2. Under the result, choose **Query this result**.

A local tab opens with SQL over that result. The table has the name of its tab, such as `sqlquery_1`. `_` means the latest result or file from another tab, which is quick for one look. It changes when another tab runs, so in a query that you keep, use the table's name.

To start with an empty tab, choose **File > New Local Query**. The **Local tables** sidebar, {key:view.local}, lists every table that you can use.

```sql
SELECT p.CustomerID, p.Total AS production, d.Total AS development
FROM sqlquery_1 p
JOIN sqlquery_2 d ON d.CustomerID = p.CustomerID
WHERE p.Total <> d.Total;
```

The result of a local query is also a table, so a query in another tab can build on it.

## Query a file

Drop a file on the window, or click it in the **Files** sidebar. Cobalt reads:

- CSV, TSV, and other text with a delimiter
- Parquet and Arrow
- JSON with one object per line, as `.jsonl` or `.ndjson`
- Delta tables, as a folder

A file isn't loaded or copied. Cobalt reads it when you run a query, so a file of several gigabytes works.

To put the file in a real table, choose **Import into a connection** on the toolbar. This works for text, Parquet, and Arrow files.

## The SQL

The engine is Apache DataFusion, and its SQL is close to PostgreSQL's. Cobalt also accepts common T-SQL, such as `TOP`, `[brackets]`, `ISNULL`, `LEN`, and `GETDATE()`, and says on the **Messages** tab what it changed.

Comparing text is case-sensitive: `'oslo'` isn't `'Oslo'`. To ignore case, use `ILIKE` or `lower()`.

## Keep a table

A result's table goes away when you close its tab. To keep it, choose **Save as local table** under the result. It is then `scratch.` and its name, in every session, until you delete it. You can also write it in SQL:

```sql
CREATE TABLE scratch.big_orders AS
SELECT * FROM sqlquery_1 WHERE Total > 10000;
```

## Compare two results

Under a result, choose **Diff with another result**. Choose the other result, and the columns that identify a row.

![A comparison of two results, with added, removed, and changed rows in different colors](diff.webp "Changed values have a color. Choose a kind above the grid to see only those rows.")

Use it to check a change to a query, or to compare a table on two servers.

## Explore without SQL

**Explore** builds a pivot table with the mouse. Open it for a result with **Explore this result**, or right-click any table or view in the **Servers** sidebar.

![Explore with a category in Rows, a territory in Columns, and the sum of sales in Values](explore.webp "Drag fields to Rows, Columns, Values, and Filters.")

- Right-click a value to choose sum, count, average, or another calculation, and to sort.
- Drag a field to **Filters** to pick values, a range, or the last days or months.
- **Top** keeps the first rows. For the largest, right-click a value and choose **Sort descending**.
- **Subtotals** adds a total for each group.

For a table on a server, the server does the work. To see the SQL, choose **SQL**. To change it by hand, choose **Open in query tab**.

To save an Explore as a file, choose **Save**. To put it on [a dashboard](dashboards), choose **Pin to dashboard**.
