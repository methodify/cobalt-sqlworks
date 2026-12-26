#!/usr/bin/env bash
# Bacpac checks: open a made-up file, query it, see what its menus offer, read a table from a local
# query, check the file, see a write refused, collect diagnostics, and turn the feature off.
# Start a test copy first: bash scripts/uia/fresh.sh
# Usage: bash scripts/gpui-bacpac.sh
set -u
cd "$(dirname "$0")/.."
pipe="${COBALT_PIPE:-cobalt.test}"
pid=$(tr -d '\r\n' < "target/uia${COBALT_SLOT:+-$COBALT_SLOT}.pid")
dir="target/bacpac-check${COBALT_SLOT:+-$COBALT_SLOT}"; work="$(cygpath -m "$PWD" 2>/dev/null || pwd)/$dir"; mkdir -p "$dir"
fails=0

A() { timeout 20 egui-agent-cli --pipe "$pipe" invoke "$@" --quiet; }
uia() { target/debug/cobalt-uia.exe --pid "$pid" "$@"; }
count() { uia find "$1" | python -c 'import json,sys; print(json.load(sys.stdin).get("count", 0))' | tr -d '\r'; }
tab() { A state | python -c 'import json,sys; d=json.load(sys.stdin)["invoked"]["result"]; t=d["tabs"][d["active_tab"]]; print(eval(sys.argv[1]))' "$1" | tr -d '\r'; }
centre() { uia find "$1" | python -c 'import json,sys
r = json.load(sys.stdin)["elements"][-1]["rect"]
print(r[0] + r[2] // 2, r[1] + r[3] // 2)' 2>/dev/null | tr -d '\r'; }
click() { # selector, action
  local cx cy
  for _ in $(seq 20); do read -r cx cy < <(centre "$1"); [ -n "${cy:-}" ] && break; sleep 0.25; done
  [ -z "${cy:-}" ] && { echo "  (nothing matches $1)"; return; }
  A pointer --args "{\"action\":\"${2:-click}\",\"x\":$cx,\"y\":$cy,\"screen\":true}" >/dev/null; sleep 0.5
}
escape() { A press --args '{"key":"Escape"}' >/dev/null; sleep 0.4; }
check() { if [ "$2" = "$3" ]; then echo "ok    $1"; else echo "FAIL  $1 (got '$2', want '$3')"; fails=$((fails + 1)); fi; }
finish() { for _ in $(seq 60); do sleep 0.25; case "$(tab '(t["run"] or {}).get("state", "none")')" in running|cancelling|none) ;; *) break ;; esac; done; }
run() { A set_query --args "$(python -c 'import json,sys; print(json.dumps({"text": sys.argv[1]}))' "$1")" >/dev/null; sleep 0.2; A run --args "{\"mode\":\"${2:-all}\"}" >/dev/null; finish; }
rows() { A results --args '{"set":0}' | python -c 'import json,sys; d=json.load(sys.stdin)["invoked"]["result"]; print(eval(sys.argv[1]))' "$1" | tr -d '\r'; }
said() { A messages | python -c 'import json,sys; print(sum(sys.argv[1] in m["text"] for m in json.load(sys.stdin)["invoked"]["result"]))' "$1" | tr -d '\r'; }

make=target/debug/examples/make.exe
[ -f "$make" ] || cargo +1.100.0 build -q --offline -p cobalt-bacpac --example make
"$make" "$work/Made up.bacpac" 100000
report() { uia find 'name~=Cobalt diagnostics;role=document' | grep -c "$1"; }
A command --args '{"id":"help.diagnostics"}' >/dev/null; sleep 0.5
check "Diagnostics are off" "$(count 'name=Not collecting') $(count 'name=Collecting diagnostics')" "1 0"
click "role=button;name=Start"
A dismiss_dialog >/dev/null; sleep 0.4
check "The status bar says that they are on" "$(count 'role=button;name=Collecting diagnostics')" "1"
A open_path --args "{\"path\":\"$work/Made up.bacpac\"}" >/dev/null
for _ in $(seq 40); do sleep 0.25; [ "$(tab 'isinstance(t["connection"], dict) and "engine" in t["connection"]')" = True ] && break; done
check "Opening the file makes a connection" "$(count 'name=server: Made up.bacpac') $(count 'name=database Made up')" "1 1"

run "SELECT TOP (3) o.orderid, c.CustomerName, o.amount FROM sales.Orders o WITH (NOLOCK) JOIN [Sales].[Customers] c ON c.customerid = o.customerid ORDER BY o.Amount DESC"
check "T-SQL runs on it" "$(rows '[d["total_rows"], d["rows"][0][0], d["columns"][2]["type"]]')" "[3, 99999, 'money']"
click "role=button;name=Collecting diagnostics"
check "The report has the steps" "$(report 'bacpac.model.*browse.*query: engine Bacpac, batches 1')" "1"
check "It has no names" "$(report 'Made up\|Sales\|Orders\|Customer\|bacpac-check')" "0"
click "role=button;name=Stop"
check "Stop stops" "$(count 'name^=Stopped: ') $(count 'role=button;name=Collecting diagnostics')" "1 0"
A dismiss_dialog >/dev/null; sleep 0.4
run "DELETE FROM Sales.Orders"
check "A write is refused" "$(tab 't["run"]["state"]') $(said 'read-only')" "failed 1"
run "SELECT count(*) FROM Sales.Orders" estimated_plan
check "Est. plan shows the plan as text" "$(tab '"text_plan" in t and "BacpacScan" in json.dumps(t["text_plan"])')" "True"

click "name=server: Made up.bacpac" rclick
check "The server's menu offers Check file" "$(count 'role=menuitem;name=Check file')" "1"
click "role=menuitem;name=Check file"; finish
check "Check file reads every row" "$(rows '[d["total_rows"], d["rows"][0][:3]]')" "[4, ['Sales', 'Orders', 100000]]"
check "Its report has no names" "$(said 'Rows: 101,000') $(A messages | grep -c 'Sales\|Made')" "1 0"

click "name=server: Made up.bacpac"; click "name=database: Made up"
click "name=database: Made up" rclick
check "The database's menu has no import" "$(count 'role=menuitem;name=New Query') $(count 'role=menuitem;name^=Import data')" "1 0"
escape
click "name=folder: Tables"; sleep 0.5
click "name~=Sales.Orders;role=button" rclick
check "A table's menu has no Edit Data" "$(count 'role=menuitem;name^=Select Top') $(count 'role=menuitem;name=Edit Data')" "1 0"
click "role=menuitem;name=Query locally"; finish
check "Query locally reads the table" "$(rows 'd["total_rows"]') $(tab 't["title"]')" "1000 Orders · local"
click "name~=Sales.Customers;role=button" rclick
click "role=menuitem;name^=Select Top"; finish
check "Select Top leaves out a computed column" "$(rows '[c["name"] for c in d["columns"]]')" "['CustomerID', 'CustomerName', 'City']"
click "name=folder: Tables"; click "name=folder: Views"
click "name~=BigOrders;role=button" rclick
check "A view offers its script and no rows" "$(count 'role=menuitem;name=Script as') $(count 'role=menuitem;name^=Select Top')" "1 0"
escape

A command --args '{"id":"connection.new"}' >/dev/null; sleep 0.6
click "name=Engine"; click "role=menuitem;name^=Bacpac file"
check "The connection dialog has the engine" "$(count 'name=database file') $(count 'name=Create if missing')" "1 0"
A dismiss_dialog >/dev/null; sleep 0.4

tabs=$(A state | python -c 'import json,sys; print(len(json.load(sys.stdin)["invoked"]["result"]["tabs"]))')
A settings --args '{"set":{"features.bacpac":false}}' >/dev/null; sleep 0.4
A open_path --args "{\"path\":\"$work/Made up.bacpac\"}" >/dev/null; sleep 0.6
check "Turned off, the file doesn't open" "$(A state | python -c 'import json,sys; print(len(json.load(sys.stdin)["invoked"]["result"]["tabs"]))')" "$tabs"
A settings --args '{"set":{"features.bacpac":true}}' >/dev/null
echo "$fails failed"
exit $((fails > 0))
