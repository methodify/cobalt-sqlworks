#!/usr/bin/env bash
# A dashboard in a window of its own (docs/design/pop_out_windows.md, slice C): its tiles refresh there
# with another tab in front, its toolbar and keys work, and it goes back.
# Start a test copy first: bash scripts/uia/fresh.sh
# Usage: COBALT_PASSWORD=… bash scripts/gpui-popdash.sh
set -u
. "$(dirname "$0")/lib.sh"
need_password
file="target/popdash$slot.cobalt-dash.json"
rm -f "$file"
# in: "main" or "dashboard", the window to look in
within() { # window, a ui.py verb and its arguments
  local t="Cobalt SQL Works"; case "$1" in dashboard) t="Dashboard ·" ;; esac; shift; UI_WINDOW="$t" ui "$@"
}
count() { within "$1" count "$2"; }
seen() { within "$1" seen "$2"; }
click() { within "$1" click "$2" 2>&1; sleep 0.6; }
win() { powershell -NoProfile -ExecutionPolicy Bypass -File scripts/uia/window.ps1 -ProcessId "$pid" "$@" </dev/null | tr -d '\r'; }
dash() { of dashboard '{"action":"state"}' "$1"; }
tile() { # title, kind, seconds, sql
  A dashboard --args "{\"action\":\"add_tile\",\"profile\":\"local\",\"database\":\"cobalt_test\",\"title\":$(quoted "$1"),\"kind\":\"$2\",\"interval_secs\":$3,\"sql\":$(quoted "$4")}" >/dev/null
}
value() { within dashboard el 'name^=tile 1 value' 'e["name"]'; }
key() { A press --args "{\"window\":\"dashboard\",\"key\":\"$1\"${2:+,$2}}" >/dev/null; sleep 0.35; }
ages() { dash '" ".join(str(t["age_secs"]) for t in d["tiles"])'; }
drawn() { for _ in $(seq 40); do [ "$(dash 'all(t["run"] == "done" for t in d["tiles"])')" = True ] && break; sleep 0.25; done; }

connect local cobalt_test

# ---- out
cmd view.pop_out_dashboard
check "Without a dashboard, no window opens" "$(win -Title "Dashboard")" none
A dashboard --args '{"action":"new","title":"Sales"}' >/dev/null
tile Clock number 3 "select convert(varchar(12), sysdatetime(), 114) as now"
tile Rows grid 0 "select id, note from dbo.big where id < 9"
tile Amounts chart 0 "select id, amount from dbo.big where id < 9"
drawn
sleep 2.5; A press --args '{"key":"f5"}' >/dev/null; sleep 1; drawn
check "F5 on a dashboard refreshes every tile" "$(dash 'd["tiles"][1]["age_secs"] <= 2 and d["tiles"][2]["age_secs"] <= 2') $(tab 'd["dialog"]')" "True none"
click main "name=pop out dashboard"; sleep 1
check "The dashboard is in its own window" "$(seen dashboard 'name=tile 3') $(count main 'name=tile 3')" "1 0"
check "Its old place says so" "$(count main 'name=In its own window')" 1
check "The grid and the chart are there" "$(seen dashboard 'name=tile 2 grid') $(count dashboard 'role=image')" "1 1"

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
front=$(tab 'd["active_tab"]')
A dashboard --args "{\"action\":\"save\",\"path\":\"$file\"}" >/dev/null; sleep 0.3
click dashboard "name=dashboard columns 2"
cmd file.new_query
before=$(value); sleep 4.5; after=$(value)
check "The clock goes on with another tab in front" "$([ -n "$before" ] && [ -n "$after" ] && [ "$after" != "$before" ] && echo yes) $(tab 't["kind"]')" "yes query"
key s '"ctrl":true'; sleep 0.4
check "Ctrl+S there saves the dashboard, and the tab in front stays" "$(python -c 'import json,sys; print(json.load(open(sys.argv[1]))["columns"])' "$file" | tr -d '\r') $(tab 't["kind"]')" "2 query"
click dashboard "name=tile 2 edit"; sleep 0.5
check "Edit tile asks in the main window, on the dashboard's tab" "$(tab 'd["dialog"] != "none"') $(tab 't["kind"]')" "True dashboard"
A dismiss_dialog >/dev/null; sleep 0.4
click dashboard "name=tile 3 remove"
check "A tile is removed there" "$(count dashboard 'name=tile 3') $(count dashboard 'name=tile 2')" "0 1"

# pin a result to it from a query tab
A activate_tab --args "{\"tab\":$((front - 1))}" >/dev/null; sleep 0.4
A set_query --args '{"text":"select id from dbo.big where id < 4"}' >/dev/null; sleep 0.3
A run --args '{"mode":"all"}' >/dev/null
for _ in $(seq 40); do sleep 0.25; [ "$(tab '(t["run"] or {}).get("state")')" = done ] && break; done
seen main "name=column id" >/dev/null
read -r x y w h < <(rect "name=column id"); pointer "{\"action\":\"rclick\",\"x\":$((x + w / 2)),\"y\":$((y + h / 2 + 40))}"
click main "name^=Pin to dashboard"
click main "name=Pin;role=button"; sleep 0.6
check "A pinned result goes to its window, and the query stays in front" "$(seen dashboard 'name=tile 3') $(tab 't["kind"]') $(tab 'd["dialog"]')" "1 query none"
A activate_tab --args "{\"tab\":$front}" >/dev/null; sleep 0.4

# ---- back
win -Title "Dashboard" -Do move -X 200 -Y 140 -W 940 -H 620 >/dev/null; sleep 0.8
place=$(win -Title "Dashboard")
win -Title "Dashboard" -Do close >/dev/null; sleep 1
check "Closing the window brings the dashboard back" "$(win -Title "Dashboard") $(seen main 'name=tile 2 grid')" "none 1"
click main "name=dashboard title"; A press --args '{"key":"end"}' >/dev/null; A press --args '{"key":"y"}' >/dev/null; sleep 0.4
check "The title box works in the main window again" "$(dash 'd["title"]')" Salesxy
cmd view.pop_out_dashboard 1.5
check "It opens where it was" "$(win -Title "Dashboard")" "$place"
click main "name=bring back"; sleep 0.6
check "Bring back closes the window" "$(win -Title "Dashboard") $(seen main 'name=tile 2 grid')" "none 1"
cmd view.pop_out_dashboard 1.5
A close_tab --args '{"force":true}' >/dev/null; sleep 1
check "Closing the tab closes its window" "$(win -Title "Dashboard")" none

rm -f "$file"
finished
