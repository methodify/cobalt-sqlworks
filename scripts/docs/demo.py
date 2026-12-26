"""A demo Cobalt for the user guide's screenshots: its own data folder, invented connections, and
the public WideWorldImporters and AdventureWorksLT samples. Your own Cobalt isn't touched.

    python scripts/docs/demo.py databases    make the demo databases in the test containers
    python scripts/docs/demo.py files        make the demo files, and the drives S: and T:
    python scripts/docs/demo.py library      make the demo connections
    python scripts/docs/demo.py remove       remove all of it again

`databases` copies cobalt_wwi and cobalt_awlt (docs/design/schema_model.md says how to get them).
shots.py takes the pictures.
"""
import json, os, pathlib, shutil, sqlite3, subprocess, sys, time

ROOT = pathlib.Path(__file__).resolve().parents[2]
EXE = ROOT / "target/debug/cobalt.exe"
UIA = ROOT / "target/debug/cobalt-uia.exe"
BASE = ROOT / "target/docs-home-base"
FILES = ROOT / "target/docs-demo"
HOMES = ROOT / "target/docs-homes"
PASSWORD = os.environ.get("COBALT_PASSWORD", "Cobalt!Dev2026pw")

SQL = {
    "make": """
drop database if exists WideWorldImporters; drop database if exists AdventureWorksLT;
if suser_id('demo') is not null drop login demo;
backup database cobalt_wwi to disk='/var/opt/mssql/data/demo_wwi.bak' with init, compression, copy_only;
backup database cobalt_awlt to disk='/var/opt/mssql/data/demo_aw.bak' with init, compression, copy_only;
restore database WideWorldImporters from disk='/var/opt/mssql/data/demo_wwi.bak' with move 'WWI_Primary' to '/var/opt/mssql/data/demo_wwi_p.mdf', move 'WWI_UserData' to '/var/opt/mssql/data/demo_wwi_u.ndf', move 'WWI_Log' to '/var/opt/mssql/data/demo_wwi_l.ldf', move 'WWI_InMemory_Data_1' to '/var/opt/mssql/data/demo_wwi_mem';
restore database AdventureWorksLT from disk='/var/opt/mssql/data/demo_aw.bak' with move 'AdventureWorksLT2022_Data' to '/var/opt/mssql/data/demo_aw.mdf', move 'AdventureWorksLT2022_Log' to '/var/opt/mssql/data/demo_aw.ldf';
create login demo with password='{pw}', check_policy=off;
deny view any database to demo; grant view server state to demo;
alter authorization on database::WideWorldImporters to demo; alter authorization on database::AdventureWorksLT to demo;
alter database WideWorldImporters set query_store = on;
""",
    "remove": """
drop database if exists WideWorldImporters; drop database if exists AdventureWorksLT;
if suser_id('demo') is not null drop login demo;
""",
}

PG = """
drop schema if exists shop cascade; create schema shop;
create table shop.customers (customer_id int primary key, name text not null, city text, country text, signed_up date);
create table shop.orders (order_id int primary key, customer_id int not null references shop.customers, ordered_at timestamptz not null, status text not null, total numeric(10,2) not null, details jsonb);
insert into shop.customers select n, (array['Tailspin Toys','Wingtip Toys','Northwind Traders','Fabrikam','Contoso','Adventure Works','Litware','Proseware'])[1+n%8]||' '||n, (array['Seattle','Lisbon','Oslo','Kyoto','Toronto','Nairobi'])[1+n%6], (array['US','PT','NO','JP','CA','KE'])[1+n%6], date '2023-01-01' + (n*7)%900 from generate_series(1,400) n;
insert into shop.orders select n, 1+(n*37)%400, timestamptz '2025-01-01' + n * interval '41 minutes', (array['new','paid','shipped','shipped','shipped','returned'])[1+n%6], round((20+ (n*7919)%48000/100.0)::numeric,2), jsonb_build_object('channel',(array['web','store','phone'])[1+n%3],'items',1+n%5) from generate_series(1,12000) n;
create index on shop.orders(customer_id); analyze;
"""


def sh(*a, **k):
    return subprocess.run([str(x) for x in a], capture_output=True, text=True, encoding="utf-8", **k)


def mssql(text):
    r = sh("docker", "exec", "cobalt-mssql", "/opt/mssql-tools18/bin/sqlcmd", "-C", "-S", "localhost", "-U", "sa", "-P", PASSWORD, "-Q", text)
    print(r.stdout[-600:], r.stderr[-600:])


def pg(text, db="shop"):
    r = sh("docker", "exec", "-i", "cobalt-postgres", "psql", "-q", "-U", "postgres", "-d", db, input=text)
    print(r.stdout[-400:], r.stderr[-400:])


class Cobalt:
    """A running demo copy."""

    def __init__(self, home, pipe="cobalt.docs", scale=1.0, size=(1416, 939), theme="light"):
        self.home, self.pipe = pathlib.Path(home), pipe
        self.home.joinpath("config").mkdir(parents=True, exist_ok=True)
        env = dict(os.environ, COBALT_HOME=str(self.home), COBALT_AGENT="1", COBALT_NO_OPEN="1", COBALT_AGENT_PIPE=pipe)
        self.p = subprocess.Popen([str(EXE)], env=env, cwd=str(ROOT), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        for _ in range(80):
            if '"tabs"' in sh("egui-agent-cli", "--pipe", pipe, "invoke", "state", "--quiet").stdout:
                break
            time.sleep(0.25)
        self.size(*size)
        self.do("settings", set={"appearance.ui_scale": scale, "appearance.theme": theme})
        time.sleep(0.6)

    def do(self, verb, **args):
        r = sh("egui-agent-cli", "--pipe", self.pipe, "invoke", verb, "--quiet", "--args", json.dumps(args))
        try:
            return json.loads(r.stdout).get("invoked", {}).get("result")
        except Exception:
            print("!", verb, args, r.stdout[:300], r.stderr[:300])

    def cmd(self, id):
        self.do("command", id=id)
        time.sleep(0.35)

    def key(self, key, **mods):
        self.do("press", key=key, **mods)
        time.sleep(0.2)

    def type(self, text):
        self.do("type_text", text=text)
        time.sleep(0.2)

    def uia(self, *a):
        r = sh(UIA, "--pid", self.p.pid, *a)
        try:
            return json.loads(r.stdout)
        except Exception:
            print("!", a, r.stdout[:300], r.stderr[:300])
            return {}

    def rect(self, pattern, which=-1):
        for _ in range(16):
            e = [x for x in self.uia("find", pattern).get("elements") or [] if x["rect"][2] > 0]
            if e:
                return e[which]["rect"]
            time.sleep(0.25)
        print("! nothing matches", pattern)

    def click(self, pattern, action="click", which=-1, dx=0.5, dy=0.5, **mods):
        r = self.rect(pattern, which)
        if r:
            self.do("pointer", action=action, x=int(r[0] + r[2] * dx), y=int(r[1] + r[3] * dy), screen=True, **mods)
            time.sleep(0.5)
        return r

    def expand(self, pattern, wait=1.0):
        self.uia("expand", pattern)
        time.sleep(wait)

    def state(self):
        return self.do("state")

    def tab(self):
        s = self.state()
        return s["tabs"][s["active_tab"]]

    def wait(self, seconds=30):
        end = time.time() + seconds
        time.sleep(0.3)
        while time.time() < end:
            if (self.tab().get("run") or {}).get("state") not in ("running", "cancelling", None):
                break
            time.sleep(0.2)
        time.sleep(0.4)

    def connect(self, profile, database=None):
        self.do("connect", profile=profile, **({"database": database} if database else {}))
        for _ in range(60):
            t = self.tab()
            if t.get("catalog_objects") or 0:
                break
            time.sleep(0.25)

    def query(self, text, run=True, **how):
        self.do("set_query", text=text)
        time.sleep(0.2)
        if run:
            self.do("run", **how)
            self.wait()

    def size(self, w, h):
        script = ("Add-Type -Namespace W -Name U -MemberDefinition '[DllImport(\"user32.dll\")] public static extern bool MoveWindow(System.IntPtr h,int x,int y,int w,int ht,bool r); [DllImport(\"user32.dll\")] public static extern bool ShowWindow(System.IntPtr h,int c);';"
                  f"$h=(Get-Process -Id {self.p.pid}).MainWindowHandle; [W.U]::ShowWindow($h,1)|Out-Null; [W.U]::MoveWindow($h,10,10,{w},{h},$true)|Out-Null")
        sh("powershell", "-NoProfile", "-Command", script)

    def shot(self, path):
        return self.uia("shot", str(path)).get("ok")

    def stop(self):
        self.p.kill()
        self.p.wait()
        time.sleep(0.5)


GROUPS = [("Production", "#D13438"), ("Development", "#2E9E5B"), ("Analytics", "#8A5CF6")]


def library():
    shutil.rmtree(BASE, ignore_errors=True)
    c = Cobalt(BASE)
    ids = {}
    add = lambda group, name, **a: ids.__setitem__((c.do("add_profile", name=name, **a) or {}).get("profile_id") or name, (group, name))
    demo = dict(user="demo", password=PASSWORD)
    add("Production", "sales-prod", server="localhost", database="WideWorldImporters", **demo)
    add("Production", "orders (Azure SQL)", server="contoso-orders.database.windows.net", auth="entra", database="orders")
    add("Development", "sales-dev", server="localhost", database="WideWorldImporters", **demo)
    add("Development", "adventureworks", server="localhost", database="AdventureWorksLT", **demo)
    add("Development", "webshop (PostgreSQL)", engine="postgres", server="localhost", port=5433, database="shop", user="postgres", password=PASSWORD)
    add("Analytics", "Contoso Warehouse (Fabric)", server="contoso.datawarehouse.fabric.microsoft.com", auth="entra", database="Contoso Warehouse")
    add("Analytics", "sales.duckdb", engine="duckdb", path="S:\\sales.duckdb")
    add("Analytics", "inventory.sqlite", engine="sqlite", path="S:\\inventory.sqlite")
    time.sleep(1)
    c.stop()
    db = sqlite3.connect(BASE / "data/cobalt.db")
    import uuid
    for n, (g, color) in enumerate(GROUPS):
        gid = str(uuid.uuid5(uuid.NAMESPACE_DNS, g))
        db.execute("insert or replace into groups(id,name,color,sort_order) values(?,?,?,?)", (gid, g, color, n))
        for i, (grp, name) in enumerate(ids.values()):
            if grp == g:
                db.execute("update profiles set group_id=?, sort_order=?, read_only_guard=? where name=?", (gid, i, g == "Production", name))
    for t in ("tab_snapshots", "history"):
        db.execute(f"delete from {t}")
    db.commit()
    print(db.execute("select name, group_id, id from profiles").fetchall())
    db.close()


def files():
    FILES.mkdir(parents=True, exist_ok=True)
    f = FILES / "inventory.sqlite"
    f.unlink(missing_ok=True)
    db = sqlite3.connect(f)
    db.executescript("""
create table item(item_id integer primary key, name text not null, category text, stock integer, reorder_at integer, unit_cost real, checked_on date);
create table movement(movement_id integer primary key, item_id integer not null references item, moved_on date, quantity integer, reason text);""")
    names = ["Desk lamp", "Notebook A5", "Fountain pen", "Ink, cobalt blue", "Paper, 90 g", "Stapler", "Ruler, steel", "Envelope C5", "Marker set", "Clipboard", "Folder, linen", "Tape dispenser"]
    cats = ["Light", "Paper", "Writing", "Writing", "Paper", "Tools", "Tools", "Paper", "Writing", "Tools", "Paper", "Tools"]
    for i, (n, c) in enumerate(zip(names, cats), 1):
        db.execute("insert into item values(?,?,?,?,?,?,?)", (i, n, c, (i * 37) % 140, 25, round(1.5 + (i * 7.3) % 40, 2), f"2026-11-{i + 10}"))
        for k in range(20):
            db.execute("insert into movement(item_id,moved_on,quantity,reason) values(?,?,?,?)", (i, f"2026-{1 + (k % 11):02d}-{1 + (i * k) % 28:02d}", ((i * k * 13) % 40) - 18, ["sale", "delivery", "count"][k % 3]))
    db.commit()
    db.close()
    import random
    r = random.Random(27)
    with open(FILES / "store_visits.csv", "w", encoding="utf-8", newline="") as o:
        o.write("visit_id,store,visited_at,minutes,spent,returning\n")
        for i in range(1, 5001):
            o.write(f"{i},{r.choice(['Seattle', 'Lisbon', 'Oslo', 'Kyoto', 'Toronto', 'Nairobi'])},2026-{r.randint(1, 11):02d}-{r.randint(1, 28):02d} {r.randint(8, 19):02d}:{r.randint(0, 59):02d},{max(1, int(r.gauss(24, 11)))},{max(0, r.gauss(48, 30)):.2f},{r.choice(['true', 'false'])}\n")
    names = ["Desk lamp", "Notebook A5", "Fountain pen", "Ink", "Stapler", "Ruler", "Envelope", "Marker set", "Clipboard", "Folder", "Tape", "Scissors", "Eraser", "Binder", "Whiteboard"]
    for month, change in (("june", lambda i: 0), ("july", lambda i: 0.4 if i % 4 == 1 else 0)):
        with open(FILES / f"price_list_{month}.csv", "w", encoding="utf-8", newline="") as o:
            o.write("sku,item,price,in_stock\n")
            for i, n in enumerate(names):
                if (month, i) not in (("june", 13), ("june", 14), ("july", 6)):
                    o.write(f"{1000 + i * 7},{n},{2.5 + i * 1.75 + change(i):.2f},{'false' if i == 9 and month == 'july' else 'true'}\n")
    md = lambda t: {"cell_type": "markdown", "metadata": {}, "source": t}
    code = lambda t: {"cell_type": "code", "metadata": {}, "source": t, "outputs": [], "execution_count": None}
    (FILES / "Sales review.ipynb").write_text(json.dumps({"nbformat": 4, "nbformat_minor": 5, "metadata": {"kernelspec": {"name": "SQL", "display_name": "SQL", "language": "sql"}, "language_info": {"name": "sql"}}, "cells": [
        md("# Sales review\n\nEach quarter, compare **sales by year**, then look at the customers behind the change."),
        code("SELECT YEAR(o.OrderDate) AS yr, COUNT(DISTINCT o.OrderID) AS orders, SUM(ol.Quantity * ol.UnitPrice) AS sales\nFROM Sales.Orders AS o\nJOIN Sales.OrderLines AS ol ON ol.OrderID = o.OrderID\nGROUP BY YEAR(o.OrderDate)\nORDER BY yr;"),
        md("## Who buys the most\n\nThe list below leaves out customers without an order this year."),
        code("SELECT TOP (10) c.CustomerName, SUM(ol.Quantity * ol.UnitPrice) AS sales\nFROM Sales.Customers AS c\nJOIN Sales.Orders AS o ON o.CustomerID = c.CustomerID\nJOIN Sales.OrderLines AS ol ON ol.OrderID = o.OrderID\nWHERE o.OrderDate >= '2016-01-01'\nGROUP BY c.CustomerName\nORDER BY sales DESC;")]}))
    (FILES / "reports").mkdir(exist_ok=True)
    (FILES / "reports/monthly sales.sql").write_text("SELECT YEAR(o.OrderDate) AS yr, MONTH(o.OrderDate) AS mo, SUM(ol.Quantity * ol.UnitPrice) AS sales\nFROM Sales.Orders AS o\nJOIN Sales.OrderLines AS ol ON ol.OrderID = o.OrderID\nGROUP BY YEAR(o.OrderDate), MONTH(o.OrderDate)\nORDER BY yr, mo;\n")
    (FILES / "reports/open orders.sql").write_text("SELECT TOP (100) * FROM Sales.Orders WHERE PickingCompletedWhen IS NULL;\n")
    (FILES / "cleanup.sql").write_text("-- nothing to clean yet\n")
    sh("subst", "S:", "/d")
    HOMES.mkdir(parents=True, exist_ok=True)
    sh("subst", "T:", "/d")
    print(sh("subst", "S:", str(FILES)), sh("subst", "T:", str(HOMES)))


def remove():
    if BASE.exists():
        c = Cobalt(BASE)
        for p in c.state().get("profiles", []):
            c.do("remove_profile", profile=p.get("id") or p.get("name"))
        c.stop()
    mssql(SQL["remove"])
    pg("drop database if exists shop;", "postgres")
    sh("subst", "S:", "/d")
    sh("subst", "T:", "/d")
    for d in (BASE, FILES, HOMES):
        shutil.rmtree(d, ignore_errors=True)


if __name__ == "__main__":
    what = sys.argv[1] if len(sys.argv) > 1 else ""
    if what == "databases":
        mssql(SQL["make"].replace("{pw}", PASSWORD))
        sh("docker", "exec", "cobalt-mssql", "bash", "-c", "rm -f /var/opt/mssql/data/demo_*.bak")
        pg("create database shop;", "postgres")
        pg(PG)
    elif what in ("files", "library", "remove"):
        globals()[what]()
    else:
        print(__doc__)
