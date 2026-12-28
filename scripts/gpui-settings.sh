#!/usr/bin/env bash
# Settings that once did nothing (w-9a65): keyword case in completions, reconnecting when a run
# finds its session closed, opening an exported file, and the log level.
# Start a test copy first: bash scripts/uia/fresh.sh (it sets COBALT_NO_OPEN, so nothing opens on
# your desktop; the log file says what would have).
# Needs the Docker SQL Server and a `local` profile.
# Usage: COBALT_PASSWORD=… bash scripts/gpui-settings.sh
set -u
cd "$(dirname "$0")/.."
pipe="${COBALT_PIPE:-cobalt.test}"
pw="${COBALT_PASSWORD:?set COBALT_PASSWORD}"
fails=0

A() { uipilot --pipe "$pipe" invoke "$@" --quiet; }
key() { A press --args "$1" >/dev/null; sleep 0.4; }
# a value of the active tab (an expression over `t`)
tab() { A state | python -c 'import json,sys; d=json.load(sys.stdin)["invoked"]["result"]; t=d["tabs"][d["active_tab"]]; print(eval(sys.argv[1]))' "$1"; }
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

home="target/uia-home${COBALT_SLOT:+-$COBALT_SLOT}"
log="$home/logs/cobalt.log"
set_to() { A settings --args "{\"set\":{\"$1\":$2}}" >/dev/null; sleep 0.6; }
text() { tab 't["text"].strip()'; }
said() { A messages | grep -c "$1"; }
state() { tab '(t["run"] or {}).get("state")'; }
connected() { tab 'isinstance(t["connection"], dict) and "engine" in t["connection"]'; }
logged() { grep -c "$1" "$log"; }

# ---- keyword case
complete_word() {
  key '{"key":"N","ctrl":true}'
  A type_text --args '{"text":"distin"}' >/dev/null; sleep 0.8
  key '{"key":"Tab"}'
}
set_to editor.uppercase_keywords_on_complete false
complete_word
check "Lower-case keywords when the setting is off" "$(text)" "distinct"
set_to editor.uppercase_keywords_on_complete true
complete_word
check "Upper-case keywords when it is on" "$(text)" "DISTINCT"

# ---- log level
check "The log file starts with the app" "$([ "$(logged 'Cobalt started')" -ge 1 ] && echo yes)" "yes"
set_to advanced.log_level '"warn"'
info() { grep -cE " (INFO|DEBUG) " "$log"; }
before=$(info)
connect local
check "At warn, connecting logs no details" "$(($(info) - before))" "0"
set_to advanced.log_level '"debug"'
connect local
check "At debug, connecting logs its details" "$([ "$(logged 'DEBUG cobalt_driver.*connecting')" -ge 1 ] && echo yes)" "yes"
set_to advanced.log_level '"info"'

# ---- reconnect
start "select 1 as a"; finish
set_to connections.reconnect_on_run false
A break_connection >/dev/null; sleep 0.3
start "select 2 as b"; finish; sleep 0.5
check "With reconnecting off, the run stops" "$(state) $(connected)" "failed False"
check "... and says why" "$(said 'Run again to open a new session')" "1"
start "select 3 as c"; sleep 0.5
# the test copy has no saved password, so it asks for one again
if [ "$(tab 'd["dialog"]')" = "password" ]; then
  key '{"key":"Escape"}'
  check "Cancelling the password leaves the tab disconnected" "$(tab 't["connection"]')" "disconnected"
  start "select 3 as c"; sleep 0.5
  A password --args "$(python -c 'import json,sys; print(json.dumps({"password": sys.argv[1]}))' "$pw")" >/dev/null
fi
for _ in $(seq 20); do sleep 0.3; [ "$(state)" = "done" ] && break; done
check "Running again opens a new session" "$(state) $(connected)" "done True"
set_to connections.reconnect_on_run true
A break_connection >/dev/null; sleep 0.3
start "select 4 as d"; finish; sleep 0.5
check "With it on, the run reconnects by itself" "$(state) $(said 'reconnected to')" "done 1"

# ---- open after save
out="$(cygpath -m "$PWD/$home" 2>/dev/null || echo "$PWD/$home")/settings-check"
save() { # file name
  rm -f "$out-$1"
  A export --args "{\"format\":\"csv\",\"path\":\"$out-$1\"}" >/dev/null
  for _ in $(seq 20); do sleep 0.3; [ -s "$out-$1" ] && break; done
  sleep 0.6
  key '{"key":"Escape"}'
}
set_to export.open_after_save false
save a.csv
check "An export stays closed when the setting is off" "$([ -s "$out-a.csv" ] && echo saved) $(logged 'opening the exported file.*a.csv')" "saved 0"
set_to export.open_after_save true
save b.csv
check "It opens when the setting is on" "$([ -s "$out-b.csv" ] && echo saved) $(logged 'opening the exported file.*b.csv')" "saved 1"
A run_to_export --args "{\"format\":\"csv\",\"path\":\"$out-c.csv\"}" >/dev/null; finish; sleep 1
check "... and so does a run to a file" "$(logged 'opening the exported file.*c.csv')" "1"
set_to export.open_after_save false

echo "$fails failed"
exit $((fails > 0))
