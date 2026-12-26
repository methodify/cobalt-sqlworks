#!/usr/bin/env bash
# Messages pane checks for the GPUI Cobalt: go to a message's line, the statistics table, copy all,
# selecting text, following a live run, an export's folder button, and the empty pane.
# Start a test copy first: bash scripts/uia/fresh.sh
# Needs the Docker SQL Server and a `local` profile.
# Usage: COBALT_PASSWORD=… bash scripts/gpui-messages.sh
set -u
cd "$(dirname "$0")/.."
pipe="${COBALT_PIPE:-cobalt.test}"
pw="${COBALT_PASSWORD:?set COBALT_PASSWORD}"
pid=$(tr -d '\r\n' < "target/uia${COBALT_SLOT:+-$COBALT_SLOT}.pid")
fails=0

A() { egui-agent-cli --pipe "$pipe" invoke "$@" --quiet; }
uia() { target/debug/cobalt-uia.exe --pid "$pid" "$@"; }
names() { uia find "$1" | python -c 'import json,sys; [print(e["name"]) for e in json.load(sys.stdin).get("elements", [])]' | tr -d '\r'; }
count() { uia find "$1" | python -c 'import json,sys; print(json.load(sys.stdin).get("count", 0))'; }
# how many match, once some do: on a busy computer a view can take a moment to show
seen() { for _ in $(seq 25); do [ "$(count "$1")" != 0 ] && break; sleep 0.2; done; count "$1"; }
# a value of the active tab (an expression over `t`)
tab() { A state | python -c 'import json,sys; d=json.load(sys.stdin)["invoked"]["result"]; t=d["tabs"][d["active_tab"]]; print(eval(sys.argv[1]))' "$1"; }
# the middle of an element, in screen pixels
centre() { uia find "$1" | python -c 'import json,sys
r = json.load(sys.stdin)["elements"][0]["rect"]
print(r[0] + r[2] // 2, r[1] + r[3] // 2)' | tr -d '\r'; }
pointer() { A pointer --args "$1" >/dev/null; sleep 0.4; }
# through the agent channel, not the desktop's mouse, so a locked screen does not matter
click() {
  local cx cy
  for _ in $(seq 20); do read -r cx cy < <(centre "$1" 2>/dev/null); [ -n "${cy:-}" ] && break; sleep 0.2; done
  if [ -n "${cy:-}" ]; then pointer "{\"action\":\"click\",\"x\":$cx,\"y\":$cy,\"screen\":true}"; else echo "  (nothing matches $1)"; fi
}
check() { # name, got, want
  if [ "$2" = "$3" ]; then echo "ok    $1"; else echo "FAIL  $1 (got '$2', want '$3')"; fails=$((fails + 1)); fi
}
connect() { # profile
  A connect --args "{\"profile\":\"$1\"}" >/dev/null
  for _ in $(seq 40); do
    sleep 0.3
    [ "$(tab 'isinstance(t["connection"], dict) and "failed" in t["connection"]')" = "True" ] && break
    [ "$(tab 'd["dialog"]')" = "password" ] && A password --args "$(python -c 'import json,sys; print(json.dumps({"password": sys.argv[1]}))' "$pw")" >/dev/null
    [ "$(tab 'isinstance(t["connection"], dict) and "engine" in t["connection"]')" = "True" ] && return
  done
  echo "  (no connection to $1)"
}
clip() { powershell -NoProfile -Command 'Get-Clipboard -Raw' | tr -d '\r'; }
start() { # sql, run arguments
  A set_query --args "$(python -c 'import json,sys; print(json.dumps({"text": sys.argv[1]}))' "$1")" >/dev/null; sleep 0.2
  A run --args "${2:-{\"mode\":\"all\"\}}" >/dev/null
}
finish() {
  for _ in $(seq 80); do
    sleep 0.25
    case "$(tab '(t["run"] or {}).get("state", "none")')" in running|cancelling|none) ;; *) break ;; esac
  done
}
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
read -r x y w < <(uia find "name^=message, line 1: first" | python -c 'import json,sys
r = json.load(sys.stdin)["elements"][0]["rect"]
print(r[0], r[1] + r[3] // 2, r[2])' | tr -d '\r')
pointer "{\"action\":\"drag\",\"x\":$((x + 1)),\"y\":$y,\"x2\":$((x + 200)),\"y2\":$y,\"screen\":true}"
A press --args '{"key":"C","ctrl":true}' >/dev/null; sleep 0.4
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
in_view() { uia find "$1" | python -c 'import json,sys
pane, e = json.loads(sys.argv[1]), json.load(sys.stdin)["elements"]
print(bool(e) and e[0]["rect"][3] > 0 and e[0]["rect"][1] >= pane[1] and e[0]["rect"][1] < pane[1] + pane[3])' "$(uia find 'name=messages;role=list' | python -c 'import json,sys; print(json.load(sys.stdin)["elements"][0]["rect"])')"; }
check "A live run's last message is in view" "$(in_view 'name~=step 60 of 60')" "True"
check "Its first has scrolled away" "$(in_view 'name~=step 1 of 60')" "False"

start $'declare @i int = 0;\nwhile @i < 60 begin\n  set @i += 1;\n  raiserror(\'step %d of 60\', 0, 1, @i) with nowait;\n  waitfor delay \'00:00:00.05\';\nend'
messages
read -r x y < <(centre "name=messages;role=list")
pointer "{\"action\":\"wheel\",\"x\":$x,\"y\":$y,\"dy\":500,\"screen\":true}"
finish; sleep 0.4
check "Scrolling up to read stops that" "$(in_view 'name~=step 1 of 60')" "True"

# ---- run to a file: the message has a button for its folder
out="$(cygpath -m "$PWD/target/gpui-messages.csv")"; rm -f "$out"
start 'select top 20 name from sys.objects'; finish
A run_to_export --args "{\"path\":\"$out\",\"format\":\"csv\"}" >/dev/null
for _ in $(seq 20); do sleep 0.3; [ -s "$out" ] && break; done
sleep 0.5; messages
check "An export's message opens its folder" "$(seen 'name=open export folder')" "1"

echo "$fails failed"
exit $((fails > 0))
