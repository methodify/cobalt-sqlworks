#!/usr/bin/env bash
# Results grid checks for the GPUI Cobalt: find in results from the keyboard.
# Start a test copy first: bash scripts/uia/fresh.sh
# Needs the Docker SQL Server and a `local` profile; pass the password in COBALT_PASSWORD.
# Input goes through the agent channel, so a locked screen does not matter.
# Prints one line per check and exits non-zero if any fails.
set -u
cd "$(dirname "$0")/.."
pipe="${COBALT_PIPE:-cobalt.test}"
pw="${COBALT_PASSWORD:?set COBALT_PASSWORD}"
pid=$(tr -d '\r\n' < "target/uia${COBALT_SLOT:+-$COBALT_SLOT}.pid")
fails=0

A() { egui-agent-cli --pipe "$pipe" invoke "$@" --quiet; }
key() { A press --args "$1" >/dev/null; sleep 0.4; }
typ() { A type_text --args "$(python -c 'import json,sys; print(json.dumps({"text": sys.argv[1]}))' "$1")" >/dev/null; sleep 0.8; }
val() { A state | python -c 'import json,sys
d=json.load(sys.stdin)["invoked"]["result"]; t=d["tabs"][d["active_tab"]]
print(eval(sys.argv[1]))' "$1" | tr -d '\r'; }
# the find in results bar: its text, matches and current match, or "closed"
found() { A grid --args '{"action":"find_state"}' | python -c 'import json,sys; f=json.load(sys.stdin)["invoked"]["result"]["find"]; print("closed" if f is None else "%s %d %d" % (f["text"] or "-", f["count"], f["current"]))' | tr -d '\r'; }
# the edit boxes on screen: the editor's own find bar adds one
edits() { target/debug/cobalt-uia.exe --pid "$pid" find "role=edit" | python -c 'import json,sys; print(json.load(sys.stdin)["count"])' | tr -d '\r'; }
query() { # run SQL and wait
  A set_query --args "$(python -c 'import json,sys; print(json.dumps({"text": sys.argv[1]}))' "$1")" >/dev/null; sleep 0.4
  A run --args '{"mode":"all"}' >/dev/null; sleep 0.6
  for i in $(seq 40); do case "$(val '(t["run"] or {}).get("state", "none")')" in running|cancelling|none) sleep 0.3 ;; *) break ;; esac; done
}
check() { # name, got, want
  if [ "$2" = "$3" ]; then echo "ok    $1"; else echo "FAIL  $1 (got '$2', want '$3')"; fails=$((fails + 1)); fi
}

A connect --args '{"profile":"local","database":"cobalt_test"}' >/dev/null
for i in $(seq 20); do [ "$(val 'd["dialog"]')" = password ] && break; sleep 0.3; done
A password --args "$(python -c 'import json,sys; print(json.dumps({"password": sys.argv[1]}))' "$pw")" >/dev/null 2>&1; sleep 2
query "select v from (values ('apple'),('pear'),('grape'),('Apple pie')) t(v)"
n=$(edits)

key '{"key":"F","ctrl":true}'
check "Ctrl+F in the editor opens the editor's find" "$(found) $(edits)" "closed $((n + 1))"
key '{"key":"Escape"}'
key '{"key":"F","ctrl":true,"shift":true}'
key '{"key":"F","ctrl":true}'
check "Ctrl+F in the grid opens find in results" "$(found) $(edits)" "- 0 0 $((n + 1))"
typ "ap"
check "Typing goes to it" "$(found)" "ap 3 0"
key '{"key":"Enter"}'
check "Enter goes to the next match" "$(found)" "ap 3 1"
key '{"key":"F","ctrl":true}'
check "Ctrl+F again stays in the results" "$(edits)" "$((n + 1))"
typ "pear"
check "... with the text selected, so typing replaces it" "$(found)" "pear 1 0"
key '{"key":"Escape"}'
check "Escape closes it" "$(found) $(edits)" "closed $n"
key '{"key":"F","ctrl":true}'; typ "pie"
check "... and leaves the keyboard in the grid" "$(found)" "pie 1 0"

# from the editor, by command, with the bar open
key '{"key":"F","ctrl":true,"shift":true}'
key '{"key":"F","ctrl":true,"shift":true}'
A command --args '{"id":"results.find"}' >/dev/null; sleep 0.5; typ "grape"
check "Find in Results takes the keyboard when the bar is open" "$(found)" "grape 1 0"
key '{"key":"Escape"}'

# the find key is the one Settings says
A settings --args '{"set":{"keybindings":{"editor.find":"Alt+F7"}}}' >/dev/null; sleep 0.6
key '{"key":"F7","alt":true}'; typ "pear"
check "A key you bind to Find works in the grid" "$(found)" "pear 1 0"
key '{"key":"Escape"}'
A settings --args '{"set":{"keybindings":{}}}' >/dev/null; sleep 0.6

query "select v from (values ('apple')) t(v) where 1 = 0"
key '{"key":"F","ctrl":true,"shift":true}'; key '{"key":"F","ctrl":true}'
check "With no rows, Ctrl+F still stays in the results" "$(found) $(edits)" "- 0 0 $((n + 1))"

# ---- charts: the donut, its directive both ways, and the picture files
uia() { target/debug/cobalt-uia.exe --pid "$pid" "$@"; }
click() {
  local cx cy
  read -r cx cy < <(uia find "$1" | python -c 'import json,sys
r = json.load(sys.stdin)["elements"][0]["rect"]
print(r[0] + r[2] // 2, r[1] + r[3] // 2)' 2>/dev/null | tr -d '\r')
  if [ -n "${cy:-}" ]; then A pointer --args "{\"action\":\"click\",\"x\":$cx,\"y\":$cy,\"screen\":true}" >/dev/null; sleep 0.8; else echo "  (nothing matches $1)"; fi
}
count() { uia find "$1" | python -c 'import json,sys; print(json.load(sys.stdin).get("count", 0))' | tr -d '\r'; }
query "$(printf -- '-- cobalt chart donut x=v y=n\nselect v, n from (values (%sapple%s, 1), (%spear%s, 2), (%splum%s, 5)) t(v, n)' "'" "'" "'" "'" "'" "'")"
sleep 0.6
check "A donut directive draws a donut" "$(count 'name=chart donut · 3 points')" "1"
click "name=chart kind pie"; sleep 0.8
check "Picking Pie rewrites the directive" "$(val 't["text"].splitlines()[0]') $(count 'name=chart pie · 3 points')" "-- cobalt chart pie x=v y=n 1"
click "name=chart kind donut"; sleep 0.8
check "... and Donut writes it back" "$(val 't["text"].splitlines()[0]')" "-- cobalt chart donut x=v y=n"
check "The strip has Save PNG and Save SVG" "$(count 'name=chart save png') $(count 'name=chart save svg')" "1 1"
out="$(cygpath -m "$PWD/target")/gpui-chart"; rm -f "$out.svg" "$out.png"
A chart_save --args "{\"path\":\"$out.svg\"}" >/dev/null; A chart_save --args "{\"path\":\"$out.png\"}" >/dev/null; sleep 1.5
check "Both files are written" "$(python - "$out" <<'PY'
import sys, xml.etree.ElementTree as E
r = E.parse(sys.argv[1] + ".svg").getroot(); ns = "{http://www.w3.org/2000/svg}"
print(r.tag == ns + "svg", len(r.findall(".//" + ns + "polygon")), "8" in [t.text for t in r.iter(ns + "text")], open(sys.argv[1] + ".png", "rb").read(4) == b"\x89PNG")
PY
)" "True 3 True True"

# ---- a script without a line gets its first one
one="select v, n from (values ('apple', 1), ('pear', 2)) t(v, n)"
lines() { val '" / ".join(l[:21] for l in t["text"].splitlines())'; }
query "$one"
click "name=chart toggle"; sleep 1.2
check "A chart adds the script's first line" "$(lines)" "-- cobalt chart bar x / select v, n from (val"
A set_query --args "$(python -c 'import json,sys; print(json.dumps({"text": sys.argv[1]}))' "$one")" >/dev/null; sleep 1.2
check "Once the text changes, nothing is written" "$(lines)" "select v, n from (val"
query "$one"; click "name=chart toggle"; sleep 1.2; click "name=chart toggle"; sleep 1.2
check "Closing the chart takes the line out" "$(lines)" "select v, n from (val"
query "$one"; click "name=chart toggle"; sleep 1.2; first=$(lines)
click "name=editor;role=edit"; key '{"key":"Z","ctrl":true}'; sleep 1.2
check "Ctrl+Z takes it out, and it stays out" "$first | $(lines)" "-- cobalt chart bar x / select v, n from (val | select v, n from (val"
sub="$(printf 'select v from (\nselect v, n from (values (1, 2)) x(v, n)\n) t')"
query "$sub"; key '{"key":"Home","ctrl":true}'; key '{"key":"Down"}'; key '{"key":"End","shift":true}'
A run --args '{"mode":"selection"}' >/dev/null; sleep 1.2; click "name=chart toggle"; sleep 1.2
check "A selected subquery gets no line" "$(val 'len(t["run"]["result_sets"][0]["columns"])') $(lines)" "2 select v from ( / select v, n from (val / ) t"
query "select 1 as a; $one"
A grid --args '{"action":"format","set":1,"column":"n","format":"currency0"}' >/dev/null; sleep 1.2
check "The second statement on a line gets its own" "$(lines)" "select 1 as a;  / -- cobalt format n=cu / select v, n from (val"
A settings --args '{"set":{"editor.view_directives_add":false}}' >/dev/null; sleep 0.4
query "$one"; click "name=chart toggle"; sleep 1.2
check "With the setting off, the script stays as it is" "$(lines)" "select v, n from (val"
A settings --args '{"set":{"editor.view_directives_add":true}}' >/dev/null; sleep 0.4

# ---- a result as a graph
graph() { A views | python -c 'import json,sys
g = json.load(sys.stdin)["invoked"]["result"]["sets"][0]["graph"]; print(eval(sys.argv[1]))' "$1" | tr -d '\r'; }
left() { uia find "$1" | python -c 'import json,sys
r = json.load(sys.stdin)["elements"][0]["rect"]; print(*r)' 2>/dev/null | tr -d '\r'; }
query "select * from (values (1, 'a', 'b'), (2, 'b', 'c'), (3, 'c', 'a'), (4, 'a', 'b'), (5, 'd', null)) t(n, source, target)"
click "name=graph toggle"
check "The graph takes the columns by name" "$(graph 'g["from"], g["to"], g["nodes"], g["edges"], g["left_out"]')" "('source', 'target', 4, 3, 0)"
check "... and draws a node for each value" "$(count 'name^=graph node ') $(count 'name=graph shows 4 nodes · 3 edges')" "4 1"
click "name=graph node b"
check "A click selects a node" "$(count 'name=graph selected b: 1 in, 1 out')" "1"
read -r x y w h < <(left "name=result graph")
read -r x0 y0 w0 h0 < <(left "name=graph node a")
A pointer --args "{\"action\":\"drag\",\"x\":$((x + 6)),\"y\":$((y + 6)),\"x2\":$((x + 46)),\"y2\":$((y + 26)),\"screen\":true}" >/dev/null; sleep 0.6
read -r x1 y1 w1 h1 < <(left "name=graph node a")
check "A drag pans and leaves the selection" "$((x1 - x0 > 20)) $((y1 - y0 > 8)) $((w1 - w0)) $(count 'name^=graph selected b')" "1 1 0 1"
A pointer --args "{\"action\":\"wheel\",\"x\":$((x + w / 2)),\"y\":$((y + h / 2)),\"dy\":3,\"ctrl\":true,\"screen\":true}" >/dev/null; sleep 0.6
read -r x2 y2 w2 h2 < <(left "name=graph node b")
check "Ctrl+wheel zooms" "$((w2 > w1))" "1"
click "name=graph zoom to fit"
check "Zoom to fit puts it back" "$(left 'name=graph node a')" "$x0 $y0 $w0 $h0"
click "name=graph close"
check "Closing goes back to the grid" "$(graph g)" "None"
query "select top 400 concat('n', row_number() over (order by (select 1))) parent, concat('n', 1 + row_number() over (order by (select 1))) child from sys.all_columns"
click "name=graph toggle"
check "Past 300 nodes, rows are left out" "$(graph 'g["nodes"], g["left_out"]') $(count 'name^=101 rows left out: a graph shows up to 300 nodes')" "(300, 101) 1"
query "select 1 a"
check "One column has no Graph button" "$(count 'name=graph toggle')" "0"

# ---- a result as a map
mapped() { A views | python -c 'import json,sys
m = json.load(sys.stdin)["invoked"]["result"]["sets"][0]["map"]; print(eval(sys.argv[1]))' "$1" | tr -d '\r'; }
query "select * from (values ('Paris', 48.86, 2.35), ('Oslo', 59.91, 10.75), ('nowhere', null, null), ('wrong', 123.0, 5.0)) t(city, latitude, longitude)"
click "name=map toggle"
check "The map takes latitude and longitude by name" "$(mapped 'm["spec"], m["places"], m["empty"], m["unreadable"], m["earth"]')" "(['latitude', 'longitude'], 2, 1, 1, True)"
check "... and says what it shows" "$(count 'name=map shows 2 places · 1 row without one') $(count "name^=1 row can't be read as a place")" "1 1"
query "select * from (values (1, 'Null Island', geography::Point(0, 0, 4326)), (2, 'a triangle', geography::STGeomFromText('POLYGON((-10 -10, 10 -10, 0 -2, -10 -10))', 4326)), (3, 'a line and a point', geography::STGeomFromText('GEOMETRYCOLLECTION(LINESTRING(-20 5, 20 5), POINT(0 10))', 4326)), (4, 'lines', geography::STGeomFromText('MULTILINESTRING((1 1, 2 2), (3 3, 4 4, 5 3))', 4326)), (5, 'empty', geography::STGeomFromText('POINT EMPTY', 4326))) t(n, name, place)"
click "name=map toggle"
check "SQL Server's geography draws" "$(mapped 'm["spec"], m["places"], m["empty"], m["unreadable"]')" "(['place'], 4, 1, 0)"
read -r x y w h < <(left "name=result map")
# (0, 0) is in the middle from side to side, and 5 degrees south of the middle from top to bottom:
# the places run from 10 degrees north to 10 degrees south
A pointer --args "{\"action\":\"click\",\"x\":$((x + w / 2)),\"y\":$((y + h / 2)),\"screen\":true}" >/dev/null; sleep 0.6
check "A click selects the place there" "$(count 'name=map selected Row 1 · n: 1 · name: Null Island')" "1"
A pointer --args "{\"action\":\"drag\",\"x\":$((x + w / 2)),\"y\":$((y + h / 2)),\"x2\":$((x + w / 2 + 60)),\"y2\":$((y + h / 2 + 20)),\"screen\":true}" >/dev/null; sleep 0.6
A pointer --args "{\"action\":\"click\",\"x\":$((x + w / 2)),\"y\":$((y + h / 2)),\"screen\":true}" >/dev/null; sleep 0.6
check "A drag moves the map, so nothing is there now" "$(count 'name^=map selected')" "0"
A pointer --args "{\"action\":\"click\",\"x\":$((x + w / 2 + 60)),\"y\":$((y + h / 2 + 20)),\"screen\":true}" >/dev/null; sleep 0.6
check "... and the place moved with it" "$(count 'name^=map selected Row 1 ')" "1"
click "name=map close"
check "Closing goes back to the grid" "$(mapped m)" "None"
query "select * from (values (1, geometry::STGeomFromText('POLYGON((0 0, 400 0, 400 300, 0 300, 0 0), (50 50, 90 50, 90 90, 50 50))', 0)), (2, geometry::STGeomFromText('MULTIPOLYGON(((500 0, 600 0, 600 50, 500 0)), ((700 0, 800 0, 800 50, 700 0)))', 0)), (3, geometry::STGeomFromText('CIRCULARSTRING(0 0, 1 1, 2 0)', 0))) t(n, g)"
click "name=map toggle"
check "A plan draws without the world, and a curve is reported" "$(mapped 'm["places"], m["earth"], m["unreadable"]') $(count "name^=1 row can't be read as a place. These coordinates")" "(2, False, 1) 1"
query "select top 10050 concat('POINT(', row_number() over (order by (select 1)) % 180, ' ', row_number() over (order by (select 1)) % 80, ')') p from sys.all_columns a cross join sys.all_columns b"
click "name=map toggle"
check "WKT text draws, up to 10,000 rows" "$(mapped 'm["spec"], m["places"], m["left_out"]') $(count 'name^=50 rows left out: a map shows up to 10,000 rows')" "(['p'], 10000, 50) 1"
query "select 1 a, 'Point of sale' b"
check "A result without places has no Map button" "$(count 'name=map toggle')" "0"

# ---- a lineage report: opens as a graph, and selecting an item leaves what uses it
A lineage_sample --args '{"rows": [
  ["Daily","DataPipeline","Load","Notebook","","pipeline.json","by id"],
  ["Load","Notebook","bronze","Lakehouse","","notebook.py","by id"],
  ["Copy","Notebook","bronze","Lakehouse","Test","notebook.py","by id"],
  ["Sales","SemanticModel","bronze","Lakehouse","","model.tmdl","by id"],
  ["Sales report","Report","Sales","SemanticModel","","definition.pbir","by path"],
  ["Idle","Notebook","","","","","uses no item Cobalt knows"]]}' >/dev/null; sleep 1
check "Lineage opens as a graph" "$(graph 'g["from"], g["to"], g["nodes"], g["edges"], g["focus"]')" "('From', 'To', 8, 5, None)"
click "name=graph node bronze (Lakehouse)"
check "Selecting an item leaves what uses it" "$(graph 'g["focus"], g["nodes"], g["edges"]') $(count 'name^=graph node ')" "('bronze', 5, 4) 5"
check "... and says how many do" "$(count 'name=graph selected bronze (Lakehouse): used by 4 items, 2 directly')" "1"
click "name=graph node Sales (SemanticModel)"
check "Another item there can be selected next" "$(graph 'g["focus"], g["nodes"]') $(count 'name=graph selected Sales (SemanticModel): used by 1 item, 1 directly')" "('Sales', 2) 1"
click "name=graph show all"
check "Show all brings the rest back" "$(graph 'g["focus"], g["nodes"]') $(count 'name=graph show all')" "(None, 8) 0"
click "name=graph node bronze (Lakehouse · Test)"
check "The same name in another workspace is its own item" "$(graph 'g["nodes"]') $(count 'name=graph node Copy (Notebook)')" "2 1"
click "name=graph node bronze (Lakehouse · Test)"
check "A second click shows all" "$(graph 'g["nodes"]')" "8"
click "name=graph node Idle (Notebook)"
check "An item nothing refers to says so" "$(count 'name=graph selected Idle (Notebook): no references to it found')" "1"
click "name=graph close"
check "Closing shows the table" "$(graph g)" "None"
click "name=graph toggle"
check "Graph opens it again, unfiltered" "$(graph 'g["focus"], g["nodes"]')" "(None, 8)"

echo "$fails failed"
exit $((fails > 0))
