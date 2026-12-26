title: Work with results
short: The results grid
tile: grid
summary: Sort, filter, search, format, and copy results, look inside long values, and learn what is in a column.

---

Everything on this page works on the rows you have, without running the query again.

## Sort and filter

- Click a column's name to sort by it. Click again to reverse the order, and a third time to go back.
- Choose the funnel next to a name to pick values or set a condition.
- Right-click a cell, and choose **Filter to this value** or **Exclude this value**.

![The filter of a column, with its values and their counts](filter.webp "Pick values, or set a condition such as greater than or contains.")

For conditions on several columns with **AND** and **OR**, right-click the grid and choose **Filter builder**. Then choose:

- **Apply** to filter the rows you have.
- **Apply to Query** to write the conditions into the query's `WHERE` clause and run it again. This works for SQL on a connection.

> **Tip:** If you stopped at the row limit, filters look only at the rows that arrived. To search all of them, use **Apply to Query**.

## Find text

Click the grid, and press **Ctrl+F**. You can match case, whole words, or a regular expression. The search looks at every row, also the ones you haven't scrolled to.

![The find bar above a result, with its matches highlighted](find.webp "Press Enter for the next match, and Shift+Enter for the previous one.")

## See a whole value

Double-click a cell to open the cell viewer. It shows text, formatted JSON and XML, and binary values as hexadecimal. **Record** shows every column of the row, one per line, which helps with wide tables.

![The cell viewer with formatted JSON](cell-viewer.webp "Choose Pop out, and the viewer follows the cell that you select.")

**Edit row** in the grid's menu shows the row as a form. From there you can open the row that a foreign key points at, and the rows of other tables that point at this one.

## Copy

Select cells and press **Ctrl+C**. To include the column names, press {key:results.copy_with_headers}. The grid's menu has more forms.

![The grid's menu, with its Copy, format, and export commands](grid-menu.webp "Copy as INSERT statements writes rows for another database. Copy as IN list writes values for a WHERE clause.")

When you select two or more cells, the status bar shows their count, sum, average, minimum, and maximum. For totals under the columns, choose **Totals row** in the menu.

## Format numbers and colors

Formats change how a value looks. Sorting, filters, and exports use the value itself.

- **Number format** shows a column as currency, a percentage, a rounded number, or a short one such as `1.2M`.
- **Conditional formatting** adds color scales, data bars, or rules, such as red for values under zero.

![A result with currency values, data bars, and colored cells](formats.webp "Bars and colors follow the rows you can see, so a filter changes them.")

To keep formats with the query, see [Views that stay with the query](view-directives).

## Learn what is in the columns

Right-click the grid and choose **Profile columns**. For each column you see the nulls, distinct values, and most frequent values. For numbers, you also see the smallest and largest value, the average, and the distribution.

![A profile of the columns of a result](profile.webp "A profile answers the first questions about data that you don't know yet.")

For one column, choose **Top values of …** in the menu. Click a value to keep only its rows.

## Arrange several results

When a script returns several results, choose how they share the space: **Stacked**, **Tabs**, or **Canvas** with two or three across.

To give a result all the space, choose **Maximize**. To put the results in a window of their own, for example on a second monitor, choose **Pop out**. The window follows the next run.

## Do more with a result

- [Draw it](charts) as a chart, pivot, map, or graph.
- [Query it with SQL](local-queries), and join it to another result.
- [Compare it with another result](local-queries#compare-two-results).
- [Save it](export) to a file, a table, or a lakehouse.
- [Change it](edit-data), if it comes from one table.
