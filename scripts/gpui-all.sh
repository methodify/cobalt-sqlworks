#!/usr/bin/env bash
# Run every GPUI check script, each on a fresh test copy, three copies at a time.
# Needs a dev build (target/debug/cobalt.exe, target/debug/cobalt-uia.exe) and what the scripts
# need; pass the SQL password in COBALT_PASSWORD. Each script's output goes to
# target/gpui-checks/<script>.log. Prints the failures and a line per script, and exits non-zero if
# any script fails. It stops only the copies it started.
# The scripts that use the clipboard share a lane, so they never run at the same time.
set -u
cd "$(dirname "$0")/.."
: "${COBALT_PASSWORD:?set COBALT_PASSWORD}"
logs=target/gpui-checks; rm -rf "$logs"; mkdir -p "$logs"

alive() { tasklist //FI "PID eq $1" //NH 2>/dev/null | grep -qi cobalt; }
lane() { # slot, then groups of scripts; a group shares one copy
  export COBALT_SLOT="$1" COBALT_PIPE="cobalt.test.$1"; shift
  local group pid s t0
  for group in "$@"; do
    pid=$(bash scripts/uia/fresh.sh)
    for _ in $(seq 60); do uipilot --pipe "$COBALT_PIPE" invoke state --quiet >/dev/null 2>&1 && break; sleep 0.25; done
    sleep 1
    for s in $group; do
      t0=$SECONDS
      bash "scripts/gpui-$s.sh" >"$logs/$s.log" 2>&1
      echo "exit $? after $((SECONDS - t0)) s" >>"$logs/$s.log"
    done
    alive "$pid" && taskkill //PID "$pid" //F >/dev/null
    for _ in $(seq 20); do alive "$pid" || break; sleep 0.3; done
  done
}
lane a editor messages plan feedback quack bacpac &
lane b uipilot "keys pointer dialogs ssh azure kusto" dacpac transfer querystore popresults popdash screenreader &
lane c themes results local notebook guard settings agents imports popout &
wait

bad=0
for s in uipilot keys pointer dialogs ssh azure kusto quack dacpac transfer querystore bacpac editor notebook local guard settings agents imports popout popresults popdash results messages plan feedback themes screenreader; do
  log="$logs/$s.log"
  grep "^FAIL" "$log"
  echo "$s: $(grep -c '^ok' "$log") ok, $(tail -1 "$log")"
  grep -q "^0 failed" "$log" && grep -q "^exit 0 " "$log" || bad=$((bad + 1))
done
echo "$bad scripts failed"
[ "$bad" = 0 ]
