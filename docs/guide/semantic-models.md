title: Semantic models
tile: fabric
summary: Query Power BI and Fabric models with DAX, build a pivot without writing any, and connect to Analysis Services.

---

A semantic model has the tables, relationships, and measures behind Power BI reports. In Cobalt you can query one and get the answer in the same grid as SQL.

## Write DAX

Double-click a model in the [Fabric sidebar](fabric), or choose **File > New DAX Query** and pick one. From a DAX tab, the new tab uses the same model. To change it, choose the model's name on the toolbar.

```dax
EVALUATE
SUMMARIZECOLUMNS(
    'Date'[Year],
    "Sales", [Total Sales]
)
```

- Suggestions come from the model: tables, columns, measures, and functions.
- {key:query.run} runs the script. Each `EVALUATE` gives its own result.
- {key:query.run_current} runs the `EVALUATE` at the cursor, with the `DEFINE` block.

## See what is in a model

Click a model in the sidebar to open its tables, columns, measures, and relationships under it. Then:

- Double-click a column or measure to insert it in the query.
- Right-click a table for its first rows, a row count, or its measures.
- Right-click a measure to evaluate it, or to open its expression as `DEFINE MEASURE` so that you can try a change. The model itself doesn't change.

## Explore without DAX

Right-click a model and choose **Explore**. Drag fields to **Rows**, **Columns**, **Values**, and **Filters**. Cobalt writes the DAX and runs it.

To see the query, choose **DAX**. To go on by hand, choose **Open in query tab**. This is also a good way to learn DAX.

The same builder works on tables. See [Explore without SQL](local-queries#explore-without-sql) for a picture.

## What you need

- The model must be in a workspace on a Fabric or Premium capacity. Microsoft doesn't offer this access for Pro workspaces.
- You need **Build** permission on the model.

## Connect to Analysis Services

For models outside Fabric, choose **Add an endpoint** under **Analysis Services** in the **Servers** sidebar.

| Kind | What to enter |
|---|---|
| **Azure Analysis Services** | The region and server name |
| **HTTP (msmdpump)** | The address of SQL Server Analysis Services on IIS |
| **Power BI workspace** | The workspace, over its XMLA endpoint |

Here you can also run MDX and queries on the `$SYSTEM` views, such as `SELECT * FROM $SYSTEM.TMSCHEMA_MEASURES`.

**Settings > Connections > Semantic models** chooses how Cobalt reaches Fabric models. **Auto** is right for most people: it uses Microsoft's query service for DAX, and XMLA for MDX.
