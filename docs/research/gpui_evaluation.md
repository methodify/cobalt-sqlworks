# GPUI as Cobalt's UI framework: a critical evaluation

*2026-12-16. Written at the founder's request to weigh GPUI (Zed's framework) against egui for
Cobalt and future desktop apps, without favouring the status quo. Facts about GPUI are as of
this date, with sources gathered by a research agent (links in the session notes; the key ones
are inline).*

*Update 2026-12-17: the spike in §7 has run. Its results, in `gpui_spike.md`, overturn §4's points
on external automation, editable-text accessibility, and the executor bridge.*

## 1. The question, stated fairly

Cobalt is about 92,000 lines of Rust. Only the app crate (44,000 lines) depends on egui, and the
directly egui-bound code is about 20,000 lines under `ui/` plus a dozen other files (app.rs,
agent.rs, parts of state.rs). The drivers, the results store, the local engine, the SQL tooling,
auth, export, tabular, Spark and the session actors (about 48,000 lines, plus most of ops.rs and
state.rs) do not touch the UI framework. So a port is a rewrite of the presentation layer, not
of the product. That makes the question a real one.

## 2. What egui actually costs us today

Honestly listed, from this project's own history:

- **We built a lot that a richer kit would give us.** A code editor (about 3,200 lines: text
  model, multi-cursor, pairs, snippets, completion popup), editor groups and docking
  (`layout.rs`), the tree rows, a matrix view, dialog layout. egui gives primitives; every
  "app-grade" control was ours to write.
- **Immediate mode fights a big stateful app.** State that a retained framework keeps per widget
  we keep in `egui::Id` temp data or in our own structs (focus frames, compact toolbar flags,
  results toolbar rows). Layout surprises are real: an overflowing `ui.horizontal` silently widens
  its parent (the 0.12.1 toolbar bug).
- **Every frame redraws everything visible.** Two million-row grids side by side drop to about
  30 fps. Fine for most use, but a ceiling.
- **The visual ceiling is lower.** egui text is grayscale-antialiased and the look reads as a
  developer tool. SQLly's screenshots look like a finished commercial product; ours look
  competent.
- **egui churns too.** 0.36 → 0.37 took a day of fixes and silently dropped the system clipboard
  (shipped in two releases before we caught it). The difference from GPUI is degree, not kind.
- **wgpu on Windows** needed a forced DX12 backend for mixed-GPU machines.

And what egui gives us that is easy to undervalue:

- **Accessibility for free.** Every egui widget reports to AccessKit by default. That is not only
  a feature for screen-reader users; it is the foundation of our whole verification method.
  `egui_agent` drives the app through the accessibility tree; every slate since September has
  been checked that way.
- **Stability of the ecosystem.** egui has been on crates.io for years with predictable minor
  releases, and its companions (egui_table, egui_plot, egui-notify, egui_commonmark, kittest)
  track it.
- **Embeddability and simplicity.** No second executor; tokio runs alongside.

## 3. What GPUI offers

- **A retained, reactive model** (entities, contexts, views that re-render on notify, taffy
  flexbox layout, Tailwind-like styling). For an app of Cobalt's size this is arguably the
  better fit: state lives with the views that own it, and only changed views rebuild.
- **Native Windows rendering**: Direct3D 11 and DirectWrite, no wgpu on Windows. Better text, and
  the mixed-GPU problem goes away.
- **gpui-kit (Longbridge's gpui-component), 1.0 on 2026-12-14**: 75+ components including a
  virtualized DataTable with pinned, resizable, sortable columns and cell selection, a Dock,
  Tree, an Editor with tree-sitter and LSP hooks, charts, command palette, dialogs. Used in a
  commercial trading app. This would replace much of what we hand-built, though the editor and
  grid would still need our features (multi-cursor details, Edit Data, number formats, find).
- **A strong in-process test harness**: deterministic scheduling, simulated input, property
  tests, leak detection, a headless Direct3D 11 renderer for screenshots.
- **Momentum**: its own repository and crates.io releases since 2026-12-09, a docs site, Apache-2.0,
  several SQL clients already built on it, SQLly among them.

## 4. What GPUI costs, today

- **It is one week old as a standalone framework.** gpui 0.3.0 shipped 2026-12-09 after 13 months
  without a crates.io release. It is pre-1.0, tracks the latest stable Rust with no MSRV promise,
  and has 22 breaking-change notes queued after the tag. One real port from the community
  republication to 0.3.0 hit 50 compile errors and behaviour changes. Zed keeps merge rights on
  the core; forks (gpui-pre, gpui-fast, gpui-ce) split the ecosystem, and gpui-kit pins
  `gpui = 0.3.0` exactly.
- **Accessibility is opt-in per element and incomplete.** Roles and labels must be declared by
  hand on every control; editable text does not yet expose value and selection; cached views drop
  their nodes; a tracking issue opened on 2026-12-16 lists core gaps. Zed itself still ships with
  accessibility switched off. For Cobalt this is two losses at once: screen-reader users, and our
  agent-driven verification.
- **No external automation.** Nothing first-party drives a GPUI app from outside. The one
  community tool needs a patched GPUI. In-process tests explicitly do not exercise native input
  or screen readers. We would have to build our verification harness again, inside the app.
- **Two executors.** GPUI owns the event loop and its own executor; our tokio-based drivers
  (tiberius, tokio-postgres, reqwest) would need a bridge, and Zed's own bridge is not published.
- **Windows rough edges** in open issues: multi-monitor window bounds, leaks across application
  lifecycles, GPU memory after window close, IME cancel, Magnifier caret tracking. Right-to-left
  text and several emoji cases are unfinished.

## 5. What a port would cost Cobalt

- Rewrite about 20,000 lines of `ui/`, plus app.rs, the agent channel and the egui types held in
  state.rs (grid state, layout rects, chart views). Restructure state into GPUI entities.
- Rebuild the verification harness (about 40 scripts and 2,400 lines of agent verbs) on GPUI's
  test context or a patched automation layer.
- Re-verify every shipped feature: connections, grid, editor, charts, plans, notebooks, Explore,
  dashboards, Files, Fabric, Spark.
- At this project's pace, six to ten weeks of slates during which the roadmap stops, followed by
  a period of regressions. The non-UI 60% of the code carries over unchanged, which is what keeps
  the number that low.

## 6. Verdict

**For Cobalt, not now; decide again with evidence, at a defined point.** The case for GPUI is
real: a better model for a large app, better Windows text, a component kit that would retire
much of our custom UI, and a higher visual ceiling. But today it would cost us the two things
our development rests on, accessibility and external automation, on a framework one week into
its independent life with a stream of breaking changes ahead. Ten weeks of no features to land
on a moving base is a poor trade this month. It may be a good trade in six months.

**For new desktop apps:** GPUI is a reasonable choice for a greenfield app where polish matters
and screen-reader support is not a launch requirement, provided you accept pinning, frequent
upgrades and writing your own test harness. If accessibility or outside automation is a
requirement from day one, egui (or Slint, or a web stack) is still the safer pick.

## 7. How to decide with data instead of opinion

A three-day spike, throwaway code in a separate repository:

1. A GPUI + gpui-kit shell with a tree, a tab strip, an editor pane and a DataTable fed from
   Cobalt's own `cobalt-results::ResultSet` (one million rows), with the session actor on tokio
   behind a bridge.
2. Measure on the founder's mixed-GPU Windows machine: grid scroll frame rate and memory, text
   quality next to egui, cold start, binary size, clean and incremental build times.
3. Try to drive it from outside: the accessibility tree through Windows UI Automation, and
   gpui-kit's headless test windows. Note what would have to be built to replace egui_agent.
4. Port one real dialog (the connection dialog) to feel the cost per screen.

Revisit criteria, any time after the spike: GPUI has shipped two or more minor releases with a
migration guide each; the accessibility tracking issue is closed and Zed ships with
accessibility on; there is a working way to drive a GPUI app from outside without patching it;
gpui-kit follows the official crate within weeks.
