title: The editor
tile: query
summary: Edit with several cursors, split the window, format SQL, and get your tabs back after a restart.

---

A query tab has a toolbar, the editor, and the results. This page is about the editor and its tabs. For what it suggests, see [Suggestions as you type](completion).

## Edit faster

| To do this | Press |
|---|---|
| Find, or replace | {key:editor.find}, or {key:editor.replace} |
| Go to a line | {key:editor.goto_line} |
| Comment lines, or a block | {key:editor.toggle_comment}, or {key:editor.toggle_block_comment} |
| Move a line up or down | <kbd>Alt+Up</kbd>, <kbd>Alt+Down</kbd> |
| Format the document | {key:query.format} |

Type a bracket or quote with text selected, and Cobalt puts the text inside the pair.

### Several cursors

- Hold **Alt** and click to add a cursor. Do it on a cursor again to remove it.
- Press **Ctrl+D** to select the next place where the selected text occurs, or **Ctrl+Shift+L** for all of them.
- Press **Ctrl+Alt+Up** or **Ctrl+Alt+Down** to add a cursor on the next line.
- Press **Ctrl+Shift+Alt** and an arrow key to select a column of text.

![Five cursors in a query, one on each line](multi-cursor.webp "What you type goes to every cursor.")

### Snippets

Type a snippet's name and accept it from the list. **Tab** goes to the next placeholder, and **Shift+Tab** to the previous one.

| Name | Inserts |
|---|---|
| `sel`, `selw` | `SELECT TOP (100)`, without and with `WHERE` |
| `cte` | A common table expression |
| `ins`, `upd`, `del` | `INSERT`, `UPDATE`, and `DELETE` |
| `proc`, `fn` | `CREATE OR ALTER` for a procedure or a function |
| `tbl`, `idx` | A table with an identity key, or an index |
| `trycatch`, `tran` | A `TRY` block, or a transaction |
| `case`, `while` | Control flow |
| `ifexists` | A `DROP` that runs only if the object exists |

To add your own, edit `snippets.toml` next to `settings.toml`. **Settings > Advanced** shows the folder. Cobalt reads the file again when it changes.

## Tabs

- {key:file.new_query} opens a query tab on the active tab's connection. The arrow beside **+** offers other kinds of tabs.
- {key:file.close_tab} closes a tab, and {key:file.reopen_closed} opens it again.
- {key:file.next_tab} goes to the next tab.
- Drag a tab to move it. To pin or rename it, right-click it.

**Your tabs survive a restart.** When you close Cobalt, or your computer restarts, Cobalt keeps the text of every tab, saved or not. They are there the next time. When you run one, it connects to the database it was on.

## Put tabs side by side

Press {key:view.split_right} to split the editor to the right, or {key:view.split_down} to split it down. You can also drag a tab to an edge of an editor.

![Two editor groups side by side, each with its own query and results](splits.webp "Each group has its own tabs, editors, and results.")

- {key:view.focus_group_1}, {key:view.focus_group_2}, and {key:view.focus_group_3} go to a group.
- {key:view.maximize_group} gives one group the whole editor area, and brings the others back.
- Drag the line between groups to resize them. To make them equal, choose **Equalize Group Sizes** in the command palette.

To put the results beside the query, not under it, choose the first tool under the results. **Settings > Appearance** sets this for new tabs.

## Files

Open a folder in the **Files** sidebar to work with it as a tree.

![The Files sidebar with queries, a notebook, a plan, and data files](files.webp "Each file opens as what it is."){.narrow}

- One click opens a query as a preview, which the next click replaces. To keep the tab, double-click the file or start to edit.
- A data file, such as Parquet or CSV, opens as [a local table](local-queries).
- A `.sqlite` or `.duckdb` file opens as [a connection](other-databases).

You can also drop files on the window. While you hold them over it, a card says how Cobalt will open each one.

If you open a file in Cobalt while it's running, the file opens in the window you have.
