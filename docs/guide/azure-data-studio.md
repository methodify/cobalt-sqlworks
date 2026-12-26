title: Move from Azure Data Studio
short: From Azure Data Studio
tile: world
summary: Bring your connections, notebooks, and shortcuts from Azure Data Studio, and find where things are in Cobalt.

---

Microsoft retired Azure Data Studio in February 2026. Cobalt is made for the same everyday work, and it keeps many of the same shortcuts.

## Import your connections

1. Choose **File > Import Azure Data Studio Connections**. Cobalt looks for the Azure Data Studio settings file on this computer. If yours is somewhere else, choose **Browse**.
2. Choose **Import**. Cobalt then says what it imported.

Your server groups come along, with the SQL Server connections in them. Connections of other kinds, such as PostgreSQL, don't. Passwords don't, because Azure Data Studio keeps them in your system's credential store under its own name. Cobalt asks for each password once.

## Open your files

- **Queries:** open a `.sql` file with {key:file.open}, drop it on the window, or open its folder in the **Files** sidebar.
- **SQL notebooks:** Cobalt opens the `.ipynb` files that Azure Data Studio saved. See [Notebooks](notebooks).
- **Query plans:** open `.sqlplan` files the same way.

## Find what you used

| In Azure Data Studio | In Cobalt |
|---|---|
| Command palette | {key:view.palette} or **F1** |
| Servers view | The **Servers** sidebar, {key:view.servers} |
| Run, or run the current statement | {key:query.run}, or {key:query.run_current} |
| Estimated plan, or actual plan | {key:query.estimated_plan}, or {key:query.actual_plan} before you run |
| Change the connection of a tab | **Change** on the toolbar |
| Query history extension | The **History** sidebar, {key:view.history} |
| Chart of a result | The **Chart** tool under the result. See [Charts, pivots, and maps](charts). |
| Server and database dashboards | Right-click a server, and choose **Dashboard**. See [Dashboards](dashboards). |
| Import wizard for flat files | **File > Import Data from File**. See [Export and import](export). |
| Dacpac wizard | Right-click a database. See [Dacpac and bacpac files](dacpac-bacpac). |
| Edit Data | Right-click a table, and choose **Edit Data**. See [Edit data](edit-data). |
| Query shortcuts, such as Alt+F1 for `sp_help` | **Settings > Query execution > Query shortcuts** |

## What Cobalt doesn't have

- **Extensions.** There is no marketplace. What Cobalt does is in the app.
- **Schema compare, source control, and SQL Agent jobs.** For source control, use Git beside Cobalt: your queries are ordinary files. For SQL Agent, use SQL Server Management Studio.
- **Jupyter kernels.** Notebooks run SQL on your connections, and [PySpark on a local Spark](spark).

## What you gain

- [Joins and values as you type](completion), from your foreign keys and your data.
- [Plan findings](plans) that name the problem and suggest a fix.
- [Queries over results and files](local-queries), without a server.
- [Fabric workspaces](fabric), with lakehouses, semantic models, and Eventhouses.
