title: Lakehouses
tile: fabric
summary: Read and write lakehouse tables from SQL, Spark, or your own computer, and choose the way that fits.

---

A Fabric lakehouse keeps tables in Delta format, and files beside them. Cobalt has four ways to work with one.

| You want to | Use |
|---|---|
| Query tables with T-SQL | The SQL analytics endpoint: double-click the lakehouse in the [Fabric sidebar](fabric) |
| Look at one table, or join it with something on your computer | A [local query](local-queries), with no Spark and no capacity for the query |
| Change tables, or run PySpark | [Spark on your computer](spark) |
| Add a table from a query | [Save the result there](export#save-to-a-fabric-lakehouse) |

## The Lakehouse sidebar

The **Lakehouse** sidebar shows the tables and files of the lakehouse that your active notebook or Spark SQL tab uses.

- Double-click a table for a query that reads it. In a notebook, you get a new cell.
- Drag a table or file into a cell to insert its name or path.
- Open folders under **Files** to see what is in them. Cobalt lists them from OneLake and copies nothing.

## Read a table without Spark

1. In the **Lakehouse** sidebar, right-click a table.
2. Choose **Query locally (no Spark)**.

A local tab opens with the first 1,000 rows. Your computer reads the table's files from OneLake with your sign-in. You can join the table with results, files, and other lakehouse tables. This only reads.

## Choose what writes do

When you use a lakehouse from Spark, a **write mode** protects it. Choose it with the lakehouse button on the toolbar.

| Write mode | What happens |
|---|---|
| **Sandbox** | Spark makes a light copy of a table when you first use it. Your changes go to the copy, and the lakehouse stays as it is. |
| **Read only** | A write fails. |
| **Write through** | Writes go to the lakehouse. |

Sandbox is where you start. Try a `MERGE` or a clean-up there, look at the result, and switch to **Write through** when it does what you want.

To see the copies, choose **Lakehouse shadows** in the session's menu. You can discard one, or take back what you changed.

> LakeSail, the [second Spark engine](spark#choose-an-engine), has no sandbox. There, start with **Read only**.
