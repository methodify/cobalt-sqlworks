# Diagnostics that users can share

*Built 2026-12-25 (w-6614).*

When something is slow or fails on a computer we can't see, **Help > Collect Diagnostics** gives a report that says which step took the time. You choose **Start**, do the slow thing, come back, and save or copy the report. It is off until you start it, it ends when Cobalt closes, and Cobalt sends it nowhere. For that reason it has no switch under **Features**.

## Why it can be shared

The recorder (`crates/cobalt-core/src/diag.rs`) can't hold a name. A step takes only:

- words from Cobalt's source (`&'static str`)
- numbers, sizes, and times
- an error's kind and its number, never its message

There is no function that takes a run-time text, so a server, a database, a table, a path, a query, a value, or an account can't get in by mistake. Keep it so. Where a table matters, record its number. `crates/cobalt-workbench/tests/diagnostics.rs` opens a file, runs queries, browses, fails to open another file, and checks that no name, path, or value is in the report.

## What it records

| Step | What it says |
|---|---|
| `connect` | the engine, for a tab or for browsing, the kind of error |
| `sign-in` | the way of signing in |
| `query` | batches, results, rows, the time to the first rows, the server's error number |
| `browse` | what was asked for, and how many came back |
| `bacpac.…` | the kind of drive, the file's size, and for each step its reads, what they read, and the time they took |

The top has the version of Cobalt and of Windows, memory, processor threads, and the memory budget. A step that still runs says so, with its time so far. The report keeps the last 5,000 steps.

To record another part of the app, add `let step = diag::step("area.what");` where it starts. The step ends when it is dropped. It costs one atomic read while nothing is collected. Exports, imports, and the Fabric requests aren't recorded on their own yet.

## What it found first

A bacpac took minutes to open on a work computer. On a made-up file of 810 MB (15,000 tables, 40,000 parts), opening made 160,000 reads of a few bytes to a few kilobytes. The `zip` crate reads the list of files in small pieces, Cobalt opened the zip twice, and it read every part's own header. A local SSD hides this: 0.5 s. At 1 ms for each read, on a network drive or with a scanner in between, it is almost three minutes.

`crates/cobalt-bacpac/src/directory.rs` reads the list in one go, and a part's header only when the part is read. The same file now opens with 30 reads. What remains is the work on `model.xml`, which grows with the number of columns.
