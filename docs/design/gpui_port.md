# Slate 6: the move to GPUI

Status: started 2026-12-17. The founder approved the staged plan in `docs/research/gpui_spike.md`
§5 and asked for the port to run to completion. The aim is the spirit of today's Cobalt, not a
pixel copy: where `gpui-component` has a better-looking or more conventional control, use it.

## 1. Rules for the whole slate

- **The egui app keeps shipping** until the GPUI app matches it. Releases stay on `cobalt-app`
  until the switch-over slice.
- **Every non-UI line is shared.** Neither front end owns state, operations, or sessions.
- **One verification tool for both.** `cobalt-uia` drives any AccessKit app through Windows UI
  Automation; each ported screen passes the same checks as its egui original.
- **GPUI and `gpui-kit` are pinned exactly** (`=0.3.0`, `=1.0.0`) and upgraded on purpose.
- **Accessibility ids are unique.** Every repeated component gets a distinct element id (GPUI
  panics in debug builds on duplicates).
- **The GPUI UI is several crates**, to keep incremental builds short.

## 2. Steps

| Step | What | Done when |
|---|---|---|
| A | `tools/cobalt-uia`: find, invoke, set value, read text, toggle, expand, grid cells, wait, screenshot, JSON out | It drives the egui Cobalt through connect, run, and read results; the password box is reachable |
| B | `crates/cobalt-workbench`: state, ops, sessions, Fabric, Spark, notebooks, and the UI-free halves of `ui/` move out of `cobalt-app`; egui types replaced by a small host trait | `cobalt-app` is a thin egui front end over it; every agent smoke script passes |
| C | `crates/cobalt-gpui` (+ `cobalt-gpui-*` UI crates): shell, Servers tree, connection dialogs, query tabs, editor, run, results grid, messages, status bar | Connect, run, and read a million rows, checked by `cobalt-uia` |
| D | Results in full: sort, filter, find, copy, export, formats, totals, record view, charts, pivot, layouts, plans | The grid and plan checks pass on both |
| E | Object explorer, history, command palette, settings, keyboard shortcuts | |
| F | Notebooks, Explore, dashboards, Files, Local, Fabric, Lakehouse, Spark, model tree | |
| G | Agent verbs on the GPUI app (the same verb set over a named pipe), release packaging | The release workflow builds `cobalt-gpui` as Cobalt |
| H | Switch-over: GPUI becomes Cobalt; `cobalt-app` (egui) is retired | The founder signs off |

## 3. Decisions taken along the way

Recorded here as they are made, with the reason.

- **Both front ends use the same accessible names** (`server: local`, `tab SQLQuery_1`, `editor`,
  `Run`, `Password for local`). The `scripts/uia/*.txt` checks are written once and run against
  either app. *Why:* parity is then a script result, not an opinion.
- **Step A done 2026-12-17.** `cobalt-uia` (find, invoke, click, set, type, keys, value, toggle,
  expand, select, focus, rows, wait, gone, shot, try; batch mode) runs `scripts/uia/smoke.txt` on
  the egui app end to end. Fixed on the way: the editor now publishes its text, tabs report the
  Tab role, the password box is labelled. The egui grid's cells are not in the accessibility tree
  (it paints them), so egui checks read the row-count text; the GPUI grid exposes cells.
- **Step B done 2026-12-17.** `crates/cobalt-workbench` holds state, ops, the session actors,
  Fabric, Spark, notebooks, Explore, the update check and the logic halves of the results UI
  (filters, row links, pivots, conditional formats, profiles), the editor model, the action enums
  and `Command`. `cobalt-app` re-exports those modules at its root, so `crate::state::…` reads the
  same in both crates. How the core reaches a front end:
  - `host::Host` (repaint, repaint after, copy text) replaces `egui::Context`; the egui app wraps
    its context in `EguiHost`.
  - Geometry in state (`Rect`, `Pos2`, `Vec2`) is `emath`, egui's math crate, which has no UI.
  - Per-item renderer caches (Markdown) live in a `UiSlot` the core never reads.
  - Agent-injected egui events moved to `CobaltApp`; tab-title glyphs are Phosphor codepoints in
    `icons`, a font both front ends load.
  - UI-only methods on core types are extension traits in the front end (`EditorTabExt`).
  Checked by `scripts/uia/smoke.txt` and `scripts/agent-smoke.sh` on the egui app. For running a
  test copy beside a working one, dev builds take `COBALT_HOME` (one folder for everything) and
  `scripts/uia/fresh.sh` seeds it with the connection library only.
- **Shared verbs and commands, 2026-12-17.** The agent verbs moved to `cobalt-workbench/src/agent.rs`
  (61 of 71; the ten that push egui input or read egui state stay in `cobalt-app`), reached through a
  `Front` trait. The command table (`COMMANDS`, shortcuts as text such as `"Ctrl+Shift+P"`) and the
  command dispatcher (`dispatch.rs`) moved too; editor, focus and window commands come back to the
  front end as `Dispatched::Front`. *Why:* each front end then only binds keys and draws.
- **Step C under way 2026-12-17.** `crates/cobalt-gpui` runs end to end: Servers tree, query tabs,
  gpui-kit's SQL editor, the editor toolbar on the shared commands, the results grid (gpui-kit
  `DataTable` over `ResultSet`, virtual rows, sort, copy, totals, record view), Results / Messages /
  Plan tabs, a plan viewer (operator boxes from `cobalt-plan`'s layout, findings, properties), status
  bar, toasts, the password and connection-chooser dialogs, and the agent pipe (`--features agent`,
  the same NDJSON protocol as egui_agent, so `scripts/agent-*.sh` work against it). Notes:
  - gpui 0.3 needs Rust 1.100; `cobalt-gpui` sets `rust-version = "1.100"` and the rest of the
    workspace keeps its minimum.
  - `gpui_platform_web` pins `unicode-properties =0.1.3`, which egui 0.37 cannot share; a vendored
    copy relaxes the pin (`vendor/gpui_platform_web/COBALT-PATCH.md`).
  - Icons are the Phosphor font the egui app uses, loaded into GPUI (`kit.rs`), so glyphs match.
  - A masked gpui-kit input exposes no value to UI Automation (by design), so the password box
    cannot be filled with `cobalt-uia set`; the GPUI agent pipe has a `password` verb instead.
  - The rest of the UI is split into modules with fixed entry points (`servers`, `panes`, `dialogs`,
    `overlays`, `pages`, `setviews`) so it can be ported in parallel.
- **Steps D–F in parallel, 2026-12-17.** Each area of the UI is its own module with a fixed entry
  point, ported by its own agent in the same tree: `servers`, `panes/*` (History, Files, Fabric,
  Lakehouse, Local, model tree, objects), `dialogs/forms` and `dialogs/data`, `overlays` (Settings,
  palette, windows), `grid` and `setviews` (grid tools, charts, summaries), `pages` (notebooks,
  Explore, dashboards), `tabbody` (getting-started panes, Spark chips, parameter strip) and
  `completion` (a gpui-kit `CompletionProvider` over `cobalt_sql::completion`). `app.rs` keeps the
  window: menu bar (`menubar.rs`), editor groups with drag-and-drop tabs, toolbar, results tabs,
  status bar, and the per-frame pump. Notes:
  - Editor groups and the results split use gpui-kit's resizable panels, so split ratios are not
    saved with the layout yet.
  - Menu items carry the `Cmd` action as well as a click handler, so each shows its key binding.
- **Every area ported, 2026-12-17.** All modules are filled in, and the GPUI build passes
  `scripts/agent-smoke.sh` (`COBALT_PASSWORD` answers the password prompt) except screenshots,
  which GPUI doesn't take. It also passes a tour of every pane, window, page and dialog
  without a crash. Notes:
  - The pump runs from the wake channel, not only from `render`, so sessions and timers make
    progress without painting.
  - Workbench edits to an editor (`PendingEdit`) go through the GPUI editor, so they are
    undoable.
  - Sibling elements that hold tables need ids of their own; otherwise gpui panics on
    duplicate accessibility ids.
  - Not yet checked by hand: anything that needs input. UI Automation's invoke and typing are
    refused while the Windows session is locked.
  - Known gaps: dragging tree rows into the editor, glyphs in menu items, chart image export,
    and GPUI text in scripts the OS has no font for (font packs only help egui).
- **Step G done, 2026-12-17.** `release.yml`'s `gpui-preview` job builds and packages
  `cobalt-gpui` on Windows (NSIS), Linux (deb, AppImage) and macOS (app), as "Cobalt SQL
  Works (GPUI preview)" with its own identifier. The packages are workflow artifacts only;
  the release job removes them until step H. A test dispatch on main built all three. The
  remaining gaps are closed: dragging tree rows into editors and files onto groups, glyphs in
  menus (the font outline as SVG), and chart Copy image / Save PNG / zoom in result sets,
  notebooks and dashboards (the chart drawn again as SVG, rasterized with resvg).
- **Step H prepared, 2026-12-17.** The branch `slate6-switch-over` holds the switch-over. On it,
  `cobalt-gpui` builds the `cobalt` binary and takes over the packaging metadata (product name
  "Cobalt SQL Works", identifier `dev.cobalt.sqlworks`, file associations, the NSIS template),
  so installs upgrade the egui Cobalt in place. Single instance is on. `release.yml` builds and
  packages `cobalt-gpui` on all three platforms, and the `gpui-preview` job is gone. The Mesa
  software-rendering DLL and its zip are gone too, because GPUI renders with Direct3D 11 on
  Windows. `crates/cobalt-app` is removed from the workspace, along with the egui workspace
  dependencies. The lockfile only lost packages; no remaining version changed. Merging the
  branch into `main` is the founder's sign-off for step H.
- **Checked through UI Automation, 2026-12-18.** The Windows session stayed locked, but UI
  Automation patterns (invoke, expand, select, set value) still work in the RDP session, so
  `scripts/uia/smoke-patterns.txt` ran against the GPUI app. It passes end to end: connect by
  expanding the server, set the query, Run, read "5 rows". Every top menu, the tab menus and
  all nine Settings pages open. The run found and fixed three gaps: expandable rows ignored the
  Expand action, dropdown buttons offered no Invoke, and selected buttons were not invocable
  (they are tabs, list options or tree items now). Earlier the same day, split ratios started
  being saved and Settings › Fonts and the font packs reached GPUI. Two differences stay:
  - Menu items cannot be invoked by UI Automation. `gpui-component` marks every item selected
    or not, and AccessKit never offers Invoke on such an element. Keyboard and mouse work. The
    fix is one line upstream (`menu/menu_item.rs`); vendoring the 6 MB crate for it is not
    worth it.
  - The masked password box hides its value and refuses a value set. Agents answer the prompt
    with the `password` verb.
- **Keyboard and mouse checked through GPUI's own dispatch, 2026-12-18.** The agent pipe's
  `press`, `type_text` and `pointer` verbs now work in the GPUI build. GPUI dispatches those
  events itself (key bindings, focus, hit testing, drags), so they run while Windows refuses OS
  input. They skip only the OS input layer. `scripts/gpui-keys.sh` (14 checks: typing,
  shortcuts, the palette, Settings, find, Enter and Escape in dialogs) and
  `scripts/gpui-pointer.sh` (11 checks: context menus on tabs, servers and columns, menu item
  clicks, splitting, connecting from the tree, dragging a table into the editor, a form dialog's
  Enter and Escape) all pass. They found and fixed three gaps: the workbench's request for
  editor focus was ignored (typing after Ctrl+N went nowhere); a closed dialog left the keyboard
  on a handle nothing draws, so shortcuts were dead until a click; and the password prompt and
  the connection picker had no Enter, Escape or arrow keys. One more upstream gap: the editor's
  find box (`gpui-component`'s search panel) has no accessible name.
- **Real input checked, 2026-12-18.** With the session unlocked, `scripts/uia/smoke.txt` passed
  against the GPUI app with OS keyboard and mouse input: a click in the editor, typing, F5, the
  password typed into the masked box, Connect, and "5 rows". A right-click opened the tab menu,
  and Escape closed it. Ctrl+, and Escape opened and closed Settings. F1, typing and Enter ran a
  palette command, and Ctrl+B undid it.
- **Visual review, 2026-12-18.** `scripts/uia/tour.sh` drives the GPUI app through 37 stops
  (results, the tree, stacked sets, sort, filter, run history, the cell viewer, totals, the
  profile, the chart, find, both plans, an error, many tabs, splits, a narrow window, dark mode,
  every sidebar view, the palette, connection dialogs, Settings, a notebook, a dashboard, a
  local query, the welcome pane, shortcuts, About) and saves a screenshot at each.
  `cobalt-uia shot` now draws the window's own pixels (`PrintWindow`), so a window in front
  does not end up in the shot. The founder's notes and the review led to these fixes:
  - Grid density: rows are the grid font size plus 11 px (24 px at the default 13), as in egui,
    and the grid follows Settings › Grid font size. gpui-component's default was 32 px.
  - Tab titles no longer overrun each other: a tab is 90–260 px with an ellipsis, the strip
    scrolls sideways and keeps the active tab in view, and **+** and the group menu stay put.
  - The editor toolbar keeps one row at any width. It measures itself at paint and gives
    things up in order: secondary labels, then secondary tools into a **⋯** menu, then the Run
    and connection labels, then Cancel and the right-hand buttons, then the database name.
  - Run history: the chips are one timeline, newest first, and clicking one highlights it in
    place and shows its result. Before, the clicked run swapped into the current slot. The
    egui app shares the change (`EditorTab::run_chips`).
  - Names in the sidebars, the welcome pane's buttons, plan node counts and the About window
    no longer run past their boxes. The chart fits its pane and labels its value axis only as
    far as the height allows. The dashboard toolbar wraps.
  - Kept as they are: the results tools at the bottom of the pane (the founder likes them)
    and the getting-started pane hiding the toolbar on an empty tab (as in egui).
- **Dialogs, 2026-12-18 (the founder's second pass).** A dialog that looks modal is modal:
  every dialog, Settings, About, Keyboard shortcuts and What's new sit over a dimmed window
  that takes no pointer input (a triple-click behind Execution options used to select editor
  text), and Escape or a click outside closes them as Cancel does. The palette and a column's
  filter popup close on a click outside too; menus opened from the popup keep it open. The
  tool windows (column profile, top values, filter builder, row form, conditional formatting,
  cell viewer, Spark log, lakehouse shadows) stay beside the work, take the keyboard when they
  open, and close on Escape, also after a click elsewhere (`floats.rs`). Also: the OS title bar
  follows the app's theme, the palette is as tall as its list in whole rows, and a run with
  no result set to show (an estimated plan) keeps the history row under its message.
  `scripts/gpui-dialogs.sh` checks all of it (21 checks). The renderer draws a translucent
  pure black as nothing, so the dimming is a near black.
  Later the same day the founder ruled on the long forms (Connection, Import, Export, Analysis
  Services endpoint): a click outside does nothing, and Escape on a changed form asks "Discard
  your changes?" first (`dialogs/guard.rs`); Cancel closes at once.
- **Editor, 2026-12-18 (the founder at work).** Three egui fixes the port had lost, and what an
  audit of the egui editor found next to them:
  - Running a selection ran the whole script: the editor's selections never reached the
    state. `pull_editors` now copies the selections and caret into `tab.editor` (bytes to
    characters), so F5, Ctrl+Enter, the estimated plan, Run to file and the query shortcuts
    see them.
  - Ctrl+Alt+Up/Down moved the tab group instead of adding a cursor: the command keys had no
    context, and GPUI counts a binding without one as the deepest, so they beat the editor's
    own keys. They are now bound in the root's `Cobalt` context (`keymap::CONTEXT`).
  - Ctrl+/ and Shift+Alt+A did nothing. The comment toggles moved from the egui editor into
    `editor_core`, and both front ends use them.
  - New in `editkeys.rs`, as in the egui editor: Alt+Up/Down move lines, Shift+Alt+Up/Down
    duplicate them, Ctrl+Shift+K deletes them, Ctrl+D and Ctrl+Shift+L, Shift+Alt+I, whole-line
    copy, cut and paste, smart Home, Ctrl+Up/Down, Ctrl+Shift+Z. They are bound in the editor's
    `Input` context; only the query editor handles them, so other text boxes fall through.
    `CobaltView::edit_active` runs any `editor_core` edit as one undoable change.
  - Ctrl+G opens the palette in line mode (`:` and a number). Format and Uppercase keep the
    caret's line, and Format leaves DAX alone. The query shortcuts (Alt+F1 = `sp_help`) are
    bound, except on a key a command has. The tab size, spaces, word wrap and closing-bracket
    settings reach the editor. A restored tab gets its caret back.
  - Keyboard column select (Ctrl+Shift+Alt+arrows) and Alt+click to remove a cursor came back on
    2026-12-23 (w-c985), in query editors and notebook cells.
  - Find follows the keyboard (w-fb96, 2026-12-23): with the grid or its find bar focused, the Find
    key opens find in results, whatever key it is bound to. `scripts/gpui-results.sh` checks it.
  - A name dragged from a sidebar lands at the pointer (w-ff00, 2026-12-23), in query editors and
    notebook cells (`editkeys::drop_text`). `scripts/gpui-pointer.sh` checks the query editor.
  - Up from a selection starts at the selection's start (w-57e4, 2026-12-23). GPUI's own Up starts
    two characters before it, so `editkeys.rs` collapses the selections first.
  - `scripts/gpui-editor.sh` checks the keys and the runs (38 checks).
- **Audit of what the port dropped, 2026-12-22.** Three static comparisons with the last egui
  source (`cde6d93:crates/cobalt-app/src`): settings no code reads, UI text that is gone, and
  workbench fields, actions and functions that only egui used. It did not exercise the app, so a
  control that is drawn but broken would not show up. Found, each a work item in the Aspen project
  "CSW":
  - The plan viewer lost most of Slate 2 (w-1c0f). Back since 2026-12-22; `scripts/gpui-plan.sh`
    checks it on SQL Server, PostgreSQL, and DuckDB plans. Three things differ from egui on
    purpose: the top operations start hidden, a plan opens at a readable zoom (80%) instead of
    fitted, and the findings step aside while you compare two plans.
  - The Messages pane lost go to line, the Statistics table, Copy all and Open folder (w-f2ac).
    Back since 2026-12-23, in `messages.rs`; `scripts/gpui-messages.sh` checks it.
  - Editor font size and bracket wrapping were ignored (w-c72f; back since 2026-12-23. The size is
    set on the query editor and notebook cells, not in the theme, so no other text moves.
    `appearance.ui_font_size`, which nothing read, is gone: UI scale covers it), as was the current-statement
    highlight (w-a871; it and the gutter timings came back on 2026-12-22, in `marks.rs`).
  - Notebook cells had no completion and none of `editkeys.rs` (w-0739). Back since 2026-12-23.
    Keys, completion, and editor commands find their editor with `editkeys::target`: the query
    editor or a cell, never the hidden editor a notebook tab also has. Before, **Ctrl+/** or
    **Format** in a notebook changed that hidden text. A code cell doesn't follow the word wrap
    setting, because its height comes from its line count. `scripts/gpui-notebook.sh` checks it.
  - Local tabs lost the diff chips, the file's name, Import into a connection, and the hover that
    lists the tables (w-f8de). Back since 2026-12-23. In a narrow group the notes shrink to icons,
    the chips become one menu, and Import moves into **⋯**. The chip shown as selected comes from
    the grid's own filters, so it is right after a new run. `scripts/gpui-local.sh` checks it.
  - The completion report (w-1c92).
  - Small losses (w-dd1d). Back since 2026-12-23: tooltips on menu entries and controls that explain
    what an action does or costs, Alt+letter keys in dialogs, the card that says what dropping a
    file does, and the count of cursors and selected characters in the status bar. The old and new
    tooltip texts were compared by script, not one by one, so a minor one may still be missing.
    Left out on purpose:
    - A bare letter doesn't answer a dialog, as it did in egui: stray typing could run a guarded
      write. Use Alt with the letter.
    - macOS has no Alt letters, because Option types characters there.
    - Entries in plain drop-down lists, such as the Import dialog's targets, have no tooltips.
  - Tab to accept a completion was a port loss too; it came back on 2026-12-22.

  Left out on purpose: the renderer choice and the software-rendering notices (GPUI uses Direct3D
  11), egui's frame-time log, and the agent's screenshot verbs (`cobalt-uia shot` does that).
