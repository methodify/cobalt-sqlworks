title: Command line
tile: start
summary: Open files and connections from a terminal, a script, or another program.

---

```text
cobalt [files…] [-S connection] [-d database]
```

| Argument | What it does |
|---|---|
| A file | Opens it: a query, plan, notebook, dashboard, data file, or database file |
| `-S`, `--server` | Connects to a saved connection, by its name or its server |
| `-d`, `--database` | With `-S`, opens this database |
| `mcp` | Starts the server for [a coding agent](agents). The agent starts it, and you don't need to. |

## Examples

Open a file on a saved connection:

```powershell
cobalt.exe report.sql -S sales-dev -d WideWorldImporters
```

Open two plans:

```powershell
cobalt.exe before.sqlplan after.sqlplan
```

If no saved connection has the name after `-S`, the connection dialog opens with that server filled in.

If Cobalt is already running, the files open in its window.

## Where the program is

The Windows installer puts `cobalt.exe` in its own folder and doesn't add it to `PATH`. To find it, right-click Cobalt in the Start menu and choose **Open file location**. The Debian package installs `cobalt` as a command.

## The log

To get more detail in the log for one start, set `COBALT_LOG` to `debug` before you start Cobalt. It takes the place of **Log level** in Settings. A log with this much detail can have the text of your queries, so look at it before you share it.
