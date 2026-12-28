#!/usr/bin/env bash
# Mouse checks for the GPUI Cobalt, through the agent pipe's `pointer` verb: context menus, menu
# items, drag and drop. GPUI dispatches those events itself (hit testing, drags), so this runs even
# while the Windows session is locked, when UI Automation refuses mouse input.
# Start a test copy first: bash scripts/uia/fresh.sh
# Needs the Docker SQL Server (`local` profile, database cobalt_test); pass the password in
# COBALT_PASSWORD. Prints one line per check and exits non-zero if any fails.
set -u
. "$(dirname "$0")/lib.sh"
need_password

ptr() { # action, selector, [selector to drag to]
  if [ "$1" = drag ]; then ui drag "$2" "$3" 2>&1; else ui click "$2" "$1" 2>&1; fi
  sleep 0.8
}

# a second tab: Split right moves the tab, and a group left empty closes
key '{"key":"N","ctrl":true}'
new=$(tab "print(d['tabs'][d['active_tab']]['title'])")
ptr rclick "name^=tab $new"
check "Right-click a tab opens its menu" "$(seen 'role=menuitem;name=Split right')" "1"
# a mouse sends many moves; one alone can arrive before the menu is drawn
for _ in 1 2 3; do ptr hover "role=menuitem;name=Close"; ptr hover "role=menuitem;name=Split right"; sleep 0.8; [ "$(count 'role=tooltip')" = 1 ] && break; done
check "A menu entry says what it does" "$(seen 'role=tooltip')" "1"
ptr click "role=menuitem;name=Split right"
check "Clicking Split right splits the group" "$(tab 'print(len(d["layout"]["groups"]))')" "2"
ptr rclick "name^=tab $new"
ptr click "role=menuitem;name=Close"
check "Close from the tab menu leaves one group" "$(tab 'print(len(d["layout"]["groups"]))')" "1"

ptr rclick "name=server: local"
check "Right-click a server opens its menu" "$([ "$(count 'role=menuitem')" -gt 3 ] && echo yes || echo no)" "yes"
key '{"key":"Escape"}'
check "Escape closes the menu" "$(count 'role=menuitem')" "0"

ptr click "name=server: local"
sleep 1
password
seen "name=database: cobalt_test" 15 >/dev/null
check "Clicking a server connects and lists its databases" "$(count 'name=database: cobalt_test')" "1"
ptr click "name=database: cobalt_test"
seen "name=folder: Tables" 10 >/dev/null
ptr click "name=folder: Tables"
seen "name~=table: " 10 >/dev/null
table=$(el "name~=table: " 'e["name"].split(": ", 1)[1]')
ptr drag "name~=table: " "role=edit;name=editor"
check "Dragging a table into the editor inserts its name" "$(tab "t=d['tabs'][d['active_tab']]['text']; print('yes' if '$table'.split('.')[-1] in t else repr(t))")" "yes"

# a drop lands at the pointer, with the caret somewhere else
dropped="[${table/./].[}]"   # dbo.x goes in as [dbo].[x]
table_at=$(centre "name~=table: ")
drop_at() { pointer "{\"action\":\"drag\",\"x\":${table_at% *},\"y\":${table_at#* },\"x2\":$1,\"y2\":$2}"; }
A set_query --args '{"text":"select * from \nwhere x = 1\n-- end"}' >/dev/null; sleep 0.5
read -r ex ey ew eh < <(rect "role=edit;name=editor")
key '{"key":"End","ctrl":true}'
drop_at $((ex + 400)) $((ey + 12))
check "A name dropped past the end of line 1 goes there" "$(tab "t=d['tabs'][d['active_tab']]; print(t['text'].replace(chr(10), '|') == 'select * from $dropped|where x = 1|-- end', t['cursor'] == 14 + len('$dropped'))")" "True True"
key '{"key":"Z","ctrl":true}'
pointer "{\"action\":\"click\",\"x\":$((ex + 110)),\"y\":$((ey + 12))}"
at=$(tab "print(d['tabs'][d['active_tab']]['cursor'])")
key '{"key":"End","ctrl":true}'
drop_at $((ex + 110)) $((ey + 12))
check "... and inside a line, where a click there puts the caret (column $at); one undo took the first back" "$(tab "t=d['tabs'][d['active_tab']]['text']; s='select * from '; print(0 < $at < len(s) and t.split(chr(10))[0] == s[:$at] + '$dropped' + s[$at:])")" "True"

text "select 1 as a, 2 as b"
A run >/dev/null
sleep 2
key '{"key":"F5"}'
[ "$(tab 'print(d["dialog"])')" = "change_connection" ] && typ "local" && key '{"key":"Enter"}'
password
seen "name=1 rows" 15 >/dev/null
ptr rclick "name=column a"
for _ in $(seq 25); do [ "$(count 'role=menuitem')" -gt 1 ] && break; sleep 0.2; done
check "Right-click a column header opens its menu" "$([ "$(count 'role=menuitem')" -gt 1 ] && echo yes || echo no)" "yes"
key '{"key":"Escape"}'

# a form dialog: Escape cancels, Enter confirms
title() { tab "print(d['tabs'][d['active_tab']]['title'])"; }
before=$(title)
ptr rclick "name^=tab $before"
ptr click "role=menuitem;name=Rename…"
check "Rename… opens the rename dialog" "$(tab 'print(d["dialog"])')" "rename"
key '{"key":"Escape"}'
check "Escape cancels it" "$(tab 'print(d["dialog"])') $(title)" "none $before"
ptr rclick "name^=tab $before"
ptr click "role=menuitem;name=Rename…"
key '{"key":"A","ctrl":true}'
A type_text --args '{"text":"Renamed"}' >/dev/null
sleep 0.5
key '{"key":"Enter"}'
check "Typing and Enter rename the tab" "$(tab 'print(d["dialog"])') $(title)" "none Renamed"

# files held over the window: a line for each says what dropping it does
files() { pointer "{\"action\":\"files\",\"phase\":\"$1\",\"x\":400,\"y\":300,\"paths\":[\"C:/none/data.parquet\",\"C:/none/thing.xyz\"]}"; }
files enter
check "Files over the window say what a drop does" "$(count 'name^=drop data.parquet: Open as a local table') $(count 'name=drop thing.xyz: Not a file Cobalt opens')" "1 1"
files exit
check "... until they leave" "$(count 'name^=drop ')" "0"

finished
