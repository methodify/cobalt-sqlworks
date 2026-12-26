"""Take the screenshots of the user guide from the demo Cobalt (demo.py makes its data).

    python scripts/docs/shots.py                 every set, three at a time
    python scripts/docs/shots.py results plans   these sets

Pictures land in target/docs-shots as PNG, and in site/img as WebP.
"""
import pathlib, shutil, subprocess, sys, time
sys.path.insert(0, str(pathlib.Path(__file__).parent))
from demo import BASE, FILES, ROOT, Cobalt
from PIL import Image

RAW, OUT = ROOT / "target/docs-shots", ROOT / "site/img"
SETS, SLOT = {}, "1"


def shots(f):
    SETS[f.__name__] = f
    return f


def start(**k):
    home = pathlib.Path(f"T:/{SLOT}/Cobalt")  # a drive of its own, so that paths in the pictures are short
    for _ in range(20):
        shutil.rmtree(home, ignore_errors=True)
        if not home.exists():
            break
        time.sleep(0.3)
    shutil.copytree(BASE, home)
    shutil.copytree(ROOT / "target/duckdb-root", home / "data", dirs_exist_ok=True)
    k.setdefault("size", (1336, 878))
    c = Cobalt(home, f"cobalt.docs{SLOT}", **k)
    c.do("settings", set={"export.last_dir": "S:\\exports"})
    return c


def snap(c, name, crop=None, wait=0.5):
    """crop: (left, top, right, bottom) in window pixels, without the 8-pixel frame; negative counts from the far edge."""
    time.sleep(wait)
    RAW.mkdir(parents=True, exist_ok=True)
    OUT.mkdir(parents=True, exist_ok=True)
    f = RAW / f"{name}.png"
    if not c.shot(f):
        return print("FAILED", name)
    im = Image.open(f).convert("RGB")
    w, h = im.size
    im = im.crop((8, 0, w - 8, h - 8))
    w, h = im.size
    if crop:
        l, t, r, b = crop
        im = im.crop((l, t, r if r > 0 else w + r, b if b > 0 else h + b))
    im.save(f)
    im.save(OUT / f"{name}.webp", quality=90, method=6)
    print(name, im.size, (OUT / f"{name}.webp").stat().st_size // 1024, "KB")


ORDERS = """SELECT TOP (500) o.OrderID, o.OrderDate, c.CustomerName, ol.Description, ol.Quantity, ol.UnitPrice
FROM Sales.Orders AS o
JOIN Sales.Customers AS c ON c.CustomerID = o.CustomerID
JOIN Sales.OrderLines AS ol ON ol.OrderID = o.OrderID
ORDER BY o.OrderDate DESC;"""

BY_REGION = """SELECT sp.SalesTerritory AS Territory,
       SUM(ol.Quantity * ol.UnitPrice) AS Sales,
       SUM(ol.Quantity * (ol.UnitPrice - si.UnitPrice * 0.6)) AS Margin,
       COUNT(DISTINCT o.OrderID) AS Orders
FROM Sales.Orders AS o
JOIN Sales.OrderLines AS ol ON ol.OrderID = o.OrderID
JOIN Warehouse.StockItems AS si ON si.StockItemID = ol.StockItemID
JOIN Sales.Customers AS c ON c.CustomerID = o.CustomerID
JOIN Application.Cities AS ci ON ci.CityID = c.DeliveryCityID
JOIN Application.StateProvinces AS sp ON sp.StateProvinceID = ci.StateProvinceID
GROUP BY sp.SalesTerritory
ORDER BY Sales DESC;"""


def only_tab(c):
    """Close the empty first tab, so that the strip starts with what the picture shows."""
    c.click("role=tabitem;name~=SQLQuery_1", action="click", which=0)
    c.cmd("file.close_tab")


@shots
def tour():
    c = start()
    c.connect("sales-dev")
    only_tab(c)
    for p in ["server: sales-dev", "database: WideWorldImporters"]:
        c.expand("name=" + p, 1.6)
    c.expand("name~=folder: Tables;within=database: WideWorldImporters", 1.5)
    c.query(ORDERS)
    snap(c, "overview")
    c.query("-- cobalt chart bar x=Territory y=Sales,Margin agg=sum\n" + BY_REGION)
    snap(c, "home-light", wait=1)
    c.do("settings", set={"appearance.theme": "dark"})
    snap(c, "home-dark", wait=1)
    c.do("settings", set={"appearance.theme": "light"})
    c.cmd("view.palette"); c.type("plan"); snap(c, "palette"); c.key("Escape")
    c.cmd("connection.find_object"); c.type("cust"); snap(c, "go-to-object"); c.key("Escape")
    c.cmd("help.welcome"); snap(c, "welcome")
    c.stop()


@shots
def connections():
    c = start()
    c.cmd("connection.new"); snap(c, "connection-new", wait=1); c.key("Escape")
    c.click("name=server: orders (Azure SQL)", action="rclick"); snap(c, "server-menu"); c.key("Escape")
    c.connect("sales-prod"); only_tab(c)
    c.query("UPDATE Sales.Customers SET CreditLimit = 5000 WHERE CustomerID = 1;", run=False)
    c.do("run"); time.sleep(1.2); snap(c, "guard"); c.key("Escape")
    c.connect("webshop (PostgreSQL)")
    c.query("SELECT order_id, ordered_at, status, total, details\nFROM shop.orders\nWHERE status = 'returned'\nORDER BY ordered_at DESC\nLIMIT 200;")
    snap(c, "postgres")
    c.cmd("connection.change"); snap(c, "connection-change"); c.key("Escape")
    c.stop()


@shots
def editor():
    c = start()
    c.connect("sales-dev"); only_tab(c)
    c.query("SELECT o.OrderID, o.OrderDate, c.CustomerName\nFROM Sales.Orders AS o\nJOIN ", run=False)
    c.key("End", ctrl=True); c.type("s"); c.key("Backspace"); c.key("Space", ctrl=True); time.sleep(0.8)
    snap(c, "complete-join", crop=(320, 50, 0, 470)); c.key("Escape")
    c.query("SELECT TOP (100) *\nFROM Sales.Customers AS c\nWHERE c.CreditLimit > 2000\n  AND c.", run=False)
    c.key("End", ctrl=True); c.type("del"); time.sleep(0.9)
    snap(c, "complete-column", crop=(320, 50, 0, 470)); c.key("Escape")
    c.query("SELECT o.OrderID, o.OrderDate, o.CustomerPurchaseOrderNumber\nFROM Sales.Orders AS o\nWHERE o.CustomerID = @customer\n  AND o.OrderDate >= @since;", run=False)
    time.sleep(1); snap(c, "parameters", crop=(320, 50, 0, 470))
    c.query("SELECT o.OrderID,\n       o.OrderDate,\n       o.ExpectedDeliveryDate,\n       o.PickingCompletedWhen\nFROM Sales.Orders AS o;", run=False)
    c.do("pointer", action="drag", x=434, y=101, x2=542, y2=161, shift=True, alt=True)
    snap(c, "multi-cursor", crop=(320, 50, 0, 330)); c.key("Escape")
    c.query(ORDERS)
    c.cmd("file.new_query"); c.query(BY_REGION); c.cmd("view.split_right"); c.cmd("view.toggle_sidebar"); time.sleep(0.5)
    snap(c, "splits")
    c.stop()


@shots
def running():
    c = start()
    c.connect("sales-dev"); only_tab(c)
    c.query("PRINT 'Orders by year';\n\nSELECT YEAR(OrderDate) AS yr, COUNT(*) AS orders\nFROM Sales.Orders GROUP BY YEAR(OrderDate) ORDER BY yr;\nGO\n\nSELECT * FROM Sales.Order;\nGO\n\nSELECT COUNT(*) AS customers FROM Sales.Customers;", run=False)
    c.do("run", statistics=True); c.wait()
    c.click("name=results tab Messages"); snap(c, "messages")
    for q in ["SELECT TOP (20) * FROM Sales.Invoices ORDER BY InvoiceDate DESC;", "SELECT COUNT(*) FROM Warehouse.StockItems;", ORDERS]:
        c.query(q)
    c.cmd("view.history"); time.sleep(0.8); snap(c, "history")
    c.cmd("view.servers"); c.cmd("query.options"); snap(c, "execution-options", wait=1); c.key("Escape")
    c.cmd("query.run_to_file"); snap(c, "run-to-file", wait=1); c.key("Escape")
    c.stop()


STOCK = """SELECT TOP (200) si.StockItemID, si.StockItemName, si.UnitPrice, si.TaxRate / 100 AS TaxRate, h.QuantityOnHand, h.LastStocktakeQuantity, h.ReorderLevel, si.CustomFields
FROM Warehouse.StockItems AS si
JOIN Warehouse.StockItemHoldings AS h ON h.StockItemID = si.StockItemID
ORDER BY h.QuantityOnHand DESC;"""


@shots
def results():
    c = start()
    c.connect("sales-dev"); only_tab(c)
    c.query(ORDERS)
    c.click("name=filter CustomerName"); snap(c, "filter", wait=0.8); c.key("Escape")
    c.do("grid", action="profile"); snap(c, "profile", wait=1); c.key("Escape")
    c.do("grid", action="totals", kind="Sum"); c.do("grid", action="find", text="mug"); snap(c, "find", crop=(320, 360, 0, 0), wait=1)
    c.do("grid", action="find", text=""); c.key("Escape")
    c.query("-- cobalt format UnitPrice=currency2 TaxRate=percent1 QuantityOnHand=number0+bars:blue LastStocktakeQuantity=number0+scale ReorderLevel=when:>=:50:fill=yellow\n" + STOCK)
    snap(c, "formats")
    c.query("SELECT TOP (50) StockItemID, CustomFields, StockItemName FROM Warehouse.StockItems;")
    c.do("select_cell", row=4, col=1); time.sleep(0.4); c.cmd("results.cell_viewer"); time.sleep(0.5); c.do("pointer", action="move", x=900, y=480); snap(c, "cell-viewer", wait=1); c.key("Escape")
    c.do("pointer", action="rclick", x=480, y=520); c.do("pointer", action="move", x=1200, y=300); snap(c, "grid-menu"); c.key("Escape")
    c.stop()


@shots
def views():
    c = start()
    c.connect("sales-dev"); only_tab(c)
    c.query("-- cobalt pivot rows=SalesTerritory cols=yr values=Sales agg=sum\nSELECT sp.SalesTerritory, YEAR(o.OrderDate) AS yr, CAST(SUM(ol.Quantity * ol.UnitPrice) AS money) AS Sales\nFROM Sales.Orders AS o\nJOIN Sales.OrderLines AS ol ON ol.OrderID = o.OrderID\nJOIN Sales.Customers AS c ON c.CustomerID = o.CustomerID\nJOIN Application.Cities AS ci ON ci.CityID = c.DeliveryCityID\nJOIN Application.StateProvinces AS sp ON sp.StateProvinceID = ci.StateProvinceID\nGROUP BY sp.SalesTerritory, YEAR(o.OrderDate)\nORDER BY yr, sp.SalesTerritory;")
    snap(c, "pivot", wait=1)
    c.query("SELECT TOP (3000) CityName, LatestRecordedPopulation, Location\nFROM Application.Cities\nWHERE LatestRecordedPopulation > 20000\nORDER BY LatestRecordedPopulation DESC;")
    c.click("name=map toggle"); snap(c, "map", wait=1.2)
    c.query("SELECT DISTINCT OBJECT_SCHEMA_NAME(parent_object_id) + '.' + OBJECT_NAME(parent_object_id) AS source,\n       OBJECT_SCHEMA_NAME(referenced_object_id) + '.' + OBJECT_NAME(referenced_object_id) AS target\nFROM sys.foreign_keys\nWHERE OBJECT_SCHEMA_NAME(parent_object_id) = 'Sales'\n  AND OBJECT_NAME(referenced_object_id) <> 'People';")
    c.click("name=graph toggle"); snap(c, "graph", wait=1.2)
    c.stop()
    c = start(size=(1716, 978))
    c.do("settings", set={"appearance.results_side": True}); c.cmd("view.toggle_sidebar")
    c.connect("sales-dev"); only_tab(c)
    c.query("""-- cobalt layout canvas columns=2

-- cobalt chart line x=month y=sales
SELECT DATEFROMPARTS(YEAR(o.OrderDate), MONTH(o.OrderDate), 1) AS month, SUM(ol.Quantity * ol.UnitPrice) AS sales
FROM Sales.Orders AS o JOIN Sales.OrderLines AS ol ON ol.OrderID = o.OrderID
GROUP BY YEAR(o.OrderDate), MONTH(o.OrderDate) ORDER BY month;

-- cobalt chart donut x=CustomerCategoryName y=customers
SELECT cc.CustomerCategoryName, COUNT(*) AS customers
FROM Sales.Customers AS c JOIN Sales.CustomerCategories AS cc ON cc.CustomerCategoryID = c.CustomerCategoryID
GROUP BY cc.CustomerCategoryName;

-- cobalt chart histogram x=UnitPrice bins=24
SELECT TOP (5000) UnitPrice FROM Sales.OrderLines WHERE UnitPrice < 120 ORDER BY NEWID();

-- cobalt format sales=currency0+bars
SELECT TOP (10) c.CustomerName, SUM(ol.Quantity * ol.UnitPrice) AS sales
FROM Sales.Orders AS o JOIN Sales.OrderLines AS ol ON ol.OrderID = o.OrderID JOIN Sales.Customers AS c ON c.CustomerID = o.CustomerID
GROUP BY c.CustomerName ORDER BY sales DESC;""")
    snap(c, "view-directives", wait=1.5)
    c.stop()


@shots
def plans():
    c = start()
    c.connect("sales-dev"); only_tab(c)
    q = "SELECT c.CustomerName, SUM(ol.Quantity * ol.UnitPrice) AS sales\nFROM Sales.Customers AS c\nJOIN Sales.Orders AS o ON o.CustomerID = c.CustomerID\nJOIN Sales.OrderLines AS ol ON ol.OrderID = o.OrderID\nWHERE ol.Description LIKE N'%mug%'\nGROUP BY c.CustomerName\nORDER BY sales DESC;"
    c.query(q, actual_plan=True)
    c.cmd("view.toggle_sidebar"); c.click("name=results tab Plan"); c.cmd("results.maximize"); time.sleep(0.6); c.cmd("plan.zoom_fit")
    c.do("plan_view", insights=True); snap(c, "plan", wait=1.2)
    c.do("plan_view", insights=False); c.click("name=plan flame chart"); snap(c, "plan-flame", wait=1)
    c.click("name=plan flame chart")
    c.query(q.replace("ol.Description LIKE N'%mug%'", "ol.StockItemID = 16"), actual_plan=True)
    c.click("name=results tab Plan"); c.cmd("results.maximize"); time.sleep(0.5); c.do("plan_view", compare="past:0"); snap(c, "plan-compare", wait=1.2)
    c.stop()
    c = start()
    c.connect("sales-dev"); only_tab(c)
    c.query("ALTER DATABASE CURRENT SET QUERY_STORE CLEAR; ALTER DATABASE CURRENT SET QUERY_STORE = ON (QUERY_CAPTURE_MODE = ALL);")
    for _ in range(3):
        c.query(BY_REGION); c.query(ORDERS); c.query(q)
    c.query("EXEC sys.sp_query_store_flush_db;")
    c.cmd("query.query_store_top"); c.wait(); snap(c, "query-store", wait=1)
    c.stop()


@shots
def data():
    c = start()
    c.connect("sales-dev"); only_tab(c)
    c.query("DROP TABLE IF EXISTS dbo.StoreVisits;")
    c.query("SELECT ColorID, ColorName, LastEditedBy FROM Warehouse.Colors;")
    c.do("edit", action="begin"); time.sleep(1.5)
    c.do("edit", action="set", row=2, col=1, value="Cobalt"); c.do("edit", action="set", row=5, col=1, value="Glaze white"); c.do("edit", action="delete", row=7)
    snap(c, "edit-data", wait=1)
    c.do("edit", action="discard"); c.do("edit", action="off")
    c.query(ORDERS)
    c.cmd("results.save_parquet"); snap(c, "export", wait=1); c.key("Escape")
    c.do("import", path="S:/store_visits.csv", table="StoreVisits"); snap(c, "import", wait=1.5); c.key("Escape")
    c.cmd("results.save_as_table"); snap(c, "save-as-table", wait=1); c.key("Escape")
    c.stop()


@shots
def local():
    c = start()
    c.do("local_tables", action="register_file", path="S:\\store_visits.csv"); time.sleep(1.5)
    c.do("local_query", text="-- a CSV file, queried where it is\nSELECT store, COUNT(*) AS visits, AVG(minutes) AS avg_minutes, SUM(spent) AS spent\nFROM store_visits\nWHERE returning\nGROUP BY store\nORDER BY spent DESC;", run=True); c.wait()
    c.cmd("view.local"); snap(c, "local-query", wait=1)
    c.do("local_tables", action="register_file", path="S:\\price_list_june.csv"); time.sleep(1)
    c.do("local_tables", action="register_file", path="S:\\price_list_july.csv"); time.sleep(1)
    c.do("diff", a="price_list_june", b="price_list_july", keys=["sku"]); c.wait(); snap(c, "diff", wait=1.2)
    c.cmd("view.files"); c.do("files_root", path="S:\\"); time.sleep(0.8); snap(c, "files", crop=(0, 50, 640, 600))
    c.stop()


@shots
def explore():
    c = start()
    c.connect("sales-dev"); only_tab(c)
    c.query("SELECT TOP (60000) sp.SalesTerritory AS Territory, cc.CustomerCategoryName AS Category, YEAR(o.OrderDate) AS Year, ol.Quantity, ol.Quantity * ol.UnitPrice AS Sales\nINTO dbo.SalesFacts FROM Sales.Orders AS o\nJOIN Sales.OrderLines AS ol ON ol.OrderID = o.OrderID\nJOIN Sales.Customers AS c ON c.CustomerID = o.CustomerID\nJOIN Sales.CustomerCategories AS cc ON cc.CustomerCategoryID = c.CustomerCategoryID\nJOIN Application.Cities AS ci ON ci.CityID = c.DeliveryCityID\nJOIN Application.StateProvinces AS sp ON sp.StateProvinceID = ci.StateProvinceID\nORDER BY o.OrderID % 7;")
    c.do("explore", action="new", profile="sales-dev", database="WideWorldImporters", table="dbo.SalesFacts"); time.sleep(2.5)
    for field, well in (("Category", "rows"), ("Territory", "columns"), ("Sales", "values")):
        c.do("explore", action="add", field=f"SalesFacts[{field}]", well=well)
    print(c.do("explore", action="state"))
    c.do("explore", action="run"); time.sleep(2); snap(c, "explore", wait=1)
    c.connect("sales-dev"); c.query("DROP TABLE dbo.SalesFacts;")
    c.stop()


@shots
def engines():
    c = start()
    (FILES / "sales.duckdb").unlink(missing_ok=True)
    for schema, table in (("Sales", "OrderLines"), ("Sales", "Orders"), ("Warehouse", "StockItems")):
        c.connect("sales-dev"); c.do("table_to_sqlite", profile="sales-dev", database="WideWorldImporters", schema=schema, table=table, path="S:\\sales.duckdb", format="duckdb"); time.sleep(3)
    print(list(FILES.glob("*.duckdb")))
    for _ in range(7):
        c.cmd("file.close_tab"); c.key("n", alt=True)
    c.do("connect", profile="sales.duckdb"); time.sleep(2)
    c.expand("name=server: sales.duckdb", 1.5)
    c.query("-- cobalt chart line x=month y=boxes\nSELECT date_trunc('month', o.OrderDate) AS month, sum(l.Quantity) AS boxes\nFROM OrderLines l\nJOIN Orders o USING (OrderID)\nGROUP BY ALL\nORDER BY month;"); snap(c, "duckdb", wait=1)
    server = subprocess.Popen([sys.executable, str(ROOT / "scripts/docs/kusto_demo.py"), "18099"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    time.sleep(1)
    c.do("add_profile", engine="kusto", server="http://127.0.0.1:18099", name="telemetry (Eventhouse)")
    c.do("connect", profile="telemetry (Eventhouse)"); time.sleep(2)
    c.query("Visits\n| where at > ago(3d)\n| summarize visitors = sum(visitors) by bin(at, 1h), store\n| render timechart"); snap(c, "kusto", wait=1)
    server.kill()
    c.stop()


@shots
def agents():
    c = start()
    c.do("settings", set={"agents.enabled": True}); c.do("agents", allow="sales-dev"); c.connect("sales-dev"); only_tab(c)
    import json, os
    from demo import EXE
    m = subprocess.Popen([sys.executable, "-I", str(ROOT / "scripts/mcp_client.py"), str(EXE), "Claude Code"], env=dict(os.environ, COBALT_HOME=str(c.home)), stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    def ask(tool, **a):
        m.stdin.write(f"{tool} {json.dumps(a)}\n"); m.stdin.flush()
        print(m.stdout.readline()[:200])
    ask("list_connections")
    ask("query", connection="sales-dev", database="WideWorldImporters", sql="SELECT COUNT(*) FROM Sales.Customers WHERE CreditLimit IS NULL")
    ask("propose_script", connection="sales-dev", database="WideWorldImporters", reason="Give customers without a credit limit the default of 2,000", script="UPDATE Sales.Customers\nSET CreditLimit = 2000\nWHERE CreditLimit IS NULL;")
    time.sleep(1); c.do("activate_tab", tab=len(c.state()["tabs"]) - 1); time.sleep(0.6)
    time.sleep(6); snap(c, "agent-proposal", crop=(320, 50, 0, 420))
    c.click("name=Agent connected"); snap(c, "agent-activity", wait=0.8, crop=(340, 150, 940, 400))
    m.kill(); c.stop()


@shots
def themes():
    c = start()
    c.connect("sales-dev"); only_tab(c)
    c.query("-- cobalt chart bar x=Territory y=Sales,Margin agg=sum\n" + BY_REGION)
    for t in ("light", "dark", "high_contrast_dark", "solarized_light", "dracula", "nord"):
        c.do("settings", set={"appearance.theme": t}); snap(c, "theme-" + t.replace("_", "-"), wait=0.8, crop=(320, 50, 960, 870))
    c.stop()


@shots
def dashboards():
    c = start()
    c.connect("sales-dev"); only_tab(c)
    c.do("dashboard", action="new", title="Sales today")
    tile = lambda title, kind, sql, **k: c.do("dashboard", action="add_tile", profile="sales-dev", database="WideWorldImporters", title=title, kind=kind, sql=sql, **k)
    tile("Orders", "number", "SELECT COUNT(*) AS orders FROM Sales.Orders", interval_secs=60)
    tile("Sales", "number", "SELECT CAST(SUM(Quantity * UnitPrice) / 1000000 AS decimal(9,1)) AS [million] FROM Sales.OrderLines", interval_secs=60)
    tile("Low stock", "number", "SELECT COUNT(*) AS items FROM Warehouse.StockItemHoldings WHERE QuantityOnHand < ReorderLevel * 20", interval_secs=30)
    tile("Sales by month", "chart", "SELECT CONVERT(char(7), o.OrderDate, 126) AS month, SUM(ol.Quantity * ol.UnitPrice) AS sales FROM Sales.Orders o JOIN Sales.OrderLines ol ON ol.OrderID = o.OrderID WHERE o.OrderDate >= '2015-01-01' GROUP BY CONVERT(char(7), o.OrderDate, 126) ORDER BY month", interval_secs=300)
    tile("Top customers", "grid", "SELECT TOP (8) c.CustomerName, COUNT(*) AS orders FROM Sales.Orders o JOIN Sales.Customers c ON c.CustomerID = o.CustomerID GROUP BY c.CustomerName ORDER BY orders DESC", interval_secs=300)
    time.sleep(3); snap(c, "dashboard", wait=1)
    c.stop()


@shots
def notebooks():
    c = start()
    c.connect("sales-dev"); only_tab(c)
    c.do("notebook", action="open", path="S:\\Sales review.ipynb"); time.sleep(1.5)
    c.do("notebook", action="run", what="all"); c.do("command", id="notebook.run_all"); time.sleep(3)
    snap(c, "notebook", wait=1)
    c.stop()


@shots
def schema():
    c = start()
    c.connect("adventureworks"); only_tab(c)
    c.expand("name=server: adventureworks", 1.2); c.click("name=database: AdventureWorksLT", action="rclick"); snap(c, "database-menu"); c.key("Escape")
    c.do("dacpac", action="extract", profile="adventureworks", database="AdventureWorksLT", path="S:\\AdventureWorksLT.dacpac"); time.sleep(3)
    snap(c, "dacpac-extract"); c.key("Escape")
    c.query("DROP INDEX IF EXISTS IX_Customer_EmailAddress ON SalesLT.Customer; ALTER TABLE SalesLT.Customer DROP COLUMN IF EXISTS Suffix; ALTER TABLE SalesLT.Product ALTER COLUMN Size nvarchar(10) NULL; DROP VIEW IF EXISTS SalesLT.vGetAllCategories;")
    c.do("dacpac", action="publish", profile="adventureworks", database="AdventureWorksLT", path="S:\\AdventureWorksLT.dacpac"); time.sleep(4)
    snap(c, "dacpac-publish"); c.click("name=Publish;role=button"); time.sleep(3); c.key("Escape"); c.key("Escape")
    c.do("bacpac", action="export", profile="adventureworks", database="AdventureWorksLT", path="S:\\AdventureWorksLT.bacpac"); time.sleep(3)
    snap(c, "bacpac-export"); c.key("Escape")
    c.stop()


@shots
def fabric():
    c = start()
    c.do("fabric_sample", account="alex@contoso.com", workspaces=[
        {"name": "Retail analytics", "sku": "F64", "region": "West US 2", "open": True, "items": [
            {"name": "Contoso Warehouse", "type": "Warehouse", "folder": "Gold", "pinned": True}, {"name": "Sales model", "type": "SemanticModel", "folder": "Gold"},
            {"name": "bronze", "type": "Lakehouse", "folder": "Landing"}, {"name": "Load orders", "type": "Notebook", "folder": "Landing"},
            {"name": "silver", "type": "Lakehouse"}, {"name": "Orders", "type": "SQLDatabase", "pinned": True}, {"name": "Clean customers", "type": "Notebook"}, {"name": "Orders mirror", "type": "MirroredDatabase"}]},
        {"name": "Store telemetry", "sku": "F8", "region": "West US 2", "open": True, "items": [{"name": "Telemetry", "type": "Eventhouse"}, {"name": "door_sensors", "type": "KQLDatabase", "pinned": True}]},
        {"name": "Finance", "sku": "F64", "region": "North Europe"}])
    c.cmd("view.fabric"); snap(c, "fabric-panel", crop=(0, 50, 640, 640), wait=1)
    c.click("name~=Retail analytics", action="rclick", which=0); snap(c, "fabric-menu"); c.key("Escape")
    r = lambda a, at, b, bt, f="notebook-content.py": [a, at, b, bt, "", f, "by id"]
    c.do("lineage_sample", rows=[r("Load orders", "Notebook", "bronze", "Lakehouse"), r("Nightly load", "DataPipeline", "Load orders", "Notebook", "pipeline-content.json"), r("Nightly load", "DataPipeline", "Clean customers", "Notebook", "pipeline-content.json"),
        r("Clean customers", "Notebook", "bronze", "Lakehouse"), r("Clean customers", "Notebook", "silver", "Lakehouse"), r("Contoso Warehouse", "Warehouse", "silver", "Lakehouse", "definition.sql"),
        r("Sales model", "SemanticModel", "Contoso Warehouse", "Warehouse", "model.tmdl"), r("Sales overview", "Report", "Sales model", "SemanticModel", "definition.pbir"), r("Store ranking", "Report", "Sales model", "SemanticModel", "definition.pbir"), r("Stock levels", "Report", "Sales model", "SemanticModel", "definition.pbir")])
    c.cmd("results.maximize"); snap(c, "fabric-lineage", wait=1.5)
    c.stop()


@shots
def settings():
    c = start()
    c.connect("sales-dev"); only_tab(c); c.query(ORDERS)
    c.cmd("view.settings"); snap(c, "settings", wait=1)
    c.click("name=settings tab Agents"); snap(c, "settings-agents", wait=0.8, crop=(208, 128, 1062, 376))
    c.click("name=settings tab Advanced"); snap(c, "settings-advanced", wait=0.8)
    c.key("Escape")
    c.cmd("help.shortcuts"); snap(c, "shortcuts", wait=0.8); c.key("Escape")
    c.stop()


if __name__ == "__main__":
    names = sys.argv[1:] or list(SETS)
    if len(names) == 1:
        SLOT = names[0]
        SETS[names[0]]()
    else:
        running = []
        while names or running:
            while names and len(running) < 3:
                running.append(subprocess.Popen([sys.executable, __file__, names.pop(0)]))
            running = [p for p in running if p.poll() is None]
            time.sleep(0.2)
