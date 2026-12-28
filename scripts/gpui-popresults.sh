#!/usr/bin/env bash
# Results in a window of their own (docs/design/pop_out_windows.md, slice B): the grid with its keys,
# sort, find, filter, edits and tools, the chart, pivot and graph, a new run, and another tab in front.
# Start a test copy first: bash scripts/uia/fresh.sh
# Usage: COBALT_PASSWORD=… bash scripts/gpui-popresults.sh
set -u
. "$(dirname "$0")/lib.sh"
need_password
# in: "main", "results" or "cell", the window to look in
within() { # window, a ui.py verb and its arguments
  local t="Cobalt SQL Works"; case "$1" in results) t="Results ·" ;; cell) t="Cell value ·" ;; esac; shift; UI_WINDOW="$t" ui "$@"
}
count() { within "$1" count "$2"; }
seen() { within "$1" seen "$2"; }
click() { within "$1" click "$2" 2>&1; sleep 0.6; }
win() { powershell -NoProfile -ExecutionPolicy Bypass -File scripts/uia/window.ps1 -ProcessId "$pid" "$@" </dev/null | tr -d '\r'; }
key() { A press --args "{\"window\":\"results\",\"key\":\"$1\"${2:+,$2}}" >/dev/null; sleep 0.35; }
first() { value; }

connect local cobalt_test

# ---- out, and the grid works there
cmd results.pop_out
check "Without results, no window opens" "$(win -Title "Results")" none
text "select id, amount, note from dbo.big where id <= 60 order by id"
A run --args '{"mode":"all"}' >/dev/null; finish
click main "name=pop out results"; sleep 1
check "The results are in their own window" "$(seen results 'name=column id') $(count main 'name=column id')" "1 0"
check "Their old place says so" "$(count main 'name=In its own window')" 1
key down; key right; key down '"shift":true'; key down '"shift":true'
check "The keys select cells, and the window adds them up" "$(seen results 'name~=Sum')" 1
click results "name=column id"; click results "name=column id"
check "A header sorts" "$(first)" 60
click results "name=filter id"
check "A column's filter opens there" "$(seen results 'name~=Search values') $(count main 'name~=Search values')" "1 0"
key escape
check "Escape closes it, not the window" "$(count results 'name~=Search values') $(count results 'name=column id')" "0 1"
click results "name=column id"
key f '"ctrl":true'
check "Ctrl+F opens the find bar there" "$(seen results 'name=find in results') $(count main 'name=find in results')" "1 0"
key 5; sleep 0.5
check "It finds what you type" "$(tab 'len(t["run"]["result_sets"])') $(count results 'name=find status')" "1 1"
key escape
check "Escape closes the bar" "$(count results 'name=find in results')" 0
A select_cell --args '{"row":2,"col":1}' >/dev/null; sleep 0.4
key enter
check "Enter opens the cell viewer there" "$(seen results 'name=cell value') $(count main 'name=cell value')" "1 0"
key escape
check "Escape closes the viewer" "$(count results 'name=cell value')" 0

# ---- chart, pivot and graph
click results "name=chart toggle"
check "The chart is there" "$(seen results 'name=chart y') $(count main 'name=chart y')" "1 0"
click results "name=pivot toggle"
check "So is the pivot" "$(seen results 'name=pivot rows') $(count main 'name=pivot rows')" "1 0"
click results "name=graph toggle"
check "And the graph" "$(seen results 'name^=graph shows') $(count main 'name^=graph shows')" "1 0"
click results "name=graph toggle"

# ---- another tab in front
cmd file.new_query
check "Another tab leaves the window" "$(seen results 'name=column id') $(tab 't["run"]')" "1 None"
click results "name=column id"; click results "name=column id"; sleep 0.4
click results "name=save locally 0"; sleep 0.6
check "A question opens in the main window, on the tab it is about" "$(tab 'd["dialog"] != "none"') $(tab 'len((t["run"] or {}).get("result_sets", []))')" "True 1"
A dismiss_dialog >/dev/null; sleep 0.4

# ---- a new run
text "select 1 as a, 2 as b; select id, note from dbo.big where id < 9"
key f5; sleep 0.8; finish
check "F5 there runs the query, and the new results show" "$(seen results 'name=column note') $(count main 'name=column note')" "1 0"
click results "name=maximize results"
check "One set can have the window" "$(count results 'name=column b') $(count main 'name=editor')" "1 1"
check "The other is hidden" "$(count results 'name=column note')" 0
click results "name=restore results"
check "And both are back" "$(seen results 'name=column note')" 1
text "declare @x int = 1"
A run --args '{"mode":"all"}' >/dev/null; finish
check "A run without results keeps the window" "$(seen results 'name~=returned no result sets') $(win -Title "Results" | grep -vc none)" "1 1"

# ---- back
text "select id, note from dbo.big where id < 9"
A run --args '{"mode":"all"}' >/dev/null; finish
click results "name=edit data 0"; seen results "name=edit add row" >/dev/null
A select_cell --args '{"row":1,"col":1}' >/dev/null; sleep 0.4
key f2; key x; key enter
check "A cell is edited there" "$(seen results 'name=edit pending 1')" 1
click results "name=edit discard"; click results "name=edit data 0"
win -Title "Results" -Do move -X 240 -Y 160 -W 900 -H 560 >/dev/null; sleep 0.8
place=$(win -Title "Results")
win -Title "Results" -Do close >/dev/null; sleep 1
check "Closing the window brings the results back" "$(win -Title "Results") $(count main 'name=column note')" "none 1"
cmd results.pop_out 1.5
check "It opens where it was" "$(win -Title "Results")" "$place"
click main "name=bring back"; sleep 0.6
check "Bring back closes the window" "$(win -Title "Results") $(count main 'name=column note')" "none 1"
A press --args '{"key":"f","ctrl":true}' >/dev/null
cmd results.find
check "Find works in the main window again" "$(seen main 'name=find in results')" 1
cmd results.pop_out 1.5
A close_tab --args '{"force":true}' >/dev/null; sleep 1
check "Closing the tab closes its window" "$(win -Title "Results")" none

finished
