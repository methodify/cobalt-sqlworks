#!/usr/bin/env bash
# Settings that once did nothing (w-9a65): keyword case in completions, reconnecting when a run
# finds its session closed, opening an exported file, and the log level.
# Start a test copy first: bash scripts/uia/fresh.sh (it sets COBALT_NO_OPEN, so nothing opens on
# your desktop; the log file says what would have).
# Needs the Docker SQL Server and a `local` profile.
# Usage: COBALT_PASSWORD=… bash scripts/gpui-settings.sh
set -u
. "$(dirname "$0")/lib.sh"
need_password

log="$home/logs/cobalt.log"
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
check "Lower-case keywords when the setting is off" "$(tab 't["text"]')" "distinct"
set_to editor.uppercase_keywords_on_complete true
complete_word
check "Upper-case keywords when it is on" "$(tab 't["text"]')" "DISTINCT"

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
  password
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

finished
