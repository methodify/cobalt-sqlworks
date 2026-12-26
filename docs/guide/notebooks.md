title: Notebooks
tile: notebook
summary: Combine queries, results, and text in one file, and open notebooks from Azure Data Studio and Fabric.

---

A notebook has cells with text and cells with code. Use one for an analysis that you want to explain, or steps that someone repeats.

To start, choose **File > New Notebook**. Cobalt also opens any `.ipynb` file, including the ones from Azure Data Studio.

![A notebook with a heading, a SQL cell, and its result](notebook.webp "Results in a notebook are the same grid as in a query tab.")

## Write and run

| To do this | Press |
|---|---|
| Run the cell | <kbd>Ctrl+Enter</kbd> |
| Run it and go to the next | <kbd>Shift+Enter</kbd> |
| Run it and add a cell | <kbd>Alt+Enter</kbd> |
| Run the selected code | {key:notebook.run_selection} |
| Run all cells | {key:query.run} |
| Leave the cell | <kbd>Escape</kbd> |

When you're outside a cell, single keys work: **A** adds a cell above, **B** adds one below, **M** makes text, **Y** makes code, **D** twice deletes, and **Z** brings a cell back.

If a cell fails, the cells after it don't run.

The button on the right of the toolbar chooses where code runs: on a connection, or on [Spark on your computer](spark).

## Results stay in the file

When you save, the rows of each result go into the file, up to 1,000 per result. Open the notebook later, and the grids are there without a run. Other programs show a table instead.

A cell's result can be a [chart](charts). Cobalt keeps its settings in the file. To put a picture of it in the file for other programs, choose **Keep in notebook**.

> **Before you share a notebook,** remember that it has the rows in it. To take them out, choose **Clear all outputs** on the toolbar.

To share it with someone who has no notebook program, choose **Export**, then **HTML page** or **Markdown**.

## Use a cell's result in SQL

Each SQL cell's result is a [local table](local-queries) named after its cell, such as `cell_2`. In a local query, you can join it with other cells and files.

## Parameters

Mark a Python cell as **Parameters cell** in its run menu, and give the variables their usual values. **Run with parameters** then asks for other values, for one run.

## Fabric notebooks

Double-click a notebook in the [Fabric sidebar](fabric) to open it. Its PySpark cells run on [Spark on your computer](spark), with the workspace's lakehouses.

- **Save** asks first, then writes the notebook back to Fabric.
- **Save As** makes a local copy, and leaves Fabric alone.
- **Open a copy** in the notebook's menu does the same from the start.
