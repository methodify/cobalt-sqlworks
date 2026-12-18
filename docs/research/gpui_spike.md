# GPUI spike: what the evaluation's questions came back with

*2026-12-17. The three-day spike from `gpui_evaluation.md` §7, run on the founder's Windows machine
in one session. The code is throwaway, in a separate local repository:
`C:\LocalData\projects\cobalt-gpui-spike` (not pushed anywhere). It builds against `gpui` 0.3.0 and
`gpui-kit` / `gpui-component` 1.0.0, and uses Cobalt's own `cobalt-core`, `cobalt-driver` and
`cobalt-results` crates by path.*

## 1. What was built

About 670 lines of Rust:

- **A shell.** A tree of `cobalt_test`'s tables loaded over a metadata connection, a tab strip with
  **+**, a SQL editor with tree-sitter highlighting and line numbers, a toolbar, and a `DataTable`.
  Double-clicking a table opens `SELECT TOP (1000)` in a new tab and runs it.
- **The grid over Cobalt's result store.** A 43-line `TableDelegate` reads `ResultSet::cell_text`
  (Arrow chunks, spill, display cache). A **Two grids** button puts a second `DataTable` over the
  same result set.
- **The tokio bridge.** `cobalt-driver` runs on its own tokio runtime. Results travel to GPUI over
  `futures-channel` channels, which work on any executor. The first result set is handed over as
  it starts and fills in place, as in Cobalt. This took 117 lines and needed nothing from Zed.
- **One real dialog.** The SQL Server part of the connection dialog: engine, server, port,
  connection string with **Apply**, authentication with the fields for each method, encryption,
  trust, database, name, read-only guard, and **Test**, **Cancel**, and **Save**. It is 205 lines;
  the egui original is 371 (it also covers file databases and PostgreSQL).
- **A frame meter.** When you click **Measure fps**, the app scrolls every visible grid by a page
  on each frame for 5 seconds, so every frame draws new cells, then reports frame times.

The three source files compiled on the first attempt once the API had been read. The API reads
like the egui code it replaces, plus entities and subscriptions for state.

## 2. Measurements

The machine reaches its display through Remote Desktop: the window sits on the Microsoft Remote
Display Adapter at **32 Hz**, so neither framework can show more than 32 frames per second here.
The figures that separate the two are CPU per frame and whether 32 fps holds.

The Cobalt figures come from an optimised Cobalt 0.18.0 built with the agent feature in a separate
target directory (never shipped), driven over `egui_agent`. The spike figures come from an
optimised build with debug assertions on, which `gpui-kit`'s driver needs.

| | GPUI spike | Cobalt (egui) |
|---|---|---|
| 1,000,000 rows, 7 columns, to the grid | 4.8–5.7 s | 4.3 s |
| Memory added by those rows | +162 MB | +161 MB |
| One grid: frame rate | 32 fps (the cap), scrolling a page every frame | 32 fps (the cap), still, repainting every frame |
| One grid: CPU per frame | about 0.5 ms (process CPU ÷ frames) | 3.0 ms mean (Cobalt's own meter) |
| Two grids: frame rate | 32 fps, p95 frame 31.7 ms, both scrolling | **26 fps**, 38 ms per frame, still |
| Two grids: CPU per frame | about 0.8 ms | 3.5 ms mean |
| Idle | no frames, no CPU | no frames, no CPU |
| First frame after start | 500–730 ms | not measured |

What this says:

- **Loading is the same**, because both use the same driver and result store. The UI framework
  doesn't touch that path.
- **GPUI draws the grid for about a sixth of egui's CPU, while doing more work.** It scrolled to new
  rows on every frame, and egui only repainted a still grid. With two grids, egui fell below the
  display's 32 Hz and GPUI held it. The time egui loses is mostly outside the CPU: 38 ms per frame
  against 3.5 ms of CPU, which points at wgpu's DX12 path and presentation. GPUI renders with
  Direct3D 11 on Windows.
- Windows counts process CPU time in 15.6 ms steps, so the GPUI figures are estimates over about
  160 frames. The two meters aren't identical: Cobalt's counts the frame's own CPU time, and the
  spike's counts every thread in the process. Both differences favour egui, so the gap is real.
- The evaluation's "two million-row grids drop to about 30 fps" was measured on this same 32 Hz
  display, so part of it was the cap.

### Build

| | GPUI spike | Cobalt |
|---|---|---|
| Cold debug build (with Cobalt's driver crates) | about 7.5 min | about 10 min (whole app) |
| Cold release build | 8.3 min | 15.5 min (with the agent feature) |
| Incremental debug build after a one-line change | **31–49 s** for 670 lines | 173 s for the 44,000-line app crate |
| Release exe | 58 MB | 117 MB (more crates: export, Delta, DataFusion, Spark) |

The incremental time is the warning sign. GPUI and `gpui-component` are generic-heavy, and the
spike's 670 lines already take half a minute to rebuild. Nothing here predicts what a 20,000-line
GPUI UI would take; it could be worse than Cobalt's 173 s, and the edit-run loop matters more
during a port than at any other time. Splitting the UI into several crates is the usual remedy and
would have to be planned in from the start.

### Toolchain

`gpui` 0.3.0 doesn't compile on Rust 1.99 (it uses `str::trim_prefix`). It needs **Rust 1.100**,
the newest stable, released 2026-11-09. The spike pins it with `rust-toolchain.toml`. Cobalt
declares `rust-version = "1.85"` and builds for Linux in a `rust:1.95` image, so a port means
following GPUI's toolchain, as the evaluation expected.

## 3. Driving it from outside, and accessibility

This is where the spike changes the evaluation most. The evaluation said nothing first-party drives
a GPUI app, and that editable text doesn't expose its value. Both are out of date.

**`gpui-kit`'s driver.** `gpui-kit` 1.0 has a `driver` feature: in a debug build with
`GPUI_KIT_DRIVER=stdin` (or a Unix socket), the app takes one command per line (`find`, `click`,
`scroll`, `key`, `drag`, `wait`) and answers each with one line of JSON. Elements are found by id,
label, or role. The spike's measurement scripts ran entirely on it. Its limits:

- no screenshots on Windows (it needs an offscreen renderer Windows doesn't have);
- a label with a space in it can't be used as a selector, so give controls ids;
- a plain `div` is only visible to it with `.role(...)`, `.aria_label(...)`, and
  `.test_support()`. `gpui-kit`'s own components (buttons, tabs, tree rows, the table) need nothing.

**Windows UI Automation, release build, no driver.** GPUI's window reports itself to UI Automation
through AccessKit. From PowerShell, with no change to the app:

- buttons, tree items, tabs, the status lines, and the grid all appear with their roles and labels;
- **Run** can be invoked through the Invoke pattern, and the status line then reads
  `status Running…`;
- the editor supports the Value and Text patterns, so its full text can be read (the evaluation
  said it couldn't);
- the grid exposes its header and the visible rows and cells (152 elements), with each row
  labelled by its cell text.

That is enough to rebuild `egui_agent`'s verification on UI Automation. egui also reports through
AccessKit, so one UI Automation driver could check **both** apps during a port, the egui app as the
reference and the GPUI app as the candidate. On macOS, the same idea works through the macOS
accessibility API; it's untested here.

**A sharp edge.** Two `DataTable`s side by side in plain wrappers gave two accessibility nodes the
same id. A debug build **panics** on this ("Duplicate a11y node id"); a release build silently
drops the node. It only happens while an assistive client is connected, which is why the driver
runs didn't catch it and the first UI Automation query did. Every repeated component needs a
distinct id, and tests have to run with an accessibility client attached.

**Found in Cobalt along the way.** Cobalt's password prompt doesn't put its text box in the
accessibility tree: the label, checkbox, and **Connect** are there, but the field isn't. A screen
reader user can't find it. That's a bug to fix in the egui app regardless of GPUI.

## 4. Against the evaluation's objections

| Objection (evaluation §4) | After the spike |
|---|---|
| One week old, pre-1.0, breaking changes queued | Unchanged. `gpui-kit` pins `gpui = "=0.3.0"`, and also offers the "GPUI Fast" fork behind a feature. |
| Accessibility opt-in and incomplete | Mostly resolved on Windows. Kit components are labelled; plain elements need role and label; the editor exposes its text. Duplicate ids are a trap. Screen readers themselves weren't tested. |
| No external automation | **Resolved.** UI Automation works on release builds, and `gpui-kit` ships an in-process driver. |
| Two executors, no published bridge | **Resolved** for Cobalt's shape: 117 lines with `futures-channel`. |
| Windows rough edges | Not seen in this spike (one window, one monitor, over Remote Desktop). Multi-monitor, IME, and leaks weren't tested. |

New costs the evaluation didn't list: GPUI needs the newest stable Rust, and incremental builds
are slow for the size of the code.

## 5. Recommendation

The spike removes two of the evaluation's three blocking objections, automation and the executor
bridge, and shows a real rendering advantage: about a sixth of the CPU per frame, and 32 fps held
where egui drops. What's left is churn (pre-1.0, a newest-Rust toolchain) and compile time.

I recommend **going ahead with Slate 6 in a way that never stops the egui app shipping**:

1. **First, a framework-neutral verification tool.** A small CLI that drives any AccessKit app
   through UI Automation (find, invoke, set value, read text and grid cells). Point it at the egui
   Cobalt now, fix what it can't reach (starting with the password box), and it becomes the
   parity check for every ported screen.
2. **Port in vertical slices behind a second binary** (`cobalt-gpui`), sharing every non-UI crate:
   the shell and Servers tree, then the editor, then the grid and results, then dialogs. Each slice
   passes the same UI Automation checks as its egui counterpart before the next starts.
3. **Split the GPUI UI into several crates from the start**, to keep incremental builds under a
   minute.
4. **Pin GPUI and `gpui-kit` exactly** and upgrade on purpose, one release at a time.

The alternative is to wait for `gpui` 0.4 with a migration guide before starting step 2. Step 1 is
worth doing either way.

This is the founder's call.
