# IntelliSense that knows the data (Slate 3)

Status: slices A and B built; C and D in progress.

Completion has always known names: schemas, tables, columns, functions, and variables. Slate 3
teaches it what is *in* the database: how tables join, what values a column holds, and which
parameters a script expects. Each part can be turned off in **Settings › Editor**, because each
part depends on something outside the editor (the catalog, a query against your data, or a guess
about your script). When one of them misbehaves, you can turn it off without losing the rest of
IntelliSense.

## A. Joins from foreign keys

The catalog now carries every foreign key in the database (`DatabaseCatalog::foreign_keys`). Each
engine loads them with one query when it loads the catalog: `sys.foreign_keys` on SQL Server,
`pg_constraint` on PostgreSQL, and the per-table key lists on SQLite and DuckDB. A failure leaves
the list empty and changes nothing else.

- **After `JOIN `**, completion offers each table that a foreign key links to a table already in
  the statement, in both directions, as a whole join:
  `Customers c ON c.CustomerId = o.CustomerId`. Joins rank above plain tables. The label starts
  with the table name, so typing filters them. A composite key gives `… AND …`.
- **After `ON `**, completion offers the condition alone, for the table that the JOIN just added.
- The suggestions open on their own after the space. Plain table names still need a letter or
  Ctrl+Space, as before.

**Aliases.** **Aliases in suggested joins** picks the style:

| Style | `OrderLines` | Notes |
|---|---|---|
| Initials (default) | `ol` | Word starts in CamelCase, `snake_case`, and spaced names. |
| First letter | `o` | |
| None | — | Columns are qualified by the table name. |

An alias already used in the statement, or one that is a keyword (`on`, `as`, `in`), gets a number
(`c2`). **Alias tables picked after FROM / JOIN too** (off by default) applies the same style when
you pick a plain table.

**Cached catalogs.** A catalog cached before this change has no foreign keys. Catalogs now carry
a format number (`CATALOG_FORMAT`), and the app reloads a cached catalog of an older format
instead of treating it as fresh.

## B. A column's values

After `col =` (or any comparison), `col LIKE`, `col IN (`, a comma inside that list, or inside an
open quote, completion offers the column's values as literals. Numbers are bare. Text is quoted,
with `N'…'` for Unicode columns in T-SQL. Inside a quote, what you typed filters the values, and
the pick replaces the whole literal.

**Cost.** Values come from a sample, not the whole table:
`SELECT DISTINCT TOP (100) … FROM (SELECT TOP (10000) col FROM t)`, or the engine's `LIMIT`
equivalent. They load once per column per tab over the profile's metadata connection, never the
tab's own session, so they don't block a running query. A failed load caches an empty list, so
the column isn't asked for again. Values are cleared when the tab's catalog reloads. Columns of
binary, XML, spatial, `hierarchyid`, vector, and `sql_variant` types get no values.

**Flow.** `complete()` returns `value_column` when the cursor wants values that aren't loaded.
The editor records the request (`EditorState::values_request`) and where it was
(`values_wait`). The app sends `MetadataRequest::SampleValues` with
`MetaPurpose::CompletionValues`. When the answer arrives and the cursor hasn't moved, the list
reopens with the values.

**Trade-off.** The values are a sample: on a large table, a value that appears only after the
first 10,000 rows isn't offered. That is the price of never scanning a big table because someone
typed `=`. The tooltip on the setting says so.

## C. Parameter strip

To do. Unbound `@name` (undeclared in its batch, T-SQL), `:name`, and `?` placeholders get a strip
above the results with one input each. On run, T-SQL gets a `DECLARE` per batch, with the type
inferred from the value. Other dialects get the literal substituted in. An empty input means
`NULL`. Setting: **Ask for parameter values before running**.

## D. Report a wrong suggestion

To do. A link at the foot of the completion list, **Wrong suggestions? Save a test case**, writes
the text, cursor, dialect, and offered items as JSON to the app's data folder and shows the path.

## Settings

| Setting | Default | Turns off |
|---|---|---|
| `editor.completion_joins` | on | Joins after JOIN and conditions after ON |
| `editor.completion_values` | on | Values, and the sample queries behind them |
| `editor.alias_style` | `initials` | (style only) |
| `editor.alias_on_table_insert` | off | (adds aliases to plain table picks) |
