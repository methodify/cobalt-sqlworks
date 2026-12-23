#!/usr/bin/env bash
# Local tab toolbar checks for the GPUI Cobalt: a diff's class filter, a file tab's import into a
# connection, the hover, and how the toolbar gives way in a narrow group.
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
cmd() { A command --args "{\"id\":\"$1\"}" >/dev/null; sleep 0.6; }
val() { A state | python -c 'import json,sys
d=json.load(sys.stdin)["invoked"]["result"]; t=d["tabs"][d["active_tab"]]
print(eval(sys.argv[1]))' "$1" | tr -d '\r'; }
uia() { target/debug/cobalt-uia.exe --pid "$pid" "$@"; }
names() { uia find "$1" | python -c 'import json,sys; print("|".join(e["name"] for e in json.load(sys.stdin).get("elements", [])))' | tr -d '\r'; }
click() {
  local x y
  read -r x y < <(uia find "$1" | python -c 'import json,sys
r = json.load(sys.stdin)["elements"][0]["rect"]
print(r[0] + r[2] // 2, r[1] + r[3] // 2)' 2>/dev/null | tr -d '\r')
  [ -n "${y:-}" ] && A pointer --args "{\"action\":\"click\",\"x\":$x,\"y\":$y,\"screen\":true}" >/dev/null; sleep 0.6
}
width() { uia find "$1" | python -c 'import json,sys; e=json.load(sys.stdin).get("elements", []); print(e[0]["rect"][2] if e else 0)' | tr -d '\r'; }
ran() { for i in $(seq 40); do case "$(val '(t["run"] or {}).get("state", "none")')" in running|cancelling|none) sleep 0.3 ;; *) break ;; esac; done; sleep 0.4; }
rows() { val 't["run"]["result_sets"][0]["visible_rows"]'; }
check() { # name, got, want
  if [ "$2" = "$3" ]; then echo "ok    $1"; else echo "FAIL  $1 (got '$2', want '$3')"; fails=$((fails + 1)); fi
}

dir=target/gpui-local; mkdir -p "$dir"
printf 'id,name,qty\n1,ann,5\n2,bob,6\n3,cy,7\n4,di,8\n' > "$dir/before.csv"
printf 'id,name,qty\n1,ann,5\n2,bob,9\n4,di,1\n5,ed,2\n6,flo,3\n7,gus,4\n' > "$dir/after.csv"
printf '{"id":1}\n' > "$dir/lines.jsonl"
reg() { A local_tables --args "$(python -c 'import json,os,sys; print(json.dumps({"action": "register_file", "path": os.path.abspath(sys.argv[1])}))' "$dir/$1")" >/dev/null; sleep 0.6; ran; }

# ---- a file tab, with nothing connected
reg before.csv; reg after.csv
check "A file tab shows its file and the import" "$(names 'name=after.csv')$(names 'name^=Import into a connection;role=button')" "after.csvImport into a connection…"
reg lines.jsonl
check "Import is off for a file it can't read" "$(uia find 'name^=Import into a connection;role=button' | python -c 'import json,sys; print(json.load(sys.stdin)["elements"][0]["enabled"])' | tr -d '\r')" "False"

# ---- a diff
A diff --args '{"a":"before","b":"after","keys":["id"]}' >/dev/null; sleep 0.6; ran
check "A diff says what it compares and the key" "$(names 'name^=before was')" "before was · after now · key id"
check "A chip for each class" "$(names 'name^=diff filter;role=button')" "diff filter all|diff filter added|diff filter removed|diff filter changed|diff filter same"
check "The counts" "$(val '[tuple(c) for c in t["local"]["diff"]["counts"] if c[1]]')" "[('added', 3), ('removed', 1), ('changed', 2), ('same', 1)]"
all=$(rows)
click 'name=diff filter added;role=button'
check "Added shows the added rows" "$(rows) $(val 't["local"]["diff"]["class"]')" "3 added"
click 'name=diff filter changed;role=button'
check "Changed replaces it" "$(rows)" "2"
click 'name=diff filter all;role=button'
check "All shows every row" "$(rows)" "$all"
click 'name=diff filter removed;role=button'
A run --args '{"mode":"all"}' >/dev/null; sleep 0.8; ran
check "A new run shows every row, and the chips agree" "$(rows) $(val 't["local"]["diff"]["class"]')" "$all None"

# ---- a narrow group
wide=$(width 'name^=before was')
cmd view.split_right; cmd view.split_right; sleep 1
check "A narrow toolbar keeps the diff's name on an icon" "$([ "$(width 'name^=before was')" -lt "$wide" ] && echo yes) $(names 'name^=before was')" "yes before was · after now · key id"
check "... and turns the chips into one menu" "$(names 'name^=diff filter;role=button')" "diff filter: All"
click 'name^=diff filter:;role=button'
click 'name=3 added'
check "The menu filters too" "$(rows) $(names 'name^=diff filter;role=button')" "3 diff filter: 3 added"

# ---- import, with nothing connected and then with a connected tab
file_tab() { A tab --args "{\"action\":\"activate\",\"tab\":$(val '[x["index"] for x in d["tabs"] if x["title"].startswith("after.csv")][0]')}" >/dev/null; sleep 0.8; }
import_state() { A import_state | python -c 'import json,os,sys; r=json.load(sys.stdin)["invoked"]["result"]; print(r["open"], os.path.basename(r.get("path", "")), r.get("destination"))' | tr -d '\r'; }
file_tab
cmd file.import_local_file
check "Import with nothing connected asks for a connection" "$(val 'd["dialog"]')" "change_connection"
A press --args '{"key":"Enter"}' >/dev/null; sleep 1
if [ "$(val 'd["dialog"]')" = password ]; then A password --args "$(python -c 'import json,sys; print(json.dumps({"password": sys.argv[1]}))' "$pw")" >/dev/null; fi
for i in $(seq 40); do [ "$(val 'd["dialog"]')" = import ] && break; sleep 0.3; done
check "... then opens the import on that file" "$(import_state)" "True after.csv table"
A press --args '{"key":"Escape"}' >/dev/null; sleep 0.5
file_tab
cmd file.import_local_file
check "With a connected tab the import opens at once" "$(import_state)" "True after.csv table"
A press --args '{"key":"Escape"}' >/dev/null

echo "$fails failed"
exit $((fails > 0))
