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
