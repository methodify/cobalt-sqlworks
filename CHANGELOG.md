# Changelog

## 0.20.1 — 2026-12-28

This release fixes tabs that went back to the wrong database after a restart, and keeps your charts with
your queries.

### Tabs and the editor

- **Fixed: your tabs go back to their databases after a restart.** Each one connected to the connection's
  default database, so a script could run against the wrong one. Local query tabs also stay local.
- **Fixed: a new notebook goes to the database you're on.** It used the connection's default database
  before.
- **Fixed on Linux: Ctrl+Alt+Up and Ctrl+Alt+Down add a cursor in the editor.** They moved the tab to
  another group before.
- **Fixed: Ctrl+Z takes out a comment that Cobalt wrote.** It did nothing before, and your earlier undo
  steps were gone.

### Charts and results

- **Your charts stay with your queries.** When you chart or pivot a result, or change its formats, Cobalt
  adds a `-- cobalt` comment above the statement, so the view comes back when you run the script again.
  Before, it did so only in a script that already had such a line. **Ctrl+Z** takes the comment out, and
  closing the chart removes it. To turn this off, clear **Settings > Editor > Also in a script that has
  no -- cobalt lines yet**.
- **Open in Excel deletes its old workbooks** from the temporary folder after a day.

### Local queries and imports

- **Fixed: `_` in a local query works again on the next run.** It means the latest result from another
  tab. Before, the second run said that the table didn't exist.
- **Fixed: a file's local table disappeared when you renamed it.**
- **The memory budget applies to local queries at once.** You no longer need to restart Cobalt.
- **A failed import cleans up after itself.** If the import made a new table, the table goes with it.

### Connections and Spark

- **The connection form shows only what the engine uses.** PostgreSQL no longer lists SQL Server's
  options, and a warehouse's tables no longer offer **Edit Data**, which can't work there.
- **On Linux without a keychain, the connection form says where a remembered password goes:** in a file
  that only your account can read, and that isn't encrypted.
- **Spark's Python stays in the runtime folder.** Installing it no longer adds launchers to your `PATH`
  or entries to the Windows registry.

## 0.20.0 — 2026-12-26

This release exports and imports bacpacs, connects to Azure Data Explorer, Fabric Eventhouses, and
DuckDB servers, and lets a coding agent query the connections you allow. It finds the queries that cost
the most, puts results and plans in windows of their own, and has a new
[user guide](https://cobaltsql.org/docs/).

### Coding agents

- **Let a coding agent query through Cobalt.** An agent such as Claude Code can look at the tables of
  the connections you allow, run queries that only read, and get a plan with Cobalt's findings. It
  never sees a password, and can't open a sign-in prompt. This is off until you turn it on in
  **Settings > Agents**, which also shows the command that connects an agent. Then allow each
  connection: edit it, and turn on **Let coding agents query this connection**. What a query returns
  goes to the agent, and from there to the company that runs its model.
  - **An agent proposes changes, and you decide.** Its script opens in a new tab with its reason, and
    runs only if you choose **Run**. The agent learns the rows affected or the error.
  - **See and stop it.** While an agent is connected, the status bar shows **Agent connected**. Click
    it for what the agent did, and for **Stop**. Its queries are in your history, under its name.

### Bacpac and dacpac files

- **Export and import bacpacs.** Right-click a database on SQL Server, Azure SQL, or SQL database in
  Fabric, and choose **Export bacpac** for one file with its schema and its rows. To make a database
  from such a file, right-click the server and choose **Import bacpac**. Microsoft's
  SqlPackage imports Cobalt's files, and Cobalt imports SqlPackage's. You can hide the dialog and go on
  working: the status bar shows how far it is. Cobalt says what a file leaves out, and what the server
  refused. To hide the menu items, turn off **Settings > Advanced > Features > Bacpac export and import**.
- **Large bacpac files open with far fewer reads.** Cobalt read a file with 40,000 parts in 160,000
  small pieces, which could take minutes on a network drive or a scanned one. It now takes about 30.
  While a file opens, the tab shows the step and the time so far, and **Stop connecting** gives up
  the wait for any connection.
- **Fixed: dacpacs from a database whose default filegroup is not `PRIMARY`.** Cobalt read their
  tables and indexes as being on `PRIMARY`, so a publish could plan moves that weren't needed. A
  package that Cobalt extracts now also says when an index is on `PRIMARY` and its table is not.
  Publishing to such a database puts on `PRIMARY` what the package has there.

### Connections

- **Connect to Azure Data Explorer and Fabric Eventhouse, and write KQL.** Choose **Kusto** as the
  engine of a new connection and enter the cluster's address. For an Eventhouse, that is its **Query
  URI**. You browse tables, materialized views, external tables, and functions, and the editor colours
  KQL and offers tables, operators, and columns as you type. **Ctrl+Enter** runs the query at the
  caret (a blank line ends a query), and rows show as they arrive. You sign in with Microsoft Entra.
  - A query that ends in `render` shows as its chart, and `// cobalt` lines keep a chart, pivot, or
    format with the query. To see rows only, turn off **Draw the chart that KQL's render asks for** in
    Settings.
  - The Fabric panel lists Eventhouses and KQL databases, and opens them on the panel's sign-in.
  - **Import data from file** loads a small file into a new or an existing table.

  To hide the engine, turn off **Settings > Advanced > Features > Kusto connections**.
- **Connect to a DuckDB server.** Choose **DuckDB server (Quack)** as the engine of a new connection, and
  enter the server and its token. You browse and query a DuckDB that runs `quack_serve` as you do a
  DuckDB file. The tab keeps one session, so transactions and temporary tables work, and **Cancel**
  stops the query on the server too. If the server made its own certificate, enter its fingerprint
  under **Advanced**. The server needs DuckDB 2.0 or later. The first connection downloads DuckDB and
  two of its extensions. Edit Data and file import don't work on a server yet. To hide the engine, turn
  off **Settings > Advanced > Features > DuckDB server connections**.
- **DuckDB 2.0.1 replaces 1.5.6.** Cobalt downloads it the next time you open a DuckDB file (20 to
  40 MB), checks the download, and removes the older version. Your files keep their format, and
  DuckDB 1.5 still opens the ones that Cobalt creates. DuckDB 2.0 changes some SQL: write
  `lambda x: x + 1` instead of `x -> x + 1`, `//` and `%` by zero are errors instead of `NULL`, and an
  error inside a transaction means that you have to roll it back.
- **Fixed: on Azure SQL, databases other than the one you connected to.** If a connection opened on one
  database, such as `master`, then completion, the lists in the tree, and Query Store's **Open plan**
  failed for the others, because Azure SQL doesn't reach from one database to another. Cobalt now
  opens a session on the database that you use. The same goes for SQL database in Fabric.
- **Fixed: LocalDB connects.** In 0.19.4, connecting to LocalDB failed with "No process is on the
  other end of the pipe". LocalDB doesn't support encryption, and Cobalt now connects without it.
  The connection stays on your computer.
- **Fixed: the read-only guard's question was cut off.** The dialog now shows the whole sentence.
- **Fixed: a failed import on PostgreSQL or DuckDB no longer blocks the tab.** The import's transaction
  stayed open, so the tab's next queries failed.
- **Fixed: an import no longer drops values that don't fit.** On SQL Server and DuckDB, and in an import
  to a file or lakehouse, a value such as `ten` in an `int` column became NULL with no message. The import
  now stops, names the column and the value, and leaves no rows. **Save as table** does the same.

### Query Store and Fabric

- **Find the queries that cost the most, and the ones that got slower.** In a database's menu, choose
  **Query Store**, then **Top queries** or **Regressed queries**. Each opens as a query you can edit.
  Right-click a row for **Open plan**, or **Compare plans** to see the plan from before beside the one
  in use now. This works on SQL Server 2016 and later, Azure SQL, and SQL databases in Fabric. It only
  reads. To hide it, turn off **Settings > Advanced > Features > Query Store insights**.
- **See what a Fabric capacity used.** Right-click a workspace in the Fabric panel and choose
  **Capacity usage**. You get the CU seconds of each of the last 14 days, how much of that was this
  workspace, how full the capacity was, and the 50 items that used the most. The figures come from
  the Fabric Capacity Metrics app, so you need access to it. If there is nothing to show, the tab
  says why. Microsoft doesn't support reading the app's data, so an update to the app can break this.

### Results, charts, and dashboards

- **Put the results, a plan, the cell viewer, or a dashboard in its own window.** Choose **Pop out** in
  the tools under the results, in the toolbar of a plan or a dashboard, or in the cell viewer, and move
  the window to another monitor while you edit the query. A dashboard goes on refreshing there. The
  results keep their chart, pivot, graph, filters, and find bar. A new run shows in the same window, and
  the cell viewer follows the cell you select. Close the window, and the view is back where it was.
  Cobalt remembers each window's place. To hide the buttons, turn off **Settings > Advanced > Features > Pop-out windows**.
- **Split a chart by a column.** Choose a column under **Series**, and each of its values gets its own
  line or bars.
- **Fixed: F5 on a dashboard refreshes its tiles.** It asked for a connection instead. The shortcuts also
  work on a dashboard or Explore tab before you click in it.
- **Fixed: assigning a variable no longer counts as a row affected.** On SQL Server, `SET @i += 1` and
  `SELECT @i = 5` added "(1 row affected)" to **Messages** and to the total in the status bar.
- **Fixed: filters on a column with a number format.** On a column shown as currency, for example, the
  funnel, **Filter to this value**, and **Top values** matched no rows. They now list and compare the
  values themselves.
- **Edit Data says no on a Fabric warehouse.** A warehouse doesn't enforce its keys, so one change could
  have reached more than one row.

### Help

- **A user guide, with pictures.** [cobaltsql.org/docs](https://cobaltsql.org/docs/) explains what Cobalt
  does and how to use it, from your first query to query plans, Fabric, and Spark. You can search it.
  Choose **Help > Documentation** to open it. The website has a new look too.
- **Collect diagnostics that you can share.** When something is slow or fails, choose **Help >
  Collect Diagnostics**, then **Start**, and do the slow thing. The report says which step took the
  time. It has counts, sizes, times, and error numbers, and no names, paths, queries, values, or
  accounts. Cobalt doesn't send it anywhere: you save or copy it.
- **Open a GitHub issue from Send Feedback.** **Open GitHub issue** copies your marked-up picture and
  opens a new issue in your browser with your note filled in. Paste the picture, then submit. Nothing
  is public until you do. You need a GitHub account.
- **Fixed: labels that were wrong or cut off.** **New Notebook** showed **Ctrl+Shift+N**, which opens a new
  connection; it has no shortcut unless you give it one. **Cancel** showed **Alt+Break** and is **Alt+C**.
  In the command palette, plan commands no longer say "Plan" twice. In the import dialog, **Append to
  existing table** is no longer cut off.
- **Fixed: opening files from the command line.** `cobalt report.sql -S sales-dev` opens the file on that
  connection; it opened in a tab without one. A file without its full path now opens when Cobalt is
  already running.

## 0.19.4 — 2026-12-23

This release lets you query a bacpac without importing it, publish a dacpac, and reach databases
through SSH tunnels, named pipes, and LocalDB. Results draw as maps and graphs, and **Tab** accepts a
completion. It also brings back what the move to a new user interface in 0.19.0 had left out, mainly
in the plan viewer, the **Messages** tab, and notebooks.

### Bacpac and dacpac files

- **Query a bacpac without importing it.** Open or drop a `.bacpac`, and it becomes a read-only
  connection in the **Servers** tree. Queries read the rows from the file, and tables join as they
  would in a database. The SQL is the local engine's, which accepts common T-SQL such as `TOP`,
  `[brackets]`, and `WITH (NOLOCK)`. Two differences matter: comparing text is case-sensitive, and
  views and procedures can be read but not run. To test a file, right-click it and choose **Check
  file**: Cobalt reads every row and writes a report with sizes, speeds, and problems, and no names
  or data, so you can share it. To use a table beside your other local tables, choose **Query
  locally**. To turn this off, clear **Bacpac files** in **Settings > Advanced > Features**.
- **Extract and publish dacpacs.** In the **Servers** tree, right-click a database on SQL Server 2016
  or later, Azure SQL, or SQL database in Fabric. **Extract dacpac** writes the database's schema to a
  file, and tells you what the file leaves out. **Publish dacpac** compares a file with the database
  and lists every step, with its SQL and a label: safe, can fail, drops, or loses data. Cobalt drops
  nothing unless you turn on **Drop what only the database has**. Nothing changes until you choose
  **Publish**. **Open script** gives you the script to read or run yourself. If a step fails, Cobalt
  undoes the whole publish, except where the preview says it can't. Microsoft's SqlPackage opens the
  files Cobalt writes, and Cobalt opens SqlPackage's. To hide the commands, clear **Dacpacs** in
  **Settings > Advanced > Features**.

### Connections and sign-in

- **SSH tunnels for SQL Server and PostgreSQL.** To reach a database behind an SSH server, select
  **Connect through an SSH server** in the connection dialog. You can sign in with the SSH agent, a
  key file, or a password. The password or passphrase is kept in the OS keychain.
  - The first time, Cobalt shows the server's key and asks whether you trust it, unless your
    `known_hosts` file already lists it. If the key changes later, Cobalt refuses to connect.
  - If the tunnel drops, the error says so and gives the reason.
  - For a named instance, enter its port.
  - To hide the option, clear **SSH tunnels** in **Settings > Advanced > Features**.
- **LocalDB and named pipes (Windows).** To connect to SQL Server Express LocalDB, enter
  `(localdb)\MSSQLLocalDB`, or another instance's name, as the server and choose **Windows
  Authentication**. Cobalt starts the instance if it isn't running. This has been tested with named
  pipes, but not with a LocalDB installation yet. For any other SQL Server that listens on a named pipe, enter `np:` and the server, such as `np:.\SQLEXPRESS`, or the pipe's full
  path.
- **Browse Azure for a SQL database.** In the connection dialog, choose **Browse Azure…** to see
  your subscriptions, their Azure SQL servers, and the databases on each. Pick a database to fill in
  the connection. The command is also in the **Query** menu and the command palette.
- **Add a firewall rule when Azure SQL refuses your address.** Cobalt offers to add a rule for your
  address only. It adds nothing until you choose **Add firewall rule**. To turn off both, clear
  **Azure SQL browsing and firewall rules** in **Settings > Advanced > Features**.
- **Entra sign-ins belong to accounts.** Connections with different accounts or tenants stay signed in
  side by side, and connections that name the same account and tenant share one sign-in. You don't need to sign in
  again after you update.
  - Signing in or out of the Fabric panel no longer changes the sign-in of one of your connections.
  - When you change a connection's account, Cobalt signs in to the new one. It used to go on with the
    old one.
- **The read-only guard catches more writes.** On a connection with the read-only guard, Cobalt now
  asks before `SELECT … INTO`, a keyword followed by a line break or tab, a procedure called without
  `EXEC`, and commands such as `BACKUP`, `RESTORE`, `DBCC`, and `COPY`. For PostgreSQL, SQLite, and
  DuckDB, it asks before any statement it doesn't recognize as a read. It no longer asks about words
  in strings and comments, or about your session's own temporary tables. A dashboard tile that would
  write shows an error instead of running. The guard can't see what a function does on the server,
  so keep using permissions to protect data.
- **Test connection tests the engine you picked.** For a new PostgreSQL, SQLite, or DuckDB connection,
  it used to test for SQL Server, and failed.
- **Importing connections keeps their engine.** Importing a connection library turned SQLite,
  DuckDB, and PostgreSQL connections into SQL Server ones, which then failed to connect. If you
  imported some before, import the file again to correct them.
- **Cancelling the password prompt** no longer leaves the tab on "connecting", where its next run
  waited forever.
- **Long connection forms fit the window.** The form scrolls, and its buttons stay in view.

### Query editor

- **Tab accepts a completion.** When the completion list is open, **Tab** inserts the highlighted
  suggestion, as **Enter** does. With no list open, **Tab** indents as before. To indent while the
  list is open, press **Escape** first.
- **Ids come with names.** After `customer_id =`, IntelliSense shows the name of the customer beside
  each id. Type a name to find its id. This works for a column with a foreign key to a table that has
  a name-like column, on SQL Server, PostgreSQL, SQLite, and DuckDB. To turn it off, clear **Show
  names beside foreign-key values** in the editor settings.
- **Continue after an error.** To run the batches after one that failed, as SSMS does, turn on
  **Continue after an error** in a tab's execution options.
- **Select a column with the keyboard.** In query editors and notebook cells, press
  **Ctrl+Shift+Alt** and an arrow key to select a box of text, one selection per line. What you type
  goes to every line. Lines too short to reach the box are skipped.
- **Tab walks a snippet's placeholders again.** After you insert a snippet such as `upd`, **Tab**
  selects the next placeholder and **Shift+Tab** the previous one. When the completion list is
  open, **Tab** accepts the suggestion first. The snippet ends at its last stop, when you press
  **Escape**, or when you move the cursor out of the placeholders. **Tab** then indents as usual.
- **The current statement is highlighted again.** The statement at the cursor, which **Ctrl+Enter**
  runs, has a light band behind it. To turn the band off, clear **Highlight the current statement**
  in the editor settings.
- **Batch times are back in the gutter.** After a run, each batch's first line shows how long the
  batch took, in red if it failed. The times go away when you edit the query.
- **Typing a bracket or quote wraps the selection again.** Select text and type `(`, `[`, `{`, `'`,
  `"`, or a backtick to put it in a pair, in query editors and notebook cells. The text stays
  selected, so you can wrap it again. To turn this off, clear **Wrap the selection when typing a
  bracket or quote** in the editor settings.
- **Drop a name where you point.** A name you drag from a sidebar into a query or a notebook cell
  goes in at the pointer. It used to go in at the cursor.
- **Alt+click removes a cursor again.** With several cursors, **Alt**+click one, or a selection, to
  take it away.
- **The status bar counts selections.** With several cursors it shows, for example, "3 selections
  (42 characters selected)", and with one selection how many characters it has.
- **The editor font size setting works again.** It applies at once to open query editors and
  notebook cells. The GPUI version had drawn both at 13 whatever you chose, so at the default of 14
  the text is now slightly larger.
- **Report wrong suggestions again.** When the completion list offers the wrong things, choose
  **Edit > Wrong Suggestions? Save a Test Case** (also in the command palette). Cobalt saves the
  last list, with your query text and the cursor position, as a JSON file in its data folder.
  Nothing is sent anywhere. The GPUI version had lost this.
- **Ctrl+Enter stops at `GO`.** The statement at the cursor used to take in the `GO` line after it,
  so **Ctrl+Enter** above a `GO 5` ran the statement five times. It now runs once.
- **The completion list closes when a dialog opens.** It used to stay open on top of the dialog.
- **The Up arrow from a selection** goes to the line above the start of the selection, in the same
  column. It landed two columns to the left, or skipped a line when the selection began near the
  start of its line.

### Results, charts, and messages

- **See a result on a map.** When a result has a latitude and a longitude column (`lat` and `lon`,
  `pickup_latitude` and `pickup_longitude`), shapes as WKT text, or a SQL Server `geography` or
  `geometry` column, choose **Map** above it. Cobalt draws points, lines, and areas over country
  outlines. Turn the mouse wheel to zoom, drag to move, and click a place to see its row. A map
  shows up to 10,000 rows. The outlines are part of Cobalt, so a map makes no network request.
  Shapes that aren't on the earth, such as a floor plan, draw without outlines. Curves aren't drawn;
  the map says how many rows it couldn't read. To hide the button, clear **Map view for results** in
  **Settings > Advanced > Features**.
- **See a result as a graph.** When a result has a from and a to column, choose **Graph** above it
  to draw the rows as nodes and edges. Cobalt picks the columns by name (such as `from` and `to`, or
  `parent_id` and `id`), or takes the first two; select two columns first, or use the lists above
  the graph, to choose others. Drag to pan, use **Ctrl** and the mouse wheel to zoom, and click a
  node to see what it touches. A graph shows up to 300 nodes and 2,000 edges, and says how many rows it left out. To hide the button, clear **Graph view for
  results** in **Settings > Advanced > Features**.
- **Donut charts.** A chart can be a **Donut**, with the total in the middle. **Pie** used to have a
  hole and is now solid, so a pie you saved before looks different. For the old look, choose
  **Donut**. In a script, write `-- cobalt chart donut`.
- **Save a chart as SVG.** Choose **Save SVG…** above a chart for a picture that stays sharp at any
  size and that you can edit in a drawing program.
- **The Messages tab does its job again.** Click a message to go to its line in the editor. With
  `SET STATISTICS IO` or `TIME` on, a table shows the reads and times for each statement and each
  table; choose **Text** to see the messages themselves. You can select text and copy it, or choose
  **Copy all**. An export's message has an **Open folder** button. While a query runs, the tab
  follows new messages unless you scroll up to read. After a run with more than 1,000 messages,
  the tab shows the last 1,000 and up to 200 earlier errors.
- **Find stays in the results.** With the results grid focused, **Ctrl+F** opens find in results. It
  now also does so when the result has no rows, and when you give **Find** another key. Pressing it
  again selects the search text; it used to jump to the editor's find.
- **Messages go to the right line after blank lines.** When a batch started with blank lines, its
  messages pointed that many lines too far down.

### Query plans

- **See where a plan's time went.** Choose **Flame chart** above an actual plan for a bar per
  operator, as wide as the time it and everything below it took. Click a bar to select the operator.
  It works on SQL Server, PostgreSQL, and DuckDB plans. To hide it, clear **Plan flame chart** in
  **Settings > Advanced > Features**.
- **The plan viewer is whole again.** The GPUI version had kept only the boxes and six finding
  titles. For SQL Server, PostgreSQL, and DuckDB plans, you can again:
  - Read each finding with its share, evidence, and fix, and copy or insert the statement that
    fixes it (for example, a missing index).
  - Zoom (the toolbar, or **Ctrl** and the mouse wheel), drag to pan, and move around with the
    minimap.
  - Find an operator, show the heaviest path, and colour the plan by cost, time, rows, or estimate
    error.
  - Read the plan as a tree, and sort its top operations by any column.
  - Filter an operator's properties, and copy one by clicking it.
  - Compare the plan with an earlier run or a saved plan file.
  - Save the plan, or copy its XML or `EXPLAIN` JSON.
- **Findings count an operator's own time correctly.** An operator that read from two or more inputs,
  such as a join, was given some of its inputs' time.
- **Estimated rows are the estimate.** On an actual plan, the viewer showed the actual rows as the
  estimate too. Each operator now shows both.
- **Plan panels fit a short pane.** With the findings and **Top operations** open in a small results
  pane, the table ran off the bottom of the window. The panels now shrink and scroll.

### Notebooks and dashboards

- **Notebook cells have completion and the editor's keys again.** SQL cells suggest your tables,
  columns, joins, and values once the notebook is connected, which happens when you first run a
  cell. In every code cell, you can move, duplicate, and delete lines, select the next match with
  **Ctrl+D**, and comment lines with **Ctrl+/** (`#` in Python and R cells, `//` in Scala). Tab
  size, spaces, and closing brackets follow the editor settings. **Escape** closes the completion
  list or goes back to one cursor before it leaves the cell.
- **Editor commands in a notebook act on the cell.** **Format Document**, **Uppercase Keywords**,
  **Find**, and the comment commands went to text the notebook doesn't show. They now work on the
  cell you're in, or the selected one. A name you insert from a sidebar goes there too.
- **Typing `%%pyspark` keeps your place.** When a cell's first line changed its language, the cell
  lost the cursor and its undo history.
- **Dashboards no longer freeze the app.** Since the GPUI version, a dashboard with a tile that
  refreshes on an interval stopped the window from responding. Tiles now refresh on their interval.

### Local queries and files

- **More T-SQL in local queries.** `N'text'` and lock hints such as `WITH (NOLOCK)` now work in a
  Local tab, and so does a column name with capital letters, with or without quotes.
- **See what a drop will do.** While you hold files over the window, a card names each one and says
  how Cobalt will open it.
- **Filter a diff by kind again.** A diff's toolbar shows which tables it compares and the key, with
  a button and a count for added, removed, changed, and unchanged rows. A filter keeps the grid's
  sort and other column filters. In a narrow group, the buttons become one menu.
- **Import a local file into a connection again.** A tab opened on a data file shows the file's name
  and **Import into a connection…**. With nothing connected, Cobalt connects first and then opens
  the import on that file. The button is off for JSON files and Delta folders, which Import can't
  read.
- **See your local tables from the toolbar.** Point to **Local** on a local tab to list the tables
  with their rows and columns, and what the last run rewrote in your SQL.

### Fabric

- **Fabric lineage opens as a graph.** To see what uses an item, directly or through other items,
  select it in the graph. To go back to the whole graph, choose **Show all**. For the table, close
  the graph. Items with the same name in different workspaces are now separate, and **To workspace**
  is empty for an item in the report's own workspace.

### Appearance, settings, and help

- **More themes, including high contrast.** In **Settings > Appearance**, choose High Contrast Light
  or Dark, Solarized Light or Dark, Catppuccin Latte, Dracula, Gruvbox Dark, or Nord. The editor,
  the grid, query plans, and charts all follow the theme. **Follow system** still switches between
  Cobalt Light and Cobalt Dark. **Toggle Light / Dark Theme** switches between the two sides of High
  Contrast and of Solarized, and goes from any other theme to Cobalt Light or Cobalt Dark.
- **Send feedback with a picture.** Choose **Help > Send Feedback** for a picture of the Cobalt
  window. Draw on it, put a box around something, or cover private data with **Redact**, and add a
  note. Then copy or save the picture, and copy the note with your Cobalt version under it. Cobalt
  sends nothing. What you redact is removed from the picture you copy or save. On Linux and macOS,
  take the picture with your system's tool and choose **Open picture**. To remove the command, clear
  **Send feedback** in **Settings > Advanced > Features**.
- **Four settings now do what they say.** They were in Settings from the start, but nothing read
  them:
  - **Uppercase keywords on completion** (Editor): when it's off, SQL keywords, functions, and types
    are suggested and inserted in lower case. Snippets and DAX keep their own case.
  - **Reconnect automatically when a run finds the session closed** (Connections): when it's off,
    the run stops and tells you, because your temporary tables and `SET` options went with the
    session. Run again to open a new one. Dashboards always reconnect.
  - **Open file after save** (Results): opens an exported file with the program for its type, or a
    Delta table's folder.
  - **Log level** (Advanced): takes effect at once, and has a new **off** choice. If you set the
    `COBALT_LOG` variable, it decides instead.
- **Cobalt keeps a log file.** The log used to go to a console that the Windows app doesn't have. It
  now goes to `cobalt.log`; **Settings > Advanced** shows where. The file starts over at 5 MB and
  keeps the previous one. Nothing is sent anywhere.
- **Menus explain themselves again.** Rest the pointer on a menu entry whose label doesn't say it all
  (lakehouse clones and write modes, Fabric, **Files**, **Servers**, the results grid, the chart
  options) to see what it does or costs. The GPUI version had lost these tooltips.
- **Alt keys in dialogs (Windows and Linux).** The underlined letter on a dialog's button works with
  **Alt** again: **Alt+S** saves, **Alt+N** doesn't. The letter alone no longer works, so typing
  meant for the editor can't answer a dialog that opens over it.
- Settings that nothing used are gone from `settings.toml`: `auto_save`, `copy_include_headers`,
  `default_auth`, `metadata_connection`, `stop_on_error`, `arithabort` (under `[execution]`),
  `temp_dir`, and `renderer`. A file that still has them loads as before.

## 0.19.3 — 2026-12-21

- **The connection picker follows your server groups.** **Choose a connection** lists your
  connections under their server groups, in the same order as the Servers sidebar. Each one has a
  dot in its group's colour (or its own colour), and each group heading shows its colour and size.
  Names stay on one line, with the server and database beside them, and the tab's own connection is
  marked **current**. To narrow a long list, type part of a name, server, database, or group;
  **Backspace** and **Escape** clear what you typed.

## 0.19.2 — 2026-12-18

- **Self-update installs again.** **Download and install**, and **Install now** after a download,
  closed Cobalt without starting the installer (only closing the window yourself did). They now
  start it, and they save your open tabs on the way out, which that path had skipped. If you're on
  0.19.0 or 0.19.1, choose **Install when I close Cobalt** and close the window to get this
  release.
- **The window opens where you left it.** Cobalt remembers the window's size and place (and whether
  it was maximized) when it closes, as the egui app did. If that place is no longer on a display,
  the window opens centred at its last size.

## 0.19.1 — 2026-12-18

- **Long forms keep what you typed.** In New connection (and Edit), Import, Export, and the
  Analysis Services endpoint, a click outside the form does nothing. **Escape** closes an
  untouched form, but once you've changed something it asks **Discard your changes?** first, with
  **Keep editing** as the default (**Escape** or **Enter** keeps you in the form). **Cancel** still
  closes at once. Short dialogs close on **Escape** or a click outside, as before.

## 0.19.0 — 2026-12-18

- **A new face.** Cobalt now draws with GPUI, the GPU-first UI toolkit, instead of egui. Every
  feature came across: connections, Servers, Fabric and the lakehouse, the editor, the results
  grid and its tools, plans, notebooks, Explore, dashboards, history, and Settings. The aim was
  the same app in spirit, not pixel for pixel, so some things look different. Your settings,
  connections, history, and open tabs carry over. The egui app is retired.
- **Dialogs act like dialogs.** Every dialog, Settings, the palette, About, and Keyboard
  shortcuts sit over a dimmed window that ignores the pointer, and **Escape** or a click outside
  closes them. Tool windows (column profile, filter builder, cell viewer, and the others) close
  on **Escape**. The Windows title bar follows the app's light or dark theme.
- **The editor's keys, as before.** Running a selection runs only the selection. **Ctrl+/**,
  **Shift+Alt+A**, **Ctrl+Alt+Up/Down** (add a cursor), **Alt+Up/Down**, **Shift+Alt+Up/Down**,
  **Ctrl+Shift+K**, **Ctrl+D**, **Ctrl+Shift+L**, **Shift+Alt+I**, whole-line copy, cut and paste,
  and smart **Home** all work in the editor. **Ctrl+G** opens the palette in line mode (`:` and a
  number). The query shortcuts in *Settings › Execution* (**Alt+F1** runs `sp_help` on the
  selection) work, and the editor follows the tab size, spaces, word wrap, and closing-bracket
  settings.
- **Run history.** The chips under the results are one timeline, newest first, with the run in
  view highlighted. The clock icon at the start of the row now clears the earlier runs (starred
  runs and the one in view stay).
- **Accessibility.** Screen readers can now read the query editor's text, the password prompt's
  box has a name, and query tabs report themselves as tabs.

## 0.18.0 — 2026-12-17

- **Fabric Studio.** Reports about a Fabric workspace as a whole, each one a result tab you can
  filter, chart, pivot, export, or copy as Markdown. Everything reads; nothing changes an item.
  - **Inventory.** Right-click a workspace (or use the list button in the Fabric panel's header for
    every workspace) for its items, their folders, types, and what Cobalt can do with each.
  - **Lineage.** Right-click a workspace for what uses what: notebooks to lakehouses and
    environments, reports to semantic models, semantic models and pipelines to their sources. It
    reads each item's definition, matching item ids and paths across workspaces.
  - **SQL endpoint drift.** On a lakehouse, **Check SQL endpoint drift** compares the Delta tables
    on OneLake with the SQL analytics endpoint: missing tables, missing columns, and types that
    don't match.
  - **Query Insights.** A warehouse's, lakehouse's, or SQL database's menu opens recent,
    long-running, or frequent queries as ordinary SQL over `queryinsights`, run at once.
  - **Open cell as query.** In any grid, right-click a text cell to open its text in a new query
    tab on the same connection. Query Insights' escaped quotes are undone.
  - *Settings › Advanced › Features* has a switch for the reports.

- **Queries that remember their view.** A comment such as `-- cobalt chart bar x=Region y=Sales`
  above a statement charts its result when the script runs. `-- cobalt pivot rows= cols= values=
  agg=` pivots it, `-- cobalt format Sales=currency0+bars` sets number formats and conditional
  formatting, and `-- cobalt layout tabs` (or `canvas columns=3`) arranges several result sets.
  When you change a result's chart, pivot, or formats, or the layout, the line above the
  statement is rewritten (**Ctrl+Z** undoes it), so the view comes back next time and travels
  with the file. Other tools see ordinary comments. Typing `-- cobalt` offers the verbs, keys,
  and the statement's column names. *Settings › Editor* has a switch for each half: applying
  directives and writing changes back.
- **Pivot a result set.** A **Pivot** button beside **Chart** shows the result as a matrix: rows,
  columns, and values picked from its columns, summed, counted, averaged, or the min, max, or
  distinct count.
- **Result layouts.** With several result sets, the results toolbar switches between stacked (as
  before), tabs (one set at a time), and a canvas two or three across.

## 0.17.0 — 2026-12-16

- **Joins from foreign keys.** After `JOIN `, IntelliSense offers whole joins to the tables a
  foreign key links to the ones already in the query, in both directions
  (`Customers c ON c.CustomerId = o.CustomerId`); after `ON `, the condition alone. They open on
  their own after the space. *Settings › Editor* picks the alias style (initials, first letter, or
  none) and can alias plain table picks too. Works on SQL Server, PostgreSQL, SQLite, and DuckDB.
- **A column's values as you type.** After `col =`, `col IN (`, or inside a quote, IntelliSense
  offers the column's values as literals (`N'…'` for Unicode columns, numbers bare). They come from
  up to 100 distinct values in the first 10,000 rows, loaded once per column over the metadata
  connection, so a large table is never scanned.
- **Parameters before you run.** When a script uses `@name` without declaring it (T-SQL), or
  `:name` / `?` (PostgreSQL, SQLite, DuckDB), a strip under the toolbar takes a value for each.
  On run, T-SQL gets a `DECLARE` on the batch's first line, typed from the value; the other engines
  get the value in place. Empty means NULL. Named `EXEC` arguments and procedure bodies don't count.
- **Report a wrong suggestion.** *Wrong suggestions? Save a test case* at the foot of the
  suggestion list saves the text, cursor, and suggestions as JSON in Cobalt's data folder, ready to
  attach to an issue.
- Joins, values, and the parameter strip can each be turned off in *Settings › Editor*.
- **Switches for the automatic extras.** *Settings › Advanced › Features* turns off plan
  findings, the plan minimap, PostgreSQL and DuckDB plan graphs (back to plain `EXPLAIN` text), and
  the foreign-key query that runs when a catalog loads. If one of them gets in your way, you can
  keep working without it.
- **Plans explain themselves.** Above the plan graph, one sentence says what matters most, and
  below it the findings, ranked: a scan or seek that reads many rows to keep few, key lookups,
  spills to tempdb, implicit conversions, estimates off by 10× or more (reported where the error
  starts), missing indexes, uneven parallel threads, and the server's own warnings (no join
  predicate, memory grant, missing statistics). Each finding shows its share of the elapsed time
  (actual plans) or of the estimated cost, says whether it was *observed* or only *estimated*, and
  gives a fix; where there is a safe statement (CREATE INDEX, UPDATE STATISTICS, ANALYZE) it can be
  copied or inserted into the editor. Click a finding to select and centre its operator.
- **Reading a plan.** *Highlight by → Estimate error* colours operators by how far the actual rows
  were from the estimate; *Heaviest path* draws the path with the most work; a minimap appears in
  the corner when the plan does not fit; the operators table has an *Est. error* column; long
  object names are cut at the node's edge.
- **Compare plans.** *Compare* on the plan toolbar puts another plan beside this one: an earlier
  run of the tab, another plan of this run, a plan open in another tab, or a `.sqlplan` file. Both
  graphs side by side, the headline figures with B against A (cost, rows, elapsed and CPU time,
  reads, memory grant, parallelism, warnings), both verdicts, and the operators matched by kind
  and object (*only in A*, *only in B*, rows or cost changed).
- **STATISTICS IO and TIME as a table.** *Query › Include IO and Time Statistics* turns both on
  for the tab; the Messages tab then offers *Statistics*: per statement its CPU, elapsed and
  compile time and each table's scans, logical, physical and read-ahead reads, with totals by
  table across the statements.
- **PostgreSQL and DuckDB plans in the plan viewer.** *Est. plan* and *Actual plan* on PostgreSQL
  and DuckDB connections now run `EXPLAIN (FORMAT JSON)` (with ANALYZE and, on PostgreSQL,
  BUFFERS) and show the plan as a graph with the operators table, properties and findings, as
  for SQL Server. Fixes are worded for the engine (`ANALYZE table` and `work_mem` on PostgreSQL).
- **Cell transforms in Edit Data.** Select cells, right-click › *Transform cells*: UPPER, lower and
  Title case, trim, remove accents, set to NULL, new UUID, current date and time. Key, identity
  and computed columns are left alone; the changes are staged like any other edit.
- **Conditional formatting.** Right-click a cell › *Conditional formatting of …*: a colour scale
  (white → red, green → red…) over the column's range, data bars, or highlight rules (>, ≥, <, ≤,
  =, ≠, between, contains, is NULL) that colour the cell or its text. Scales and bars span the
  lowest to highest value in the visible rows, so filtering re-ranges them. Rules follow the
  column by name; the values themselves are untouched.
- **Edit Row form, referenced and related rows.** Right-click a cell › *Edit row…* shows the row as
  a form: each column's type, nullability and key flags, Previous / Next, and with Edit Data on,
  editable fields (with NULL and Now buttons) that stage into the grid's changes. A foreign-key
  column opens the row it points at; *Related rows* opens the rows of other tables that point at
  this one. The grid's context menu also has *Open referenced row in …* on a foreign-key cell.
  Works on SQL Server, PostgreSQL and SQLite results that read one table.
- **The catalog follows DDL on every connection.** After a run with CREATE, ALTER or DROP the tab's
  completion catalog and the tree reload on SQL Server and PostgreSQL too (it was file databases
  only), so a table you just created can be completed and edited at once.
- **Top values and the filter builder.** Right-click a cell › *Top values of …* lists the column's
  most frequent values over the visible rows, with counts and shares; click a value to keep only
  it, × to hide it. *Filter builder…* edits the grid's filters as conditions that must all hold
  plus OR groups (`A AND B AND (C OR D)`), with =, ≠, contains, starts / ends with, comparisons,
  between, is one of and NULL tests. *Apply* filters the grid; *Apply to Query* writes the
  conditions into the query's WHERE clause (extending one that is there, before ORDER BY /
  LIMIT) and runs it again, in the engine's own quoting.
- **Run history per tab.** After a second run, a strip above the results lists the tab's runs
  (`Current · 15:09:57 · 3 rows · 30 ms`, then earlier ones, newest first). Click a chip to see
  that run's results and messages again; hover shows its script; the star keeps a run past the
  limit of five earlier runs; × forgets one.
- **Edit Data on SQL Server, Azure SQL and Fabric SQL database.** The same staged grid as on
  SQLite, DuckDB and PostgreSQL: change cells, add and delete rows, see the statements, Save in
  one transaction (a TRY/CATCH around `BEGIN TRANSACTION`, so a refused change rolls back
  everything and the error lands in Messages). Rows are addressed by the primary key; identity
  and computed columns are left to the server; text goes in as `N'…'` so Unicode survives. The
  tree's *Edit Data* opens `SELECT TOP (1000)` on the table's database. Read-only connections
  (a SQL analytics endpoint) say so instead.

## 0.16.0 — 2026-11-11

- **One Cobalt.** Opening a `.sql` (or any file) from Explorer while Cobalt is running hands
  it to the running window instead of starting a second one: the file opens there and the
  window comes forward. A second plain launch just brings the window forward.
- **The editor keeps its keys.** Ctrl+Alt+Up/Down add cursors again while the editor has the
  keyboard (as do Alt+Up/Down, Ctrl+Shift+Alt+arrows, Ctrl+D and Ctrl+Shift+L); *Move Tab to
  Group Above / Below* still answer to Ctrl+Alt+Up/Down from the grid or the tree, and from
  the command palette anywhere.
- **Brackets survive completion.** Typing `[` then a name and accepting a completion (Tab,
  Enter or a click) used to drop the bracket, which matters for names like `order`. The
  completion now keeps the bracket you opened, and a column or table whose name is a T-SQL
  keyword is bracketed whenever it is completed.
- **LakeSail writes to a lakehouse without schemas.** `saveAsTable`, `CREATE TABLE … AS` and
  `writeTo` on a plain lakehouse wrote the Delta table under a `dbo/` folder Fabric then showed
  as a broken table. The worker now asks whether a lakehouse keeps its tables under schema
  folders (the Fabric item's default schema, else a listed table's storage location) and writes
  a plain lakehouse's table straight under `Tables/`.
- **Files sidebar: clicks land, and the folder closes.** Since 0.15.3 a click on a file row
  showed the drag cursor and opened nothing: a second drag-only hit area sat on top of the row
  and took the pointer. The row now carries its own drag payload, so click, double-click and
  drag all work. A *Close folder* button in the header forgets the folder.
- **Number formats.** A numeric column can show as money, a percentage, a rounded count or a
  compact `1.2M` instead of every digit the engine sent: right-click the grid › *Number
  format* (the selected columns, or the one under the pointer) and pick a preset
  (`1,234` · `1,234.6` · `1,234.57` · `$1,234.57` · `$1,235` · `12.3%` · `1.2M`). In Explore
  the value chip's menu has the same *Number format*; a value from a semantic model follows
  the model's own format string (`$#,0`, `#,0.00`, `0.0%`) until you pick one. The value
  itself is untouched: sorting, filtering, totals, charts and exports see the number. Agent:
  `grid {action: format, column, format: auto|number[n]|currency[n]|percent[n]|compact}`,
  `grid {action: cell, row, col}` (the text as shown), `explore {action: format, index, format}`.

## 0.15.3 — 2026-10-30

- **Servers tree: drag to arrange.** Drag a connection onto another to put it just before it
  (in that connection's group, or ungrouped), onto a group to move it in; drag a group onto a
  group to put it before it among its siblings. *Move to group* on the connection's menu is
  still there. The order is kept in the connection library.
- **Fabric explorer: folders.** A workspace's items show under the folders they are kept in
  on Fabric (nested folders too), with the folder's item count; the search box opens the
  folders holding a match. Folders come from the Fabric folders API alongside the item list;
  a workspace without folders looks as before.
- **Files sidebar: every row does what a drop does** (`docs/design/files_tab.md`). The list
  shows what Cobalt sees each file as (SQL, Spark SQL, DAX, notebook, Python, plan, dashboard,
  Explore, CSV / TSV / Parquet / Arrow / JSON lines, Excel, SQLite database, DuckDB database,
  Delta table, text) and lists database files, workbooks and every Arrow spelling it used to
  hide; an eye toggle lists every other file too. Click opens the file as that kind: a data
  file as a local table in a Local tab, a database file as a connection, a notebook in the
  notebook editor, a plan in the plan viewer, a workbook in the import dialog; queries keep the
  preview-tab behaviour. The context menu offers the kind's verbs (*Query as a local table*,
  *Import into a table…*, *Open as a connection*, *Open the notebook*, *Open as text*, …) and
  folders get *Open as the root*; an *Up* button walks to the parent. *Open* (Ctrl+O) goes
  through the same door, so a CSV picked there is a local table too.

## 0.15.2 — 2026-10-30

- **LakeSail: `lakehouse.table` names on a plain lakehouse.** Fabric Spark reads a lakehouse
  without schemas as a database, so `spark.read.table("dataverse.dirpartytable")` and
  `SELECT … FROM dataverse.dirpartytable` work there; LakeSail sees each lakehouse as a
  catalog and wanted the schema in between (`IllegalArgumentException: invalid argument:
  empty namespace`), accepting only `dataverse.dbo.dirpartytable`. Cobalt's worker now
  fills the schema in: a two-part name whose first part is a lakehouse becomes
  `lakehouse.<its schema>.table` in `spark.table`, `spark.read.table`, `DeltaTable.forName`,
  the DataFrame writers and SQL text (string literals, column references, function calls and
  three-part names are left alone). The worker module is refreshed from the running Cobalt
  build whenever the LakeSail engine starts, so a fix like this no longer waits for
  *Reinstall / update LakeSail*.

## 0.15.1 — 2026-10-30

- **Fixed: the clipboard and links since 0.14.0.** Copy and paste between Cobalt and other
  applications stopped working in 0.14.0 (inside Cobalt they still did), and links opened
  nowhere. eframe 0.37 made the system clipboard and the browser opener explicit features
  (`clipboard`, `links`) that its defaults turn on; Cobalt names its eframe features one by
  one and had not picked the two up. Both are back on.

## 0.15.0 — 2026-10-30

- **PostgreSQL is a connection.** The connection dialog's engine list gains *PostgreSQL*:
  server, port (5432 unless given), database, user name and password; *Encrypt* and *Trust
  server certificate* under Advanced apply (*Optional* tries TLS and falls back). The server
  sits in the Servers tree with its schemas, tables and views, sequences, functions and
  procedures, columns with defaults and identity, primary / unique / foreign / check keys and
  indexes with their definitions; *Script as* writes `CREATE TABLE` from the catalog,
  `CREATE OR REPLACE VIEW` / `FUNCTION` from the server's own text, `CALL` or `SELECT * FROM`
  for Execute, `SELECT … LIMIT` for Select. Query tabs speak PostgreSQL: its keywords and
  functions complete, `"quoted"` names, `$$ dollar-quoted $$` bodies keep their semicolons,
  `::` casts and `$1` parameters lex as themselves. A run goes statement by statement over the
  simple query protocol (decision D013): a statement that returns rows is described by the
  server first, so integers, floats, booleans, dates, times, timestamps with and without a
  zone, `bytea` and `uuid` arrive as themselves and everything else — `numeric`, arrays, json,
  intervals, user types — as text labelled with its PostgreSQL type name. Rows affected,
  `RAISE NOTICE` output and errors with their SQLSTATE and line land in the Messages pane; an
  error inside a script's own `BEGIN` rolls the transaction back and says so; *Cancel* sends
  the backend cancel request; *Est. plan* and *Actual plan* put `EXPLAIN` / `EXPLAIN ANALYZE`
  in the Plan pane.
- **Writing into PostgreSQL.** *Save results as table* and *Import data from file* onto a
  PostgreSQL tab create the table (`public` unless a schema is given) and load it with
  `COPY … FROM STDIN`; **Copy to SQLite file…** and **Copy to DuckDB file…** take a PostgreSQL
  table along. *Explore* over a PostgreSQL table writes the local engine's dialect (ROLLUP /
  GROUPING run natively); *Edit Data* works on PostgreSQL tables with a primary key
  (schema-qualified names, booleans as TRUE / FALSE); a save the server refuses — a foreign
  key, a duplicate — is rolled back and the grid keeps its edits with the error.
- **Agent.** `add_profile {engine: "postgres", server, port?, database?, user, password?,
  name?}`; `connect`, `edit`, `results_to_table`, `table_to_sqlite`, `explore` and the rest
  work on a PostgreSQL tab as on any other.
- **Test bed.** `tests/seed_postgres.sql` seeds a Docker PostgreSQL 16 (`cobalt-postgres`,
  localhost:5433); the driver's integration tests run with `COBALT_TEST_POSTGRES=1`.

## 0.14.0 — 2026-10-30

- **DuckDB databases are connections.** Open a `.duckdb` file (File › Open Database File…
  tells SQLite and DuckDB apart by their headers; File › New DuckDB Database…; the Servers
  rail's database button; a drop; or a connection whose engine is *DuckDB database file*) and
  it sits in the Servers tree with its schemas, tables and views, columns, keys, indexes and
  the CREATE text DuckDB keeps. Query tabs speak DuckDB (its keywords and functions complete,
  `"quoted"` names), results carry DuckDB's types (decimals, timestamps with zones, lists and
  structs shown as text), *Est. plan* and *Actual plan* put `EXPLAIN` / `EXPLAIN ANALYZE` in
  the Plan pane, and a run with DDL refreshes the tab's completion and the tree. The engine
  itself is not in the installer: the official DuckDB 1.5.6 library (about 20 MB) downloads
  into Cobalt's data folder on the first connection and is loaded at run time, so the binary
  stays small and the build stays fast (decision D011).
- **Writing into DuckDB.** *Save results as table* and *Import data from file* on a DuckDB tab,
  a **DuckDB database** export format (Fail / Replace table / Append rows; every result set of a
  *Run to File* into the one file), and **Copy to DuckDB file…** on a server table: 2 million
  SQL Server rows become a 10 MB DuckDB file in about four seconds.
- **The bridge and the grid.** *Query locally* on a DuckDB table registers it with the local
  engine (read through DuckDB on every scan, only the columns a query asks for), the Local
  sidebar's Databases group lists it, Diff works, and Explore writes the local engine's dialect
  (ROLLUP / GROUPING run natively on DuckDB). *Edit Data* works on DuckDB tables with their
  primary key or rowid, as on SQLite.
- **egui 0.37.** Cobalt moves to egui / eframe 0.37 (decision D012, superseding D010). The
  one visible change is text: with 0.37's system font provider, every glyph a system font has
  renders — arrows, math and box symbols, Cyrillic, Greek, CJK and colour emoji — where 0.36
  showed boxes until a font pack had been fetched. Also from 0.37: widgets describe themselves
  to assistive technology with AccessKit roles, collapsing headers included; the chart capture
  uses the new screenshot callback. Companions: egui_table 0.11, egui-notify 0.24,
  egui_commonmark 0.26, egui_plot 0.38, egui_kittest 0.37, egui_agent 0.4.0 (ported to 0.37 in
  methodify/egui_agent), and egui-phosphor 0.14 vendored under `vendor/` with its egui pin
  bumped.
- **LakeSail runs Fabric notebooks' `delta` imports.** `delta-spark` 4.2.0 (Fabric Runtime
  2.0's own pin) is part of the LakeSail environment, installed without its dependencies (the
  Connect-only `pyspark-client` stands in for `pyspark`), and the worker replaces
  `delta.tables.DeltaTable` with a class that runs the API as SQL on Sail: `forPath`,
  `forName`, `isDeltaTable`, `toDF`, `alias`, `update`, `delete`, and `merge` with every
  `whenMatched…` / `whenNotMatched…` / `whenNotMatchedBySource…` clause. Conditions and values
  are SQL strings (a Spark Connect `Column` cannot be rendered back to SQL and is refused with a
  message); `history`, `vacuum`, `optimize` and `restore…` raise `NotImplementedError` naming
  the SQL Sail lacks. A cell that fails with `ModuleNotFoundError` now gets a hint naming the
  Fabric package roster (Settings › Spark › Fabric packages) or Python packages. *Reinstall /
  update LakeSail* adds delta-spark to an existing environment.
- **Agent.** `add_profile {engine: duckdb}`, `open_database {engine}`, `local_duckdb`,
  `duckdb {status|install|remove}`, `table_to_sqlite {format: duckdb}`; `import_state` reports a
  plain export dialog; the roster hint is in the cell's messages.
- Under the hood: `cobalt-duckdb` (libloading bindings over DuckDB's C API, one database
  instance per file per process, Arrow through the C data interface, Arrow streams registered
  as views for writes); `SqlType::Other` is a struct variant (the agent's state JSON could not
  serialise the newtype, which a list column surfaced); `"double quotes"` lex as identifiers in
  the DuckDB dialect; a file engine's plan text is marked by the driver and routed to the Plan
  pane.

## 0.13.0 — 2026-10-28

- **SQLite databases are connections.** Open a `.sqlite` / `.db` file (File › Open SQLite
  database…, New SQLite database…, the Servers rail's database button, a drop on the window,
  or a connection whose engine is *SQLite database file*; files are recognised by their header,
  not their extension) and it sits in the Servers tree like a server: one database, `main`,
  with its Tables and Views, columns with their declared types, indexes, keys, scripts
  (CREATE verbatim from `sqlite_schema`, DROP, SELECT). Query tabs on it run SQLite SQL with
  the usual grid, Messages, history, hot-exit snapshots and *Change…*; the editor highlights and
  completes SQLite's keywords and functions, quotes names SQLite's way (`"Mixed Case"`), and
  *Select Top* writes `LIMIT`. Result columns are typed by the column's declared affinity
  (`INTEGER` → bigint, `REAL` → float, `TEXT`, `BLOB`), expressions by the first value seen; a
  value of another storage class is coerced when it parses and otherwise shows as NULL with a
  count in Messages. *Estimated plan* shows `EXPLAIN QUERY PLAN` as a tree. Errors carry
  SQLite's code and line, not a T-SQL severity line. Read-only and create-if-missing are
  connection options.
- **Writing into SQLite.** *Save results as table* and *Import data from file* target a SQLite
  tab like any other (the table is created with SQLite affinities from the columns, the rows go
  in as one transaction; *Append to existing* reads the table's columns). *Save results as…*
  has a **SQLite database** format: a table (named after the file unless you say otherwise)
  in a new or existing file, with *Fail / Replace table / Append rows* when it exists; *Run to
  File* writes every result set of the run into the one file as `name`, `name_2`, …; dates
  become ISO text, decimals numbers. A table in the Servers tree has **Copy to SQLite file…**:
  take a SQL Server, Azure SQL or Fabric table with you as a local database (2 million rows in
  about four seconds).
- **The scratch database.** Cobalt keeps `scratch.sqlite` in its data folder and lists it in
  the Servers tree as *Scratch*: a file connection like any other, for tables you will write
  to, index and come back to. *Save results as table* goes there when no tab is connected;
  the Import dialog's target list offers it; its menu has *Empty scratch database…* instead of
  Delete.
- **SQLite tables in the local engine.** *Query locally* on a table of a file connection (or
  the agent's `local_sqlite`) registers it with the local engine, read from the file on every
  scan with only the columns a query asks for, and opens a Local tab over it: join it with
  results, files, scratch and lakehouse tables, Diff it against anything. The Local sidebar
  lists them under **Databases**.
- **Explore over SQLite tables.** The pivot builder on a table of a file connection writes
  SQLite: `"quoted"` names, `LIMIT`, `LIKE … ESCAPE`, `datetime('now', '-30 days')`, and
  subtotals as a `UNION ALL` of the grouping levels (SQLite has no `ROLLUP`).
- **Edit Data.** On a SQLite tab, a grid that came from a single-table `SELECT` carrying the
  table's key (its primary key columns, or `rowid AS "rowid"`) can be edited: the results
  toolbar's pencil turns it on, the tree's *Edit Data* opens a table ready to edit.
  Double-click or F2 edits a cell (typing into a selected cell starts it with what you typed),
  Enter keeps the value, Tab moves on, Escape cancels, *+ Row* adds a row at the bottom, Delete
  (or *Delete rows*) marks the selected rows; edited cells, deleted and new rows are tinted.
  Nothing is written as you type: the *Pending changes* strip counts the changes, *SQL* shows
  the statements (`UPDATE … WHERE "id" = …`, `DELETE`, `INSERT`), **Save** runs them in one
  transaction and runs the query again, **Discard** drops them. A failed save rolls back, keeps
  the staged changes and shows the error. Sorting and filtering wait until the changes are
  saved or dropped. SQL Server gets the same grid with keys from the catalog later.
- **Agent.** `add_profile {engine: "sqlite", path, read_only?, create?}`, `open_database
  {path, create?}`, `remove_profile`, `open_scratch`, `results_to_table {target: "scratch"}`,
  `export {format: "sqlite", table?, mode?}`, `table_to_sqlite`, `local_sqlite {path, table}`,
  `edit {action: begin|set|insert|delete|save|discard|pending, …}`, `edit_table`; the tab's
  status bar chip reads *SQLite*.
- Under the hood: a `cobalt-sqlite` crate shared by the driver, the exporter and the local
  engine (declared types from SQL types, Arrow rows into prepared inserts, affinity reading);
  the driver runs SQLite on a thread per connection with `sqlite3_interrupt` for cancel and
  rolls back a transaction a failing batch opened; `"double quotes"` lex as identifiers in the
  SQLite dialect; a `schemas` engine capability drives the tree.

## 0.12.1 — 2026-10-27

- **Toolbars fit their group.** With two groups side by side, a query's toolbar ran past its
  group and, worse, widened the pane under it, so the results toolbar's buttons were drawn under
  the neighbouring group. The editor toolbar now drops its button labels when the pane is
  narrow (the labels stay in the tooltips and in the accessibility names) and wraps onto a
  second line if even that does not fit; the results toolbar moves its tools to a second row
  when they would collide with the Results / Messages tabs. Both return to one row when the
  pane is wide enough again.

## 0.12.0 — 2026-10-27

- **Editor groups: split views.** The editor area is a tree of groups, each a strip of tabs
  with its own editor and results, split side by side or stacked to any depth. Make one by
  dragging a tab onto an editor area (five drop zones: the middle joins that group, the four
  edges split it on that side), onto another group's strip, from a tab's menu (*Split right*,
  *Split down*, *Move to group*), from the strip's `…` menu, or with Ctrl+\ and Ctrl+Shift+\.
  Ctrl+Alt+arrows move the active tab to the neighbouring group (making one at the edge);
  Ctrl+1, 2, 3 focus a group; Alt+1 … 9 pick a tab in it; Ctrl+Tab cycles within the group.
  Gutters drag; double-click one to equalize; *Maximize group* (Ctrl+Shift+M, the strip's `…`
  menu) gives one group the whole area and restores it. An emptied group closes on its own and
  the tree collapses back; the last group shows the welcome pane; *Close group* closes its tabs
  with one confirmation. Every command that acts on "the active tab" keeps doing so; a click in
  a group makes it the active one. The layout, which tab sits where and the gutter ratios, is
  saved with the hot-exit snapshots and restored on the next start.
- **Tab reordering.** Drag a tab along its strip (an insertion caret shows where it lands);
  pinned tabs stay at the left. Ctrl+Shift+PageUp / PageDown move the active tab left / right.
  New tabs open to the right of the active tab (Settings › Appearance: at the end instead).
- **Results beside the editor.** The results toolbar's new toggle lays the editor and the
  results side by side, with the same draggable separator; per tab, remembered across restarts;
  Settings › Appearance sets the default for new tabs.
- **Preview tabs.** A single click on a file in the Files sidebar opens a preview tab (italic
  title) that the next single click reuses; editing, running, pinning, renaming, dragging or a
  double-click keeps it. Settings › Appearance turns previews off.
- **Files onto groups.** Drag a file out of the Files sidebar onto an editor group: it opens
  there (query files, notebooks, plans, data files as local tables, as a drop on the window).
- **Strip polish.** The strip scrolls to a tab activated by key; each strip's `…` menu lists its
  tabs and has the group commands; a tab's accessibility label carries its group when two
  groups show the same title.
- Dependencies: egui 0.37 was evaluated and deferred (see `docs/decisions/D010`); the unused
  egui_dock dependency is gone.
- Agent: `state.layout` (the split tree, groups with tab indices, rects, the active group),
  `tab {action: move|split|activate|results_side, tab?, group?, index?, side?, on?}`, `group
  {action: focus|close|maximize|equalize|list, group?}`, `open_path {path, preview?}`; tabs carry
  `preview` and `results_side`; labels `gutter n`, `group menu n`, `drop <zone> group n`,
  `results side`, `results separator`, `new tab (group n)`, `tab <title> (group n)`.

## 0.11.4 — 2026-10-23

- **Alt shortcuts no longer type.** Alt+Shift+F (Format Document) formatted the query and also
  put an "F" in it: Windows delivers the letter as text alongside the keystroke, and the editor
  took it. A consumed shortcut now takes its text with it, so Alt+Shift+F, Alt+Shift+P (Parse),
  Alt+Shift+A (Toggle Block Comment) and Alt+C (Cancel) do only their job; the editor also
  ignores text that arrives with Alt held (AltGr characters still type).
- **AltGr no longer quits or zooms.** egui's built-in Cmd+Q and Ctrl+plus / minus / 0 handlers
  accept extra modifiers, and AltGr arrives as Ctrl+Alt: on a German, French or similar layout,
  typing `@` (AltGr+Q) closed Cobalt and `}` (AltGr+0) reset the zoom. Both built-ins are off;
  Cobalt's own Ctrl+Q and Ctrl+plus / minus / 0 match their modifiers exactly.

## 0.11.3 — 2026-10-22

- **Change connection, in every state.** A query tab's toolbar has an explicit *Change…* next
  to the connection: when connected (beside Disconnect; clicking the server name still works and
  says so on hover), after a failed connect, and when disconnected next to *Connect to <last
  server>*, so a tab can be pointed at a different server or database without connecting to the
  old one first or opening a new tab. Also in the Query menu and the command palette as Change
  Connection….

## 0.11.2 — 2026-10-22

- **Scratch tables everywhere they are named.** A scratch table's registry name is
  `scratch.<name>`, and every place that turned a table name into SQL quoted it as one
  identifier (`"scratch.x"`, a table that does not exist): Query from the Local sidebar and the
  Local root, Insert name into editor, Explore over a scratch table, Diff with a scratch table,
  the distinct-value picker, and Save as scratch table from a scratch table. One helper now
  writes `scratch."x"` (or `scratch.x` in text you edit) and all of them use it.
- **Grid: dragging the vertical scroll bar no longer selects the rightmost column.** A press on
  the scroll bar, which lies over the last visible column's cells, counted as a press on that
  cell and the drag extended the selection down the column.

## 0.11.1 — 2026-10-22

- **Local tables sidebar.** A new rail tab (the lightning bolt, Ctrl+Shift+L) is the roster of
  the in-process engine: every table grouped by where it comes from (results live with their
  tabs, files and Delta folders, scratch tables kept across sessions, OneLake tables, tables
  made by statements) with rows, columns and what each costs (the memory a result holds, the
  size of a file), a filter over names and columns, and expand for the columns with their types.
  Right-click a table: Query (a Local tab), Explore (the pivot builder), Diff with…, Save as
  scratch table… (any table, not only a result), Rename…, Reveal the tab, Copy name, Insert name
  into editor, and Forget / Delete (with a confirmation that says what happens: a result table is
  forgotten and comes back when its tab runs, a file stays on disk, a scratch table's file is
  deleted). The header has New local query and Register a file or Delta folder… (a picker); the
  summary line totals the memory held. Double-click queries the table.
- **Explore any table.** *Explore* on a table or view in the Servers tree (SQL Server, Azure SQL,
  Fabric) opens the pivot builder over it: the field list comes from the table's columns, the
  builder writes T-SQL (`[db].[schema].[table]`, `TOP (n)`, `GROUP BY ROLLUP`, `GROUPING`,
  `LIKE … ESCAPE`, `DATEADD` for relative dates) and runs it on the connection; the "is one
  of" filter picker lists the column's distinct values from the server; *Open in query tab*
  hands the T-SQL to a query tab on the same connection; *Pin to dashboard* makes a tile on
  that connection; the tab is restored after a restart. The generated-query pane and button say
  SQL rather than DAX for SQL and local sources.
- **Completion in Local tabs quotes a schema and a name apart.** Accepting `scratch.orders`
  no longer produces a single bracketed `[scratch.orders]`; the schema is offered as a schema,
  the table after the dot, and a name is quoted (`"Mixed Case"`) only when the engine would fold
  it. Columns with capitals complete as `"countryOrRegion"`.
- Agent: `explore {action: new, profile: <SQL profile>, table: "schema.name", database?}`,
  `explore {action: distinct, field}` with `state.explore.distinct`; `local_tables {action:
  save_scratch, name, from: <table>}`, `{action: forget, name}`; `state.local_tables[*]` carry
  `memory_bytes` and `file_bytes`; labels `sidebar Local`, `local table: <name>`, `local
  filter`, `local new query`, `local register`, `forget local go`; toolbar buttons are now
  reachable by their text (`Open in query tab`).

## 0.11.0 — 2026-10-21

- **Local query, slice A: SQL over your results, in-process.** A DataFusion engine lives in the
  app (`cobalt-local`, DataFusion 53 on the same Arrow as everything else). Every result set of
  every open tab is a **local table** the moment it starts arriving, named after its tab
  (`sqlquery_1`, `sqlquery_1_2` for a second set; `_` is always the latest), with no copy: the
  engine reads the same spill-aware chunks the grid holds, and a table goes when its tab closes
  or runs again. A **Local query** tab (the + menu, File, "A click on + opens", the Local root's
  menu) runs SQL over them with the normal editor (completion of table names, columns and the
  engine's 287 functions), F5 / Ctrl+Enter, Cancel, the row cap with fetch-more (paused exactly at
  the cap), Run to File, Export, history, and **Est. plan** (the engine's logical and physical
  plan in Messages). Results stream into the same grid and are tables themselves, so queries
  chain. **Query this result** on any result set opens a Local tab over it. The Servers tree has
  a **Local** root listing the tables with rows, columns and the producing tab (expand for the
  columns; Query, Reveal the tab, Rename). **T-SQL sugar** (Settings › Query execution, on by
  default): `[name]` → `"name"`, `SELECT TOP n` → `LIMIT n`, `ISNULL` → `COALESCE`,
  `GETDATE()` / `SYSDATETIME()` → `now()`, `LEN` → `length`, each rewrite noted in Messages.
  The engine's memory pool is the app's memory budget and it spills to the spill directory.
  Measured: the streaming grid is unchanged (a million rows in 4.2 s before and after, frame
  times within noise). Agent: `local_query {text, run}`, `local_tables {action: list | rename |
  query}`, `state.local_tables`. Design: `docs/design/local_query.md`.
- **Local query, slice B: files and Delta tables.** Parquet, CSV / TSV / delimited text (header
  and delimiter sniffed), JSON lines, Arrow IPC files and **Delta folders** (through delta-rs,
  so deletion vectors and column mapping work) are local tables too: dropped on the window,
  *Query as a local table* in the Files sidebar, or `CREATE EXTERNAL TABLE` in a Local tab. A
  dropped data file now opens as a **Local tab over the file** with a 1,000-row preview already
  run (no connection needed), a file chip on the toolbar, and *Import into a connection…* that
  takes the file to the Import dialog on a connected tab; a Delta folder opens the same way
  (the Spark route stays as the fallback when the local reader cannot). Files are read on every
  scan, so a multi-gigabyte Parquet costs nothing until queried and streams through the grid
  under the row cap. Tables made by statements (`CREATE TABLE … AS`) appear in the Local root
  after the run. Agent: `local_tables {action: register_file, path}`; `drop` classifies data
  files as `LocalTable`.
- **Local query, slice C: Diff, and Explore over local tables.** **Diff with…** on any result
  set (or a local table in the Servers tree) opens a setup dialog: A (was), B (now), the key
  columns (guessed: a primary key, `id`, `…_id`, `…key`, `…code`), the compared columns. The
  Diff tab runs one query (`FULL OUTER JOIN` on the keys, `IS DISTINCT FROM` across the compared
  columns, nulls equal) and shows the rows tinted — added green, removed red, changed amber with
  the differing cells lit — with every compared column beside its `<column>__was` value, a chip
  per class with its count (click to show only that class), and the SQL in the editor to keep.
  **Explore this result** (and *Explore* on a local table) opens the pivot builder over the
  local table: the same wells, drag and drop, filters with distinct-value pickers, Top N,
  subtotals (`GROUP BY ROLLUP`) and the matrix, now emitting SQL for the local engine; *Open in
  query tab* hands the SQL to a Local tab. Agent: `diff {a, b, keys?, compare?}`, `explore
  {action: new, table}`; labels `diff locally <set>`, `explore locally <set>`, `diff filter
  <class>`, `diff go`.
- **Local query, slice D: scratch tables, notebook cells, lakehouse tables, tiles.** Result
  tables live with their tab; **Save as local table…** (the box icon on a result set's toolbar)
  keeps one: the rows are written as Parquet under the app data folder (`data/local/scratch`)
  and the table is `scratch.<name>` in this and every later session until *Delete the scratch
  table* in the Local root (or `DROP TABLE scratch.<name>`). `CREATE TABLE scratch.<name> AS
  SELECT …` in a Local tab does the same. A SQL notebook's cells register as `cell_1`,
  `cell_2`, … (a re-run replaces that cell's table only), so a Local tab, Diff or Explore can
  join cells. Lakehouse tables: *Query locally (no Spark)* on a table in the Lakehouse pane
  reads the Delta table straight from OneLake with your Fabric sign-in into a Local tab
  (read-only; the Spark route is unchanged). Dashboards: **Pin to dashboard** on a Local tab or
  a local Explore tab makes a tile that runs on the local engine (scratch tables and files are
  stable across sessions; a tile over a result table shows the error until that tab runs again).
  The T-SQL sugar now also resolves names case-insensitively: a bare `countryorregion` becomes
  `"countryOrRegion"` when that is a column of a local table (the engine folds bare names to
  lower case, which lakehouse and Parquet columns rarely are); each rewrite is noted in Messages.
  Agent: `local_tables {action: save_scratch, name, set?}`, `{action: remove_scratch, name}`,
  `{action: register_onelake, workspace_id, lakehouse_id, table}`; label `save locally <set>`,
  dialog `save_scratch` (`scratch name`, `scratch save`).

## 0.10.4 — 2026-10-21

- **Stylised names and symbols render.** The mathematical alphanumerics (𝓚𝓲𝔂𝓪, 𝐬𝐚𝐫𝐚𝐡, 𝙈𝙖𝙧𝙞𝙙𝙞𝙤𝙧),
  dingbats (✕ ✰ ❀) and emoji modifiers drew as boxes: the on-demand loader did not map those
  blocks to a font. They now take the Symbols pack (Segoe UI Symbol on Windows).
- **Settings › Fonts: a font manager.** A registry of downloadable packs (Noto Sans CJK,
  Noto Sans Symbols and Math, Arabic / Hebrew and neighbours, Indic scripts, Thai / Lao /
  Khmer / Myanmar, Ethiopic / Tibetan / Mongolian / Cherokee, plus Noto Sans and JetBrains
  Mono as alternative interface and editor fonts), each with its size and licence (OFL, from
  the Noto project and JetBrains), downloaded into Cobalt's data folder and loaded at startup
  ahead of any system font. The list ships with the app and refreshes from cobaltsql.org on
  request. Pick the **interface font** and the **editor and grid font** from the bundled
  defaults, an installed pack, or any font file on the computer. When text uses a script no
  font on the computer draws, a card offers the pack that covers it (Download, Settings,
  Not now, Don't suggest again; the suggestion is a setting). Agent: `fonts {action: state |
  download | remove | refresh | set_ui | set_mono | suggest}`.

## 0.10.3 — 2026-10-21

- **Non-Latin text renders.** Japanese, Chinese, Korean, Arabic, Hebrew, Indic, Thai and
  other scripts drew as boxes everywhere (the editor, the grid, the trees): egui's bundled
  fonts cover Latin, Greek and Cyrillic only. Cobalt now borrows the system's fonts on
  demand: the first time a script is drawn, its font is read from the OS font folder (Yu
  Gothic, Microsoft YaHei / JhengHei, Malgun Gothic, Segoe UI, Nirmala UI, Leelawadee UI…
  on Windows; Hiragino / PingFang / Apple SD Gothic Neo on macOS; the Noto CJK collection or
  whatever `fc-match` names on Linux) and appended to both font families as a fallback.
  Nothing loads for ASCII-only sessions; a Japanese dataset costs one font once. Kanji
  without kana follows the locale (Japanese, Traditional or Simplified Chinese glyph style);
  kana, bopomofo or hangul in the text decide outright. Agent: `state.font_packs` lists what
  was loaded.

## 0.10.2 — 2026-10-20

- **Drop files on the window.** Dragging files from the desktop onto Cobalt now opens them,
  and while they hover a card says what the drop will do with each one. A `.sql` file opens
  in a query tab of the dialect its text reads as: T-SQL (brackets, `GO`, `NOLOCK`, `DECLARE
  @`…), Spark SQL (backticks, `USING DELTA`, `LATERAL VIEW`, `LIMIT`…), or DAX / MDX
  (`EVALUATE`, `ON COLUMNS`, `$SYSTEM`); a text that does not say follows the "A click on +
  opens" setting. `.dax`, `.msdax`, `.mdx`, `.hql` and `.sparksql` name their dialect. A T-SQL
  file lands in the empty active tab (or a new tab on the active connection), a Spark file on
  the active lakehouse, a DAX file on the active model, or the model chooser opens and the file
  loads once a model is picked. Also handled: `.sqlplan` and showplan `.xml` (the plan viewer),
  `.ipynb` and Fabric `notebook-content.py` (a notebook), any other `.py` (a PySpark notebook
  with the file as one cell), `.cobalt-dash.json` and `.cobalt-explore.json`, data files
  (`.csv .tsv .txt .parquet .arrow .feather .jsonl .xlsx`, JSON arrays: the Import dialog on
  the active tab's connection), a Cobalt connections export (imported) and an Azure Data Studio
  `settings.json` (the ADS importer), a folder with a `_delta_log` (a Spark SQL tab reading the
  Delta table) and any other folder (the Files sidebar). A file that is already open is
  brought to front rather than opened twice; several files at once each go their own way.
  Agent: `drop {paths, classify?: true, hover?: true|false}`.

## 0.10.1 — 2026-10-14

- **Semantic models: the transport is a setting.** Settings › Connections › **Semantic
  models** chooses how Cobalt reaches a Power BI / Fabric model: **Auto** (the Arrow query API
  for DAX, the XMLA endpoint when the text is MDX or a `$SYSTEM` DMV), **Arrow query API**
  only, or **XMLA** for everything. It applies to every query on a model: DAX tabs, Explore,
  the model explorer, dashboard tiles. The per-tab XMLA toggle is gone; the status bar still
  names the transport the last run used, and the language label reads "DAX / MDX" whenever
  MDX can run. Azure Analysis Services and HTTP endpoints always use XMLA.
- **New DAX query, with a model chooser.** The **+** menu, the File menu and the "A click on +
  opens" setting offer *New DAX query*. With a DAX or Explore tab active the new tab inherits
  its model; otherwise a chooser lists the Fabric workspaces (signed in on the Fabric panel)
  and the saved Analysis Services endpoints on the left, their models on the right, a filter
  box, and a *Recent models* entry; *Add an endpoint…* opens the endpoint dialog from there.
- **Connection controls on DAX and Explore tabs.** The model's name on the toolbar is a button
  that opens the chooser to switch the tab to another model (Connect / Change Connection do
  the same): the new model's catalog loads, the tab is retitled, and an Explore tab's wells
  start over. An empty DAX tab shows a getting-started pane for DAX: the model and its size,
  *Choose another semantic model…*, *Explore this model*, starting-point queries that insert
  (`INFO.VIEW.TABLES()`, measures, `TOPN`, `SUMMARIZECOLUMNS`), the recent models, and tips
  that match the transport setting.
- **Explore: drag and drop.** Drag a field from the list onto Rows, Columns, Values or
  Filters (a label follows the pointer; wells that take the field are outlined, the one under
  the pointer lit; a measure dropped on Rows or Columns is refused with a note). Drag a chip
  to reorder within its well (it lands before the chip it is dropped on), to move it to another
  well (a value keeps its aggregation when it comes back), or back onto the field list to
  remove it. The sort follows a reordered value. Agent: `explore {action: "drop", field, well,
  from?, before?}`; `pointer {action: "down" | "up"}` for half a gesture.

## 0.10.0 — 2026-10-14

- **Analysis Services over XMLA, in pure Rust (slice C).** The Servers tree gains an
  **Analysis Services** root for saved XMLA endpoints: Azure Analysis Services (the Fabric
  panel's Entra sign-in, cluster resolution), SQL Server Analysis Services through its HTTP
  endpoint (`msmdpump.dll` on IIS, basic or anonymous authentication, the password in the
  keyring), and Power BI workspaces over XMLA (the official client library's handshake, found by
  decompiling it: a workload token from the Power BI service, the capacity resolved to its
  cluster; confirmed live for DAX, DMVs and MDX). Expand an endpoint
  for its models (`DBSCHEMA_CATALOGS`), click a model for the model explorer (the `TMSCHEMA_*`
  DMVs, or INFO.VIEW where the server supports it), double-click for a query tab: DAX, **MDX**
  (`Format=Tabular`, so a cellset lands in the grid with MDX unique names as columns) and the
  **`$SYSTEM` DMVs** all run through the same tab, with the same results area, Explore and
  dashboard tiles as Fabric models. The transport is plain SOAP over HTTPS (MS-SSAS: text XML
  negotiated with `X-Transport-Caps-Negotiation-Flags`, `BeginSession` / `Session` headers,
  `Cancel` in the session, the rowset's inline XSD read into Arrow batches, `_xHHHH_` names
  decoded), no .NET and no binary XML. A Power BI DAX tab has an **XMLA** toggle on its toolbar;
  the status bar names the transport in use (Arrow query API or XMLA). Test from the endpoint
  dialog connects and lists the models. Agent: `tabular_profile {action: add|list|remove|
  catalogs|test}`, `dax_query {profile, model}`, `explore {action: new, profile, model}`.

- **Explore: a pivot-table builder on semantic models (slice B).** Right-click a semantic
  model › Explore (or "Explore with this measure" on a measure) for a tab with the model's
  fields on the left and four wells: Rows, Columns, Values, Filters. Click a column to add it
  (numeric columns go to Values as a Sum, others to Rows), a measure to add it to Values;
  right-click for the other wells. Value chips choose Sum / Count / Count distinct / Average /
  Min / Max for columns; chips sort ascending or descending and move left or right; Top N and
  Subtotals are on the toolbar. Filters: is one of (a picker of the column's values, loaded
  from the model), is not one of, between, contains, starts with, in the last n days / months
  / years, blank, not blank. The DAX is generated (`SUMMARIZECOLUMNS` with `TREATAS` /
  `FILTER` tables, `ROLLUPADDISSUBTOTAL`, `TOPN`, `ORDER BY`), shown on request, copied, or
  opened in a DAX query tab to edit. The query runs on every change (Auto, or Run by hand) and
  lands in the usual results area; with a field in Columns the result shows as a matrix (a
  local pivot: row keys down, column keys across, subtotal rows set off, copy as tab-separated
  text), with Flat a click away. An Explore saves as a `.cobalt-explore.json` file (File ›
  Open and the command line open it) and pins to a dashboard: tiles gain a source, so a tile
  can query a semantic model through the Fabric panel's sign-in, and a tile pinned from Explore
  opens in Explore again. The spec (`cobalt_core::explore::ExploreSpec`) is engine-agnostic; a
  SQL emitter can follow. Agent: `explore {action: new|state|add|remove|agg|sort|top_n|
  subtotals|filter|remove_filter|run|dax|save|open|matrix}`, tab kind `explore`, `state` tabs
  carry an `explore` block with the spec, the DAX and the matrix's first rows.

- **Semantic models: DAX query tabs and the model explorer (slice A).** Power BI / Fabric
  semantic models now appear in the Fabric panel under their workspace. Double-click opens a
  DAX query tab: DAX syntax, completion from the model (tables as `'Table'`, columns after
  `'Table'[`, measures after `[`, the model's own function list, snippets), several
  `EVALUATE`s giving several result sets, Ctrl+Enter running the EVALUATE under the caret with
  the DEFINE block, the usual grid, charts, totals, find, exports, Run to File and history, a row
  cap with "Run again without the cap", Stop. Queries run through Microsoft's Arrow query API
  (`executeDaxQueries`: Arrow IPC straight into the results store, lossless types) as the
  Fabric panel's account, so a model on a Fabric or Premium capacity with Build permission is
  all it takes; Pro workspaces are refused with the reason. Click a model row for the model
  explorer: tables with columns (type, key, hidden), measures (format, expression on hover when
  the service shows it), hierarchies, relationships (cardinality, direction, active); hidden
  objects on request; double-click inserts `'Table'[Column]` / `[Measure]` into the active DAX
  tab; context menus with quick queries (Top 100 rows, Count rows, Distinct values, Column
  summary, Evaluate measure, Evaluate by a column, Define measure, Define all measures, the
  INFO.VIEW metadata). "Copy connection string" gives the `powerbi://` data source for Excel,
  SSMS, DAX Studio or Tabular Editor. New crate `cobalt-tabular` (the transport; an XMLA
  transport follows in slice C); the Power BI token audience joins the sign-in (the app
  registration needs the delegated `Dataset.Read.All` permission). Agent: `dax_query`,
  `model`, tab kind `dax`, `fabric_state` lists `semantic_models`. Design:
  `docs/design/semantic_models.md`.

## 0.9.5 — 2026-10-11

- **LakeSail: lakehouse Files for Python, `notebookutils`, and the DataFrame write guard
  (slice B).** On the LakeSail engine `/lakehouse/default/Files/...` now works for plain Python
  IO the way it does on Local Spark (fetch on first open, folder listings from OneLake, writes
  into the local mirror and pushed to OneLake in write-through), `import notebookutils` /
  `mssparkutils` resolve to the same shim (`fs` over `/lakehouse/...` and `abfss://` paths,
  `runtime.context`, `notebook.exit`, `credentials`, `variableLibrary`; `notebook.run` says it is
  Local Spark only), and the Lakehouse pane's Pull / Refresh / Remove local copy work on Sail.
  The LakeSail environment installs the base local-spark-mcp package (no pyspark, no Java) for
  these pure-Python halves, so the two engines share one implementation. A read-only session
  now refuses `df.write` to OneLake too (an `abfss://` path or a lakehouse table), not only SQL;
  in write-through `df.write.saveAsTable("dbo.t")` on a lakehouse table becomes a Delta write at
  the table's path followed by a catalog refresh, and `writeTo(...).create()` says to use
  `saveAsTable` or SQL. `notebookutils.notebook.exit(value)` ends the cell cleanly.
- **Lakehouse listings through Fabric's table API on both engines.** The Lakehouse pane and the
  Spark SQL completion catalog now list a lakehouse's tables through Fabric's own table API (one
  call per schema, however many tables; a table's columns in one call) instead of crawling
  `Tables/` over OneLake's file listing and reading every table's Delta log. The crawl stays as
  the fallback when the API is not available for a lakehouse; the session log says which reader
  answered and how long it took. The LakeSail catalog uses the same client. A request to the
  local-spark-mcp team asks the JVM worker to take this listing from Cobalt
  (`docs/requests/local-spark-mcp-0.8.2-request.md`).
- **Notebooks: parameters cell, Run with parameters, `%pip` reporting.** A Python cell's run
  menu has *Parameters cell* (Fabric's `parameters` tag; the badge shows on the cell), and the
  toolbar's *Run with parameters…* lists its `name = value` lines for editing and runs every
  cell with the changed values appended to that cell for the run only, the way Fabric's Run
  with parameters and `notebookutils.notebook.run(path, args)` do. `%pip install` / `!pip
  install` lines in a cell are no longer sent to the session: the cell reports the packages
  and *Add to runtime* puts them in the runtime's Python packages and starts the install into
  every engine environment.
- **Charts on a result set.** The Chart button next to Maximize (query tabs and Spark SQL tabs)
  turns a result set into a bar, histogram, line, area, scatter or pie chart in place of the
  grid. A histogram bins a numeric or date column (bin count from the data, or your own) and
  counts rows per bin, or sums another column, so a population's shape shows before any GROUP
  BY: 1.3 million rows bin in about 30 ms. A strip
  picks the X column (or row number), one or more numeric Y columns (or a count of rows), the
  aggregation when X repeats (sum, count, average, min, max, count distinct, or none for every
  row), top-N with an "other" bucket for categories, stacked and horizontal. The chart follows
  the grid's sort and filter and a re-run; the selection seeds X and Y; hovering shows the
  values, the legend toggles series, drag zooms and double-click resets; clicking a bar or
  point selects its rows in the grid. Copy image puts the chart on the clipboard, Save PNG…
  writes it to a file. No row budget: a 1.3-million-row result charts in about 0.2 s. The agent
  drives it with `grid {action: chart, …}` and reads `chart_state`.
- **Dashboards.** File › New Dashboard (or a server's context menu › Dashboard for its home
  page) opens a page of tiles: each tile is a query on a connection shown as a number, a chart
  or a small grid, refreshed on an interval (by hand, 30 s to 1 hour) or by Refresh now / all.
  Add tile… writes a query; a result set in any query tab pins itself through its context menu
  › Pin to dashboard…, bringing its query, connection and chart settings along. Tiles have
  their own connections and edit in place (title, query, connection, database, interval, size;
  a chart tile's settings through its sliders button). A dashboard is a `.cobalt-dash.json`
  file you can share: connections are named by profile id, name and server, resolved from the
  reader's library. The server's home page remembers its file. The agent drives it with
  `dashboard {action: new|open|home|pin|save|add_tile|update_tile|remove_tile|refresh|state}`.
- **Charts in notebook cells.** The same Chart button on a cell's result grid; the chart's
  settings live in the cell (`metadata.cobalt.charts`) so it comes back on open and after a
  re-run, and *Keep in notebook* saves it as a picture in the cell's outputs so the `.ipynb`
  shows it in Fabric, VS Code and GitHub (Cobalt re-attaches it as a live chart). Cells now
  draw `image/png` outputs they carry, so pictures from Fabric notebooks (matplotlib, plotly's
  static export) show too.
- **LakeSail Files: a one-line `open(...).write(...)` pushes to OneLake in write-through.**
  The mirror wrapper was collected before the write ran; methods taken from it now keep it
  alive and it pushes when collected.
- **Find in results searches the whole result set.** The scan used to stop silently after
  200,000 cells (a 29-column, 1.3-million-row result was searched to row ~7,000). It now runs on
  a thread over every visible cell, matches appear as they are found with the first one selected
  at once, and the status reads "n of m · scanning k%" until the scan is done and "No matches"
  only then. Changing the text, an option or the sort / filter restarts it.

## 0.9.4 — 2026-10-10

- **One Fabric package roster for both engines, from local-spark-mcp 0.8.0.** The
  local-spark-mcp team answered Cobalt's advisory with 0.8.0: every runtime profile now carries
  a curated roster of Fabric's notebook-facing Python packages (56 for fabric-2.0, 57 for
  fabric-1.3, at Fabric's versions, from Microsoft's published environment files at a recorded
  commit), opt-in, in a machine-readable manifest. Cobalt now reads the rosters from that
  manifest (a copy of the package's `profiles.json` at the pinned tag, which also replaces the
  profile pins Cobalt kept by hand) instead of its own 34-package list. Settings › Spark runtime:
  on Local Spark a **Fabric packages** checkbox installs the profile's roster into its
  environment (Install, Reinstall / update and Install Python packages all honour it); on LakeSail
  the roster picker offers both profiles' rosters. The status line counts the packages at
  Fabric's version and names the ones at another version and the ones that would not install
  here. Where a Fabric pin has no wheel for the environment's Python (fabric-2.0's scipy on
  Python 3.11), the manifest's platform fallback is installed instead and the status says
  "platform fallback" rather than counting it as drift. On LakeSail the roster leaves out
  protobuf (Fabric 2.0's 5.29.6 would stop the PySpark Connect client loading; Sail keeps its own
  6.33 line) and the engine's own pins are re-asserted after a roster install. The pin moves to
  local-spark-mcp 0.8.1 (additive, worker protocol 2).

## 0.9.3 — 2026-10-09

- **LakeSail: Fabric packages.** Settings › Spark runtime › Fabric packages (LakeSail only):
  *None* or *fabric-2.0*, a roster of the Python packages Fabric Runtime 2.0 ships, at Fabric's
  versions, taken from Microsoft's published environment file; Install adds them to the
  LakeSail environment, skipping and naming any without a wheel for this machine. Java, Spark
  and Delta stay Sail's own. The status line says how many of the roster are in.
- **Nested columns (struct, array, map).** A table with such columns failed on both engines
  ("Casting from Struct … to LargeUtf8 not supported" on Local Spark, "Struct type missing
  'fields' array" on LakeSail). The grid now renders nested values as text the way Arrow
  prints them, and the LakeSail catalog takes a table's exact Spark schema from its Delta log
  (Fabric's table API only says "struct"), so nested types reach Sail whole.
- The workspace list in the lakehouse button scrolls (a tenant with dozens of workspaces ran
  off the screen).
- An advisory for the local-spark-mcp team on carrying Fabric's Python packages in the JVM
  engine's profiles too: `docs/requests/local-spark-mcp-fabric-packages.md`.

## 0.9.2 — 2026-10-09

- Settings › Spark runtime: switching the Engine row re-reads the components of that engine at once (without saving), so the readout never shows the other engine's install state.
- Settings › Libraries installs Python packages into every installed engine environment (Local Spark and LakeSail), so a wheel added for one engine is importable on the other; the status column reads the selected engine's environment. Before, LakeSail sessions never saw the packages.
- A notebook cell that starts with `%%sql` (or `%%pyspark`) runs as that language whatever the
  cell's language dropdown says, as on Fabric; before, a cell marked PySpark sent the magic to
  IPython ("Cell magic `%%sql` not found").

## 0.9.1 — 2026-10-09

- **LakeSail: the lakehouse catalog comes from Fabric, nothing is mounted.** Cobalt now serves
  Sail a Unity-compatible catalog on loopback, backed by Fabric's own OneLake table API: one call
  lists a lakehouse's schemas, one lists a schema's tables, one fetches a table's columns the
  first time a statement names it, all cached for the session and shared by every tab and
  notebook. A lakehouse with thousands of tables is ready as soon as the session is; `SHOW
  TABLES` is instant; Spark type names are normalised so every table loads (the gap in Sail's
  own OneLake catalog); `DROP TABLE` through the catalog is refused instead of deleting the
  OneLake folder; in write-through mode `CREATE TABLE` lands under `Tables/<schema>/<name>`.
  Plain lakehouses expose their tables as `<lakehouse>.dbo.<table>`, as Fabric reports them.
  The Lakehouse pane's Refresh forgets the cached listing of that lakehouse.

## 0.9.0 — 2026-10-09

- **LakeSail as a second Spark engine (experimental).** Settings › Spark runtime › Engine (also
  the Spark menu › Engine and the notebook kernel picker) chooses between *Local Spark (JVM)* —
  local-spark-mcp on a Fabric runtime profile, as before — and *LakeSail*: Sail 0.7.2, a Rust
  Spark Connect server with no Java, installed as one Python environment (about 250 MB, a
  minute) that starts in seconds. Spark SQL query tabs, notebooks (PySpark and `%%sql` cells,
  `display`, Stop) and the Lakehouse pane run on either; switching restarts the session. On
  LakeSail, lakehouse tables are read straight from OneLake with the signed-in account's token
  and mounted on first use; sessions are read-only by default or write-through (INSERT / UPDATE /
  DELETE / MERGE reach OneLake); there is no sandbox clone, no `notebookutils` and no shadows
  yet, and the UI says so. Design: `docs/design/lakesail_runtime.md`; findings for the Sail
  team: `docs/requests/lakesail-0.7.2.md`.
- **Updates install themselves.** When a newer release is found (Help › Check for updates, or
  the start-up check), "Download and install" fetches the installer for this machine, checks
  it against the release's SHA256SUMS, closes Cobalt and runs it; "Install when I close Cobalt"
  does the same at exit; the download page stays a click away.
- **Tabs.** Right-click › Close others (and the new Close all) now close every other tab,
  asking once for the ones with unsaved changes instead of silently skipping them. The + on
  the tab strip has a menu (and a right-click) for a query, a Spark SQL query or a notebook, and
  which one a plain click opens is a choice in that menu.
- **Dialog buttons answer to their letter alone**: S / N / C in the "Unsaved changes"
  dialog, no Alt needed (Alt still works; typing in a text field is never intercepted).
- **Ctrl+Enter runs the selection** when there is one (like F5); without a selection it runs
  the statement under the caret as before.
- The column filter window uses the same window chrome as the rest of the app.
- The "Search commands" button on the menu bar opens the command palette (it used to close
  itself at once).

## 0.8.3 — 2026-10-08

- **A Spark menu on the menu bar.** Start, restart, stop and interrupt the local Spark session,
  open its log and the Lakehouse shadows, reach the runtime settings, start a Spark SQL query
  or show the Lakehouse pane, whatever tab is open and whether or not the session is up. The
  status bar's Spark entry is now a readout only (its right-click menu moved here).
- **Getting to a lakehouse from a new Spark SQL tab.** File → New Spark SQL Query asks for the
  workspace and lakehouse when there is nothing to inherit; the tab keeps its toolbar while the
  getting-started pane is shown, and that pane is now about Spark: choose or change the
  lakehouse, the lakehouses you have used, the session state, Spark tips. A lakehouse's
  context menu on the Fabric panel has "New Spark SQL query". "Connect this tab" on a Spark tab
  opens the picker.
- The arrow character the UI font lacks is no longer used in buttons and messages
  ("Settings › Editor" instead of a box).

## 0.8.2 — 2026-10-08

- The changelog window substitutes the one arrow character the UI font lacks, so
  "Settings › Editor" no longer shows a box.
- **Spark SQL tabs: plans, Parse, completion, Spark syntax, a lakehouse picker.** Est. plan
  shows `EXPLAIN EXTENDED` of the selection or the statement under the caret in the Plan tab
  (parsed, analyzed, optimized and physical sections, copyable); Parse analyzes every
  statement without running anything and names the first one that fails. Completion knows the
  lakehouse: tables, schemas and columns (read from the tables' Delta logs, no session
  needed), with backtick quoting where a name needs it. The editor highlights Spark SQL:
  backtick identifiers, `"text"` strings, Spark keywords and functions (SQL cells on the Spark
  kernel too). A capped result offers "Run again without the cap". Servers → Local Spark →
  "Choose a lakehouse…" and the tab's lakehouse chip open a workspace / lakehouse picker. A
  notebook SQL cell's run menu has "Open in a Spark SQL tab".
- **local-spark-mcp 0.7.0 is the new pin: Spark SQL tabs stream.** Each statement of a Spark
  SQL tab runs through the worker's `run_sql` and its rows arrive in batches, so the grid fills
  while the query runs and Run to File streams every row without holding the result in memory.
  `INSERT`, `UPDATE`, `DELETE`, `MERGE` and `CREATE TABLE … AS` report "(n rows affected)", a
  merge with its inserted / updated / deleted split. `SHOW TABLES` on a lakehouse lists every
  table, not only the ones the session touched. Errors name the failing statement.
- **Spark SQL query tabs.** A query tab that runs on the local Spark session instead of a
  connection: Servers → *Local Spark* lists the lakehouses bound to open notebooks and tabs,
  pinned on the Fabric panel, or used before; double-click one for `SparkSQL_1 · test`, or
  use File → New Spark SQL Query. The tab's toolbar has the session chip (start, stop,
  restart, interrupt, log) and the lakehouse chip (workspace, default lakehouse, write mode),
  like a Spark notebook. Run (all, selection, current statement) runs every statement in the
  tab's own context: each statement that returns rows is a result set in the normal grid,
  statements without rows report "Statement n completed", a failing statement ends the run
  with Spark's analysis message as one line, Cancel interrupts the Spark jobs. Run to File
  writes the collected rows to any export target; history records the run under *Local Spark*;
  the Lakehouse pane follows the tab and inserts a `SELECT` for a table; hot exit restores the
  tab with its binding. Not yet: execution plans, Parse, fetch-more on the row cap (the cap is
  Settings → Notebooks).
- **local-spark-mcp 0.6.6 is the new pin.** In a context whose default lakehouse is
  schema-enabled, the lakehouse is the current catalog as on Fabric, so `publicholidays`,
  `dbo.publicholidays` and `test.dbo.publicholidays` all resolve. Settings → Spark runtime
  offers the update.
- **`%%sql` cells work again on the local Spark kernel.** Since notebooks got their own
  contexts, the SQL helper was only defined in the worker's shared namespace, so a `%%sql`
  cell (or a cell switched to SQL) failed with "`__cobalt_sql` is not defined". The helpers are
  now installed in every context. A failing SQL cell shows the Spark analysis message as one
  error line instead of the Python traceback and the Java stack.
- **The editor caret blinks over Remote Desktop.** 0.8.1 made it visible there, but blinking
  still waited for a window-focus signal that Remote Desktop sessions never deliver; the
  signal is now trusted only once it has been seen in the session.
- Release builds restore a dependency cache warmed on the main branch, so tag builds no
  longer compile every dependency from scratch.
- Code quality: the workspace builds without compiler or clippy warnings in both the
  release and the agent configuration (dead code removed, agent-only paths gated behind the
  feature, the top-operations table in the plan viewer now sorts by Object when that column
  is chosen, the crates declare the 1.85 minimum Rust version).

## 0.8.1 — 2026-10-07

- **Updating over an installed version no longer walks you through the old uninstaller.** The
  Windows installer still asks once whether to remove the previous version; after that the
  previous uninstaller runs silently.
- **No more console flashes on Windows.** The one remaining subprocess started without the
  no-window flag (the `uv --version` probe the runtime page and the session start run) has it.
- **The editor caret shows over Remote Desktop.** It followed the OS window's focus flag,
  which RDP sessions (and the software renderer) can leave unset while you type; it now
  follows the editor's own focus and merely stops blinking when the window is in the background.
- **Brackets and quotes behave like VS Code.** With text selected, typing `(` `[` `{` `'` `"` or
  `` ` `` wraps the selection instead of replacing it, at every cursor, and keeps the selection
  on the wrapped text so a second bracket wraps again (`[` is handy for T-SQL identifiers). With
  nothing selected, typing an opener inserts its partner with the caret between — not before a
  word character, and quotes neither right after a word nor inside an open string — typing the
  closer over the inserted one steps past it, and Backspace inside an empty pair removes both.
  Both behaviours are on by default and have switches under Settings → Editor (the old
  "auto-close brackets" setting now does something).
- **Help → What's New shows the changelog in the app.** The copy bundled with the build opens
  at once; the latest from GitHub replaces it when the fetch comes back (with a note either
  way), rendered as Markdown with Refresh and Open on GitHub.
- **Settings tab labels are left-aligned.**
- **The Spark runtime button says what it will do.** "Update Spark to 0.6.4" when only the
  local-spark-mcp package is behind the pin, "Install for me" when something is missing,
  "Reinstall / update" otherwise; the tooltip lists what is kept (uv, Python, the JDK and the
  environment are reused when present) and what is fetched, and the step labels say "Checking …
  (installed only if missing)". This is what the install always did; it just never said so.

## 0.8.0 — 2026-10-07

- **Every notebook gets its own Spark context.** With local-spark-mcp 0.5.0 (the new runtime pin)
  each notebook runs in its own context inside the one local Spark session: its own variables
  and imports, temp views, SQL settings, current database and UDFs, while tables, lakehouse
  clones, cached data and jars are shared. Two notebooks no longer step on each other's `df`, and
  a notebook's **default lakehouse is its own** — two notebooks bound to different lakehouses
  share one session with no restart. The context is created on the notebook's first run and
  released when the notebook closes; the session keeps running.
- **A notebook from another workspace attaches to the running session** instead of asking for a
  restart (`register_lakehouse`, 0.4.3): its lakehouses join the session's catalog, the kernel
  chip shows "+1" workspace, and a lakehouse whose name clashes with one already attached is
  reported rather than replaced. Only a different write mode, or a lakehouse on a session that
  was started without one, still needs a restart, and the chip says which.
- **Spark jobs are named after the cell.** The cell's first line goes to the worker as the job
  description (0.4.3), so `status` and the Spark UI say what is running.
- **Session lifecycle you can set** (Settings → Notebooks & Spark → Session lifecycle). *Start
  the session*: when a Spark notebook opens (default — the session comes up in the background
  while you read, so the first cell is instant), when Cobalt starts, or only when a cell runs.
  *End the session*: after N idle minutes (default 60, a toast says so), only when you stop it,
  or when the last Spark notebook closes. Closing a notebook never stops the session on its own;
  the status bar and the kernel menu show how many notebooks are attached. A session nobody has
  used yet (an early start, say) is rebound on the spot when a notebook binds a lakehouse or runs
  with one, with the queued cell carried over, so no restart hint appears for it.
- **Per-lakehouse policies, remembered.** The lakehouse button now sets, for that lakehouse
  wherever a session attaches it: *Preload* nothing / the tables used in earlier sessions / all
  tables, and *Keep clones between sessions* (the shallow clones stay on disk and are reused
  next time). The per-notebook preload checkbox is gone; an old notebook that had it ticked
  behaves as "all tables" for its default lakehouse until the policy is set.
- **Lakehouse pane.** A new sidebar (View → Show Lakehouse Pane, or the lakehouse button on a
  notebook) for the active Spark notebook's lakehouse, like the Fabric notebook's left pane:
  **Tables**, grouped by schema, with the session's clone state (cloned / written, with the
  clone time) and Clone now / Discard clone / Rewind on each; **Files**, listed live from OneLake
  with sizes, folders opening on demand, nothing synced — Pull to local puts a folder or file in
  the mirror for native readers, Remove local copy drops it, and the pane shows how much is
  local. Double-click a table or file (or right-click → Insert) for a PySpark cell that reads
  it; drag a name into a cell. A picker switches between the workspace's lakehouses and can make
  one the notebook's default. Known issue: local-spark-mcp 0.6.2's `shadow_status` lists no
  clones (reported upstream), so the "cloned / written" markers and the Shadows window stay empty
  until the next worker release; the clones themselves work.
- **Notebook cells stay still.** The cell header (cell type, language, position controls) is
  always visible instead of appearing on hover, so moving the mouse over a notebook no longer
  makes cells jump.
- **Lakehouse Files without syncing** (local-spark-mcp 0.6.4, the new pin). Spark's relative
  `Files/…` is the notebook's default lakehouse on OneLake, streamed with your token; nothing is
  copied, and in sandbox or read-only mode a Spark write under `Files/` is refused before it
  reaches OneLake. Python's Fabric path `/lakehouse/default/Files/…` works too: a file is fetched
  the first time it is opened, folders are listed from OneLake, and each notebook sees its own
  lakehouse. Native readers that open files from C (DuckDB, Arrow files) still need the folder
  pulled with `sync_files` first, and the error says so. Settings → Notebooks & Spark →
  Lakehouse Files switches back to the full local mirror; the Spark runtime page shows the
  mirror's size with a Clear button. `notebookutils.fs` has Fabric's full surface in cells
  (`ls`, `exists`, `mkdirs`, `rm`, `cp`, `mv`, `put`, `head`, `append`, mounts) on both
  `abfss://` and `/lakehouse/…` paths; writes to OneLake need write-through.
- Spark jobs are grouped under the notebook's title (context names, 0.5.1), and closing a
  notebook whose cell is running interrupts it and releases its context.
- Agent: `kernel` state carries `features`, `contexts`, `idle_s` and `last_call`;
  `kernel {action: call, method, params}` runs any worker method; `notebook set_lakehouse`
  takes `preload_policy` (`none|last|all`) and `keep_clones`; `settings {set: {...}}`.

## 0.7.4 — 2026-10-06

- **Fixed: "Start session" did nothing.** Starting (or restarting) the local Spark session from
  the notebook toolbar's kernel menu or the status bar queued a blank placeholder cell to kick
  the session off, and the queue pump silently dropped it, so nothing started and nothing was
  logged. Start, Restart and Stop-then-Start now go through the same session-start path the
  first cell uses, lakehouse binding and OneLake token included, without needing a cell.

## 0.7.3 — 2026-10-06

- **local-spark-mcp 0.4.2: Stop interrupts the cell, the session survives.** The runtime pin moves
  to 0.4.2 (protocol 2). Stop on a running Spark cell now sends `interrupt` on the worker's new
  control socket: Spark jobs are cancelled within seconds, the cell ends as *cancelled* with what
  it printed so far plus "Interrupted (Spark jobs cancelled)", and the session, its namespace and
  its lakehouse clones stay. Stop again while that is pending ends the session (for a cell stuck
  in pure Python, which Windows cannot interrupt mid-call). Cell output **streams** as the cell
  runs instead of arriving at the end. Replies are checked against their request id on both
  sockets; a mismatch restarts the worker instead of misattributing results. The environment is
  brought to 0.4.2 by "Reinstall / update" on the Spark runtime page; on an older environment
  Stop keeps killing the worker and the session log says why.
- **DataFrames arrive natively.** `display(df)`, a bare DataFrame or pandas frame as a cell's last
  expression, and `%%sql` results come back as Arrow attached to the worker's reply; the hook
  Cobalt used to install into the session (IPC files under the runtime folder plus a marker
  line) is gone on 0.4.1, kept only for older environments. The row cap for all three is
  Settings → Notebooks → "Rows a Spark DataFrame brings back" (`display(df, limit=N)` overrides).
- **Schema-enabled lakehouses in Spark cells.** A lakehouse whose tables live in schema folders
  gets a catalog named after it, so `test.dbo.publicholidays`, `SHOW TABLES IN test.dbo` and
  `USE test` work as in a Fabric notebook; an unqualified `publicholidays` resolves to the default
  schema of the default lakehouse, and tables at the top level stay `test.<table>` (0.4.1 shipped
  the catalog, 0.4.2 made every table of such a lakehouse materialize with it in place).
- **Fixed: worker sockets were non-blocking on Windows.** An accepted socket inherits the
  listener's non-blocking mode there, so the wait for a cell's reply spun instead of blocking and
  the interrupt acknowledgement was reported as a timeout the moment it was sent (the cell was
  still cancelled). Both sockets block now; the acknowledgement arrives in milliseconds.
- **Preload is the worker's again.** Cobalt's own token endpoint now also serves the Fabric API
  scope on request, so the worker lists a lakehouse's tables through its own OneLake filesystem
  (schema folders included) and clones them in parallel with no credential of its own; the
  Shadows window polls its progress on the control socket while cells run.
- **local-spark-mcp 0.3.5.** The runtime pin moves to 0.3.5, which shipped most of Cobalt's
  requests: user jars and Maven coordinates now go to the session as `extra_jars` and
  `extra_packages` (Ivy resolves Maven packages with their dependencies, so a coordinate alone
  is enough), replacing the classpath workaround and the single-artifact download; the
  Libraries page's install step is for Python packages only. The package's own **healthcheck**
  runs on the Spark runtime page (versions, profile, JDK and winutils verdicts, catalog jar).
  `init` passes the profile so a mismatched environment is refused with a clear message.
  **Preload**: a lakehouse binding can ask for the default lakehouse's tables to be cloned in the
  background right after the session starts; the Shadows window shows the progress. Per-table
  **Discard** in the Shadows window uses the new per-table call instead of a rewind. "Reinstall / update" on the
  runtime page brings an existing environment to 0.3.5.
- **Cell run queue, visible and cancellable.** Running several cells (Run all, Run cells above,
  Shift+Enter in a row) queues them in notebook order; a waiting cell shows an hourglass in place
  of its play button, and clicking it (or "Cancel queued run" in the cell's menu) takes the cell
  back to inert. A running cell's button is Stop.
- **Per-cell run menu** (the small chevron under the play button): Run cell, Run selected code,
  Run all above this cell, Run this cell and all below.
- **Ctrl+Shift+Enter runs the selected code** in the focused cell (the whole cell when nothing is
  selected); the cell's source is untouched and its outputs show the selection's result. Ctrl+Enter
  runs the focused cell as before. In a query tab Ctrl+Shift+Enter runs the selection.
  Agent: `notebook {action: dequeue, index}`, `notebook {action: run_selection, index?, selection?}`.
- **PySpark cells are highlighted as Python**, not T-SQL: `#` comments (an apostrophe in one no
  longer opens a string that swallows the rest of the cell), string prefixes and triple quotes,
  numbers, keywords, common builtins (`spark`, `display`, `F`, `T`…), decorators and `%magics`.
  SQL completion and current-statement tracking stay on SQL cells; Markdown cells edit as plain
  text; Toggle Line Comment uses `#` in Python cells.

## 0.7.2 — 2026-10-06

- **Libraries for the Spark environment** (Settings → Notebooks & Spark → Libraries). Python
  packages as PyPI requirement specs or wheel files, installed into the runtime's environment
  with uv and importable in Spark sessions; Java libraries as jar files or Maven coordinates
  (`group:artifact:version`, fetched from Maven Central into the runtime folder), put on the Spark
  classpath when a session starts. The page shows what is installed or fetched; **Install
  libraries** saves the lists and runs the job with a log. Maven coordinates bring only the
  artifact itself — add its dependencies too.
- **Opening a notebook from Fabric shows a tab at once** with a spinner and the item's name while
  the definition is fetched; the explorer row spins too. A failed fetch stays in the tab with the
  reason, Retry and Close instead of a toast.
- **Session menu on the notebook toolbar.** The Local Spark chip's menu now manages the session —
  Start or Restart, Stop, Interrupt the running cell, Session log, Lakehouse shadows — alongside
  the kernel choice. The status-bar entry keeps the same menu.
- Agent: `runtime {action: libraries}`.

## 0.7.1 — 2026-10-06

- **Permissions that grow with the app.** A sign-in only ever carries the permissions consented
  at the time, so a refresh token from an older Cobalt could never pick up a permission the app
  registration gained later (Item.ReadWrite.All for notebooks was the first). The Fabric panel now
  checks the token's scopes against what Cobalt needs and shows a banner naming the missing ones
  with **Grant permissions…**, which runs the browser flow with `prompt=consent` so Entra shows the
  permissions screen again. Any 403 InsufficientScopes from Fabric raises the same banner, and the
  error toasts point at it. When a tenant requires an administrator to approve, the banner offers
  the admin-consent link to copy. **Sign out** now forgets the account for real (refresh token and
  cached tokens), and the sign-in after it always goes through the browser with the account
  picker. Agent: `fabric {action: sign_in|sign_out|grant|refresh}`, `fabric_scopes` reports
  `missing`.
- **Settings reorganised** into pages — Appearance, Editor, Query execution, Results & export,
  Connections, Notebooks & Spark, Keyboard, Advanced — with a navigation list on the left; "Reset
  this page to defaults" replaces the all-or-nothing reset; the last page is remembered.
- **Window chrome.** Secondary windows (Settings, cell viewer, column profile, session log,
  lakehouse shadows, About, shortcuts) share one look: a flat left-aligned title bar with a plain
  close button, rounded corners and a soft shadow, instead of egui's collapsible window with the
  centred title and triangle. Menus and popups got the softer shadow too.

## 0.7.0 — 2026-10-06 — Notebooks and local Spark

The notebooks release (`docs/design/notebooks_roadmap.md`, D009), built as three slates and
shipped together: SQL notebooks and the Cobalt-managed local Spark runtime, PySpark cells on
that runtime, and OneLake-bound sessions with Fabric notebooks in the explorer.

### SQL notebooks and the Spark runtime

- **Notebooks**: File → New Notebook (Ctrl+Shift+N), or open any `.ipynb` (Azure Data Studio SQL
  notebooks and Fabric notebooks included) or a Fabric Git `notebook-content.py`. Markdown cells
  render in place (double-click or Enter to edit, Shift+Enter to render); SQL cells use the Cobalt
  editor (IntelliSense against the tab's connection, multi-cursor, snippets) and run through the
  tab's connection with the full result grid under each cell: sort/filter, copy, find, profile
  columns, Save results as…, Save as table, Open in Excel, open in its own tab. Run cell
  (Ctrl+Enter), run and advance (Shift+Enter), run and insert (Alt+Enter), Run all (F5), Run cells
  above; a failing cell stops the queue. Jupyter's command-mode keys: ↑/↓, Enter, A, B, M, Y, D D,
  Z (undo delete). Outputs are saved in the file — an Arrow payload (Settings → Notebooks → rows
  per result set) plus HTML/Markdown/text previews — so grids come back on reopen and other tools
  still render something. Notebooks take part in hot exit, the Files sidebar (plus "New notebook
  here"), the command line and the `.ipynb` file association. Export as an HTML page or Markdown
  with results embedded.
- **Spark runtime (Settings → Spark runtime)**: Cobalt provisions a local Spark matching a Fabric
  runtime (`fabric-2.0` = Spark 4.1.1 / Delta 4.2.0 / Python 3.13, or `fabric-1.3`) into its own
  app-data folder: a pinned `uv`, a uv-managed Python (3.11 on Windows, SPARK-53759), a virtual
  environment with `local-spark-mcp` and its pyspark/delta-spark, and Microsoft Build of OpenJDK
  (or Temurin) — never Oracle. "Use what I have" adopts a JDK or uv already on the machine; every
  download is SHA-256 checked and resumable; a first Spark session pre-warms the Delta/Hadoop jars
  into a local Ivy cache; the smoke test runs `SELECT 1` through local-spark-mcp's worker protocol.
  Re-check, Remove runtime, log file. Nothing is downloaded until you click Install.
- Internals: new crates `cobalt-notebook` (nbformat 4 + Fabric metadata, Git `.py` form, HTML/MD
  export) and `cobalt-runtime` (manifest, detection, provisioning, worker protocol client); the
  editor widget is now hosted (`EditorHost`) so a query tab and a notebook cell share one editor.
  Agent verbs `notebook {…}` and `runtime {…}`; `state` tabs carry `kind` and `cells`.

### PySpark cells on the local Spark kernel

- **Local Spark kernel**: a notebook's kernel button (toolbar, right) now offers *Local Spark*
  next to the tab's connection; PySpark notebooks pick it by default. Code cells run on the
  runtime from Settings → Spark runtime through local-spark-mcp's worker: Python cells via
  `run_code` with a persistent IPython namespace (`spark`, `F`, `T`, `notebookutils`…), SQL and
  `%%sql` cells via `spark.sql` (several statements per cell; the last one is shown). The first
  cell starts the session (about 25 s here) and the status bar shows it: version, uptime, running;
  click for restart / stop / the session log (Spark, py4j and Ivy output). Query menu: Restart /
  Stop Local Spark Session, Local Spark Session Log.
- **DataFrames in the grid**: `display(df)`, a bare DataFrame expression, pandas DataFrames and
  `%%sql` results arrive as Arrow (typed, not JSON rows) and open in the normal results grid with
  everything that implies (sort/filter, copy, exports, Save as table…). `display()` shows 1,000 rows
  like Fabric unless given `limit=`; bare expressions and `%%sql` use Settings → Notebooks → "Rows a
  Spark DataFrame brings back" (10,000). Outputs save into the `.ipynb` like SQL results.
- **Errors and output**: stdout, stderr (Spark log noise filtered), IPython's traceback for the
  failing line, and a failing cell stops the queue. Stop / Alt+C interrupts the running cell — the
  worker protocol has no interrupt yet, so the session is killed and the next cell starts a fresh
  one (asked of local-spark-mcp in `docs/requests/local-spark-mcp.md`).
- Agent: `kernel {action: status|start|stop|restart|interrupt|log}`, `notebook set_kernel`,
  `state.kernel`.

### OneLake-bound sessions, shadows and Fabric notebooks

- **Lakehouse-bound Spark sessions.** A notebook on the Local Spark kernel can be bound to a
  Fabric workspace, a default lakehouse and a write mode (lakehouse button on the toolbar;
  Fabric notebooks pick it up from their metadata and write it back). The session registers every
  lakehouse in the workspace as a Spark database, so `test.sales_import` or `spark.table(...)`
  just work; OneLake is read through a token endpoint inside Cobalt that serves the signed-in
  Fabric account's storage token to the JVM (loopback only, per-start secret, no `az login`).
  The first touch of a table makes a Delta **shallow clone** under the runtime folder:
  **Sandbox** (default) reads and writes the clone and never touches OneLake; **Read only**
  refuses writes; **Write through** makes tables external OneLake tables so writes land in the
  lakehouse. A session keeps its binding until restarted; the toolbar warns when a notebook's
  binding differs and offers the restart.
- **Lakehouse shadows** (kernel menu, Query → Lakehouse Shadows…, or the lakehouse button): the
  clones in the running session with their state (read / written) and version; Discard all,
  Discard written, per-table Discard and Rewind to the clone's first version.
- **Fabric notebooks in the explorer.** Workspaces list their Notebook items; double-click opens
  one bound to the item (Save writes back after a confirmation through `updateDefinition`; Save
  As… makes a local copy and detaches), "Open a copy" opens it detached, plus Open in Fabric
  portal. Both the `.ipynb` and the Git `.py` definition forms are read. Needs the delegated
  permission `Item.ReadWrite.All` on the app registration (reading and writing item definitions);
  listing works with `Item.Read.All`, and the error says what to add when the scope is missing.
- Fabric client: generic item listing, POST with long-running-operation polling,
  `getDefinition` / `updateDefinition` / create notebook. Agent: `fabric_notebooks`,
  `notebook {open_fabric|save_fabric|set_lakehouse}`, `shadows`, `fabric_scopes`; `state.toasts`.

### Polish

- **Modal hotkeys**: the confirmation dialogs (unsaved changes, save to Fabric, delete
  connection/group, read-only guard) take Windows-style mnemonics — the underlined letter with
  Alt (Alt+S Save, Alt+N Don't save, Alt+D Delete, Alt+R Run anyway), Enter for the default
  action where it is safe (Save), Esc for Cancel — so closing a stack of dirty tabs is
  Ctrl+W, Alt+N, Ctrl+W, Alt+N.
- Reopen Closed Tab (Ctrl+Shift+T) brings a notebook back as a notebook, and a notebook opened
  from Fabric keeps its item binding across hot exit and reopen.
- A result grid in a notebook cell no longer paints over the tab strip and toolbar when the
  notebook is scrolled past it (the grid is clipped to the notebook's viewport; the same clip
  applies to the results pane). A notebook bound to a lakehouse resolves the workspace and
  lakehouse names itself instead of showing ids until the Fabric panel is opened. Agent:
  `pointer {action: scroll, x, y, dy}`.
- Notebook cell layout: the editor is a bordered box whose line-number band ends with the code
  (it used to spill into the output), and outputs sit in an indented block under it with a rule
  on the left — consecutive lines of PRINT/stdout as one text block, errors as a red block, result
  grids below with their row count and timing.


## 0.6.1 — 2026-10-05

- **Ctrl+F follows the focus**: with a result grid focused (click into it) Ctrl+F opens Find in
  results; in the editor it opens the editor's find bar as before. Find in results is also on the
  results toolbar and in the grid's context menu, so it is discoverable without the palette.

## 0.6.0 — 2026-10-05

The remaining V1.x backlog, plus two V2 items that fit:

- **Results**: the find bar gained *match case*, *whole word* and *regular expression* toggles, a
  live match count, Shift+Enter for the previous match, and every match is highlighted in the
  grid. A **totals row** (grid context menu → Totals row: Sum, Avg, Min, Max, Count or Distinct)
  sits under the headers and follows filters and new rows. **Profile columns** (toolbar, context
  menu, Results menu) opens a window with nulls, distinct, min/max/avg, top values and a
  distribution bar per column.
- **Editor**: drag a table, view or procedure from the Servers tree into the editor to insert its
  bracketed name at the drop point. **Format document** now follows Settings → Editor (keyword
  case, indent, blank lines between statements).
- **Execution**: the full session SET surface — ANSI_NULLS, ANSI_PADDING, ANSI_WARNINGS,
  QUOTED_IDENTIFIER, CONCAT_NULL_YIELDS_NULL, NUMERIC_ROUNDABORT, IMPLICIT_TRANSACTIONS,
  LOCK_TIMEOUT and DEADLOCK_PRIORITY — as tri-state options per tab (Query → Execution options)
  with defaults in Settings; "(default)" leaves the server's setting alone.
- **Query shortcuts** (Settings → Query shortcuts): Alt+F1 runs `sp_help` on the selection or the
  word at the caret, Ctrl+1 `sp_who`, Ctrl+2 `sp_lock`, Ctrl+3 `sp_helptext`; add your own with
  `{sel}` as the placeholder.
- **Editable keyboard shortcuts** (Settings → Keyboard shortcuts): every command's binding can be
  changed or cleared; invalid combinations are flagged, Reset restores the default.
- **Files sidebar** (left rail, View → Show Files): open a folder of .sql files and browse it as a
  tree; click opens, right-click reveals in the file manager or creates a new file; the folder is
  remembered.
- **Getting-started pane** beside a fresh empty query tab: connect, open, import, Fabric, recent
  connections, tips; hide it from the pane or Settings → Appearance; Help → Welcome brings it
  back. Optional **SPID in tab titles** (Settings → Appearance).
- **Plan viewer**: a *Highlight by* choice colours operators by cost, estimated rows, actual rows,
  elapsed time or logical reads, and *Tree* shows the operator tree as indented text with the key
  numbers (click selects the node; Find node highlights there too).
- **Authentication**: Entra service principals can use a **certificate** (a PEM with the
  certificate and its unencrypted RSA key; the client assertion is signed locally) instead of a
  secret, and a new **Managed identity** method takes a token from the Azure instance metadata
  service or the App Service identity endpoint (system- or user-assigned). Connection strings with
  `Authentication=Active Directory Managed Identity` map to it. Neither could be exercised against
  a live tenant from the dev box; the assertion builder and PEM parser are unit-tested.
- Dev: agent verbs `grid {totals|profile|find|find_state}`, `files_root`, `plan_view`.

## 0.5.0 — 2026-10-01

- **Save results as table** (grid context menu, results toolbar, Results menu): load a result set
  — or the selected cells — into a new or existing table on the database of *any connected tab*,
  not only the one the query ran on, so results can be copied across servers (prod → scratch,
  SQL Server → Fabric). Same dialog as Import Data: edit names and types, create or append, one
  transaction with progress and cancel. Agent: `results_to_table {table, schema?, existing?,
  target?}`.
- **Selection summary in the status bar**: select two or more cells and the status bar shows
  Count, and for numeric cells Sum, Avg, Min and Max, plus Distinct and Null counts (first 200,000
  cells).
- **Snippets with tab stops, and your own snippets.** Accepting a snippet (e.g. `sel`, `cte`)
  selects its first placeholder; Tab and Shift+Tab walk the placeholders, Escape leaves. A
  `snippets.toml` next to settings.toml (a commented template is created) adds your own, with the
  same `${1:placeholder}` / `$0` syntax, reloaded when the file changes. Suggestions do not pop up
  while placeholders are being filled in (Ctrl+Space still works).
- Editor: toggle comment, block comment and Run selection apply to every cursor (Run selection
  runs all selected ranges in document order); **keyboard column selection** with
  Ctrl+Shift+Alt+arrows; a "No more matches" notice when Ctrl+D runs out.
- Object explorer: **Filter…** on the Tables/Views/Procedures/… folders (context menu) narrows a
  single folder by name or schema, with "n of m" in the folder row; **Group objects by schema**
  (server context menu) nests a folder's objects under one row per schema.
- Describe hover shows the table's **row count and reserved size** (from the partition stats).
- Results: **Open in Excel** (toolbar, context menu, Results menu) writes a temporary .xlsx and
  opens it with the default app.
- **Import Data from File can write to any export target.** The Import dialog has a Destination
  choice: a table in the tab's database (bulk insert, as before) or *File or lakehouse…*, which
  hands the file to the export dialog: CSV/TSV, JSON, JSON Lines, XML, Markdown, Excel, Parquet,
  Arrow or Delta, to a local path or a OneLake lakehouse (Delta table or Files). Rows stream
  from the file straight to the writer with the column names, types and exclusions set in the
  dialog (a CSV of strings becomes a typed Parquet file, for instance). No connection is needed
  for file targets, so the dialog opens on a disconnected tab too. Agent: `import {…,
  destination: "file"}` + `import_to {format, path | lakehouse, name}`.
- Fixed: a tab whose remembered database had disappeared (a deleted lakehouse SQL endpoint, a
  dropped database) could not reconnect: Connect kept asking for the vanished database, failed,
  and the tab was dead until closed. A "database not found" login failure now forgets that
  database and connects to the profile's default once, with a toast saying so (a run queued for
  the old database is not replayed).

## 0.4.2 — 2026-09-30

- **Editor rewrite: multi-cursor editing and VS Code mouse selection.** The editor is now
  Cobalt's own widget (the model in `crates/cobalt-app/src/ui/editor/core.rs`, the design in
  `docs/design/editor_multicursor.md`) instead of egui's single-cursor `TextEdit`.
  - Multiple cursors: Ctrl+Alt+Up/Down adds a cursor above/below each cursor, Alt+Click adds
    (or removes) one, Shift+Alt+drag makes a column selection, Ctrl+D selects the word and then
    each next occurrence, Ctrl+Shift+L selects every occurrence, Shift+Alt+I puts a cursor at the
    end of every selected line, Escape drops the extra cursors. Every motion (Home/End, words,
    Up/Down with a sticky column, PageUp/Down, Shift variants) and every edit (typing, Backspace,
    Delete, Enter with auto-indent, Tab/Shift+Tab indent, paste) applies to all cursors, and one
    multi-cursor edit is one undo step. Copy of N selections pastes one line per cursor; a copy
    from a single empty cursor takes the whole line and pastes above.
  - Also new: Alt+Up/Down moves lines, Shift+Alt+Up/Down duplicates them, Ctrl+Shift+K deletes
    them, Home toggles between the first non-blank and column 1, Ctrl+Backspace/Delete delete
    words.
  - Mouse: selection happens on press. Double-press and drag extends by whole words, triple-press
    and drag by whole lines (the VS Code / ADS gesture); Shift+click extends.
  - The status bar reads "n selections (k characters selected)" with more than one cursor.
- Fixed: an empty editor drew its line number on the top edge of the gutter (egui reports an empty
  text as a zero-height row); the caret was invisible on an empty last line after clicking there.
- Fixed: keyboard shortcuts matched with extra modifiers (Ctrl+Shift+L ran "estimated plan" as if
  it were Ctrl+L); bindings now require the exact modifiers.
- Completion popup opens on typed text only (not after indent, paste or undo), and only plain
  Tab/Enter/arrows drive it (Shift+Tab outdents again).
- Release: every published file now carries a **GitHub artifact attestation** (Sigstore, keyless,
  from the workflow identity). Verify a download with
  `gh attestation verify <file> --repo methodify/cobalt-sqlworks`.
- Dev: agent `pointer` gained `alt`, `tripleclick`, `dbldrag` and `tripledrag`; new `paste` and
  `focus` verbs; `state` tabs carry `cursors`.

## 0.4.1 — 2026-09-24

- **Sessions survive long idle stretches.** Leaving a tab open for hours (a Fabric or Azure
  gateway, or a NAT, drops the idle TCP session) used to end in a run that spun, then failed with
  no message, a tab that still said "connected", a reconnect into the wrong database, and an empty
  database list whose Refresh button never worked. Now:
  - the TCP socket has keepalive on (30 s, as SqlClient sets it), so gateways and NATs keep the
    mapping and a vanished peer is noticed within seconds;
  - a tab idle for more than a minute pings the server before its next run; a dead connection is
    replaced in place, silently refreshing an expired Entra token from the stored refresh token,
    and the run proceeds — Messages says "The connection had been closed while idle (6 h 12 min);
    reconnected to *db* as SPID *n*". If the sign-in itself has expired, the tab reconnects through
    the normal sign-in and the run is repeated once connected;
  - transport-level errors and command timeouts appear in Messages (they only set the red badge
    before), and a session ended mid-run (severity 20+ errors such as "session is in the kill
    state", or an I/O error) flips the tab to disconnected at once instead of at the next run;
  - a reconnect goes back to the database the tab was in, not the profile's default;
  - the object explorer / database-list connection heals itself: an idle-dropped or expired
    metadata session is reopened with fresh credentials and the request retried, and the tree
    always holds the newest credentials from a tab connect.
- Dev: `COBALT_IDLE_PING_SECS` (default 60) and `COBALT_TEST_EXPIRED_TOKENS=1` knobs, agent verb
  `break_connection`, `databases` in the agent `state` tab JSON.

## 0.4.0 — 2026-09-22

- **Windows installer and zip now include a software renderer**: Mesa llvmpipe as a single
  `opengl32.dll` (from mmozeiko/build-mesa 26.2.3, MIT/Apache-2.0; licences ship next to the exe).
  Cobalt uses it only when the machine has no GPU, so VMs and RDP sessions go from ~4 fps to
  full speed; desktops with a GPU are unchanged. Also published separately as
  `cobalt-software-rendering-<version>-windows-x86_64.zip` for existing installs. Adds ~16 MB to
  the download and ~58 MB on disk.
- **Import Data from File** (File menu; a database's context menu in Servers): CSV/TSV/delimited
  text, Parquet and Arrow IPC into a new or an existing table. The file's shape is inferred
  (delimiter, header, column types) with a preview; every column's SQL type and nullability can be
  edited before loading; existing tables take their types from the server. Rows stream from the
  file through the tab's connection as a TDS bulk insert inside one transaction, with progress and
  Cancel (rollback). Measured: 50,000 mixed-type rows in 0.2 s locally.
- Editor: **per-batch timings in the gutter** after a run (red for a batch that failed), shown
  while the text is unchanged.
- Plan tab: a **warning badge** counts warnings and missing indexes; the plan header can insert
  the suggested CREATE INDEX at the cursor.
- Connection editor: paste an ADO.NET / SqlClient **connection string** and Apply to fill the
  fields (server, port, database, auth, encryption, options). The Server field no longer steals
  focus every frame.
- Results grid: **Exclude this value / Exclude selected values** next to Filter to selected values.
- History: a one-click **Run** button on every entry.
- **Renderer choice at start-up**. Without a GPU the only Direct3D adapter is Windows' WARP, which
  drew a frame in ~280 ms (3–4 fps). Cobalt now picks: a GPU → wgpu as before; no GPU plus a Mesa
  llvmpipe `opengl32.dll` next to `cobalt.exe` → OpenGL through Mesa (~5 ms a frame, measured);
  no GPU and no Mesa → WARP with a warning toast and a status-bar badge. Settings → Advanced →
  Renderer overrides the choice (`COBALT_RENDERER` too). See docs/alpha_notes.md → Running without
  a GPU.
- Adapter selection now prefers discrete > integrated > virtual > CPU explicitly and logs the pick.
- Dev: `COBALT_PERF=1` frame stats, `perf` / `spin` / `viewport` agent verbs, `COBALT_ADAPTER` and
  `COBALT_SPANS` diagnostics.

## 0.3.1 — 2026-09-21

- Object explorer: **Describe on hover** — hover a table, view or table type to see its columns
  with types and nullability (identity columns highlighted). Columns load on first hover and are
  cached on the node.
- **Go to Object** (Ctrl+Shift+O, or `#` in the command palette): fuzzy-find any table, view or
  procedure the app knows about — catalogs of connected tabs plus whatever the Servers tree has
  expanded — and open it (SELECT TOP 1000, or a script for procedures) in one keystroke.
- **Command-line launch**: `cobalt file.sql other.sqlplan -S <connection> -d <database>`. Files
  open in tabs; `-S` matching a saved connection (name or server) opens a query tab on it, an
  unknown server opens the connection editor pre-filled. The installers register `.sql` and
  `.sqlplan` so double-clicking a file opens it in Cobalt.
- Read-only guard: connections with the guard now show a **lock badge** on the tab title and the
  Servers row, not only in the toolbar.
- Save results / Run to File: the dialog **remembers the last format** you chose (as well as the
  folder), and the completion message in Messages has an **Open folder** button for local targets.

## 0.3.0 — 2026-09-21

- **Run to File** (Query menu, toolbar, Ctrl+Shift+F5): run a query straight into a file or a
  OneLake lakehouse without filling the grid. Every result set streams from the wire to the
  target as it arrives (CSV, TSV, JSON, JSON Lines, XML, Markdown, Excel, Parquet, Arrow, Delta;
  local file or lakehouse Delta table / Files upload), with back-pressure so memory stays flat.
  The grid keeps a 1,000-row preview of each set, the status bar shows rows written, the outcome
  lands in Messages, and cancelling the query discards the partial output. A second result set
  gets a `_2` suffix, and so on.
- Results grid: **View row as record** (context menu) opens the viewer in Record mode — every
  column of the row as name/value lines with previous/next row, copy the row as JSON, and click a
  value to open it. The cell viewer has a Record toggle too. Made for wide Fabric tables.
- File menu: **Export Connections…** / **Import Connections…** — the connection library as JSON
  (groups and connections; never passwords or secrets), merged on import.
- macOS: the app bundle is now ad-hoc code-signed and the dmg built with `hdiutil`. Apple Silicon
  refused the unsigned 0.2.2 bundle as "damaged"; it now shows the standard unidentified-developer
  prompt (right-click → Open) until the app is notarized. The fixed dmg was re-uploaded to v0.2.2.
- Dev: `run_to_export` and `library` agent verbs.

## 0.2.2 — 2026-09-18

- Results grid: **click-and-drag selects a range** again. Pressing a cell selects it at once and
  dragging extends from it; previously a press flashed a range from the old cell, then collapsed to
  a single cell and ignored the drag. Shift+click extends as before.
- Results grid: the column **filter popup opens beside its column header** instead of the window's
  top-left corner (and stays where you drag it afterwards).
- Results: **Maximize** now gives the result set the whole tab by hiding the editor; the same button,
  the grid context menu, or Escape in the grid restores it. Before, with one result set it did nothing.
- Results grid: new context-menu action **Filter to selected values** — every column the selection
  spans gets an "in (…)" filter of the selected cells' values (other filters and sorts are kept).
- Results: a filtered result set's header reads "n of m rows".
- Fabric explorer: expanding an item now shows **that item's database** (Tables, Views,
  Programmability, Schemas…) directly. Previously the inline explorer treated the item like a
  server and listed every database on the workspace's shared SQL endpoint, duplicating the
  workspace's own item list one level down. "Refresh objects" added to the item context menu.
- Fabric explorer: a SQL database's analytics-endpoint child row appears when the database is
  expanded, rather than always.
- Fabric explorer: pinned and recent items resolve on sign-in (their workspaces' items load
  eagerly) instead of reading "not found" until you expand the workspace.
- Export to OneLake: the dialog **remembers the last lakehouse** you exported to.
- Dev: `pointer` agent verb (click / right-click / double-click / drag in screenshot pixels) fed
  through eframe's raw-input hook, so agent runs can exercise real mouse interaction.

## 0.2.1 — 2026-09-18

- Fabric explorer: chevron on an item opens an **inline object explorer** (databases → tables →
  columns/keys/indexes, same tree as Servers) without leaving the panel.
- Fabric explorer: **Recent** section (last six items you opened) above Pinned.
- Fabric explorer: a SQL database's **SQL analytics endpoint** appears as a child row and opens
  against the workspace's warehouse host.
- Fabric explorer: capacity SKU next to the region when the registration grants
  `Capacity.Read.All` (silently skipped otherwise).
- Lakehouse context menu: **Export results here…** opens Save-results with that lakehouse
  preselected (Delta, schema pre-filled).

## 0.2.0 — 2026-09-18

- **Fabric explorer**: a Fabric icon on the left rail (Ctrl+Shift+B). Sign in once with your Entra
  account (an existing Entra connection is adopted silently), browse every workspace you can reach
  and its warehouses, lakehouse SQL endpoints, SQL databases and mirrored databases. Double-click
  opens a connected query tab, no saved connection needed. Pin favourites, search, *Save to
  Servers*, copy the connection string, open in the Fabric portal.
- **Export to OneLake**: the Save-results dialog can target a lakehouse. Delta tables land in
  `Tables/` (queryable from the lakehouse SQL endpoint right away); Parquet, CSV, Excel and the other
  formats land in `Files/`. Schema-enabled lakehouses are detected (`defaultSchema`) and Delta
  tables go under `Tables/<schema>/`, defaulting to the lakehouse's schema.
- Entra: one refresh token now serves SQL, the Fabric REST API and OneLake once the app
  registration's permissions are consented to (Power BI Service → Workspace.Read.All,
  Item.Read.All, OneLake.ReadWrite.All; optionally Azure Storage → user_impersonation).
- Agent verbs: `fabric_state`, `fabric {action}`, `export {lakehouse, name}`.

## 0.1.1 — 2026-09-18

- Check for updates: Help → Check for Updates…, plus a once-per-start check (Settings → Updates to turn
  it off or stop skipping a version).
- Database switcher: the toolbar combo is always a switcher when connected. A failed list keeps the
  current database and offers *Refresh list* (with the error on hover); engines without `USE` switch
  by reconnecting.
- The tab follows a `USE` run from the editor (title, status bar, completion catalog).
- Fabric Warehouse's per-statement "Statement ID / Query hash" info lines are shown muted, without
  the Msg/Level header.
- Release builds no longer contain the dev-only egui_agent channel.
- Build: faster release workflow (prebuilt packager), Linux-only CI, macOS dmg named without spaces.

## 0.1.0 — 2026-09-17

First release. Connection library, object explorer, editor with completion, streaming results grid,
exports (CSV/Excel/JSON/XML/Markdown/Parquet/Arrow/Delta), estimated and actual plans, history,
light/dark, Entra ID sign-in to Fabric Warehouse, SQL analytics endpoints and SQL database in Fabric,
Windows integrated auth. Installers for Windows and Linux; experimental macOS dmg.
