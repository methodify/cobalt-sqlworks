title: Spark on your computer
short: Local Spark
tile: spark
summary: Run PySpark and Spark SQL on your own computer against Fabric lakehouses, without using capacity for compute.

---

Cobalt can install and run Spark on your computer. Your notebooks and Spark SQL queries work with the tables in your Fabric lakehouses, and your computer does the work. Reading from OneLake still counts as storage use.

## Set it up

1. Go to **Settings > Notebooks & Spark > Spark runtime**.
2. Choose an engine and, for Local Spark, a **Runtime profile**.
3. Choose **Install for me**, or **Install LakeSail for me**.

Cobalt downloads what is missing into its own folder, and then starts Spark once to test it. **Remove runtime** deletes that folder. **Remove LakeSail** removes only LakeSail.

### Choose an engine

| | Local Spark | LakeSail (experimental) |
|---|---|---|
| What it is | Apache Spark, in the versions of a Fabric runtime | Sail, a Spark-compatible engine written in Rust |
| Needs Java | Yes, and Cobalt can install it | No |
| First start | 20 to 60 seconds | A few seconds |
| [Sandbox for writes](lakehouses#choose-what-writes-do) | Yes | No |
| Choose it for | Code that has to work the same in Fabric | Fast answers, and small computers |

To change the engine later, use **Spark > Engine**. The session restarts.

## Run PySpark

Open or create a [notebook](notebooks), and choose Local Spark or LakeSail with the button on the right of the toolbar. Then choose the lakehouse button and pick a workspace, a default lakehouse, and a [write mode](lakehouses#choose-what-writes-do).

```python
df = spark.read.table("orders")
display(df.groupBy("region").count())
```

- `display` shows a DataFrame in Cobalt's grid, with filters, charts, and exports.
- A cell that starts with `%%sql` runs Spark SQL.
- `notebookutils` and `/lakehouse/default/Files/…` work as in Fabric for most uses.
- Each notebook has its own variables and default lakehouse. They share one Spark session.

## Run Spark SQL

Choose **File > New Spark SQL Query**, and pick a lakehouse. The tab works as any query tab does: suggestions, several results, [Run to file](running#run-to-a-file), and history. **Est. plan** shows Spark's plan as text.

## Add libraries

**Settings > Notebooks & Spark > Libraries** installs Python packages and wheels, and adds jar files and Maven packages. If a cell has `%pip install`, Cobalt offers to add the package to the runtime instead.

To have the Python packages that Fabric has, turn on **Fabric packages** under **Spark runtime**, and choose **Reinstall / update**. For LakeSail, pick a Fabric runtime from the list.

## Manage the session

The **Spark** menu starts, restarts, interrupts, and stops the session, and opens its log. By default the session starts when you open a Spark notebook, and stops after 60 minutes without use. **Settings > Notebooks & Spark > Session lifecycle** changes both.

**Stop** on a running cell interrupts the cell and keeps the session.
