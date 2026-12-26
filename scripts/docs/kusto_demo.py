"""The Kusto stand-in of the check scripts with door sensors in it, for the user guide's picture.
Usage: python scripts/docs/kusto_demo.py PORT"""
import datetime, math, pathlib, re

at = pathlib.Path(__file__).resolve().parents[2] / "tests/kusto_stand_in.py"
source = at.read_text(encoding="utf-8")
source = source.replace('DB = "Sales data"', 'DB = "door_sensors"')
source = re.sub(r"^COLUMNS = .*$", 'COLUMNS = {"Visits": [("store", "string"), ("door", "string"), ("at", "datetime"), ("visitors", "long")], "people": [("name", "string"), ("age", "int")]}', source, flags=re.M)
source = source.replace("COLUMNS[\"orders\"]", 'COLUMNS["Visits"]')

head, tail = source.split("class Cluster", 1)
exec(compile(head, str(at), "exec"))


def rows_of(csl):
    stores, start = ["Lisbon", "Oslo", "Seattle"], datetime.datetime(2026, 12, 1, 8)
    row = lambda i: [(start + datetime.timedelta(hours=i // 3)).strftime("%Y-%m-%dT%H:%M:%SZ"), stores[i % 3], int(60 + 45 * math.sin(i / 3 / 24 * 6.28 + i % 3) + 18 * (i % 3) + (i * 7) % 11)]
    return [("at", "datetime"), ("store", "string"), ("visitors", "long")], 3 * 72, row



exec(compile("class Cluster" + tail, str(at), "exec"))
