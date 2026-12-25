#!/usr/bin/env bash
# Pop-out windows (docs/design/pop_out_windows.md): the plan and the cell viewer move to a window of
# their own, follow a new run and another cell, and come back when the window closes.
# Start a test copy first: bash scripts/uia/fresh.sh
# Usage: COBALT_PASSWORD=… bash scripts/gpui-popout.sh
set -u
cd "$(dirname "$0")/.."
pipe="${COBALT_PIPE:-cobalt.test}"
pw="${COBALT_PASSWORD:?set COBALT_PASSWORD}"
pid=$(tr -d '\r\n' < "target/uia${COBALT_SLOT:+-$COBALT_SLOT}.pid")
fails=0
A() { timeout 20 egui-agent-cli --pipe "$pipe" invoke "$@" --quiet; }
# in: "main", "plan" or "cell", the window to look in
uia() { local t="Cobalt SQL Works"; case "$1" in plan) t="Plan ·" ;; cell) t="Cell value ·" ;; esac; shift; target/debug/cobalt-uia.exe --pid "$pid" --title "$t" "$@"; }
count() { uia "$1" find "$2" | python -c 'import json,sys; print(json.load(sys.stdin).get("count", 0))' | tr -d '\r'; }
click() { # window, selector; through the agent channel, so a locked screen does not matter
  local x y w=""
  read -r x y < <(uia "$1" find "$2" 2>/dev/null | python -c 'import json,sys
r = json.load(sys.stdin)["elements"][0]["rect"]
print(r[0] + r[2] // 2, r[1] + r[3] // 2)' 2>/dev/null | tr -d '\r')
  [ "$1" = main ] || w="\"window\":\"$1\","
  if [ -n "${y:-}" ]; then A pointer --args "{$w\"action\":\"click\",\"x\":$x,\"y\":$y,\"screen\":true}" >/dev/null; sleep 0.6; else echo "  (nothing matches $2 in $1)"; fi
}
win() { powershell -NoProfile -ExecutionPolicy Bypass -File scripts/uia/window.ps1 -ProcessId "$pid" "$@" </dev/null | tr -d '\r'; }
tab() { A state | python -c 'import json,sys; d=json.load(sys.stdin)["invoked"]["result"]; t=d["tabs"][d["active_tab"]]; print(eval(sys.argv[1]))' "$1" | tr -d '\r'; }
finish() { for _ in $(seq 60); do sleep 0.25; case "$(tab '(t["run"] or {}).get("state", "none")')" in running|cancelling|none) ;; *) break ;; esac; done; sleep 0.4; }
text() { A set_query --args "$(python -c 'import json,sys; print(json.dumps({"text": sys.argv[1]}))' "$1")" >/dev/null; sleep 0.3; }
command() { A command --args "{\"id\":\"$1\"}" >/dev/null; sleep "${2:-0.8}"; }
check() { if [ "$2" = "$3" ]; then echo "ok    $1"; else echo "FAIL  $1 (got '$2', want '$3')"; fails=$((fails + 1)); fi; }

A connect --args '{"profile":"local","database":"cobalt_test"}' >/dev/null
for _ in $(seq 40); do
  sleep 0.3
  [ "$(tab 'd["dialog"]')" = password ] && A password --args "$(python -c 'import json,sys; print(json.dumps({"password": sys.argv[1]}))' "$pw")" >/dev/null
  [ "$(tab 'isinstance(t["connection"], dict) and "engine" in t["connection"]')" = True ] && break
done

# ---- the plan
command plan.pop_out
check "Without a plan, no window opens" "$(win -Title "Plan")" none
text "select top 5 id, amount from dbo.big order by amount"
A run --args '{"mode":"estimated_plan"}' >/dev/null; finish
click main "name=results tab Plan"
click main "name=pop out plan"; sleep 1
check "The plan is in its own window" "$(count plan 'name~=plan figures') $(count main 'name~=plan figures')" "1 0"
check "Its old place says so" "$(count main 'name=In its own window')" 1
click plan "name=plan tree"
check "Its buttons work there" "$(count plan 'name=plan zoom in')" 0
click plan "name=plan tree"
click plan "name=find an operator"
A press --args '{"window":"plan","key":"s"}' >/dev/null; sleep 0.5
check "So does its text box" "$(count plan 'name~=plan find next')" 1
text "select count(*) from dbo.all_types"
A run --args '{"mode":"estimated_plan"}' >/dev/null; finish
check "A new plan shows in the same window" "$(count plan 'name~=all_types') $(count main 'name~=plan figures')" "$(count plan 'name~=all_types') 0"
text "select id, amount, note from dbo.big where id < 50 order by id"
A press --args '{"window":"plan","key":"f5"}' >/dev/null; sleep 1; finish
check "F5 there runs the tab's query" "$(tab 'len(t["run"]["result_sets"])')" 1
check "A run without a plan keeps the window" "$(count plan 'name~=The last run has no plan')" 1
A run --args '{"mode":"estimated_plan"}' >/dev/null; finish
win -Title "Plan" -Do move -X 260 -Y 180 -W 900 -H 600 >/dev/null; sleep 0.8
place=$(win -Title "Plan")
win -Title "Plan" -Do close >/dev/null; sleep 1
check "Closing the window brings the plan back" "$(win -Title "Plan") $(count main 'name~=plan figures')" "none 1"
command plan.pop_out 1.5
check "It opens where it was" "$(win -Title "Plan")" "$place"
click main "name=bring back"; sleep 0.6
check "Bring back closes the window" "$(win -Title "Plan") $(count main 'name~=plan figures')" "none 1"

# ---- the cell viewer
A run --args '{"mode":"all"}' >/dev/null; finish
click main "name=results tab Results"
command results.pop_out_cell
check "Without a cell, no window opens" "$(win -Title "Cell value")" none
A select_cell --args '{"row":2,"col":1}' >/dev/null; sleep 0.4
command results.cell_viewer
check "The viewer opens over the app first" "$(count main 'name=cell value')" 1
click main "name=pop out cell viewer"; sleep 1
check "The cell viewer is in its own window" "$(count cell 'name=cell value') $(count main 'name=cell value')" "1 0"
A select_cell --args '{"row":4,"col":0}' >/dev/null; sleep 0.8
check "It follows the selected cell" "$(count cell 'name=viewer cell id, row 5')" 1
click cell "name=viewer record mode"
check "The record has every column" "$(count cell 'name~=record value')" 3
click cell "name=record next row"
check "Next row moves it" "$(count cell 'name=viewer record, row 6')" 1
A press --args '{"window":"cell","key":"escape"}' >/dev/null; sleep 0.8
check "Escape closes it, and the viewer is back" "$(win -Title "Cell value") $(count main 'name=viewer record, row 6')" "none 1"

# ---- the window belongs to its tab, and to the switch
A run --args '{"mode":"estimated_plan"}' >/dev/null; finish
command plan.pop_out 1.5
A settings --args '{"set":{"features.pop_out_windows":false}}' >/dev/null; sleep 1
click main "name=results tab Plan"
check "Turned off, the plan is back without the button" "$(win -Title "Plan") $(count main 'name~=plan figures') $(count main 'name=pop out plan')" "none 1 0"
A settings --args '{"set":{"features.pop_out_windows":true}}' >/dev/null; sleep 0.6
command plan.pop_out 1.5
A close_tab --args '{"force":true}' >/dev/null; sleep 1
check "Closing the tab closes its window" "$(win -Title "Plan")" none
check "The app is still there" "$(tab 'len(d["tabs"]) >= 1')" True

# ---- closing the main window quits (last: the copy is gone after it)
if [ "${POPOUT_QUIT:-1}" = 1 ]; then
  A connect --args '{"profile":"local","database":"cobalt_test"}' >/dev/null
  for _ in $(seq 40); do sleep 0.3; [ "$(tab 'isinstance(t["connection"], dict) and "engine" in t["connection"]')" = True ] && break; done
  text "select 1 as a"
  A run --args '{"mode":"estimated_plan"}' >/dev/null; finish
  command plan.pop_out 1.5
  check "A window is open before quitting" "$([ "$(win -Title "Plan")" != none ] && echo yes)" yes
  win -Title "Cobalt SQL Works" -Do close >/dev/null
  for _ in $(seq 20); do sleep 0.3; tasklist //FI "PID eq $pid" //NH | grep -qi cobalt || break; done
  check "Closing the main window quits" "$(tasklist //FI "PID eq $pid" //NH | grep -ci cobalt)" 0
fi

echo "$fails failed"
exit $((fails > 0))
