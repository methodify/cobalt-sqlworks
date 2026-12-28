# D019: The dev agent channel is uipilot

**Status:** asked for by the founder, 2026-12-27 · supersedes the wiring in D007 ·
**Revisit when:** uipilot and `gpui-kit` need different versions of GPUI

## Context

D007 put egui_agent in the app from its first commit. The move to GPUI left it behind, so
`cobalt-gpui` had a pipe server of its own that spoke egui_agent's protocol and answered only
Cobalt's verbs. To find an element, a script asked Windows UI Automation for its place on the screen
and sent a pointer event there. egui_agent is now uipilot, and it supports GPUI 0.3, the version
Cobalt builds.

## Decision

- **`uipilot_gpui` serves the pipe.** Our server is gone. Cobalt's verbs, their names, their
  arguments, and the pipe names stay as they were.
- **Cobalt's verbs come first, uipilot acts on elements.** A verb with no target goes to
  `cobalt_workbench::agent`. A verb with a target, `set-value`, `query`, and `wait-for` work on the
  accessibility tree that GPUI builds. `snapshot` carries `state` under `data`, so `wait-for` can
  wait for a value in it.
- **It stays out of release builds.** `uipilot_gpui` is an optional dependency behind the `agent`
  feature, and the channel opens only when `COBALT_AGENT` is set.
- **Screenshots have their own feature, `agent-shots`.** They turn on GPUI's `test-support`, which
  changes its executor and app code. The checks run on the plain `agent` build, which is closer to
  the app people install.
- **`cobalt-uia` stays, for one script.** `scripts/gpui-screenreader.sh` reads the window as a screen
  reader does, through Windows, which uipilot doesn't test.
- **The check scripts share `scripts/lib.sh`.** They find an element by its label or role, and click it
  with uipilot's mouse, so hit testing still applies (w-8e32). Cobalt's `pointer` verb stays for a point
  inside an element, such as a place on a map.
- **CI runs the app without a display, on Linux.** `COBALT_HEADLESS=1` uses GPUI's headless windows,
  which do layout, text, and input, and draw nothing. They have no frame clock, so the dev build draws
  ten frames a second itself. `scripts/headless.sh` runs the check scripts that use uipilot alone.
  Screenshots, the desktop's own windows, and what Windows shows a screen reader stay with the checks
  on Windows.
