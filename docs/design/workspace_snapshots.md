# Workspace snapshots: what changed in a Fabric workspace

*Status: proposed 2026-12-23 (w-4bcf). Nothing is built. Section 8 lists what needs a decision.*

You take a snapshot of a Fabric workspace before a deployment, and another one after. Cobalt shows
what was added, removed, renamed, and changed, down to the lines of a notebook. Cobalt only reads
from Fabric; the snapshots stay on your computer.

Fabric Warehouse has a feature called *warehouse snapshots*: a read-only view of a warehouse at a
point in time. Ours is something else, so the app always says **workspace snapshot**.

## 1. What SQLly does

[SQLly's snapshots](https://sqlly.app/docs/fabric-studio/snapshots) (the page is marked as in
progress) record a workspace's item list and the definitions that SQLly can read:

- They hold no table data. At most 40 items get a definition; the rest are named as omitted.
- They stay on the computer, the newest 20 for each workspace.
- A comparison lists items as added, removed, renamed, modified, no access, or unchanged. It
  matches items by ID, or by type and name between two workspaces.
- An incomplete snapshot is marked *Partial*.

## 2. What a snapshot holds

| Part | Contents | When |
|---|---|---|
| Header | Workspace name and ID, the account, the time, the Cobalt version, and whether it is complete | Slice A |
| Inventory | Each item's ID, type, name, description, and folder | Slice A |
| Definitions | The files Fabric returns for each item whose definition Cobalt can read | Slice A |
| Table schemas | Tables and columns of lakehouses and warehouses | Slice C, if wanted |

- **No limit of 40 items.** Lineage already reads every definition in a workspace (175 on the work
  tenant). A snapshot reads them the same way, eight at a time, with progress and a **Cancel**.
- **Nothing is left out silently.** An item without a definition keeps its inventory row and the
  reason: no permission, a type that has none, a protected label, or no answer in 90 seconds.
- **Notebook outputs are removed before saving.** Outputs can hold rows from your tables, and
  they would show up as changes each time someone runs the notebook.
- **Schemas come later** because they need more than the Fabric API: OneLake for the Delta tables
  and a SQL connection for each warehouse. Drift (Fabric Studio, section 3) already reads both.

## 3. Where snapshots are kept

- Each snapshot is one `.zip` file in Cobalt's data folder, under
  `fabric-snapshots/<account>/<workspace>`. It holds `snapshot.json` and the definition files under
  their own names, so you can open it without Cobalt.
- Cobalt writes to a temporary name and renames the file at the end. A cancelled snapshot leaves
  nothing behind.
- Cobalt keeps the newest 20 for each workspace and deletes older ones. A snapshot you mark
  **Keep** doesn't count and is never deleted automatically.
- **The files aren't encrypted.** Definitions can contain code, connection IDs, file paths, and
  the object IDs of people with access. Anything a person typed into a notebook, including a
  password, is in there too. The first snapshot says so before it starts.

## 4. How two are compared

Compare two snapshots, or a snapshot with the workspace as it is now (Cobalt takes a new snapshot
first).

**Matching.** Items match by ID, so a renamed item shows as renamed rather than as one removed and
one added. Two different workspaces match by type and name, and the report says that this is a
guess.

**Result for each item**

| Result | Meaning |
|---|---|
| Added, Removed | The item is in only one of the two |
| Renamed, Moved | Same ID, with another name or folder |
| Changed | At least one definition file differs |
| Unchanged | Every definition file is the same |
| Not compared | One side has no definition; the report gives the reason |

An item can be both renamed and changed. When a snapshot's item list is incomplete, *Removed*
becomes *Missing*, because the item may still exist.

**Files.** JSON is compared after sorting its keys; the order of a list still counts. Other text is
compared by line, ignoring the kind of line ending. Binary files, and text over 1 MB, are compared
by hash only.

**Where you see it.** The comparison opens as a report tab, like the inventory and lineage: one row
for each item, which you can filter, sort, and export. A second result lists the changed files with
the number of lines added and removed. Double-click a file to open its line-by-line difference in
a tab.

## 5. In the app

The workspace's menu in the Fabric panel gets **Take workspace snapshot** and **Workspace
snapshots…**. The second opens a list with the time, the number of items, and whether each one is
complete, and has **Compare**, **Compare with now**, **Keep**, and **Delete**.

Snapshots are taken only when you ask. There is no schedule.

## 6. Permissions and limits

- **Reading a definition needs write permission.** Fabric's `getDefinition` changes nothing, but it
  requires read and write permission on the item and the `Item.ReadWrite.All` scope. A viewer gets
  the inventory only, and the snapshot says so.
- `getDefinition` allows 200 calls a minute. When Fabric answers 429, Cobalt waits for the time in
  `Retry-After` and continues.
- Fabric also has a bulk export of definitions. We wouldn't use it at first: it needs the
  contributor role, and it fails when any item has a protected label.

## 7. Slices, switch, and checks

| Slice | What | Tested without Fabric by |
|---|---|---|
| A | Take, store, list, keep, and delete | Unit tests, with made-up items and definitions |
| B | Compare, the report, and the line-by-line view | Unit tests for each result in section 4, and a UI script over two stored snapshots |
| C | Table schemas, if wanted | Unit tests over made-up catalogs |

The switch is **Settings › Advanced › Features › Workspace snapshots**, on by default. It hides both
menu entries and leaves the stored files alone. The agent verb is `fabric_snapshot`.

**Live test, arranged with the founder first.** One snapshot of a workspace, read-only, to learn
which item types return a definition, how long it takes, and how large the file is. A second one
straight after must report every item as unchanged. If it doesn't, Fabric returns something that
varies between calls, and the comparison has to ignore it.

## 8. Decisions

1. **Are inventory and definitions enough to start?** Recommended: yes. Decide on schemas (slice C)
   after you have used A and B.
2. **Is it acceptable to store definitions unencrypted on the computer?** Recommended: yes, with the
   notice in section 3. They are the same files a Git-connected workspace puts in its repository.
3. **Remove notebook outputs?** Recommended: yes, always.
4. **Keep the newest 20 for each workspace, plus the ones marked Keep?** Recommended: yes.
