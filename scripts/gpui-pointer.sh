#!/usr/bin/env bash
# Mouse checks for the GPUI Cobalt, through the agent pipe's `pointer` verb: context menus, menu
# items, drag and drop. GPUI dispatches those events itself (hit testing, drags), so this runs even
# while the Windows session is locked, when UI Automation refuses mouse input. Positions come from
# UI Automation's rectangles (`screen: true`).
# Start a test copy first: bash scripts/uia/fresh.sh target/debug/cobalt-gpui.exe
# Needs the Docker SQL Server (`local` profile, database cobalt_test); pass the password in
# COBALT_PASSWORD. Prints one line per check and exits non-zero if any fails.
set -u
cd "$(dirname "$0")/.."
pipe="${COBALT_PIPE:-cobalt.test}"
pw="${COBALT_PASSWORD:?set COBALT_PASSWORD}"
pid=$(tr -d '\r\n' < target/uia.pid)
fails=0

A() { egui-agent-cli --pipe "$pipe" invoke "$@" --quiet; }
uia() { target/debug/cobalt-uia.exe --pid "$pid" "$@"; }
count() { uia find "$1" | python -c 'import json,sys; print(json.load(sys.stdin).get("count", 0))'; }
# the centre of the first element matching a selector, in screen pixels ("" if none)
centre() { uia find "$1" | python -c 'import json,sys
e = json.load(sys.stdin).get("elements") or []
print("" if not e else "%d %d" % (e[0]["rect"][0] + e[0]["rect"][2] // 2, e[0]["rect"][1] + e[0]["rect"][3] // 2))'; }
ptr() { # action selector [selector2 for a drag]
  local a b
  a=$(centre "$2"); [ -z "$a" ] && { echo "  (nothing matches $2)"; return 1; }
  set -- "$1" "$2" "${3:-}" $a
  if [ "$1" = drag ]; then
    b=$(centre "$3"); [ -z "$b" ] && { echo "  (nothing matches $3)"; return 1; }
    set -- "$@" $b
    A pointer --args "{\"action\":\"drag\",\"x\":$4,\"y\":$5,\"x2\":$6,\"y2\":$7,\"screen\":true}" >/dev/null
  else
    A pointer --args "{\"action\":\"$1\",\"x\":$4,\"y\":$5,\"screen\":true}" >/dev/null
  fi
  sleep 0.8
}
key() { A press --args "$1" >/dev/null; sleep 0.6; }
st() { A state | python -c "import json,sys; d=json.load(sys.stdin)['invoked']['result']; $1"; }
check() { # name, got, want
  if [ "$2" = "$3" ]; then echo "ok    $1"; else echo "FAIL  $1 (got '$2', want '$3')"; fails=$((fails + 1)); fi
}

# a second tab: Split right moves the tab, and a group left empty closes
key '{"key":"N","ctrl":true}'
new=$(st "print(d['tabs'][d['active_tab']]['title'])")
ptr rclick "name^=tab $new"
check "Right-click a tab opens its menu" "$(count 'role=menuitem;name=Split right')" "1"
ptr click "role=menuitem;name=Split right"
check "Clicking Split right splits the group" "$(st 'print(len(d["layout"]["groups"]))')" "2"
ptr rclick "name^=tab $new"
ptr click "role=menuitem;name=Close"
check "Close from the tab menu leaves one group" "$(st 'print(len(d["layout"]["groups"]))')" "1"

ptr rclick "name=server: local"
check "Right-click a server opens its menu" "$([ "$(count 'role=menuitem')" -gt 3 ] && echo yes || echo no)" "yes"
key '{"key":"Escape"}'
check "Escape closes the menu" "$(count 'role=menuitem')" "1"   # the window's System menu stays

ptr click "name=server: local"
sleep 1
A password --args "{\"password\":\"$pw\"}" >/dev/null 2>&1
uia wait "name=database: cobalt_test" 15000 >/dev/null
check "Clicking a server connects and lists its databases" "$(count 'name=database: cobalt_test')" "1"
ptr click "name=database: cobalt_test"
uia wait "name=folder: Tables" 10000 >/dev/null
ptr click "name=folder: Tables"
uia wait "name~=table: " 10000 >/dev/null
table=$(uia find "name~=table: " | python -c 'import json,sys; print(json.load(sys.stdin)["elements"][0]["name"].split(": ", 1)[1])')
ptr drag "name~=table: " "role=edit;name=editor"
check "Dragging a table into the editor inserts its name" "$(st "t=d['tabs'][d['active_tab']]['text']; print('yes' if '$table'.split('.')[-1] in t else repr(t))")" "yes"

A set_query --args '{"text":"select 1 as a, 2 as b"}' >/dev/null
A run >/dev/null
sleep 2
key '{"key":"F5"}'
[ "$(st 'print(d["dialog"])')" = "change_connection" ] && key '{"key":"Enter"}'
A password --args "{\"password\":\"$pw\"}" >/dev/null 2>&1
uia wait "name=1 rows" 15000 >/dev/null
ptr rclick "name=column a"
check "Right-click a column header opens its menu" "$([ "$(count 'role=menuitem')" -gt 2 ] && echo yes || echo no)" "yes"
key '{"key":"Escape"}'

# a form dialog: Escape cancels, Enter confirms
title() { st "print(d['tabs'][d['active_tab']]['title'])"; }
before=$(title)
ptr rclick "name^=tab $before"
ptr click "role=menuitem;name=Rename…"
check "Rename… opens the rename dialog" "$(st 'print(d["dialog"])')" "rename"
key '{"key":"Escape"}'
check "Escape cancels it" "$(st 'print(d["dialog"])') $(title)" "none $before"
ptr rclick "name^=tab $before"
ptr click "role=menuitem;name=Rename…"
key '{"key":"A","ctrl":true}'
A type_text --args '{"text":"Renamed"}' >/dev/null
sleep 0.5
key '{"key":"Enter"}'
check "Typing and Enter rename the tab" "$(st 'print(d["dialog"])') $(title)" "none Renamed"

echo "$fails failed"
exit $((fails > 0))
