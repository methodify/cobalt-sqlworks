# Queries that remember their view (Slate 4)

Status: built 2026-12-16 (slices A–D). Where the build differs from this design:

- Directives apply to query tabs on a connection (SQL Server, Azure SQL, Fabric, PostgreSQL,
  SQLite, DuckDB). Local engine tabs don't read them yet.
- The layout line is written back only after a whole-script run; a statement or selection run
  never moves line 1.
- A view change is written back while the text is what the run (or the last write-back) left. Once
  you type, changes stay in the results until the next run.

A result set's view is how you choose to look at it: a chart, a pivot, number formats,
conditional formatting, and how several result sets share the space. Today that view lasts until
the next run. Slate 4 writes it into the SQL as `-- cobalt …` comments, so the view comes back
when the file runs again, on another machine, or for a colleague you send the file to. Other
tools see ordinary comments and ignore them. The syntax decision (comments in the SQL, not a
sidecar file) is settled in D014.

- KQL scripts have them too (2026-12-25, w-3170), written `// cobalt …`. A line belongs to the query
  below it, and can stand above its `let` statements. A query's own `render` draws a chart when no
  line asks for a chart or pivot; see [Kusto connections](kusto.md).

## 1. What it looks like

```sql
-- cobalt layout tabs

-- cobalt chart bar x=Region y=Sales,Profit agg=sum top=10
-- cobalt format Sales=currency0 Profit=currency0+bars Margin=percent1+scale
SELECT Region, SUM(Sales) AS Sales, SUM(Profit) AS Profit, AVG(Margin) AS Margin
FROM sales.Orders GROUP BY Region;

-- cobalt pivot rows=Region cols=Year values=Sales agg=sum
SELECT Region, YEAR(OrderDate) AS Year, Sales FROM sales.Orders;
```

## 2. Grammar

One directive per line: `-- cobalt <verb> <words…>`. A word is `key=value`, a bare flag, or a
positional value. A value with spaces, commas or `=` is double-quoted, with `""` for a quote
inside. Lists are comma-separated. Unknown keys and verbs are ignored and kept, so a newer
Cobalt's directives don't break an older one.

| Verb | Words |
|---|---|
| `chart` | kind (`bar`, `line`, `area`, `scatter`, `pie`, `donut`, `histogram`), `x=`, `y=` list, `agg=` (`none`, `sum`, `count`, `avg`, `min`, `max`, `count_distinct`), `top=`, `bins=`, `series=` (a column: each of its values becomes a series), flags `stacked`, `horizontal` |
| `pivot` | `rows=` list, `cols=` list, `values=` list, `agg=` (default `sum`) |
| `format` | `<column>=<item>+<item>…`. An item is a number format (`number2`, `currency0`, `percent1`, `compact`) or a conditional rule: `bars[:color]`, `scale[:low:high]`, `when:<op>:<value>[:<value2>]:fill=<color>` or `…:text=<color>`. Colors are names (`red`, `green`, `yellow`, `blue`, `orange`, `white`) or `#rrggbb`. |
| `layout` | `stacked` (the default), `tabs`, or `canvas` with `columns=N` (default 2) |

`chart`, `pivot` and `format` take `set=N` for a statement that returns several result sets
(default 1).

## 3. Which result set a directive belongs to

- `chart`, `pivot` and `format` belong to the statement that follows them in the same batch:
  the comment lines directly above a statement, before any other statement.
- `layout` belongs to the whole script, wherever it is. The last one wins.
- Result sets carry the batch they came from. Within a batch, Cobalt predicts which statements
  return rows (`SELECT` without `INTO` or variable assignment, `WITH … SELECT`, `VALUES`,
  `TABLE`, `SHOW`, `DESCRIBE`, `PRAGMA`, `EXEC` / `EXECUTE` / `CALL`, DuckDB's `FROM …`) and
  gives the batch's result sets to those statements in order. A statement with directives
  `set=2` takes the next set too.
- When a batch returns more or fewer sets than predicted (an `EXEC` that returns three, an `IF`
  that skips a `SELECT`), sets are still handed out in order. That is the one case where a
  directive can land on the wrong result. It shows a view the user can change, and the next
  write puts the directive where the user's change says.
- Running only the current statement (Ctrl+Enter) or a selection reads the directives directly
  above it in the editor, even outside the selection.

## 4. Applied on run

When a result set starts, its directives become its view: the chart toggle is on with the spec,
or the pivot is on, the grid has the number formats and conditional rules. Names that aren't
columns of the result are skipped; nothing fails. The layout directive sets the results area's
layout for that run.

## 5. Written when the view changes

When you change a result's chart, pivot, number formats, or conditional formatting, or the
layout, Cobalt rewrites that statement's `-- cobalt` lines (or the `layout` line) to match:

- Only `-- cobalt` lines of the changed verb are replaced, in the comment block directly above
  the statement; other comments stay. A new directive goes right above the statement.
- Turning a chart or pivot off removes its line. Clearing all formats removes the `format` line.
- The write is an ordinary edit: Ctrl+Z undoes it. It waits until the view has been still for
  half a second, so dragging through chart options makes one edit, not twenty.
- A script without lines gets its first one the same way. The first time ever, a message says what the
  comment is. A selected part of a statement, such as a subquery, gets none, and neither does a script
  over 1 MB.
- Nothing is written when the editor text has changed since the run in a way Cobalt can't
  follow (the statement isn't where it was), for a notebook cell, a dashboard tile, or a DAX or
  Spark tab.
- A layout change writes `-- cobalt layout …` on the first line of the script.

## 6. Completion

Inside `-- cobalt`, completion offers the verbs, then each verb's keys, flags and values: chart
kinds, aggregations, number formats, rule kinds, colors, layouts, and the column names of the
statement's last result (else its tables' columns from the catalog).

## 7. Result layouts

- **Stacked:** today's layout. Each result set gets an equal share of the height, and the area
  scrolls.
- **Tabs:** one result set at a time, with a tab per set (`Result 1 · 12 rows`).
- **Canvas:** the result sets in a grid, `columns=N` across, each a tile with its own grid,
  chart or pivot.

A layout control on the results toolbar switches between them; the choice is written back as
`-- cobalt layout`.

## 8. Pivot on a result set

A **Pivot** toggle beside **Chart** shows the result as a matrix: row fields down, column fields
across, value columns aggregated in the cells. It follows the grid's sort and filter, like the
chart. A strip above it picks rows, columns, values and the aggregation.
`cobalt_results::pivot` gains an aggregation (`PivotSpec::agg`), so it can summarize detail rows
as well as arrange Explore's already-summarized ones.

## 9. Settings

| Setting | Default | Turns off |
|---|---|---|
| `editor.view_directives_apply` | on | Directives are left alone on run; results open as plain grids |
| `editor.view_directives_write` | on | View changes are never written into the SQL |
| `editor.view_directives_add` | on | A script without `-- cobalt` lines never gets its first one (2026-12-26, the founder's choice) |
| `editor.kql_render` | on | KQL's `render` shows rows only |

## 10. Slices

- **A.** `cobalt_sql::directives`: parse, write, bind to statements, completion.
- **B.** Apply on run; stacked, tabs and canvas layouts with the toolbar control.
- **C.** Pivot on a result set (aggregating pivot, toggle, strip).
- **D.** Write-back with the debounce, settings, agent verbs, docs.
