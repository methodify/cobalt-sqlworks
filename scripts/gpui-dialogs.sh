#!/usr/bin/env bash
# Dialog checks for the GPUI Cobalt: a modal takes the pointer from the window behind it, and
# Escape or a click outside closes it; floating windows close on Escape; the run history stays
# in reach when the run in view has no result set. Input goes through the agent pipe
# (`pointer`, `press`), so it runs while Windows refuses OS input.
# Start a test copy first: bash scripts/uia/fresh.sh
# Usage: COBALT_PASSWORD=… bash scripts/gpui-dialogs.sh
set -u
. "$(dirname "$0")/lib.sh"
need_password

# a point in the window just left of the element a selector matches (outside a dialog)
click_outside() {
  local x y w h; read -r x y w h < <(rect "$1")
  h=$((h / 2 < 40 ? h / 2 : 40)); x=$((x > 65 ? x - 60 : 5)); pointer "{\"action\":\"click\",\"x\":$x,\"y\":$((y + h))}"
}
esc='{"key":"Escape"}'

dialog='name=Execution options for this tab'

# a modal: the window behind takes no clicks, a click outside and Escape close it
cmd query.options
check "Execution options opens" "$(count "$dialog")" "1"
click "$dialog"
check "A click inside keeps it open" "$(count "$dialog")" "1"
click_outside "$dialog"
check "A click outside closes it" "$(count "$dialog")" "0"
cmd query.options
key "$esc"
check "Escape closes it" "$(count "$dialog")" "0"

cmd view.settings
check "Settings opens" "$(count 'name=Settings;role=window')" "1"
click_outside 'name=Settings;role=window'
check "A click outside closes Settings" "$(count 'name=Settings;role=window')" "0"
cmd view.palette
check "The palette opens" "$(count 'name=Command palette')" "1"
click_outside 'name=Command palette'
check "A click outside closes the palette" "$(count 'name=Command palette')" "0"
cmd help.about
check "About opens" "$(count 'name~=About Cobalt;role=window')" "1"
key "$esc"
check "Escape closes About" "$(count 'name~=About Cobalt;role=window')" "0"
cmd help.about
click_outside 'name~=About Cobalt;role=window'
check "A click outside closes About" "$(count 'name~=About Cobalt;role=window')" "0"

# floating result windows close on Escape, also after a click elsewhere
connect local cobalt_test
# an estimated plan: a run whose only result set is the plan, so the grid has nothing to show
text "SELECT TOP 5 id, category FROM dbo.big ORDER BY id"
A run --args '{"mode":"estimated_plan"}' >/dev/null; finish
A run >/dev/null; finish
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
click_outside 'name=Filter: category;role=window'
check "A click outside closes it" "$(count 'name=Filter: category;role=window')" "0"

# a run with no result set keeps the history
click "name=results tab Results"
click "name=run past 0"
check "The plan-only run is in view" "$(count 'name=0 rows;role=statusbar')" "1"
check "…and the history is still there" "$(count 'name=run past 0')" "1"
click "name=run past 0"
check "A click goes back to the other run" "$(count 'name=5 rows;role=statusbar')" "1"

# a long form keeps what you typed: a click outside does nothing; Escape asks once it changed
dlg() { tab "print(d['dialog'])"; }
ask='name=Discard your changes?;role=window'
cmd connection.new
check "New connection opens" "$(dlg)" "connection"
click_outside "name=New connection;role=window"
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
UI_PICK=last click "name=Cancel;role=button"
check "Cancel closes it without asking" "$(dlg)" "none"

# Alt and a button's letter
cmd file.new_query
text "select 1"
key '{"key":"W","ctrl":true}'
key '{"key":"N"}'
check "A letter alone doesn't answer Unsaved changes" "$(dlg)" "confirm_close"
key '{"key":"C","alt":true}'
check "Alt+C cancels" "$(dlg)" "none"
n=$(tab 'print(len(d["tabs"]))')
key '{"key":"W","ctrl":true}'
key '{"key":"N","alt":true}'
check "Alt+N closes without saving" "$(dlg) $((n - $(tab 'print(len(d["tabs"]))')))" "none 1"

finished
