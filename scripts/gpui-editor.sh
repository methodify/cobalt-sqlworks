#!/usr/bin/env bash
# Query editor checks for the GPUI Cobalt: the egui editor's keys (VS Code's) and running a
# selection, through the agent pipe's `press` and `type_text` verbs.
# Start a test copy first: bash scripts/uia/fresh.sh
# Needs the Docker SQL Server and a `local` profile first in the connection list; pass the
# password in COBALT_PASSWORD. Prints one line per check and exits non-zero if any fails.
set -u
cd "$(dirname "$0")/.."
pipe="${COBALT_PIPE:-cobalt.test}"
pw="${COBALT_PASSWORD:?set COBALT_PASSWORD}"
fails=0

A() { egui-agent-cli --pipe "$pipe" invoke "$@" --quiet; }
key() { A press --args "$1" >/dev/null; sleep 0.4; }
typ() { A type_text --args "$(python -c 'import json,sys; print(json.dumps({"text": sys.argv[1]}))' "$1")" >/dev/null; sleep 0.4; }
# a value from the active tab in `state` (a Python expression over `t`, the tab, and `d`, the state)
tab() { A state | python -c 'import json,sys; d=json.load(sys.stdin)["invoked"]["result"]; t=d["tabs"][d["active_tab"]]; print(eval(sys.argv[1]))' "$1"; }
text() { tab 't["text"]' | python -c 'import sys; print(sys.stdin.read().rstrip("\n").replace("\n", "|"))'; }
check() { # name, got, want
  if [ "$2" = "$3" ]; then echo "ok    $1"; else echo "FAIL  $1 (got '$2', want '$3')"; fails=$((fails + 1)); fi
}

pid=$(tr -d '\r\n' < "target/uia${COBALT_SLOT:+-$COBALT_SLOT}.pid")
uia() { target/debug/cobalt-uia.exe --pid "$pid" "$@"; }

key '{"key":"N","ctrl":true}'
typ "select 1 as a"; key '{"key":"Escape"}'; key '{"key":"Enter"}'
typ "select 2 as b"; key '{"key":"Escape"}'; key '{"key":"Enter"}'
typ "select 3 as c"; key '{"key":"Escape"}'
base="select 1 as a|select 2 as b|select 3 as c"
check "three lines typed" "$(text)" "$base"

key '{"key":"ArrowUp","alt":true}'
check "Alt+Up moves the line up" "$(text)" "select 1 as a|select 3 as c|select 2 as b"
key '{"key":"ArrowDown","alt":true}'
check "Alt+Down moves it back" "$(text)" "$base"
key '{"key":"/","ctrl":true}'
check "Ctrl+/ comments the caret's line" "$(text)" "select 1 as a|select 2 as b|-- select 3 as c"
key '{"key":"/","ctrl":true}'
check "Ctrl+/ again uncomments it" "$(text)" "$base"
key '{"key":"Z","ctrl":true}'
key '{"key":"Z","ctrl":true}'
check "Ctrl+Z undoes the toggles" "$(text)" "$base"
key '{"key":"ArrowDown","alt":true,"shift":true}'
check "Shift+Alt+Down duplicates the line" "$(text)" "$base|select 3 as c"
key '{"key":"K","ctrl":true,"shift":true}'
check "Ctrl+Shift+K deletes the line" "$(text)" "$base"

key '{"key":"Home","ctrl":true}'
key '{"key":"D","ctrl":true}'
check "Ctrl+D selects the word at the caret" "$(tab 't["cursors"]')" "[[0, 6]]"
key '{"key":"D","ctrl":true}'
check "Ctrl+D again adds the next match" "$(tab 'len(t["cursors"])')" "2"
key '{"key":"L","ctrl":true,"shift":true}'
check "Ctrl+Shift+L selects every match" "$(tab 'len(t["cursors"])')" "3"
check "The status bar counts the selections" "$(uia find 'name=3 selections (18 characters selected)' | python -c 'import json,sys; print(len(json.load(sys.stdin).get("elements", [])))')" "1"
check "Ctrl+Shift+L in the editor leaves the sidebar alone" "$(tab 'd["sidebar"]')" "Servers"
key '{"key":"Escape"}'
check "Escape keeps one cursor" "$(tab 'len(t["cursors"])')" "1"
groups=$(tab 'json.dumps(d["layout"])')
key '{"key":"ArrowDown","ctrl":true,"alt":true}'
check "Ctrl+Alt+Down in the editor adds a cursor" "$(tab 'len(t["cursors"])')" "2"
check "... and leaves the tab groups alone" "$(tab 'json.dumps(d["layout"])')" "$groups"
key '{"key":"Escape"}'

key '{"key":"Home","ctrl":true}'
key '{"key":"C","ctrl":true}'
key '{"key":"V","ctrl":true}'
check "Ctrl+C, Ctrl+V with no selection copies the line above" "$(text)" "select 1 as a|$base"
key '{"key":"Z","ctrl":true}'
check "Ctrl+Z takes the pasted line back" "$(text)" "$base"
key '{"key":"End","ctrl":true}'
key '{"key":"Home"}'
check "Home goes to the line's first character" "$(tab 't["cursor"]')" "28"

key '{"key":"G","ctrl":true}'
typ "2"
key '{"key":"Enter"}'
check "Ctrl+G, a number and Enter go to that line" "$(tab 't["cursor"]')" "14"
key '{"key":"End","ctrl":true}'
A command --args '{"id":"editor.uppercase_keywords"}' >/dev/null; sleep 0.5
check "Uppercase keywords keeps the caret's line" "$(text) $(tab 't["cursor"]')" "SELECT 1 AS a|SELECT 2 AS b|SELECT 3 AS c 28"
key '{"key":"Z","ctrl":true}'

# run the last line only
key '{"key":"End","ctrl":true}'
key '{"key":"Home","shift":true}'
key '{"key":"F5"}'
d=$(tab 'd["dialog"]')
[ "$d" = "change_connection" ] && key '{"key":"Enter"}' && d=$(tab 'd["dialog"]')
if [ "$d" = "password" ]; then typ "$pw"; key '{"key":"Enter"}'; fi
for i in $(seq 40); do
  s=$(tab '(t["run"] or {}).get("state", "none")')
  case "$s" in running|cancelling|none) sleep 0.5 ;; *) break ;; esac
done
check "F5 with a selection runs only the selection" "$(tab '[c["name"] for r in t["run"]["result_sets"] for c in r["columns"]]')" "['c']"
key '{"key":"Home"}'
key '{"key":"ArrowUp"}'
key '{"key":"Enter","ctrl":true}'
for i in $(seq 40); do
  s=$(tab '(t["run"] or {}).get("state", "none")')
  case "$s" in running|cancelling) sleep 0.5 ;; *) break ;; esac
done
check "Ctrl+Enter runs the statement at the caret" "$(tab '[c["name"] for r in t["run"]["result_sets"] for c in r["columns"]]')" "['b']"
# Alt+F1 runs sp_help on the selection (a query shortcut)
A set_query --args '{"text":"sys.objects"}' >/dev/null; sleep 0.5
key '{"key":"A","ctrl":true}'
key '{"key":"F1","alt":true}'
for i in $(seq 40); do
  s=$(tab '(t["run"] or {}).get("state", "none")')
  case "$s" in running|cancelling) sleep 0.5 ;; *) break ;; esac
done
check "Alt+F1 runs sp_help on the selection or word" "$(tab 'len(t["run"]["result_sets"]) > 1')" "True"

# the history icon clears the earlier runs; the run in view stays
# a click through the agent channel, not the desktop's mouse, so a locked screen does not matter
uia_click() {
  local cx cy
  read -r cx cy < <(uia find "$1" | python -c 'import json,sys
r = json.load(sys.stdin)["elements"][0]["rect"]
print(r[0] + r[2] // 2, r[1] + r[3] // 2)' 2>/dev/null | tr -d '\r')
  [ -n "${cy:-}" ] && A pointer --args "{\"action\":\"click\",\"x\":$cx,\"y\":$cy,\"screen\":true}" && sleep 0.3
}
past() { uia find "name^=run past;role=button" | python -c 'import json,sys; print(len([e for e in json.load(sys.stdin).get("elements", []) if not e["name"].endswith((" star", " forget"))]))'; }
before=$(past)
uia_click "name=clear run history" >/dev/null; sleep 0.7
check "Clear removes the earlier runs ($before before) and keeps the one in view" "$(past) $(tab 't["run"] is not None')" "0 True"

# Tab takes the highlighted completion; with no list open it indents, as before
key '{"key":"N","ctrl":true}'
typ "sele"; sleep 1
key '{"key":"Tab"}'
check "Tab accepts the highlighted completion" "$(text)" "SELECT"
key '{"key":"A","ctrl":true}'; key '{"key":"Delete"}'
typ "x"; key '{"key":"Escape"}'; key '{"key":"Enter"}'; typ "y"; key '{"key":"Escape"}'
key '{"key":"Home"}'; key '{"key":"Tab"}'
check "Tab with no list open indents" "$(text)" "x|    y"
key '{"key":"A","ctrl":true}'; key '{"key":"Tab"}'
check "Tab on a selection indents its lines" "$(text)" "    x|        y"

# a snippet's stops: Tab and Shift+Tab walk them, an open list takes Tab first
sel() { tab '"|".join(t["text"][min(c):max(c)] for c in t["cursors"])'; }
snip() { key '{"key":"N","ctrl":true}'; typ "$1"; sleep 1; key '{"key":"Tab"}'; }
snip upd
s1=$(sel); typ "1"; key '{"key":"Tab"}'
s2=$(sel); key '{"key":"Tab"}'
s3=$(sel); key '{"key":"Tab","shift":true}'; key '{"key":"Tab","shift":true}'
check "Tab and Shift+Tab walk a snippet's stops" "$s1 $s2 $s3 $(sel)" "table column value 1"
key '{"key":"Tab"}'; typ "sys"; sleep 1; key '{"key":"Tab"}'
s1=$(tab 't["text"].splitlines()[1].startswith("SET ") and t["text"].splitlines()[1] != "SET sys = value"'); key '{"key":"Tab"}'
check "An open list takes Tab before the snippet does" "$s1 $(sel)" "True value"
key '{"key":"Tab"}'; key '{"key":"Tab"}'; typ ";"
check "The last stop is after the snippet" "$(tab 't["text"].splitlines()[-1]')" "WHERE condition;;"
key '{"key":"Home"}'; key '{"key":"Tab"}'
check "Tab indents again after the last stop" "$(tab 't["text"].splitlines()[-1]')" "    WHERE condition;;"
snip upd
key '{"key":"Escape"}'; key '{"key":"Tab"}'
check "Escape leaves the snippet, and Tab indents" "$(tab 't["text"].splitlines()[0]')" "    UPDATE table"
snip upd
key '{"key":"End","ctrl":true}'; key '{"key":"Home"}'; key '{"key":"Tab"}'
check "Moving out of the snippet's stops leaves it" "$(tab 't["text"].splitlines()[-1]')" "    WHERE condition;"

# a wrong list can be saved as a test case, after the list itself has closed
reports=target/uia-home${COBALT_SLOT:+-$COBALT_SLOT}/data/completion-reports
rm -rf "$reports"
key '{"key":"N","ctrl":true}'
typ "sele"; sleep 1; key '{"key":"Escape"}'
A command --args '{"id":"editor.save_completion_report"}' >/dev/null; sleep 0.7
check "The last suggestions are saved as a test case" "$(python -c 'import glob,json,sys; d=[json.load(open(f,encoding="utf-8")) for f in glob.glob(sys.argv[1]+"/*.json")]; print(len(d), d[0]["text"], d[0]["cursor"], any(i["label"]=="SELECT" for i in d[0]["items"]))' "$reports")" "1 sele 4 True"

# the statement at the caret is highlighted, and each batch's time shows in the gutter until an edit
key '{"key":"N","ctrl":true}'
A set_query --args '{"text":"select 1 as a\nselect 2\n  as b\nGO\nselect 4 as c\nGO\nselect 1/0 as d\n"}' >/dev/null; sleep 0.5
key '{"key":"Home","ctrl":true}'
check "The statement at the caret is highlighted" "$(tab 't["statement"]')" "select 1 as a"
key '{"key":"ArrowDown"}'; key '{"key":"ArrowDown"}'
check "The highlight follows the caret" "$(tab 't["statement"].replace("\n", "|")')" "select 2|  as b"
key '{"key":"F5"}'
for i in $(seq 40); do
  s=$(tab '(t["run"] or {}).get("state", "none")')
  case "$s" in running|cancelling|none) sleep 0.5 ;; *) break ;; esac
done
times() { uia find "name^=batch times" | python -c 'import json,re,sys; print("; ".join(re.sub(r"[0-9.]+ m?s", "N", e["name"]) for e in json.load(sys.stdin).get("elements", [])))'; }
check "Each batch's time is in the gutter" "$(times)" "batch times: line 1 N, line 5 N, line 7 N failed"
key '{"key":"End"}'; typ " "
check "An edit takes the times away" "$(times)" ""

# ---- a foreign key's values come with the names of the rows they refer to
# label:detail of the first suggestions offered, through the saved test case
list() {
  rm -f "$reports"/*.json
  A command --args '{"id":"editor.save_completion_report"}' >/dev/null; sleep 0.7
  python -c 'import glob,json,sys; d=json.load(open(glob.glob(sys.argv[1]+"/*.json")[0],encoding="utf-8")); print(", ".join(i["label"] + " " + (i["detail"] or "") for i in d["items"][:5]))' "$reports" | tr -d '\r'
}
key '{"key":"N","ctrl":true}'
A connect --args '{"profile":"local","database":"cobalt_test"}' >/dev/null
for i in $(seq 40); do
  [ "$(tab 'd["dialog"]')" = password ] && typ "$pw" && key '{"key":"Enter"}'
  [ "$(tab 't["catalog_objects"] or 0')" != 0 ] && break; sleep 0.5
done
typ "select * from shop.orders where customer_id ="; key '{"key":"Escape"}'; typ " "; sleep 1.5
# on a busy computer the foreign keys load after the tables, and a new list can take a moment:
# ask again until the list starts as it should
offers() {
  for _ in $(seq 10); do
    offered=$(list); case "$offered" in "$1"*) break ;; esac
    key '{"key":"Escape"}'; key '{"key":"Backspace"}'; typ " "; sleep 1.5
  done
}
offers "1 Ann"
check "customer_id = offers ids with names" "$offered" "1 Ann, 2 Bob, 3 Cy, 4 Dee, 5 Eve"
key '{"key":"ArrowDown"}'; key '{"key":"Tab"}'
check "A pick inserts the id" "$(text)" "select * from shop.orders where customer_id = 2"
key '{"key":"Backspace"}'; typ "dee"; sleep 0.8; key '{"key":"Tab"}'
check "Typing a name finds its id" "$(text)" "select * from shop.orders where customer_id = 4"
A settings --args '{"set":{"editor.completion_fk_names":false}}' >/dev/null; sleep 0.6
key '{"key":"Backspace"}'; key '{"key":"Backspace"}'; typ " "; sleep 1.5
offers "1 customer_id value"
check "The switch leaves the ids alone" "$(echo "$offered" | cut -d, -f1)" "1 customer_id value"
A settings --args '{"set":{"editor.completion_fk_names":true}}' >/dev/null; sleep 0.4
key '{"key":"Escape"}'

# ---- settings that reach an open editor
set_text() { A set_query --args "$(python -c 'import json,sys; print(json.dumps({"text": sys.argv[1]}))' "$1")" >/dev/null; sleep 0.4; }
setting() { A settings --args "{\"set\":{$1}}" >/dev/null; sleep 0.6; }
set_text "name"
key '{"key":"A","ctrl":true}'; typ "["
check "A bracket wraps the selection" "$(text)" "[name]"
typ "'"
check "The text stays selected, so a quote wraps it again" "$(text)" "['name']"
key '{"key":"Z","ctrl":true}'
check "One undo takes one wrap away" "$(text)" "[name]"
key '{"key":"A","ctrl":true}'; typ ")"
check "A closing bracket replaces the selection" "$(text)" ")"
set_text "name"
setting '"editor.auto_surround":false'
key '{"key":"A","ctrl":true}'; typ "("
check "With wrapping off, a bracket replaces the selection" "$(text | cut -c1)$(text | grep -c name)" "(0"
setting '"editor.auto_surround":true'

# the width a line of text takes, in screen pixels: a click past its end puts the caret there
set_text "$(printf 'x%.0s' $(seq 60))"
col_at() { # window x offset into the editor: the column a click there lands on
  read -r x y w h < <(uia find "name=editor;role=edit" | python -c 'import json,sys; print(*json.load(sys.stdin)["elements"][0]["rect"])' | tr -d '\r')
  A pointer --args "{\"action\":\"click\",\"x\":$((x + 400)),\"y\":$((y + 12)),\"screen\":true}" >/dev/null; sleep 0.4
  tab 't["cursor"]'
}
setting '"appearance.editor_font_size":12'; small=$(col_at)
setting '"appearance.editor_font_size":24'; large=$(col_at)
check "The editor font size changes an open editor ($small, then $large columns)" "$(python -c 'import sys; a,b=map(int,sys.argv[1:]); print(1.6 < a / max(b, 1) < 2.6)' "$small" "$large")" "True"
setting '"appearance.editor_font_size":14'

# ---- Up from a selection: the line above its start, in that column
set_text "$(printf 'aaaaaaaa\nbbbbbbbb\ncccccccc')"
right() { for _ in $(seq "$1"); do key "{\"key\":\"ArrowRight\",\"shift\":${2:-false}}"; done; }
third() { key '{"key":"End","ctrl":true}'; key '{"key":"Home"}'; }
third; right 5; right 2 true; key '{"key":"ArrowUp"}'
check "Up from a selection goes above its start" "$(tab 't["cursors"]')" "[[14, 14]]"
third; right 5; for _ in 1 2 3; do key '{"key":"ArrowLeft","shift":true}'; done; key '{"key":"ArrowUp"}'
check "... a backward one too" "$(tab 't["cursors"]')" "[[11, 11]]"
third; right 3 true; key '{"key":"ArrowUp"}'
check "... and from the line start it goes up one line, not two" "$(tab 't["cursors"]')" "[[9, 9]]"
key '{"key":"ArrowRight"}'; key '{"key":"ArrowDown","ctrl":true,"alt":true}'; right 3 true; key '{"key":"ArrowUp"}'
check "... with two cursors, each goes up" "$(tab 'sorted(t["cursors"])')" "[[1, 1], [10, 10]]"
key '{"key":"Escape"}'

# ---- column select, and Alt+click on a cursor
set_text "$(printf 'abcdef\nab\n\nabcdef')"
key '{"key":"Home","ctrl":true}'; for i in 1 2 3; do key '{"key":"ArrowRight"}'; done
col() { key "{\"key\":\"Arrow$1\",\"ctrl\":true,\"shift\":true,\"alt\":true}"; }
groups=$(tab 'json.dumps(d["layout"])')
col Right; col Right
check "Ctrl+Shift+Alt+Right selects to the right" "$(tab 't["cursors"]')" "[[3, 5]]"
col Down; col Down; col Down
check "... Down makes a box, past the lines too short for it" "$(tab 't["cursors"]')" "[[3, 5], [14, 16]]"
col Left; col Left; col Left
check "... Left turns it round" "$(tab 't["cursors"]')" "[[3, 2], [9, 9], [14, 13]]"
col Up; col Up
check "... Up takes lines away" "$(tab 't["cursors"]')" "[[3, 2], [9, 9]]"
check "... and the tab groups stay as they were" "$(tab 'json.dumps(d["layout"])')" "$groups"
key '{"key":"Home","ctrl":true}'; col Down; col Down; col Down; typ "- "
check "Typing goes to each line of the box" "$(text)" "- abcdef|- ab|- |- abcdef"
set_text "$(printf 'one\ntwo\nthree')"
key '{"key":"End","ctrl":true}'; key '{"key":"Home"}'; key '{"key":"D","ctrl":true}'
read -r ex ey ew eh < <(uia find "name=editor;role=edit" | python -c 'import json,sys; print(*json.load(sys.stdin)["elements"][0]["rect"])' | tr -d '\r')
alt_click() { A pointer --args "{\"action\":\"click\",\"x\":$((ex + 400)),\"y\":$((ey + 12 + $1)),\"alt\":true,\"screen\":true}" >/dev/null; sleep 0.6; }
alt_click 0
check "Alt+click past a line adds a cursor at its end" "$(tab 't["cursors"]')" "[[3, 3], [8, 13]]"
alt_click 0
check "Alt+click on that cursor removes it" "$(tab 't["cursors"]')" "[[8, 13]]"
key '{"key":"Home","ctrl":true}'; key '{"key":"End"}'; alt_click 0
check "Alt+click leaves the only cursor" "$(tab 't["cursors"]')" "[[3, 3]]"

echo "$fails failed"
exit $((fails > 0))
