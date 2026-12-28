#!/usr/bin/env bash
# Notebook cell checks for the GPUI Cobalt: completion and the editor's keys in code cells, the
# settings a cell's editor follows, and that nothing reaches the notebook tab's own hidden text.
# Start a test copy first: bash scripts/uia/fresh.sh
# Needs the Docker SQL Server; pass the password in COBALT_PASSWORD.
# Input goes through the agent channel, so a locked screen does not matter.
# Prints one line per check and exits non-zero if any fails.
set -u
cd "$(dirname "$0")/.."
pipe="${COBALT_PIPE:-cobalt.test}"
pw="${COBALT_PASSWORD:?set COBALT_PASSWORD}"
fails=0

A() { uipilot --pipe "$pipe" invoke "$@" --quiet; }
key() { A press --args "$1" >/dev/null; sleep 0.3; }
typ() { A type_text --args "$(python -c 'import json,sys; print(json.dumps({"text": sys.argv[1]}))' "$1")" >/dev/null; sleep 0.4; }
cmd() { A command --args "{\"id\":\"$1\"}" >/dev/null; sleep 0.5; }
setting() { A settings --args "{\"set\":{$1}}" >/dev/null; sleep 0.5; }
# a Python expression over `t` (the active tab), `c` (its selected cell) and `d` (the state)
val() { A state | python -c 'import json,sys
d=json.load(sys.stdin)["invoked"]["result"]; t=d["tabs"][d["active_tab"]]; cells=t["cells"] or []; c=cells[t["selected_cell"]] if cells else None
print(eval(sys.argv[1]))' "$1" | tr -d '\r'; }
src() { val 'c["source"].replace("\n", "|")'; }
sel() { val '"/".join(c["source"][min(s):max(s)] for s in c["cursors"])'; }
check() { # name, got, want
  if [ "$2" = "$3" ]; then echo "ok    $1"; else echo "FAIL  $1 (got '$2', want '$3')"; fails=$((fails + 1)); fi
}
# fill cell $1 with $2 and put the caret at the start of its editor
cell() {
  A notebook --args "$(python -c 'import json,sys; print(json.dumps({"action": "set_cell", "index": int(sys.argv[1]), "text": sys.argv[2]}))' "$1" "$2")" >/dev/null; sleep 0.4
  key '{"key":"Home","ctrl":true}'
}

# a connection with no default database: the notebook has to follow the tab's
A add_profile --args '{"name":"no default","server":"localhost","user":"sa"}' >/dev/null
A connect --args '{"profile":"no default","database":"cobalt_test"}' >/dev/null; sleep 0.5
login() { # answer the password prompt when it comes
  for i in $(seq 20); do [ "$(val 'd["dialog"]')" = password ] && break; [ "$(val 't["catalog_objects"] or 0')" != 0 ] && return; sleep 0.3; done
  A password --args "$(python -c 'import json,sys; print(json.dumps({"password": sys.argv[1]}))' "$pw")" >/dev/null 2>&1
}
login
for i in $(seq 40); do [ "$(val 't["catalog_objects"] or 0')" != 0 ] && break; sleep 0.5; done
cmd file.new_notebook
# a notebook connects when a cell first runs
typ "select 1"; key '{"key":"Enter","ctrl":true}'
login
for i in $(seq 40); do [ "$(val 't["catalog_objects"] or 0')" != 0 ] && break; sleep 0.5; done
check "The notebook has the connection's catalog" "$(val 't["kind"], (t["catalog_objects"] or 0) > 0')" "('notebook', True)"
check "The notebook is on the database of the tab before it" "$(val 't["connection"]["database"]')" cobalt_test
hidden=$(val 't["text"]')
[ "$(val 't["selected_cell"]')" = 0 ] && key '{"key":"Enter"}' # the prompt took the keyboard: back into the cell
key '{"key":"A","ctrl":true}'; key '{"key":"Delete"}'

# ---- completion
typ "sele"; sleep 0.8; key '{"key":"Tab"}'
check "Tab accepts a completion in a SQL cell" "$(src)" "SELECT"
typ " * from dbo.bi"; sleep 0.8; key '{"key":"Enter"}'
check "Enter accepts a table of the connection" "$(val 'c["source"].lower()')" "select * from dbo.big"
key '{"key":"A","ctrl":true}'; typ "sele"; sleep 0.8
key '{"key":"Escape"}'; typ "x"
check "Escape closes the list and stays in the cell" "$(src)" "selex"
key '{"key":"Escape"}'; key '{"key":"Escape"}'; typ "zz"
check "Escape again leaves the cell" "$(src)" "selex"
key '{"key":"Enter"}'
key '{"key":"A","ctrl":true}'; typ "upd"; sleep 0.8; key '{"key":"Tab"}'
s1=$(sel); key '{"key":"Tab"}'; s2=$(sel); key '{"key":"Tab","shift":true}'
check "Tab and Shift+Tab walk a snippet in a cell" "$s1 $s2 $(sel)" "table column table"
key '{"key":"Escape"}'; key '{"key":"Tab"}'
check "Escape leaves the snippet, not the cell" "$(val 'c["source"].splitlines()[0]')" "    UPDATE table"

# ---- keys in a SQL cell
base="select 1 as a|select 2 as b|select 3 as c"
lines=$(printf 'select 1 as a\nselect 2 as b\nselect 3 as c')
cell 0 "$lines"
key '{"key":"ArrowDown","alt":true}'
check "Alt+Down moves the line" "$(src)" "select 2 as b|select 1 as a|select 3 as c"
key '{"key":"ArrowUp","alt":true}'
check "Alt+Up moves it back" "$(src)" "$base"
key '{"key":"ArrowDown","alt":true,"shift":true}'
check "Shift+Alt+Down duplicates it" "$(src)" "select 1 as a|$base"
key '{"key":"K","ctrl":true,"shift":true}'
check "Ctrl+Shift+K deletes it" "$(src)" "$base"
key '{"key":"Home","ctrl":true}'
key '{"key":"/","ctrl":true}'
check "Ctrl+/ comments the line" "$(src)" "-- $base"
key '{"key":"/","ctrl":true}'
key '{"key":"Home","ctrl":true}'; key '{"key":"D","ctrl":true}'; key '{"key":"D","ctrl":true}'
check "Ctrl+D selects the word, then the next match" "$(sel)" "select/select"
typ "x"
check "Typing goes to both cursors" "$(src)" "x 1 as a|x 2 as b|select 3 as c"
key '{"key":"Escape"}'; [ "$(val 'len(c["cursors"])')" = 1 ] || key '{"key":"Escape"}' # the first may close a list
check "Escape goes back to one cursor" "$(val 'len(c["cursors"])')" "1"
key '{"key":"Home","ctrl":true}'; key '{"key":"ArrowDown","ctrl":true,"shift":true,"alt":true}'; key '{"key":"ArrowRight","ctrl":true,"shift":true,"alt":true}'
check "Ctrl+Shift+Alt+arrows select a box" "$(sel)" "x/x"
cell 0 "    select 1"
key '{"key":"End"}'; key '{"key":"Home"}'
check "Home goes to the first character" "$(val 'c["cursors"]')" "[[4, 4]]"
key '{"key":"Home"}'
check "Home again goes to the line start" "$(val 'c["cursors"]')" "[[0, 0]]"
cell 0 "$(printf 'aaaaaaaa\nbbbbbbbb')"
key '{"key":"End","ctrl":true}'; for _ in 1 2 3; do key '{"key":"ArrowLeft","shift":true}'; done; key '{"key":"ArrowUp"}'
check "Up from a selection goes above its start" "$(val 'c["cursors"]')" "[[5, 5]]"
cell 0 "$(printf '%%%%sql\nselect 1 as a')"
cmd editor.uppercase_keywords
check "Uppercase keywords changes the cell and keeps its magic line" "$(src)" "%%sql|SELECT 1 AS a"

# ---- settings
cell 0 "x"
setting '"editor.tab_size":2'
key '{"key":"Tab"}'
check "Tab size follows Settings in an open cell" "$(src)" "  x"
setting '"editor.auto_close_brackets":true'
key '{"key":"A","ctrl":true}'; key '{"key":"Delete"}'; typ "("
check "Closing brackets on" "$(src)" "()"
setting '"editor.auto_close_brackets":false'
key '{"key":"A","ctrl":true}'; key '{"key":"Delete"}'; typ "("
check "Closing brackets off" "$(src)" "("
# a new cell gets them too
key '{"key":"Escape"}'; key '{"key":"Escape"}'; key '{"key":"B"}'
key '{"key":"Tab"}'; typ "("
check "A new cell starts with the same settings" "$(val 't["selected_cell"]') $(src)" "1   ("
setting '"editor.tab_size":4,"editor.auto_close_brackets":true'

# ---- a Python cell; typing the magic line changes the language under the caret
cell 1 ""
typ "%%python"; key '{"key":"Enter"}'; typ "ab"
check "Typing %%python keeps the caret in the cell" "$(src)" "%%python|ab"
cell 1 "$(printf '%%%%pyspark\nsele = 1\nb = 2')"
key '{"key":"ArrowDown"}'; key '{"key":"/","ctrl":true}'
check "Ctrl+/ in a Python cell uses #" "$(src)" "%%pyspark|# sele = 1|b = 2"
key '{"key":"ArrowDown","alt":true}'
check "Alt+Down works in a Python cell" "$(src)" "%%pyspark|b = 2|# sele = 1"
cmd editor.uppercase_keywords
cmd query.format
check "The SQL commands leave a Python cell alone" "$(src)" "%%pyspark|b = 2|# sele = 1"
key '{"key":"End","ctrl":true}'; key '{"key":"Enter"}'; typ "sele"; sleep 0.6; key '{"key":"Tab"}'
check "No SQL suggestions in a Python cell" "$(val 'c["source"].splitlines()[-1].rstrip()')" "sele"

# ---- the tab's own text, which a notebook hides
key '{"key":"Escape"}'
for k in '{"key":"ArrowUp","alt":true}' '{"key":"/","ctrl":true}' '{"key":"K","ctrl":true,"shift":true}' '{"key":"V","ctrl":true}'; do key "$k"; done
cmd editor.find; typ "q"
check "No key or command reached the tab's hidden text" "$(val 't["text"]')" "$hidden"

echo "$fails failed"
exit $((fails > 0))
