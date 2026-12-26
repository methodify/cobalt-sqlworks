title: Charts, pivots, and maps
tile: chart
summary: Turn a result into a chart, a pivot table, a map, or a graph, without another tool.

---

The tools under a result change how you see it. Each follows the grid's sort and filter. To go back to the rows, choose the tool again. On a database connection, Cobalt [keeps a chart or pivot in the script](view-directives) as a comment, so it comes back at the next run.

## Charts

Choose **Chart**, and pick a kind: bar, histogram, line, area, scatter, pie, or donut.

![Four charts and grids from one script, side by side](view-directives.webp "A line chart, a donut, a histogram, and a grid with data bars, all from one script.")

| Option | What it does |
|---|---|
| **X** | The column along the bottom, or the row number |
| **Y** | One or more numeric columns, or a count of rows |
| Sum, count, average, and others | What to do when several rows have the same X |
| **Series** | Gives each value of a column its own line or bars |
| **Top** | Keeps the largest categories. With a sum or count, the rest become "other". |
| **Stacked**, **Horizontal** | How bars are drawn. Areas can be stacked too. |

- Rest the pointer on a point for its values.
- To zoom, hold **Ctrl** and turn the mouse wheel, or drag a box with the right mouse button. Drag to move. Double-click to see everything again.
- Click a bar or point, and go back to the grid: its rows are selected. If they aren't next to each other, only the first is.

To take a chart with you, choose **Copy image**, **Save PNG**, or **Save SVG**. An SVG stays sharp at any size.

A **histogram** shows how the values of one column are spread. Choose the column under **Bin**, and leave **Y** empty. The chart counts all the rows you have, so you don't need a `GROUP BY` first.

## Pivots

Choose **Pivot**, then pick columns for **Rows**, **Columns**, and **Values**, and how to add them up.

![A pivot with categories down and years across](pivot.webp "The pivot adds up the rows you have.")

To build a pivot over a whole table without writing SQL, use [Explore](local-queries#explore-without-sql).

## Maps

Choose **Map** for a result with places in it. Cobalt recognizes:

- A latitude and a longitude column, such as `lat` and `lon`
- Shapes as WKT text
- SQL Server's `geography` and `geometry` types

![Stores on a map of Europe](map.webp "Turn the mouse wheel to zoom, and click a place for its row.")

A map draws up to 10,000 rows. The outlines are part of Cobalt, so your places don't go to a map service.

## Graphs

Choose **Graph** for a result that connects things, such as employees and managers, or tables and foreign keys. It needs a "from" and a "to" column. Cobalt picks them by name, and you can choose others.

![Foreign keys between tables, drawn as a graph](graph.webp "Click a node to see what it touches.")

A graph draws up to 300 nodes and 2,000 edges, and says how many rows it left out.

## Keep a view

A comment in the query can hold a chart, pivot, or format, so that it comes back at the next run. See [Views that stay with the query](view-directives).

To watch a number or chart that refreshes, pin it to [a dashboard](dashboards).
