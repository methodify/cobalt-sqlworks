title: Views that stay with the query
short: Views in your SQL
tile: chart
summary: Keep charts, pivots, formats, and layouts as comments in the SQL, so that a script opens the way you left it.

---

A chart usually goes away when you close the tab. Cobalt can keep it in the script, as a comment that starts with `-- cobalt`:

```sql
-- cobalt chart bar x=Region y=Sales agg=sum top=10
SELECT Region, Sales FROM sales.Orders;
```

Run the script, and the result opens as that chart. Send the file to a colleague, and they see the same. Other programs see a comment and ignore it.

![A script with four comment lines, and its four results as charts and a formatted grid](view-directives.webp "One script makes a small report: two charts, a histogram, and a grid with data bars.")

## Let Cobalt write them

Run a query, and turn on a chart or a pivot, or change a format. Cobalt adds the comment above the statement, and keeps it up to date as you change the view. If you close the chart, its line goes away. To take a change out of the script, press **Ctrl+Z**.

To have Cobalt change only scripts that already have such a line, turn off **Settings > Editor > Also in a script that has no -- cobalt lines yet**. You can then start a script by typing `-- cobalt chart bar` above a statement and running it.

If you changed the text since the last run, Cobalt waits for the next run before it writes.

## Write them yourself

A line belongs to the statement under it. Type `-- cobalt`, and Cobalt suggests the words and your columns.

| Line | What it sets |
|---|---|
| `chart` | A kind: `bar`, `line`, `area`, `scatter`, `pie`, `donut`, or `histogram`. Then `x=`, `y=`, `agg=`, `top=`, `bins=`, `series=`, `stacked`, and `horizontal`. |
| `pivot` | `rows=`, `cols=`, `values=`, and `agg=` |
| `format` | A format for each column, such as `Sales=currency0` |
| `layout` | `stacked`, `tabs`, or `canvas columns=2`, for the whole script. Cobalt writes this one only after a run of the whole script. |

`agg=` is one of `none`, `sum`, `count`, `avg`, `min`, `max`, or `count_distinct`.

Separate several columns with commas: `y=Sales,Profit`. Put a name with spaces in double quotes: `x="Order year"`.

### Formats

| Write | To get |
|---|---|
| `Price=number2` | Two decimals |
| `Sales=currency0` | Currency without decimals |
| `Margin=percent1` | A percentage with one decimal |
| `Visits=compact` | A short number, such as 1.2M |
| `Sales=currency0+bars` | A format with data bars |
| `Margin=scale:white:green` | A color scale |
| `Stock=when:<:10:fill=red` | A color for values that match a condition |

### Examples

```sql
-- cobalt layout canvas columns=2

-- cobalt chart line x=month y=sales
SELECT month, SUM(sales) AS sales FROM dbo.Monthly GROUP BY month ORDER BY month;

-- cobalt pivot rows=Region cols=Year values=Sales agg=sum
SELECT Region, YEAR(OrderDate) AS Year, Sales FROM sales.Orders;

-- cobalt format Sales=currency0+bars Margin=percent1
SELECT Region, SUM(Sales) AS Sales, AVG(Margin) AS Margin
FROM sales.Orders GROUP BY Region;
```

If a statement returns several results, such as a procedure, add `set=2` to a line for the second one.

In [KQL](eventhouse), the lines start with `// cobalt`.

## Turn them off

**Settings > Editor** has three switches: **Apply -- cobalt view directives when a script runs**, **Write view changes back into the script**, and **Also in a script that has no -- cobalt lines yet**.

Cobalt reads these lines in query tabs on a connection. It doesn't read them in local query, notebook, DAX, and Spark tabs.
