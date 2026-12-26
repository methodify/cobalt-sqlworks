# Pop-out windows: which views can leave the main window

*Status: slice A (the plan and the cell viewer) built 2026-12-24 (w-6d60); the code is in
`crates/cobalt-gpui/src/popout.rs`. The operator agreed to the recommendations in section 5 on
2026-12-23. Slice B (result sets with the chart, pivot, graph, and map) built 2026-12-25 (w-ce6d).
Slice C, dashboards, built 2026-12-25 (w-6acc).*

You press **Pop out** on a plan, and it moves to its own window, which you can put on a second
monitor while you edit the query. Next time, it opens where you left it.

## 1. What SQLly does

[SQLly](https://sqlly.app/changelog/v0-91-0) added this piece by piece between versions 0.70.0 and
0.91.0: results, the relationship diagram, the row editor, View Row as Form, data transfer,
connection management, and the server monitoring panes. Edits in progress move with the dialog. The
version notes don't say whether a window's place is remembered.

## 2. Candidates

A view is worth popping out when you look at it while you work somewhere else. A dialog that asks
one question and closes isn't.

| View | Why you'd want it in its own window | Work | Proposed |
|---|---|---|---|
| **Execution plan**, including a comparison of two | Needs space, and you read it while you change the query | Medium | Yes, first |
| **Result set**: grid, chart, or pivot | Keep a result or a chart in view while you write the next query | Large | Yes, second |
| **Cell viewer** | Long JSON or XML beside the grid, updated as you move to another cell | Small | Yes, first |
| **Graph view and lineage** | Large graphs | Comes with result sets | Yes, second |
| **Dashboard** | Stays on a second monitor and refreshes | Medium | Yes, third |
| Column profile, row form | Useful beside the grid, but both already move inside the main window | Small each | Later, if you miss them |
| Spark session log | Follow it while a notebook runs | Small | Later, if you miss it |
| Editor tabs and groups | A different feature, *second windows* in `editor_groups.md`: whole tabs, each with its own editor and layout | Very large | No |
| Settings, export, import, and connection dialogs | You finish them and close them | Medium | No |
| Confirmations and small forms | They must stay in front of what they ask about | – | No |

## 3. How it behaves

- **Pop out** is a button in the view's toolbar and an entry in its menu. The view moves; it is
  never in both places. Its old place says "In its own window", with a **Bring back** button.
- **Closing the window brings the view back.** Nothing is lost, and a running query isn't touched.
- **The window belongs to its tab.** Closing the tab closes it. A new run of the tab shows the new
  plan or result in the same window. If the new run has none, the window says so and stays open.
- **Closing the main window closes them all** and quits Cobalt, as it does today.
- **The title** names the view and the tab, for example *Plan · SQLQuery_3*.
- **Place and size are remembered for each kind of view**, including the monitor. When that monitor
  is gone, the window opens over the main one. The main window already works this way. A second
  window of the same kind opens slightly offset.
- **After a restart, nothing pops out by itself**, because results and plans aren't kept.
- **The results move as a whole**: every set of the run, in the layout you chose, with the tools, the
  run history, the find bar, and the filter windows. A line at the bottom shows how the run stands and
  what the selected cells add up to. The window stays with its tab while you work in another one.
- **A question or a new tab opens in the main window**, for example **Save as table**. If it is a
  question, Cobalt first shows the tab it is about.
- **A dashboard moves as a whole**, with its toolbar, and refreshes on its timers while you work in
  another tab. **Add tile** and **Edit tile** ask in the main window. If you pin a result to a dashboard
  that is in its own window, you stay on the query.
- **Keys.** The view's own shortcuts work in its window. F5 there runs the tab's query, so you can
  rerun it without going back. In a dashboard's window, F5 refreshes every tile and Ctrl+S saves the
  dashboard.

The switch is **Settings › Advanced › Features › Pop-out windows**, on by default.

## 4. How it is built

The app has one window and one root view, `CobaltView`, which owns all state. A pop-out window gets
a small root of its own that draws one view from the same state, so nothing is copied or kept in
step. These parts assume a single window today and need work:

- keyboard focus, and the shortcuts that act on "the active tab"
- menus, tooltips, and toasts, which must appear in the window you are using
- redrawing: a finished query must update every window that shows it
- the agent channel and the check scripts, which look for one window
- background work: GPUI's `update_in` uses the window that drew the state last, so the loops that run
  the app name the main window themselves
- text boxes: one belongs to the window that made it, so each pop-out window has its own. The find bar's
  is made again when the results change windows; its text is in the state.
- floating windows (a filter, Top values, the cell viewer): each window keeps its own list
  (`floats::swap`), which decides what gets the keyboard and what Escape closes
- the grid itself moves: a table isn't tied to a window, so its scroll position and selection stay

Slices: **A** the window itself, the cell viewer, and the plan; **B** result sets with the chart,
pivot, and graph; **C** dashboards.

**Checks.** Unit tests for the remembered place, including a monitor that is gone. A UI script pops
each view out, reruns the query, closes the window, closes the tab, and restarts to compare the
window's place. **For you to check:** a second monitor, and one with a different scale, which the
scripts can't do.

## 5. Decisions

1. **Which views?** Recommended: the plan, the cell viewer, result sets (with chart, pivot, and
   graph), and dashboards.
2. **Does closing the window bring the view back?** Recommended: yes. The alternative closes the
   view, as SQLly does for its monitoring panes.
3. **Is slice A enough for a first release?** Recommended: yes. Result sets are the largest part,
   and slice A shows whether you use the feature.
