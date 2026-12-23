# IntelliSense that knows the data (Slate 3)

Status: built (slices A–D), 2026-12-16.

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

**Names for foreign keys (w-1e90, built 2026-12-23).** When the column has a single-column foreign
key, each value shows the name of the row it refers to: `2  Bob`. Typing a name, or a word in it,
finds its id; columns that match what you typed come first, because `= na` may be the start of a
column.

- **Which column is the name** (`name_column`): a text column called `name`, then the table's own
  name plus `name` (`customer_name`), a full or display name, a title, label, or caption, any other
  `…name`, a description, and a code. If none fits, the values stay plain. Cobalt doesn't guess with
  another text column.
- **Cost.** The same query as the values, plus one lookup by key per value, so at most 100 rows of the
  other table. DuckDB has no index to look up in and may read the table.
- **Failure.** If the names can't be read (no permission on the other table), the values load alone.
- **Limits.** Composite keys, views, and columns with no declared foreign key have no names.

## C. Parameter strip

When the script uses parameters it doesn't define, a strip under the toolbar shows one input for
each (`cobalt_sql::params`):

- **T-SQL:** `@names` that nothing in their batch declares. A batch that creates a procedure,
  function, or trigger has none, since its `@names` are its own parameters. Named arguments
  (`EXEC p @arg = …`) aren't parameters, but a variable passed as their value is.
- **Other engines:** `:name` and `?` (numbered `?1`, `?2` in the strip). Casts (`::int`) and
  text inside strings or comments are left alone.

On run, T-SQL gets one `DECLARE` per batch that uses parameters, on the batch's first line, so
error line numbers stay right. Each type comes from its value: `int` / `bigint`, `decimal(p, s)`,
`date` / `datetime2`, else `nvarchar(n)`. Other engines get the literal in place of the
placeholder. An empty input is `NULL` (`sql_variant` in T-SQL). Values stay with the tab. The run
that Edit Data generates is left as it is. Setting: **Ask for parameter values before running**
(`editor.parameter_strip`).

## D. Report a wrong suggestion

*In the GPUI app this is a command, **Edit > Wrong Suggestions? Save a Test Case**, because
gpui-component's list has no footer. It saves the last list offered, which has closed by then.*

At the foot of the completion list, **Wrong suggestions? Save a test case** writes the text, the
cursor, the dialect, the database, and the offered items as JSON to
`<data dir>/completion-reports/`, and a toast shows the path. Nothing is sent anywhere. The file
has an `expected` field to fill in, and it maps one-to-one onto a `completion.rs` unit test.

## Settings

| Setting | Default | Turns off |
|---|---|---|
| `editor.completion_joins` | on | Joins after JOIN and conditions after ON |
| `editor.completion_values` | on | Values, and the sample queries behind them |
| `editor.completion_fk_names` | on | The names beside foreign-key values, and reading the other table |
| `editor.alias_style` | `initials` | (style only) |
| `editor.alias_on_table_insert` | off | (adds aliases to plain table picks) |
| `editor.parameter_strip` | on | The strip, and the binding at run time |
