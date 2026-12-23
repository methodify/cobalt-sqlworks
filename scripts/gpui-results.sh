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
pid=$(tr -d '\r\n' < target/uia.pid)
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

echo "$fails failed"
exit $((fails > 0))
