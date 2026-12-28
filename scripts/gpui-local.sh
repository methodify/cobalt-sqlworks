#!/usr/bin/env bash
# Local tab toolbar checks for the GPUI Cobalt: a diff's class filter, a file tab's import into a
# connection, the hover, and how the toolbar gives way in a narrow group.
# Start a test copy first: bash scripts/uia/fresh.sh
# Needs the Docker SQL Server and a `local` profile; pass the password in COBALT_PASSWORD.
# Prints one line per check and exits non-zero if any fails.
set -u
. "$(dirname "$0")/lib.sh"
need_password

names() { ui names "$1" | paste -sd'|'; }
width() { el "$1" 'e["rect"][2]'; }
rows() { tab 't["run"]["result_sets"][0]["visible_rows"]'; }

dir=target/gpui-local; mkdir -p "$dir"
printf 'id,name,qty\n1,ann,5\n2,bob,6\n3,cy,7\n4,di,8\n' > "$dir/before.csv"
printf 'id,name,qty\n1,ann,5\n2,bob,9\n4,di,1\n5,ed,2\n6,flo,3\n7,gus,4\n' > "$dir/after.csv"
printf '{"id":1}\n' > "$dir/lines.jsonl"
reg() { A local_tables --args "$(python -c 'import json,os,sys; print(json.dumps({"action": "register_file", "path": os.path.abspath(sys.argv[1])}))' "$dir/$1")" >/dev/null; sleep 0.6; finish; }

# ---- a file tab, with nothing connected
reg before.csv; reg after.csv
check "A file tab shows its file and the import" "$(names 'name=after.csv')$(names 'name^=Import into a connection;role=button')" "after.csvImport into a connection…"
reg lines.jsonl
check "Import is off for a file it can't read" "$(el 'name^=Import into a connection;role=button' 'e["enabled"]')" "False"

# ---- a diff
A diff --args '{"a":"before","b":"after","keys":["id"]}' >/dev/null; sleep 0.6; finish
check "A diff says what it compares and the key" "$(names 'name^=before was')" "before was · after now · key id"
check "A chip for each class" "$(names 'name^=diff filter;role=button')" "diff filter all|diff filter added|diff filter removed|diff filter changed|diff filter same"
check "The counts" "$(tab '[tuple(c) for c in t["local"]["diff"]["counts"] if c[1]]')" "[('added', 3), ('removed', 1), ('changed', 2), ('same', 1)]"
all=$(rows)
click 'name=diff filter added;role=button'
check "Added shows the added rows" "$(rows) $(tab 't["local"]["diff"]["class"]')" "3 added"
click 'name=diff filter changed;role=button'
check "Changed replaces it" "$(rows)" "2"
click 'name=diff filter all;role=button'
check "All shows every row" "$(rows)" "$all"
click 'name=diff filter removed;role=button'
A run --args '{"mode":"all"}' >/dev/null; sleep 0.8; finish
check "A new run shows every row, and the chips agree" "$(rows) $(tab 't["local"]["diff"]["class"]')" "$all None"

# ---- a narrow group
cmd view.toggle_sidebar # room for the words, in any font
wide=$(width 'name^=before was')
cmd view.toggle_sidebar
cmd view.split_right; cmd view.split_right; sleep 1
check "A narrow toolbar keeps the diff's name on an icon" "$(narrow=$(width 'name^=before was'); [ "$narrow" -lt "$wide" ] && echo yes || echo "$narrow of $wide pixels") $(names 'name^=before was')" "yes before was · after now · key id"
check "... and turns the chips into one menu" "$(names 'name^=diff filter;role=button')" "diff filter: All"
click 'name^=diff filter:;role=button'
click 'name=3 added'
check "The menu filters too" "$(rows) $(names 'name^=diff filter;role=button')" "3 diff filter: 3 added"

# ---- import, with nothing connected and then with a connected tab
file_tab() { A tab --args "{\"action\":\"activate\",\"tab\":$(tab '[x["index"] for x in d["tabs"] if x["title"].startswith("after.csv")][0]')}" >/dev/null; sleep 0.8; }
import_state() { of import_state '' '" ".join([str(d["open"]), d.get("path", "").replace(chr(92), "/").split("/")[-1], str(d.get("destination"))])'; }
file_tab
cmd file.import_local_file
check "Import with nothing connected asks for a connection" "$(tab 'd["dialog"]')" "change_connection"
key '{"key":"Enter"}'
if [ "$(tab 'd["dialog"]')" = password ]; then password; fi
for i in $(seq 40); do [ "$(tab 'd["dialog"]')" = import ] && break; sleep 0.3; done
check "... then opens the import on that file" "$(import_state)" "True after.csv table"
key '{"key":"Escape"}'
file_tab
cmd file.import_local_file
check "With a connected tab the import opens at once" "$(import_state)" "True after.csv table"
key '{"key":"Escape"}'

finished
