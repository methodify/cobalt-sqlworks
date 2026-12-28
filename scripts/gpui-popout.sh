#!/usr/bin/env bash
# Pop-out windows (docs/design/pop_out_windows.md): the plan and the cell viewer move to a window of
# their own, follow a new run and another cell, and come back when the window closes.
# Start a test copy first: bash scripts/uia/fresh.sh
# Usage: COBALT_PASSWORD=… bash scripts/gpui-popout.sh
set -u
. "$(dirname "$0")/lib.sh"
need_password
# in: "main", "plan" or "cell", the window to look in
within() { # window, a ui.py verb and its arguments
  local t="Cobalt SQL Works"; case "$1" in plan) t="Plan ·" ;; cell) t="Cell value ·" ;; esac; shift; UI_WINDOW="$t" ui "$@"
}
count() { within "$1" count "$2"; }
seen() { within "$1" seen "$2"; }
click() { within "$1" click "$2" 2>&1; sleep 0.6; }
win() { powershell -NoProfile -ExecutionPolicy Bypass -File scripts/uia/window.ps1 -ProcessId "$pid" "$@" </dev/null | tr -d '\r'; }

connect local cobalt_test

# ---- the plan
cmd plan.pop_out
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
cmd plan.pop_out 1.5
check "It opens where it was" "$(win -Title "Plan")" "$place"
click main "name=bring back"; sleep 0.6
check "Bring back closes the window" "$(win -Title "Plan") $(count main 'name~=plan figures')" "none 1"

# ---- the cell viewer
A run --args '{"mode":"all"}' >/dev/null; finish
click main "name=results tab Results"
cmd results.pop_out_cell
check "Without a cell, no window opens" "$(win -Title "Cell value")" none
A select_cell --args '{"row":2,"col":1}' >/dev/null; sleep 0.4
cmd results.cell_viewer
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
cmd plan.pop_out 1.5
A settings --args '{"set":{"features.pop_out_windows":false}}' >/dev/null; sleep 1
click main "name=results tab Plan"
check "Turned off, the plan is back without the button" "$(win -Title "Plan") $(count main 'name~=plan figures') $(count main 'name=pop out plan')" "none 1 0"
A settings --args '{"set":{"features.pop_out_windows":true}}' >/dev/null; sleep 0.6
cmd plan.pop_out 1.5
A close_tab --args '{"force":true}' >/dev/null; sleep 1
check "Closing the tab closes its window" "$(win -Title "Plan")" none
check "The app is still there" "$(tab 'len(d["tabs"]) >= 1')" True

# ---- closing the main window quits (last: the copy is gone after it)
if [ "${POPOUT_QUIT:-1}" = 1 ]; then
  A connect --args '{"profile":"local","database":"cobalt_test"}' >/dev/null
  for _ in $(seq 40); do sleep 0.3; [ "$(tab 'isinstance(t["connection"], dict) and "engine" in t["connection"]')" = True ] && break; done
  text "select 1 as a"
  A run --args '{"mode":"estimated_plan"}' >/dev/null; finish
  cmd plan.pop_out 1.5
  check "A window is open before quitting" "$([ "$(win -Title "Plan")" != none ] && echo yes)" yes
  win -Title "Cobalt SQL Works" -Do close >/dev/null
  for _ in $(seq 20); do sleep 0.3; tasklist //FI "PID eq $pid" //NH | grep -qi cobalt || break; done
  check "Closing the main window quits" "$(tasklist //FI "PID eq $pid" //NH | grep -ci cobalt)" 0
fi

finished
