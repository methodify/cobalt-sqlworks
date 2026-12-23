# Procedure mode: deploy and run in one step

*Status: proposed 2026-12-23 (w-e36c). Nothing is built. Section 7 lists what needs a decision.*

You edit a stored procedure, fill in its parameters above the results, and press one button. Cobalt
deploys the procedure, runs it with those values, and shows the results. A **Test run** does the
same and then puts everything back, so you can try a change without keeping it.

Today that takes three steps: run the `ALTER`, write an `EXEC` with a `DECLARE` for each parameter
somewhere else, and run that.

## 1. What SQLly does

[SQLly 0.15.0](https://sqlly.app/changelog/v0.15.0) calls it *procedure mode*. When a tab begins
with `CREATE` or `ALTER PROCEDURE`, a **Proc** button lights up. With it on:

- A strip shows a field for each parameter, with a **NULL** box, and the outputs after a run.
- **Run** deploys the procedure first, and then runs it.
- It switches between `CREATE` and `ALTER` to match the server.
- A **Rollback** box wraps both steps in a transaction that is always rolled back.

The notes don't say which engines it works on.

## 2. What we would build

When the tab holds one procedure definition, the parameter strip that Cobalt already has shows the
procedure's own parameters, with two buttons:

| Button | What it does |
|---|---|
| **Deploy and run** | Deploys the procedure, then runs it with the values in the strip |
| **Test run** | The same inside a transaction, then rolls back |

- **F5 doesn't change.** It runs the text in the editor, which deploys the procedure and nothing
  more. This differs from SQLly on purpose: someone who presses F5 to save a procedure doesn't
  expect it to run.
- **Parameters.** Each field shows the type. An empty field uses the default; a parameter without
  one must have a value. A **NULL** box sets `NULL`. Values are checked before anything is sent.
- **After the run**, the strip shows the return code and the output values. Result sets, messages,
  and an actual plan appear where they always do.
- **If the deployment fails, nothing runs.** Otherwise you would be looking at results from the old
  version.
- **The script as you wrote it stays in the editor.** Cobalt sends `CREATE OR ALTER`, which keeps
  the permissions granted on the procedure, whichever verb you wrote.
- **History** keeps what was sent, so you can see the values that a run used.

## 3. What a test run can't undo

I tried this on SQL Server 2022. After a rollback, the old definition was back and the inserted
rows were gone, including when the procedure had its own `BEGIN TRAN` and `COMMIT`.

**The exception is a procedure that ends a transaction it didn't start.** A lone `COMMIT` inside the
procedure kept both the new definition and the inserted row. Cobalt can detect this only afterward,
because the transaction is gone. It would then say, in red, that the changes were kept. It would
also warn before a test run when the text has more `COMMIT`s than `BEGIN TRAN`s.

A rollback also doesn't undo identity and sequence numbers that were used, or anything done outside
the database, such as mail or a linked server. While a test run is going, other sessions that call
the procedure wait for it. The button's tooltip would say so.

## 4. Safety

- On a connection with the read-only guard, both buttons ask first. A test run asks too, because of
  section 3.
- If you opened the procedure with **Script as > ALTER** and someone has changed it on the server
  since, Cobalt asks before it overwrites their version. SQLly's notes don't mention this check.

## 5. Where it works

| Engine | Deploy and run | Test run |
|---|---|---|
| SQL Server 2016 SP1 and later, Azure SQL, SQL database in Fabric | Yes | Yes |
| Fabric Warehouse and SQL analytics endpoint | Yes, by the documentation | Not until we try it: the documentation doesn't say that a procedure can be created inside a transaction |
| Older SQL Server, Azure Synapse | No. They lack `CREATE OR ALTER`. | No |
| PostgreSQL | Later | Later |

Trying it on the Warehouse would create and drop one procedure in a test schema, and I would ask you
first.

**Not in the first version:** functions, views, and triggers; a file with several procedures; table
parameters (an empty table is passed); and stepping through code.

## 6. Switch and checks

**Settings > Advanced > Features > Procedure mode** (default on) hides the fields and buttons.

A check script would run against the Docker server: every parameter type, defaults and `NULL`,
outputs and the return code, a failed deployment that must not run the old version, a test run that
leaves nothing behind, the lone `COMMIT`, the read-only guard, and a change made by someone else.

## 7. Decisions

1. **F5.** Leave it as deploy only, with separate buttons (recommended), or deploy and run as SQLly
   does?
2. **Test run.** Include it, with the limits in section 3 (recommended), or leave it out because it
   can't undo everything?
3. **Someone else's change.** Ask before overwriting it (recommended), or leave that check out?
4. **Functions.** Start with procedures only (recommended), or include functions, which would run as
   a `SELECT`?
