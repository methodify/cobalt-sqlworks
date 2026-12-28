#!/usr/bin/env bash
# Messages pane checks for the GPUI Cobalt: go to a message's line, the statistics table, copy all,
# selecting text, following a live run, an export's folder button, and the empty pane.
# Start a test copy first: bash scripts/uia/fresh.sh
# Needs the Docker SQL Server and a `local` profile.
# Usage: COBALT_PASSWORD=… bash scripts/gpui-messages.sh
set -u
. "$(dirname "$0")/lib.sh"
need_password

messages() { click "name=results tab Messages"; }

connect local

# ---- go to line: the error is on line 5, in the second batch
start $'print \'first\';\ngo\n\n\nselect 1/0;\nselect * from no_such_table;\n'
finish; messages
check "An error is marked with its line" "$(count 'name^=message, line 5: Msg 8134')" "1"
click "name^=message, line 5: Msg 8134"
check "A click goes to the line" "$(tab 't["text"][:t["cursor"]].count(chr(10)) + 1')" "5"
click "name^=message, line 1: first"
check "A PRINT goes to its line too" "$(tab 't["text"][:t["cursor"]].count(chr(10)) + 1')" "1"

# ---- copy
click "name=copy all messages"
check "Copy all" "$(clip | grep -cE 'first|Divide by zero|no_such_table')" "3"
read -r x y w h < <(rect "name^=message, line 1: first"); y=$((y + h / 2))
pointer "{\"action\":\"drag\",\"x\":$((x + 1)),\"y\":$y,\"x2\":$((x + 200)),\"y2\":$y}"
key '{"key":"C","ctrl":true}'
check "Drag selects a message's text and Ctrl+C copies it" "$(clip | head -1)" "first"
check "The drag did not move the caret" "$(tab 't["text"][:t["cursor"]].count(chr(10)) + 1')" "1"

# ---- statistics
start $'set statistics io, time on;\nselect count(*) from dbo.big;\nselect max(name) from sys.objects;\nset statistics io, time off;'
finish; messages
check "The statistics table" "$(seen 'name=statistics;role=table')" "1"
check "It has a row for the table read" "$(names 'name^=statistics big: ' | head -1 | grep -cE '[1-9][0-9]* logical reads')" "1"
click "name=messages as text"
check "The messages as text" "$(count 'name=statistics;role=table') $([ "$(count 'name^=message, line;name~=logical reads')" -ge 2 ] && echo yes)" "0 yes"
click "name=statistics table"
check "And back" "$(seen 'name=statistics;role=table')" "1"

# ---- a live run's messages stay in view
start $'declare @i int = 0;\nwhile @i < 60 begin\n  set @i += 1;\n  raiserror(\'step %d of 60\', 0, 1, @i) with nowait;\n  waitfor delay \'00:00:00.05\';\nend'
messages; finish; sleep 0.4
in_view() { # is the element in the pane's box?
  local x y w h px py pw_ ph; read -r px py pw_ ph < <(rect "name=messages;role=list")
  read -r x y w h < <(rect "$1" 2>/dev/null); [ -n "${h:-}" ] && [ "$h" -gt 0 ] && [ "$y" -ge "$py" ] && [ "$y" -lt $((py + ph)) ] && echo True || echo False
}
check "A live run's last message is in view" "$(in_view 'name~=step 60 of 60')" "True"
check "Its first has scrolled away" "$(in_view 'name~=step 1 of 60')" "False"

start $'declare @i int = 0;\nwhile @i < 60 begin\n  set @i += 1;\n  raiserror(\'step %d of 60\', 0, 1, @i) with nowait;\n  waitfor delay \'00:00:00.05\';\nend'
messages
read -r x y < <(centre "name=messages;role=list")
pointer "{\"action\":\"wheel\",\"x\":$x,\"y\":$y,\"dy\":500}"
finish; sleep 0.4
check "Scrolling up to read stops that" "$(in_view 'name~=step 1 of 60')" "True"

# ---- run to a file: the message has a button for its folder
out="$(native "$PWD/target/gpui-messages.csv")"; rm -f "$out"
start 'select top 20 name from sys.objects'; finish
A run_to_export --args "{\"path\":\"$out\",\"format\":\"csv\"}" >/dev/null
for _ in $(seq 20); do sleep 0.3; [ -s "$out" ] && break; done
sleep 0.5; messages
check "An export's message opens its folder" "$(seen 'name=open export folder')" "1"

finished
