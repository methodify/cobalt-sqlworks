title: Query history
short: History
tile: history
summary: Find any query you ran, see how it went, and open it again.

---

Cobalt keeps every query you run, with its connection, time, duration, number of rows, and whether it succeeded. To open the **History** sidebar, press {key:view.history}.

![The History sidebar with earlier queries, their duration, and their server](history.webp "Type a table's name to find the queries that used it.")

## Find a query

Type in **Search history**. The search looks at the whole text of each query, not only its first line. To see only the queries that you marked, choose **Starred only**.

## Use it again

Double-click a query to open it in a new tab. Right-click it for more:

- **Open and run** runs it on the connection it had.
- **Copy SQL** copies the text.
- **Star** keeps it when you clear the history.
- **Delete** removes it.

## Keep less, or nothing

The history stays on your computer, in Cobalt's own database. By default Cobalt keeps 10,000 queries for 90 days. The settings are in **Settings > Connections**:

- To change the limits, use **Keep for (days)** and **Max entries**.
- To stop, clear **Record query history**.

To remove what is there, choose the bin at the top of the sidebar. Starred queries stay.

> **Queries can have private data in them.** The history has the text of your queries, including any values in it. It doesn't have the rows they returned.

Queries that [a coding agent](agents) runs through Cobalt are in the history too, under the agent's name.
