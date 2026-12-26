title: Run queries
tile: start
summary: Run a script, a statement, or a selection, read messages, set options for a tab, and send a result straight to a file.

---

## Choose what to run

| To run | Press |
|---|---|
| The whole script | {key:query.run} |
| The statement at the cursor | {key:query.run_current} |
| Only some lines | Select them, then press either key |
| Into a file | {key:query.run_to_file} |

The statement at the cursor has a light band behind it, so you can see what {key:query.run_current} runs.

To stop a query, choose **Cancel** or press {key:query.cancel}. The server stops working on it too.

On SQL Server connections, you can check a script without running it: choose **Parse** or press {key:query.parse}.

After a run, the first line of each batch shows how long the batch took.

## Large results

Rows show as they arrive. Each result stops at 10,000 rows, and the server keeps the query open. Then you choose:

- **Fetch 10,000 more** or **Fetch all** goes on where it stopped.
- **Stop** ends the query and keeps the rows you have.

To change the limit, go to **Settings > Query execution > Row cap per result set**. A result that doesn't fit in the memory budget moves to disk, so millions of rows work.

If you only want the file, [run the query to a file](#run-to-a-file). The rows then don't stay in memory.

## Messages

The **Messages** tab has what the server says: rows affected, `PRINT` output, and errors. To go to an error's line in the editor, click the error.

![The Messages tab with the reads and times of each statement](messages.webp "With IO and time statistics on, a table replaces the server's text.")

To see what a query reads, choose **Query > Include IO and Time Statistics**, and run it. This works on SQL Server, Azure SQL, and SQL database in Fabric. The tab shows CPU time, elapsed time, and the reads of each table. Choose **Text** for the server's own words.

## Earlier runs of a tab

After the second run, the row under the results lists this tab's runs. Click one to see its result again. Cobalt keeps five earlier runs. To keep one for longer, choose its star.

This list is about one tab. For everything you ran, see [History](history).

## Options for one tab

Choose **Query > Execution Options**.

![The execution options of a tab](execution-options.webp "These settings are for this tab only.")

| Option | What it does |
|---|---|
| **Row cap**, **Timeout seconds** | Limits for this tab |
| **Isolation level** | How the session reads data that others are changing |
| **SET** options | `NOCOUNT`, `ARITHABORT`, `XACT_ABORT`, and the ANSI options |
| **Continue after an error** | Runs the batches after one that failed, as SQL Server Management Studio does |
| **LOCK_TIMEOUT**, **DEADLOCK_PRIORITY** | How the session behaves when it waits for others |

**Settings > Query execution** sets the row cap, timeout, ANSI options, `LOCK_TIMEOUT`, and `DEADLOCK_PRIORITY` for new tabs. You set the others in each tab.

## Run to a file

To write a result to a file without showing it, press {key:query.run_to_file}. Cobalt shows the first rows, and writes the rest as they arrive.

![Run to file, with a choice of formats and destinations](run-to-file.webp "The destination can be a local file or a Fabric lakehouse.")

Use this for results that are too large to look at. [Export and import](export) has the formats.

## Shortcuts for procedures

A query shortcut runs SQL on what you selected. **Alt+F1** runs `sp_help` on the selected name. Change it or add your own in **Settings > Query execution > Query shortcuts**. `{sel}` in the SQL stands for the selected text.

If a shortcut's keys already belong to a command, the command wins. The defaults **Ctrl+1**, **Ctrl+2**, and **Ctrl+3** go to [editor groups](editor#put-tabs-side-by-side), so give `sp_who`, `sp_lock`, and `sp_helptext` other keys if you use them.
