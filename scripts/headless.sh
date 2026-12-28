#!/usr/bin/env bash
# Run check scripts against a dev Cobalt with no display, on Linux. Each script gets a fresh copy:
# its own data folder, a connection named `local`, and the agent channel on its own pipe.
# Needs `cargo build -p cobalt-gpui --features agent`, `uipilot`, and a SQL Server on
# localhost:1433 with tests/seed.sql, whose sa password is in COBALT_PASSWORD.
# The app's output is in target/headless-<script>.log.
# Only scripts that use uipilot alone can run here: no cobalt-uia, PowerShell, or taskkill.
# Usage: COBALT_PASSWORD=… bash scripts/headless.sh <script>…   (uipilot = scripts/gpui-uipilot.sh)
set -u
cd "$(dirname "$0")/.."
: "${COBALT_PASSWORD:?set COBALT_PASSWORD}"
[ "$(uname)" = Linux ] || { echo "GPUI runs without a display on Linux only"; exit 2; }
export COBALT_SLOT=headless COBALT_PIPE=cobalt.test.headless
home="$PWD/target/uia-home-headless" # where the scripts look, by the slot's name
app=
trap '[ -n "$app" ] && kill $app 2>/dev/null' EXIT

A() { timeout 20 uipilot --pipe "$COBALT_PIPE" invoke "$@" --quiet; }
start() { # log
  rm -rf "$home"; mkdir -p "$home"
  COBALT_HOME="$home" COBALT_AGENT=1 COBALT_HEADLESS=1 COBALT_NO_OPEN=1 COBALT_WINDOW=1400x900 COBALT_AGENT_PIPE=$COBALT_PIPE \
    target/debug/cobalt >"$1" 2>&1 &
  app=$!
  for _ in $(seq 120); do
    kill -0 $app 2>/dev/null || return 1
    A state >/dev/null 2>&1 && { A add_profile --args '{"name":"local","server":"localhost","user":"sa"}' >/dev/null; return; }
    sleep 0.5
  done
  return 1
}

bad=0
for s in "$@"; do
  echo "== $s"; t0=$SECONDS; log="target/headless-$s.log"
  if start "$log"; then
    bash "scripts/gpui-$s.sh"; code=$?
    kill -0 $app 2>/dev/null || { echo "FAIL  Cobalt stopped during $s"; code=1; }
  else
    echo "FAIL  Cobalt did not start"; code=1
  fi
  [ $code = 0 ] || { bad=$((bad + 1)); echo "-- the end of $log"; grep -v "a11y\|text_system" "$log" | tail -n 60; }
  kill $app 2>/dev/null; wait $app 2>/dev/null; app=
  echo "$s took $((SECONDS - t0)) s"
done
echo "$bad scripts failed"
[ $bad = 0 ]
