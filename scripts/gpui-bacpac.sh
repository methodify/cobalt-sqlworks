#!/usr/bin/env bash
# Bacpac checks: open a made-up file, query it, see what its menus offer, read a table from a local
# query, check the file, see a write refused, collect diagnostics, and turn the feature off.
# Start a test copy first: bash scripts/uia/fresh.sh
# Usage: bash scripts/gpui-bacpac.sh
set -u
. "$(dirname "$0")/lib.sh"
export UI_PICK=last
dir="target/bacpac-check$slot"; work="$(native "$PWD")/$dir"; mkdir -p "$dir"

escape() { key '{"key":"Escape"}'; }
rows() { of results '{"set":0}' "$1"; }
said() { of messages '' "sum($(quoted "$1") in m['text'] for m in d)"; }

make=target/debug/examples/make.exe
[ -f "$make" ] || cargo +1.100.0 build -q --offline -p cobalt-bacpac --example make
"$make" "$work/Made up.bacpac" 100000
report() { ui find 'name~=Cobalt diagnostics;role=document' | grep -c "$1"; }
cmd help.diagnostics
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
run "SELECT count(*) FROM Sales.Orders" '{"mode":"estimated_plan"}'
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

cmd connection.new
click "name=Engine"; click "role=menuitem;name^=Bacpac file"
check "The connection dialog has the engine" "$(count 'name=database file') $(count 'name=Create if missing')" "1 0"
A dismiss_dialog >/dev/null; sleep 0.4

tabs=$(tab 'len(d["tabs"])')
settings '"features.bacpac":false'
A open_path --args "{\"path\":\"$work/Made up.bacpac\"}" >/dev/null; sleep 0.6
check "Turned off, the file doesn't open" "$(tab 'len(d["tabs"])')" "$tabs"
settings '"features.bacpac":true'
finished
