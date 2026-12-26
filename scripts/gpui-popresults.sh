#!/usr/bin/env bash
# Results in a window of their own (docs/design/pop_out_windows.md, slice B): the grid with its keys,
# sort, find, filter, edits and tools, the chart, pivot and graph, a new run, and another tab in front.
# Start a test copy first: bash scripts/uia/fresh.sh
# Usage: COBALT_PASSWORD=… bash scripts/gpui-popresults.sh
set -u
cd "$(dirname "$0")/.."
pipe="${COBALT_PIPE:-cobalt.test}"
pw="${COBALT_PASSWORD:?set COBALT_PASSWORD}"
pid=$(tr -d '\r\n' < "target/uia${COBALT_SLOT:+-$COBALT_SLOT}.pid")
fails=0
A() { timeout 20 egui-agent-cli --pipe "$pipe" invoke "$@" --quiet; }
# in: "main", "results" or "cell", the window to look in
uia() { local t="Cobalt SQL Works"; case "$1" in results) t="Results ·" ;; cell) t="Cell value ·" ;; esac; shift; target/debug/cobalt-uia.exe --pid "$pid" --title "$t" "$@"; }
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
seen() { local n=0; for _ in $(seq 16); do n=$(count "$1" "$2"); [ "$n" != 0 ] && break; sleep 0.25; done; echo "$n"; }
key() { A press --args "{\"window\":\"results\",\"key\":\"$1\"${2:+,$2}}" >/dev/null; sleep 0.35; }
first() { A results --args '{"set":0}' | python -c 'import json,sys; print(json.load(sys.stdin)["invoked"]["result"]["rows"][0][0])' | tr -d '\r'; }

A connect --args '{"profile":"local","database":"cobalt_test"}' >/dev/null
for _ in $(seq 40); do
  sleep 0.3
  [ "$(tab 'd["dialog"]')" = password ] && A password --args "$(python -c 'import json,sys; print(json.dumps({"password": sys.argv[1]}))' "$pw")" >/dev/null
  [ "$(tab 'isinstance(t["connection"], dict) and "engine" in t["connection"]')" = True ] && break
done

# ---- out, and the grid works there
command results.pop_out
check "Without results, no window opens" "$(win -Title "Results")" none
text "select id, amount, note from dbo.big where id <= 60 order by id"
A run --args '{"mode":"all"}' >/dev/null; finish
click main "name=pop out results"; sleep 1
check "The results are in their own window" "$(seen results 'name=column id') $(count main 'name=column id')" "1 0"
check "Their old place says so" "$(count main 'name=In its own window')" 1
[ -n "${SHOT:-}" ] && uia results shot "$SHOT" >/dev/null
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
[ -n "${SHOT:-}" ] && uia results shot "${SHOT%.png}-chart.png" >/dev/null
click results "name=pivot toggle"
check "So is the pivot" "$(seen results 'name=pivot rows') $(count main 'name=pivot rows')" "1 0"
click results "name=graph toggle"
check "And the graph" "$(seen results 'name^=graph shows') $(count main 'name^=graph shows')" "1 0"
click results "name=graph toggle"

# ---- another tab in front
command file.new_query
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
command results.pop_out 1.5
check "It opens where it was" "$(win -Title "Results")" "$place"
click main "name=bring back"; sleep 0.6
check "Bring back closes the window" "$(win -Title "Results") $(count main 'name=column note')" "none 1"
A press --args '{"key":"f","ctrl":true}' >/dev/null
command results.find
check "Find works in the main window again" "$(seen main 'name=find in results')" 1
command results.pop_out 1.5
A close_tab --args '{"force":true}' >/dev/null; sleep 1
check "Closing the tab closes its window" "$(win -Title "Results")" none

echo "$fails failed"
exit $((fails > 0))
