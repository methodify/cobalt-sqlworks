title: Fabric workspaces
tile: fabric
summary: Sign in once, browse every workspace, open items as queries, and see what uses what.

---

The **Fabric** sidebar shows the workspaces your account can reach, with warehouses, lakehouses, SQL databases, Eventhouses, semantic models, and notebooks. To open it, press {key:view.fabric}.

![The Fabric sidebar with pinned items, two workspaces, and folders](fabric-panel.webp "Items are in the same folders as in Fabric. The workspaces in these pictures are invented."){.narrow}

## Sign in

Choose **Sign in with Microsoft**, and finish in your browser. Cobalt lists your workspaces.

If a banner says that Cobalt needs new permissions, choose **Grant permissions**. If Microsoft then says that an administrator has to approve, the banner has **Copy admin consent link**. Send that link to your administrator.

## Open an item

| Item | Double-click for |
|---|---|
| Warehouse, SQL database, mirrored database | A query tab |
| Lakehouse | A query on its SQL analytics endpoint, which is read-only |
| Eventhouse, KQL database | [A KQL query](eventhouse) |
| Semantic model | [A DAX query](semantic-models) |
| Notebook | [The notebook](notebooks#fabric-notebooks) |

To browse the tables of a warehouse, lakehouse, or database without opening a query, choose the arrow beside it.

To find an item, type in **Filter workspaces and items**. To keep one at the top, right-click it and choose **Pin**. To add a warehouse or SQL database to your own connections, choose **Save to Servers**.

## See a workspace as a whole

Right-click a workspace for three reports. They only read.

![A workspace's menu](fabric-menu.webp "Each report opens in a tab, and you can filter, chart, and save it like any result.")

### Inventory

**Inventory** lists every item with its type, folder, and description. For all your workspaces together, choose the list at the top of the sidebar.

### Lineage

**Lineage** shows what each notebook, pipeline, report, and semantic model uses. It opens as a graph. Click an item to see what depends on it, directly or through other items. Look there before you change or delete an item. The graph shows whole items, not single tables, and covers what the items of this workspace use.

![The lineage of a workspace as a graph](fabric-lineage.webp "To go back to the whole graph, choose Show all.")

Cobalt finds the links in the definitions of the items. If it can't read a definition, the report says so, because that item may still use what you're looking at.

### Capacity usage

**Capacity usage** shows how many capacity units the workspace's capacity used on each of the last 14 days, how much of that was this workspace, and which items used the most.

The figures come from Microsoft's Fabric Capacity Metrics app, so you need access to that app. Microsoft doesn't support reading its data from other programs, so an update can break this report.

## Look at one item

Right-click a warehouse or lakehouse:

- **Query Insights** opens the recent, long-running, or frequent queries. To open the text of one, right-click it and choose **Open cell as query**.
- **Check SQL endpoint drift** compares a lakehouse's Delta tables with what its SQL analytics endpoint shows. Use it when a new table or column is missing in SQL.

## Good to know about Fabric SQL

- A warehouse shows estimated plans. It doesn't give actual plans.
- A new lakehouse table can take a few minutes to appear in the SQL analytics endpoint.
- To write to a lakehouse, [save a result there](export#save-to-a-fabric-lakehouse) or use [Spark](spark).
