#!/usr/bin/env bash
# Dialog checks for the GPUI Cobalt: a modal takes the pointer from the window behind it, and
# Escape or a click outside closes it; floating windows close on Escape; the run history stays
# in reach when the run in view has no result set. Input goes through the agent pipe
# (`pointer`, `press`), so it runs while Windows refuses OS input.
# Start a test copy first: bash scripts/uia/fresh.sh
# Usage: COBALT_PASSWORD=… bash scripts/gpui-dialogs.sh
set -u
cd "$(dirname "$0")/.."
pipe="${COBALT_PIPE:-cobalt.test}"
pw="${COBALT_PASSWORD:?set COBALT_PASSWORD}"
pid=$(tr -d '\r\n' < "target/uia${COBALT_SLOT:+-$COBALT_SLOT}.pid")
fails=0

A() { egui-agent-cli --pipe "$pipe" invoke "$@" --quiet; }
uia() { target/debug/cobalt-uia.exe --pid "$pid" "$@"; }
count() { uia find "$1" | python -c 'import json,sys; print(json.load(sys.stdin).get("count", 0))'; }
# the centre of the first element matching a selector, in screen pixels ("" if none)
centre() { uia find "$1" | python -c 'import json,sys
e = json.load(sys.stdin).get("elements") or []
print("" if not e else "%d %d" % (e[0]["rect"][0] + e[0]["rect"][2] // 2, e[0]["rect"][1] + e[0]["rect"][3] // 2))'; }
click_at() { A pointer --args "{\"action\":\"click\",\"x\":$1,\"y\":$2,\"screen\":true}" >/dev/null; sleep 0.8; }
click() { local a; a=$(centre "$1"); [ -z "$a" ] && { echo "  (nothing matches $1)"; return 1; }; click_at $a; }
# a point in the window just left of the element a selector matches (outside a dialog)
outside() { uia find "$1" | python -c 'import json,sys
e = (json.load(sys.stdin).get("elements") or [{"rect": [400, 400, 0, 0]}])[0]["rect"]
print("%d %d" % (max(e[0] - 60, 5), e[1] + min(e[3] // 2, 40)))'; }
# wait for the active tab's run to finish (up to 20 s)
waitrun() { sleep 0.4; for _ in $(seq 80); do
  s=$(A state | python -c "import json,sys; d=json.load(sys.stdin)['invoked']['result']; r=(d['tabs'][d['active_tab']].get('run') or {}); print(r.get('state', 'none'))" 2>/dev/null)
  case "$s" in running|cancelling|'') sleep 0.25 ;; *) return ;; esac; done; }
key() { A press --args "$1" >/dev/null; sleep 0.6; }
cmd() { A command --args "{\"id\":\"$1\"}" >/dev/null; sleep 0.8; }
st() { A state | python -c "import json,sys; d=json.load(sys.stdin)['invoked']['result']; $1"; }
check() { # name, got, want
  if [ "$2" = "$3" ]; then echo "ok    $1"; else echo "FAIL  $1 (got '$2', want '$3')"; fails=$((fails + 1)); fi
}
esc='{"key":"Escape"}'
dialog='name=Execution options for this tab'

# a modal: the window behind takes no clicks, a click outside and Escape close it
cmd query.options
check "Execution options opens" "$(count "$dialog")" "1"
click "$dialog"
check "A click inside keeps it open" "$(count "$dialog")" "1"
click_at $(outside "$dialog")
check "A click outside closes it" "$(count "$dialog")" "0"
cmd query.options
key "$esc"
check "Escape closes it" "$(count "$dialog")" "0"

cmd view.settings
check "Settings opens" "$(count 'name=Settings;role=window')" "1"
click_at $(outside 'name=Settings;role=window')
check "A click outside closes Settings" "$(count 'name=Settings;role=window')" "0"
cmd view.palette
check "The palette opens" "$(count 'name=Command palette')" "1"
click_at $(outside 'name=Command palette')
check "A click outside closes the palette" "$(count 'name=Command palette')" "0"
cmd help.about
check "About opens" "$(count 'name~=About Cobalt;role=window')" "1"
key "$esc"
check "Escape closes About" "$(count 'name~=About Cobalt;role=window')" "0"
cmd help.about
click_at $(outside 'name~=About Cobalt;role=window')
check "A click outside closes About" "$(count 'name~=About Cobalt;role=window')" "0"

# floating result windows close on Escape, also after a click elsewhere
A connect --args '{"profile":"local","database":"cobalt_test"}' >/dev/null; sleep 0.5
A password --args "{\"password\":\"$pw\"}" >/dev/null; sleep 2.5
# an estimated plan: a run whose only result set is the plan, so the grid has nothing to show
A set_query --args '{"text":"SELECT TOP 5 id, category FROM dbo.big ORDER BY id"}' >/dev/null
A run --args '{"mode":"estimated_plan"}' >/dev/null; waitrun
A run >/dev/null; waitrun
A grid --args '{"action":"profile"}' >/dev/null; sleep 1
check "The column profile opens" "$(count 'name~=Column profile;role=window')" "1"
key "$esc"
check "Escape closes it" "$(count 'name~=Column profile;role=window')" "0"
A grid --args '{"action":"profile"}' >/dev/null; sleep 1
click "name=column category"
key "$esc"
check "Escape closes it after a click in the grid" "$(count 'name~=Column profile;role=window')" "0"

# a column's filter popup: its own menus keep it open, a click outside closes it
click "name=filter category"
check "The filter popup opens" "$(count 'name=Filter: category;role=window')" "1"
click "name=filter condition"
click "role=menuitem;name=contains"
check "Choosing from its menu keeps it open" "$(count 'name=Filter: category;role=window')" "1"
click_at $(outside 'name=Filter: category;role=window')
check "A click outside closes it" "$(count 'name=Filter: category;role=window')" "0"

# a run with no result set keeps the history
click "name=results tab Results"
click "name=run past 0"
check "The plan-only run is in view" "$(count 'name=0 rows;role=statusbar')" "1"
check "…and the history is still there" "$(count 'name=run past 0')" "1"
click "name=run past 0"
check "A click goes back to the other run" "$(count 'name=5 rows;role=statusbar')" "1"

# a long form keeps what you typed: a click outside does nothing; Escape asks once it changed
dlg() { st "print(d['dialog'])"; }
typ() { A type_text --args "$(python -c 'import json,sys; print(json.dumps({"text": sys.argv[1]}))' "$1")" >/dev/null; sleep 0.5; }
ask='name=Discard your changes?;role=window'
cmd connection.new
check "New connection opens" "$(dlg)" "connection"
click_at $(outside "name=New connection;role=window")
check "A click outside keeps the long form open" "$(dlg)" "connection"
key "$esc"
check "Escape closes it while untouched" "$(dlg)" "none"
cmd connection.new
typ "somehost"
key "$esc"
check "Escape after typing asks first" "$(dlg) $(count "$ask")" "connection 1"
key "$esc"
check "Escape again keeps editing" "$(dlg) $(count "$ask")" "connection 0"
key "$esc"
click "name=Discard;role=button"
check "Discard closes it" "$(dlg)" "none"
cmd connection.new
typ "somehost"
# the dialog's Cancel (the toolbar's Cancel behind it matches too, disabled)
click_at $(uia find "name=Cancel;role=button" | python -c 'import json,sys
e = [x for x in json.load(sys.stdin).get("elements", []) if x["enabled"]][-1]["rect"]
print("%d %d" % (e[0] + e[2] // 2, e[1] + e[3] // 2))')
check "Cancel closes it without asking" "$(dlg)" "none"

# Alt and a button's letter
cmd file.new_query
A set_query --args '{"text":"select 1"}' >/dev/null; sleep 0.4
key '{"key":"W","ctrl":true}'
key '{"key":"N"}'
check "A letter alone doesn't answer Unsaved changes" "$(dlg)" "confirm_close"
key '{"key":"C","alt":true}'
check "Alt+C cancels" "$(dlg)" "none"
n=$(st 'print(len(d["tabs"]))')
key '{"key":"W","ctrl":true}'
key '{"key":"N","alt":true}'
check "Alt+N closes without saving" "$(dlg) $((n - $(st 'print(len(d["tabs"]))')))" "none 1"

echo "$fails failed"
exit $((fails > 0))
