#!/usr/bin/env bash
# Run check scripts against a dev Cobalt with no display, on Linux: a fresh data folder, a
# connection named `local`, and the agent channel on its own pipe. The app stops at the end.
# Needs `cargo build -p cobalt-gpui --features agent`, `uipilot`, and a SQL Server on
# localhost:1433 whose sa password is in COBALT_PASSWORD. The app's log is target/headless.log.
# Only scripts that use uipilot alone can run here: no cobalt-uia, PowerShell, or taskkill.
# Usage: COBALT_PASSWORD=… bash scripts/headless.sh <script>…   (uipilot = scripts/gpui-uipilot.sh)
set -u
cd "$(dirname "$0")/.."
: "${COBALT_PASSWORD:?set COBALT_PASSWORD}"
[ "$(uname)" = Linux ] || { echo "GPUI runs without a display on Linux only"; exit 2; }
export COBALT_PIPE=cobalt.headless
home="$PWD/target/headless-home"; rm -rf "$home"; mkdir -p "$home"
COBALT_HOME="$home" COBALT_AGENT=1 COBALT_HEADLESS=1 COBALT_NO_OPEN=1 COBALT_WINDOW=1400x900 COBALT_AGENT_PIPE=$COBALT_PIPE \
  target/debug/cobalt >target/headless.log 2>&1 &
app=$!
trap 'kill $app 2>/dev/null' EXIT

A() { timeout 20 uipilot --pipe "$COBALT_PIPE" invoke "$@" --quiet; }
up=no
for _ in $(seq 120); do
  kill -0 $app 2>/dev/null || break
  A state >/dev/null 2>&1 && { up=yes; break; }
  sleep 0.5
done
[ $up = yes ] || { echo "FAIL  Cobalt did not start"; tail -n 40 target/headless.log; exit 1; }
# the server can still be starting
for _ in $(seq 60); do (exec 3<>/dev/tcp/127.0.0.1/1433) 2>/dev/null && break; sleep 1; done
A add_profile --args '{"name":"local","server":"localhost","user":"sa"}' >/dev/null

bad=0
for s in "$@"; do
  echo "== $s"
  bash "scripts/gpui-$s.sh" || bad=$((bad + 1))
done
kill -0 $app 2>/dev/null || { echo "FAIL  Cobalt stopped during the checks"; bad=$((bad + 1)); }
echo "$bad scripts failed"
[ $bad = 0 ]
