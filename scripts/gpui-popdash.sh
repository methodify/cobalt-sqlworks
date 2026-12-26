#!/usr/bin/env bash
# A dashboard in a window of its own (docs/design/pop_out_windows.md, slice C): its tiles refresh there
# with another tab in front, its toolbar and keys work, and it goes back.
# Start a test copy first: bash scripts/uia/fresh.sh
# Usage: COBALT_PASSWORD=… bash scripts/gpui-popdash.sh
set -u
cd "$(dirname "$0")/.."
pipe="${COBALT_PIPE:-cobalt.test}"
pw="${COBALT_PASSWORD:?set COBALT_PASSWORD}"
pid=$(tr -d '\r\n' < "target/uia${COBALT_SLOT:+-$COBALT_SLOT}.pid")
file="target/popdash${COBALT_SLOT:+-$COBALT_SLOT}.cobalt-dash.json"
rm -f "$file"
fails=0
A() { timeout 20 egui-agent-cli --pipe "$pipe" invoke "$@" --quiet; }
# in: "main" or "dashboard", the window to look in
uia() { local t="Cobalt SQL Works"; [ "$1" = main ] || t="Dashboard ·"; shift; target/debug/cobalt-uia.exe --pid "$pid" --title "$t" "$@"; }
count() { uia "$1" find "$2" | python -c 'import json,sys; print(json.load(sys.stdin).get("count", 0))' | tr -d '\r'; }
click() { # window, selector, [action], [pixels below];  through the agent channel, so a locked screen does not matter
  local x y w=""
  read -r x y < <(uia "$1" find "$2" 2>/dev/null | python -c 'import json,sys
r = json.load(sys.stdin)["elements"][0]["rect"]
print(r[0] + r[2] // 2, r[1] + r[3] // 2 + int(sys.argv[1]))' "${4:-0}" 2>/dev/null | tr -d '\r')
  [ "$1" = main ] || w="\"window\":\"$1\","
  if [ -n "${y:-}" ]; then A pointer --args "{$w\"action\":\"${3:-click}\",\"x\":$x,\"y\":$y,\"screen\":true}" >/dev/null; sleep 0.6; else echo "  (nothing matches $2 in $1)"; fi
}
win() { powershell -NoProfile -ExecutionPolicy Bypass -File scripts/uia/window.ps1 -ProcessId "$pid" "$@" </dev/null | tr -d '\r'; }
state() { A state | python -c 'import json,sys; d=json.load(sys.stdin)["invoked"]["result"]; t=d["tabs"][d["active_tab"]]; print(eval(sys.argv[1]))' "$1" | tr -d '\r'; }
dash() { A dashboard --args '{"action":"state"}' | python -c 'import json,sys; d=json.load(sys.stdin)["invoked"]["result"]; print(eval(sys.argv[1]))' "$1" | tr -d '\r'; }
tile() { A dashboard --args "$(python -c 'import json,sys; print(json.dumps(dict(action="add_tile", profile="local", database="cobalt_test", title=sys.argv[1], kind=sys.argv[2], interval_secs=int(sys.argv[3]), sql=sys.argv[4])))' "$@")" >/dev/null; }
value() { uia dashboard find 'name^=tile 1 value' | python -c 'import json,sys; e=json.load(sys.stdin)["elements"]; print(e[0]["name"] if e else "")' | tr -d '\r'; }
command() { A command --args "{\"id\":\"$1\"}" >/dev/null; sleep "${2:-0.8}"; }
check() { if [ "$2" = "$3" ]; then echo "ok    $1"; else echo "FAIL  $1 (got '$2', want '$3')"; fails=$((fails + 1)); fi; }
seen() { local n=0; for _ in $(seq 16); do n=$(count "$1" "$2"); [ "$n" != 0 ] && break; sleep 0.25; done; echo "$n"; }
key() { A press --args "{\"window\":\"dashboard\",\"key\":\"$1\"${2:+,$2}}" >/dev/null; sleep 0.35; }
ages() { dash '" ".join(str(t["age_secs"]) for t in d["tiles"])'; }
drawn() { for _ in $(seq 40); do [ "$(dash 'all(t["run"] == "done" for t in d["tiles"])')" = True ] && break; sleep 0.25; done; }

A connect --args '{"profile":"local","database":"cobalt_test"}' >/dev/null
for _ in $(seq 40); do
  sleep 0.3
  [ "$(state 'd["dialog"]')" = password ] && A password --args "$(python -c 'import json,sys; print(json.dumps({"password": sys.argv[1]}))' "$pw")" >/dev/null
  [ "$(state 'isinstance(t["connection"], dict) and "engine" in t["connection"]')" = True ] && break
done

# ---- out
command view.pop_out_dashboard
check "Without a dashboard, no window opens" "$(win -Title "Dashboard")" none
A dashboard --args '{"action":"new","title":"Sales"}' >/dev/null
tile Clock number 3 "select convert(varchar(12), sysdatetime(), 114) as now"
tile Rows grid 0 "select id, note from dbo.big where id < 9"
tile Amounts chart 0 "select id, amount from dbo.big where id < 9"
drawn
sleep 2.5; A press --args '{"key":"f5"}' >/dev/null; sleep 1; drawn
check "F5 on a dashboard refreshes every tile" "$(dash 'd["tiles"][1]["age_secs"] <= 2 and d["tiles"][2]["age_secs"] <= 2') $(state 'd["dialog"]')" "True none"
click main "name=pop out dashboard"; sleep 1
check "The dashboard is in its own window" "$(seen dashboard 'name=tile 3') $(count main 'name=tile 3')" "1 0"
check "Its old place says so" "$(count main 'name=In its own window')" 1
check "The grid and the chart are there" "$(seen dashboard 'name=tile 2 grid') $(count dashboard 'role=image')" "1 1"
[ -n "${SHOT:-}" ] && uia dashboard shot "$SHOT" >/dev/null

# ---- its toolbar and keys
click dashboard "name=dashboard columns 3"
check "The columns change there" "$(dash 'd["columns"]')" 3
click dashboard "name=dashboard title"; key end; key x
check "So does the title" "$(dash 'd["title"]')" Salesx
sleep 2.5; key f5; sleep 1; drawn
check "F5 there refreshes every tile" "$(dash 'd["tiles"][1]["age_secs"] <= 2 and d["tiles"][2]["age_secs"] <= 2')" True
click dashboard "name=tile 3 configure"
check "The chart's settings open there" "$(seen dashboard 'name=chart y')" 1
click dashboard "name=tile 3 configure"

# ---- another tab in front
front=$(state 'd["active_tab"]')
A dashboard --args "{\"action\":\"save\",\"path\":\"$file\"}" >/dev/null; sleep 0.3
click dashboard "name=dashboard columns 2"
command file.new_query
before=$(value); sleep 4.5; after=$(value)
check "The clock goes on with another tab in front" "$([ -n "$before" ] && [ -n "$after" ] && [ "$after" != "$before" ] && echo yes) $(state 't["kind"]')" "yes query"
key s '"ctrl":true'; sleep 0.4
check "Ctrl+S there saves the dashboard, and the tab in front stays" "$(python -c 'import json,sys; print(json.load(open(sys.argv[1]))["columns"])' "$file" | tr -d '\r') $(state 't["kind"]')" "2 query"
click dashboard "name=tile 2 edit"; sleep 0.5
check "Edit tile asks in the main window, on the dashboard's tab" "$(state 'd["dialog"] != "none"') $(state 't["kind"]')" "True dashboard"
A dismiss_dialog >/dev/null; sleep 0.4
click dashboard "name=tile 3 remove"
check "A tile is removed there" "$(count dashboard 'name=tile 3') $(count dashboard 'name=tile 2')" "0 1"

# pin a result to it from a query tab
A activate_tab --args "{\"tab\":$((front - 1))}" >/dev/null; sleep 0.4
A set_query --args '{"text":"select id from dbo.big where id < 4"}' >/dev/null; sleep 0.3
A run --args '{"mode":"all"}' >/dev/null
for _ in $(seq 40); do sleep 0.25; [ "$(state '(t["run"] or {}).get("state")')" = done ] && break; done
seen main "name=column id" >/dev/null
click main "name=column id" rclick 40
click main "name^=Pin to dashboard"
click main "name=Pin;role=button"; sleep 0.6
check "A pinned result goes to its window, and the query stays in front" "$(seen dashboard 'name=tile 3') $(state 't["kind"]') $(state 'd["dialog"]')" "1 query none"
A activate_tab --args "{\"tab\":$front}" >/dev/null; sleep 0.4

# ---- back
win -Title "Dashboard" -Do move -X 200 -Y 140 -W 940 -H 620 >/dev/null; sleep 0.8
place=$(win -Title "Dashboard")
win -Title "Dashboard" -Do close >/dev/null; sleep 1
check "Closing the window brings the dashboard back" "$(win -Title "Dashboard") $(seen main 'name=tile 2 grid')" "none 1"
click main "name=dashboard title"; A press --args '{"key":"end"}' >/dev/null; A press --args '{"key":"y"}' >/dev/null; sleep 0.4
check "The title box works in the main window again" "$(dash 'd["title"]')" Salesxy
command view.pop_out_dashboard 1.5
check "It opens where it was" "$(win -Title "Dashboard")" "$place"
click main "name=bring back"; sleep 0.6
check "Bring back closes the window" "$(win -Title "Dashboard") $(seen main 'name=tile 2 grid')" "none 1"
command view.pop_out_dashboard 1.5
A close_tab --args '{"force":true}' >/dev/null; sleep 1
check "Closing the tab closes its window" "$(win -Title "Dashboard")" none

rm -f "$file"
echo "$fails failed"
exit $((fails > 0))
