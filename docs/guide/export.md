title: Export and import
tile: export
summary: Save results in twelve formats, load files into tables, and copy rows from one server to another.

---

## Save a result

Right-click the grid and choose **Save results as**. To save only some cells, select them and choose **Save selection as**.

![The export dialog with its formats and options](export.webp "The options change with the format.")

| Format | Good for |
|---|---|
| **Excel workbook** | People who work in Excel. Numbers and dates stay numbers and dates. |
| **CSV**, **TSV** | Any other program |
| **JSON**, **JSON Lines**, **XML** | Applications |
| **Markdown table** | Documents, issues, and chats |
| **Parquet**, **Arrow IPC (Feather)** | Python, Spark, and DuckDB. Columns keep their types. |
| **Delta Lake table (folder)** | A folder that Fabric and Spark read as a table |
| **SQLite database (table)**, **DuckDB database (table)** | A database file that you can query |

To look at a result in Excel without choosing a file, choose **Open in Excel**.

**Settings > Results & export** has the defaults, such as the CSV delimiter, and **Open file after save**.

## Save to a Fabric lakehouse

Under **Destination**, choose **OneLake lakehouse**, and pick the lakehouse. A Delta table goes to its tables, and other formats go to its files. You need to be signed in to the [Fabric sidebar](fabric).

## Save a large result

[Run to file](running#run-to-a-file) writes the rows as they arrive. Use it when a result has millions of rows.

## Load a file into a table

1. Connect a tab to the database.
2. Choose **File > Import Data from File**, and choose the file. Cobalt reads CSV, TSV, Parquet, and Arrow files. To load an Excel sheet, save it as CSV first.
3. Under **Target table**, choose **Create new table** or **Append to existing table**.
4. Look at the columns. You can rename a column, change its type, or leave it out.
5. Choose **Import**.

![The import dialog, with the columns, their types, and a preview](import.webp "Cobalt suggests types from the content of the file.")

The rows go in as one transaction, so a file that fails leaves no rows behind. If a value doesn't fit its column's type, the import stops and names the column. To load the file anyway, change the column's type to text. If Cobalt made a new table for it, the empty table stays. Kusto has no transactions: there, the message says how many rows went in. A DuckDB server doesn't take files yet.

**File or lakehouse** sends the file to another format, or to a lakehouse.

## Copy rows to another server

1. Run the query on the first server.
2. Connect another tab to the second server.
3. In the first tab, right-click the grid and choose **Save as table**.
4. Under **Target connection**, choose the second tab.

![Save results as a table, with a choice of target connection](save-as-table.webp "The list has every connected tab, so rows can go from SQL Server to PostgreSQL.")

If nothing is connected, the rows can go to the **Scratch** database that Cobalt keeps.
