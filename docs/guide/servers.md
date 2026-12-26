title: The Servers sidebar
short: Servers and objects
tile: world
summary: Browse databases, script objects, find a table by name, and see what each menu offers.

---

The **Servers** sidebar shows your connections and everything in them. To open it, press {key:view.servers}. To hide or show the sidebar, press {key:view.toggle_sidebar}.

## Browse a server

Expand a server for its databases, and a database for its tables, views, procedures, functions, and other objects. Expand a table for its columns, keys, and indexes. Cobalt reads each part when you open it.

- Rest the pointer on a table for its columns, row count, and size.
- Drag a table into the editor to insert its name. Double-click a column to insert it at the cursor.
- In a database with more than 40 objects, type in **Filter objects** to show only names that match. In a smaller one, right-click a folder and choose **Filter**.
- To group objects by schema, or to show system databases, right-click the server.

![A server's menu, with New Query, Dashboard, Connect, and other commands](server-menu.webp "Right-click a server, a database, or an object for its menu.")

## Go to an object by name

Press {key:connection.find_object}, and type part of a name. The list has the tables, views, procedures, and functions that Cobalt has read, from all your connected databases.

![Go to Object, listing the objects that match what was typed](go-to-object.webp "Type a few letters, and press Enter.")

## Work with a table or view

Right-click a table or view:

| Command | What it does |
|---|---|
| **Select Top 1000 Rows** | Opens a query tab and runs it. You choose the number in **Settings > Query execution**. |
| **Edit Data** | Tables only: opens the rows in [a grid you can change](edit-data) |
| **Explore (pivot builder, no SQL)** | Opens [a pivot builder](local-queries#explore-without-sql) over the table |
| **Script as** | Writes `CREATE`, `DROP`, or `SELECT`, and `ALTER` for a view. Procedures and functions have `EXECUTE`. |
| **Copy to SQLite file**, **Copy to DuckDB file** | Copies every row of a server's table to a database file on your computer |
| **Insert name into editor** | Puts the name at the cursor |

## Work with a database

![A database's menu](database-menu.webp "The menu of a SQL Server database.")

- **New Query** opens a tab on that database.
- **Import data from file** loads a file into a table. See [Export and import](export).
- **Extract dacpac**, **Publish dacpac**, and **Export bacpac** work with [schema and data packages](dacpac-bacpac).
- **Query Store** shows [what costs the most, and what got slower](query-store).

## Keep the list tidy

- Drag a connection to another place, or onto a group. Drag a group to move it with everything in it.
- To find a connection, type in **Filter servers**.
- If someone else changed the database, choose **Refresh**. After you run `CREATE`, `ALTER`, or `DROP` yourself, Cobalt refreshes the tree and the suggestions.

## Other roots in the tree

The tree also has:

- **Local Spark**, with [the lakehouses you use from Spark](spark).
- **Local**, with [the results and files that you can query without a server](local-queries).
- **Analysis Services**, for [models outside Fabric](semantic-models#connect-to-analysis-services).
- **Scratch**, a SQLite database that Cobalt keeps for you. Use it for tables that you want to write to and come back to.
