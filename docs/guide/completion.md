title: Suggestions as you type
short: IntelliSense
tile: query
summary: Complete names, whole joins, values, and parameters, and tell Cobalt when a suggestion is wrong.

---

Cobalt suggests names while you type, from the database that the tab uses. To accept the highlighted suggestion, press **Tab** or **Enter**. To close the list, press **Escape**. To open it yourself, press {key:editor.complete}.

## Names

After `FROM` and `JOIN` you get tables and views. After a table's name or alias and a dot, you get its columns. Cobalt also suggests keywords, functions, schemas, procedures, and [snippets](editor#snippets).

If a name needs brackets or quotes, Cobalt adds them in the way of the tab's database.

## Joins

After `JOIN`, Cobalt offers whole joins to the tables that a foreign key links to the ones in your query, in both directions. After `ON`, it offers the condition.

![After JOIN, the list has whole joins with their ON condition](complete-join.webp "One key writes the table, its alias, and the condition.")

Choose how aliases look, or turn them off, with **Aliases in suggested joins** in **Settings > Editor**.

## Values

After `column =`, `column IN (`, or inside a quote, Cobalt offers values that the column has.

![After an equals sign, the list has values from the column](complete-column.webp "Values come from your data.")

If the column has a foreign key, such as `customer_id`, you see the customer's name beside each ID. Type a name to find its ID.

Cobalt reads up to 100 different values from the table's first 10,000 rows, once for each column. It never reads a whole large table.

## Parameters

A script from an application often has parameters without values. A strip above the editor then asks for them.

![The parameter strip above a query that uses two undeclared variables](parameters.webp "Enter the values, and run. An empty value means NULL.")

- On SQL Server, it asks for each `@name` that the script doesn't declare. Cobalt adds a `DECLARE` when it runs the script. Your text doesn't change.
- On PostgreSQL, SQLite, and DuckDB, it asks for `:name` and `?`.

## When a name is missing

Cobalt reads a database's names once and keeps them. If someone else adds a table, press {key:connection.refresh_intellisense} to read them again. After your own `CREATE`, `ALTER`, or `DROP`, Cobalt does this for you.

## When a suggestion is wrong

Choose **Edit > Wrong Suggestions? Save a Test Case**. Cobalt saves the last list, your query, and the cursor's position in a file, and shows where it is. Attach the file to [an issue](https://github.com/methodify/cobalt-sqlworks/issues). It has your query text, so look at it first. Cobalt sends nothing.

## Turn parts off

**Settings > Editor** has a switch for suggestions while typing, joins, values, names beside foreign keys, and the parameter strip.
