#!/usr/bin/env bash
# Kusto checks: make a connection to a stand-in for a cluster (tests/kusto_stand_in.py), browse it,
# and write and run KQL. Nothing here leaves this computer or signs in.
# Start a test copy first: bash scripts/uia/fresh.sh
# Usage: bash scripts/gpui-kusto.sh
set -u
. "$(dirname "$0")/lib.sh"
export UI_PICK=last
port=18083
# not through `python` on the path alone: the Windows launcher would leave the real one running
real=$(python -c 'import sys; print(sys._base_executable)')
"$real" tests/kusto_stand_in.py $port & stand_in=$!
trap 'kill $stand_in 2>/dev/null' EXIT

# what the stand-in was asked: a Python expression over `d`
asked() { "$real" -c "import json,sys,urllib.request; d=json.load(urllib.request.urlopen('http://127.0.0.1:$port/')); print($1)" | tr -d '\r'; }
dlg="print(d['dialog'])"
sets="print([(s['rows'], [c['type'] for c in s['columns']]) for s in r.get('result_sets', [])])"

# ---- the connection
cmd connection.new
click "name=Engine"; click "role=menuitem;name~=Kusto"
check "The form asks for a cluster, and for no port" "$(count 'name=Cluster;role=edit') $(count 'name=Port;role=edit')" "1 0"
click "name=Authentication"
check "Only ways to sign in to Entra are offered" "$(count 'role=menuitem;name~=Entra') $(count 'role=menuitem;name=SQL Login') $(count 'role=menuitem;name=Windows Authentication')" "3 0 0"
key '{"key":"Escape"}'
fill Cluster "http://kusto.example.com"; fill Name kusto-check
click "name=Save & Connect"
check "An address without https is refused" "$(tab "$dlg") $(seen 'name~=https')" "connection 1"
click "name=Cluster;role=edit"; key '{"key":"A","ctrl":true}'; typ "http://127.0.0.1:$port"
click "name=Test connection"
check "A cluster on this computer needs no sign-in" "$(seen "name~=1.0.1")" 1
click "name=Save & Connect"; until_is "print(t.get('catalog_objects'))" 5
check "The tab connects to the first database" "$(tab "$dlg") $(tab "print((t['connection'] or {})['database'] if isinstance(t['connection'], dict) else t['connection'], t.get('catalog_objects'))")" "none Sales data 5"
[ "$(tab "print(t.get('catalog_objects'))")" = 5 ] || { echo "FAIL  Not connected: the rest needs it"; exit 1; }
check "The status bar says KQL" "$(count 'name=language: KQL')" 1

# ---- run
text $'orders\n| take 3\n\npeople'
key '{"key":"Home","ctrl":true}'; key '{"key":"ArrowDown"}'
check "The caret's block is the statement" "$(tab "print(repr(t['statement']))")" "'orders\n| take 3'"
key '{"key":"Enter","ctrl":true}'; finish
check "Ctrl+Enter runs it, and numbers, times, and dynamic values keep their types" "$(tab "$sets")" "[(3, ['bigint', 'datetime2(7)', 'decimal', 'json'])]"
key '{"key":"F5"}'; finish
check "F5 runs every block" "$(tab "print([s['rows'] for s in r['result_sets']])")" "[3, 2]"
text $'orders | take 1\n\nmissing\n| take 1\n\npeople'
key '{"key":"F5"}'; finish
check "An error says what is wrong, and stops the script" "$(tab "print(r['state'], [s['rows'] for s in r['result_sets']], any('isn\'t a table' in m['text'] for m in r['messages'] if m['error']))")" "failed [1] True"
text "orders | take 2 | extend forever = 1"
key '{"key":"F5"}'; sleep 1.5
check "Rows show before the query ends" "$(tab "print(r['state'], [s['rows'] for s in r['result_sets']])")" "running [2]"
A cancel >/dev/null; finish
check "Cancel stops it on the cluster too" "$(tab "print(r['state'])") $(asked "len(d['stopped'])")" "cancelled 1"

# Parse and Est. plan promise not to run the script, so they send nothing
text ".drop table orders"; n=$(asked "len(d['seen'])")
key '{"key":"L","ctrl":true}'; key '{"key":"P","shift":true,"alt":true}'; sleep 1
A command --args '{"id":"query.parse"}' >/dev/null; cmd query.estimated_plan
check "Est. plan and Parse send nothing" "$(asked "len(d['seen']) - $n")" 0

# ---- charts: what `render` asks for, and `// cobalt` lines
chart() { of views '' '"{kind} {x} {y} {series}".format_map(dict.fromkeys(("kind", "x", "y", "series")) | (d["sets"][0]["chart"] or {}))'; }
text "sales | render timechart"
key '{"key":"F5"}'; finish
check "render draws its chart, with a line for each region" "$(chart)" "line day ['n'] region"
settings '"editor.kql_render":false'
key '{"key":"F5"}'; finish
check "Switched off in Settings, render shows rows only" "$(chart)" "None None None None"
settings '"editor.kql_render":true'
# (Git Bash would make a `/` of a `//` that starts an argument)
text $'\n// cobalt chart bar x=name y=age\npeople\n| render piechart'
key '{"key":"F5"}'; finish
check "A // cobalt line wins over render" "$(chart)" "bar name ['age'] None"
click "name=chart kind line"
until_is "print(t['text'].splitlines()[1])" "// cobalt chart line x=name y=age"
check "A change to the chart goes back to the line" "$(tab "print(t['text'].splitlines()[1])")" "// cobalt chart line x=name y=age"

# ---- load a file
printf 'id,a note\n1,"say ""hi"""\n2,\n' > target/kusto-load$slot.csv
A import --args "{\"path\":\"$(native "$PWD")/target/kusto-load$slot.csv\",\"table\":\"my table\"}" >/dev/null
check "A file loads into a new table" "$(seen 'name~=Imported 2 rows into my table')" 1
check "... through a create command and one ingest" "$(asked "*[s['csl'].split('<|')[-1].replace(chr(10), '|') for s in d['seen'] if s['csl'].startswith(('.create', '.ingest'))]")" ".create table ['my table'] (id: long, ['a note']: string) |\"1\",\"say \"\"hi\"\"\"|\"2\",|"
A dismiss_dialog >/dev/null; rm -f target/kusto-load$slot.csv

# ---- write
text ""
key '{"key":"Home","ctrl":true}'
typ "ord"; sleep 1
check "Table names are offered" "$(offers orders)" yes
text "orders | "; key '{"key":"End","ctrl":true}'; key '{"key":"Backspace"}'; typ " "; sleep 1
check "Operators are offered after a pipe" "$(offers where summarize take)" yes
key '{"key":"Escape"}'; typ "where am"; sleep 1
check "The table's columns are offered" "$(offers amount)" yes
key '{"key":"Tab"}'
check "Tab accepts one" "$(tab "print(t['text'].strip())")" "orders | where amount"
key '{"key":"/","ctrl":true}'
check "Ctrl+/ comments with //" "$(tab "print(t['text'].strip())")" "// orders | where amount"

# ---- browse
click "name=Collapse all"; click "name~=server: kusto-check"
check "A server lists its databases" "$(seen 'name~=database: Sales data') $(count 'name~=database: Spare')" "1 1"
click "name~=database: Sales data"
check "A database has Kusto's folders" "$(seen 'name~=folder: Tables') $(count 'name~=folder: Materialized views') $(count 'name~=folder: External tables') $(count 'name~=folder: Functions') $(count 'name~=folder: Stored')" "1 1 1 1 0"
click "name~=folder: Tables"; click "name~=able: orders"; [ "$(seen "name~=folder: Columns")" = 1 ] && click "name~=folder: Columns"
check "A table lists its columns" "$(seen 'name~=column: placed at')" 1

# ---- the switch and the guard
cmd connection.new
settings '"features.kusto":false'
click "name=Engine"
check "Switched off in Settings, the engine isn't offered" "$(count 'role=menuitem;name~=Kusto') $(count 'role=menuitem;name=PostgreSQL')" "0 1"
key '{"key":"Escape"}'; A dismiss_dialog >/dev/null
settings '"features.kusto":true'
[ "$(tab "$dlg")" = none ] || click "name=Cancel;role=button"

A remove_profile --args '{"profile":"kusto-check"}' >/dev/null
finished
