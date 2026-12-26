title: Dashboards
tile: dial
summary: Put numbers, charts, and small grids on one page, from any of your connections, and let them refresh.

---

A dashboard is a page of tiles. Each tile is a query on one of your connections, shown as a number, a chart, or a grid.

![A dashboard with three numbers, a chart, and a small grid](dashboard.webp "Each tile has its own connection and its own refresh interval.")

## Make one

1. Choose **File > New Dashboard**.
2. Choose **Add tile**.
3. Enter a title, choose a connection, and write the query. A number tile shows the first cell of the result.
4. Choose how to show it, how often to refresh, and how large it is.

Or start from a result. In any query tab, right-click the grid and choose **Pin to dashboard**. The query, connection, and chart come along. The tile runs the whole script and shows its first result, so pin from a tab with one query.

**Explore** can pin its result too, so a tile can also show [a semantic model](semantic-models).

## Use it

- {key:query.run} or **Refresh all** refreshes every tile.
- A tile can refresh by itself, from every 30 seconds to every hour. Think of the load on the server when you choose.
- **Pop out** moves the dashboard to its own window, for example on a second monitor. It goes on refreshing there.

## A page for each server

Right-click a server and choose **Dashboard**. Add tiles, and save it. From then on, **Dashboard** opens that page.

## Share it

Press {key:file.save} to save the dashboard as a `.cobalt-dash.json` file. The file has the queries, and the names, servers, and databases of the connections. It has no passwords. When someone else opens it, Cobalt finds the connections with the same names or servers in their list.

A tile on a connection with the [read-only guard](connections#guard-a-production-server) can't write. It shows an error instead.
