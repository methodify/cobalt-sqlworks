#!/usr/bin/env bash
# Keyboard checks for the GPUI Cobalt, through the agent pipe's `press` and `type_text` verbs.
# GPUI dispatches those keys itself (key bindings, the focused element, text input), so this runs
# even while the Windows session is locked, when UI Automation refuses keyboard input.
# Start a test copy first: bash scripts/uia/fresh.sh
# Needs the Docker SQL Server and a `local` profile first in the connection list; pass the
# password in COBALT_PASSWORD. Prints one line per check and exits non-zero if any fails.
set -u
cd "$(dirname "$0")/.."
pipe="${COBALT_PIPE:-cobalt.test}"
pw="${COBALT_PASSWORD:?set COBALT_PASSWORD}"
pid=$(tr -d '\r\n' < "target/uia${COBALT_SLOT:+-$COBALT_SLOT}.pid")
fails=0

A() { egui-agent-cli --pipe "$pipe" invoke "$@" --quiet; }
key() { A press --args "$1" >/dev/null; sleep 0.7; }
typ() { A type_text --args "$(python -c 'import json,sys; print(json.dumps({"text": sys.argv[1]}))' "$1")" >/dev/null; sleep 0.5; }
dialog() { A state | python -c 'import json,sys; print(json.load(sys.stdin)["invoked"]["result"]["dialog"])'; }
count() { target/debug/cobalt-uia.exe --pid "$pid" find "$1" | python -c 'import json,sys; print(json.load(sys.stdin).get("count", 0))'; }
text() { A state | python -c 'import json,sys; d=json.load(sys.stdin)["invoked"]["result"]; print(d["tabs"][d["active_tab"]]["text"])'; }
check() { # name, got, want
  if [ "$2" = "$3" ]; then echo "ok    $1"; else echo "FAIL  $1 (got '$2', want '$3')"; fails=$((fails + 1)); fi
}

key '{"key":"N","ctrl":true}'
typ "select 42 as answer"
check "Ctrl+N focuses the new editor; typing lands there" "$(text)" "select 42 as answer"
key '{"key":"F5"}'
check "F5 on a tab with no connection opens the picker" "$(dialog)" "change_connection"
key '{"key":"Escape"}'
check "Escape closes the picker" "$(dialog)" "none"
key '{"key":"F5"}'
typ "zzqq"
key '{"key":"Enter"}'
check "Typing filters the picker; Enter with no match does nothing" "$(dialog)" "change_connection"
key '{"key":"Escape"}'
check "Escape with a filter clears it and keeps the picker open" "$(dialog)" "change_connection"
typ "zz"
for _ in 1 2; do key '{"key":"Backspace"}'; done
key '{"key":"Escape"}'
check "Backspace empties the filter; Escape then closes the picker" "$(dialog)" "none"
key '{"key":"F5"}'
key '{"key":"ArrowDown"}'
key '{"key":"ArrowUp"}'
key '{"key":"Enter"}'
check "Arrows and Enter choose a connection (password prompt)" "$(dialog)" "password"
key '{"key":"Escape"}'
check "Escape closes the password prompt" "$(dialog)" "none"
key '{"key":"F5"}'
# a tab whose connection was started goes straight to the password prompt
[ "$(dialog)" = "change_connection" ] && key '{"key":"Enter"}'
typ "$pw"
key '{"key":"Enter"}'
sleep 3
check "Enter in the password prompt connects and the run finishes" "$(count 'name=1 rows')" "1"
key '{"key":"F1"}'
check "F1 opens the command palette" "$(count 'role=edit;name=palette')" "1"
key '{"key":"Escape"}'
check "Escape closes the palette" "$(count 'role=edit;name=palette')" "0"
key '{"key":"P","ctrl":true,"shift":true}'
typ "toggle sidebar"
key '{"key":"Enter"}'
check "Ctrl+Shift+P, a filter and Enter run a command (sidebar hidden)" "$(count 'name=Filter servers')" "0"
key '{"key":"B","ctrl":true}'
check "Ctrl+B shows the sidebar again" "$(count 'name=Filter servers')" "1"
key '{"key":",","ctrl":true}'
check "Ctrl+, opens Settings" "$(count 'role=window;name=Settings')" "1"
key '{"key":"Escape"}'
check "Escape closes Settings" "$(count 'role=window;name=Settings')" "0"
edits=$(count 'role=edit')
key '{"key":"F","ctrl":true}'
# the find box (gpui-component's) has no accessible name: count the edit boxes instead
check "Ctrl+F opens the editor's find bar" "$(count 'role=edit')" "$((edits + 1))"
key '{"key":"Escape"}'
before=$(count 'name^=tab SQLQuery')
key '{"key":"W","ctrl":true}'
d=$(dialog)
[ "$d" = "confirm_close" ] && key '{"key":"Escape"}'
check "Ctrl+W on an edited tab asks first; Escape keeps it" "$(count 'name^=tab SQLQuery')" "$before"

echo "$fails failed"
exit $((fails > 0))
