# Plans that explain themselves (Slate 2)

*Status: built 2026-12-16, unreleased. Roadmap Slate 2 (`roadmap_sqlly.md` §4).*

The plan viewer shows what SQL Server will do. This slate makes it say what is wrong and
what to do about it, in plain language, and brings PostgreSQL and DuckDB plans into the same
view.

## Slices

| Slice | What |
|---|---|
| A | **Findings.** `cobalt_plan::insights`: a one-sentence verdict and ranked findings per statement. An Insights strip at the top of the plan viewer; click a finding to select its operator. |
| B | **Reading the graph.** Colour by estimate error; the heaviest path highlighted; a minimap; an Est. error column in the operators table. |
| C | **Compare.** Two plans side by side: this run's plan against an earlier run's or a `.sqlplan` file, with the statement figures and the operators matched by object. |
| D | **Statistics IO and TIME.** The `SET STATISTICS IO/TIME` messages parsed into a table (per table: scans, logical, physical and read-ahead reads; per statement: CPU and elapsed time). |
| E | **Other engines.** PostgreSQL `EXPLAIN (FORMAT JSON)` and DuckDB `EXPLAIN (FORMAT JSON)` converted to the same plan model, so the graph, the operators table and the findings work on them. |

## Findings

A finding has a kind, a severity (high, medium, low), a confidence, the operator it is about,
its share of the statement, a sentence that says what happens, and a fix (text, and SQL when
there is a safe statement to offer).

- **Confidence.** *Observed* when it comes from run-time counters or a warning the server
  raised; *estimated* when it comes from the optimizer's estimates only. The label is shown,
  so an estimated plan never claims to know what happened.
- **Share.** In an actual plan with timings, the operator's own elapsed time over the
  statement's; otherwise its share of the estimated cost. The label says which.
- **Order.** Severity first, then share.

| Kind | Fires when | Fix offered |
|---|---|---|
| Reads many, keeps few | A scan or seek reads at least 10,000 rows and keeps under 10% of them | An index on the filtered columns (the missing-index SQL when the server suggested one for the table) |
| Key lookup | A Key or RID Lookup runs at least 100 times | Add the looked-up columns to the seek's index as INCLUDE columns |
| Spill | A sort, hash or exchange spilled to tempdb | Fix the row estimate; sort fewer or narrower rows |
| Implicit conversion | `PlanAffectingConvert` (high when it blocks a seek) | Compare with a value of the column's own type |
| Estimate error | Actual rows differ from the estimate by 10× or more and by at least 1,000 rows, at the operator where the error starts | `UPDATE STATISTICS` on the table |
| Missing index | The server suggested an index (high at 50% impact, medium at 20%) | The CREATE INDEX statement |
| Parallel skew | One thread did at least twice its share of a parallel operator's rows | Usually data skew or an estimate error upstream |
| No join predicate | The server's warning | Check the join conditions |
| Memory grant | The server's grant warning or a wait for memory | Fix the row estimate |
| Columns with no statistics | The server's warning | `CREATE STATISTICS` |

The verdict is one sentence: the top finding with its share, or, with no findings, the
costliest step. The findings are the same rules for every engine; the PostgreSQL and DuckDB
importers map their operators onto the model (scans are recognised by name).

## Flame chart (w-3f66, built 2026-12-23)

**Flame chart** opens a panel below the graph. Each operator that took time has a bar, under its
parent's. A bar's width is the time of the operator and everything below it; its colour is the
operator's own share. A click selects the operator, as in **Top operations**. Bars are in plan order,
which says nothing about when an operator ran.

`cobalt_plan::flame::times` works out the times, and the findings use the same figures:

- A row-mode time includes the children's, so the operator's own time is the rest. A batch-mode time
  (and every DuckDB time) is the operator's own, so the children's are added.
- Children that add up to more than their parent overlapped, as parallel branches do. The slowest one
  counts, and their bars share its width.
- An estimated plan has no run times, and the panel says so. It has its own message for a plan whose
  operators all took 0 ms.

*Settings › Advanced › Features › Plan flame chart* hides it.

## Notes from building it

- Estimated plans: a scan with no filter is not a finding (a TOP's row goal reads a handful of
  rows however large the table), so "reads many, keeps few" needs a predicate.
- Parallel operators count one execution per thread while the estimate covers all threads, so
  estimate errors divide by executions per thread; a parallel Top N (N rows on every thread) is
  left out.
- PostgreSQL reports rows and times per loop: the importer multiplies by the loop count, and
  compares estimates per loop. DuckDB has no costs: an estimated plan's operator cost is its
  estimated cardinality, an analyzed plan's is its own time (DuckDB times operators without their
  children).
- EXPLAIN ANALYZE on PostgreSQL and DuckDB returns the plan instead of the rows, as before; an
  actual plan there is a plan, not a run with a plan.
- The plans travel from the drivers as `plan:postgres` / `plan:duckdb` messages (the statement on
  the first line, the JSON after it); SQLite keeps its text plan.
