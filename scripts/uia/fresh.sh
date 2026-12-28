#!/usr/bin/env bash
# Start a test Cobalt beside any running one: its own data folder (COBALT_HOME, dev builds only)
# seeded with your connection library and settings, but no tabs, history, layout or Fabric
# account, so nothing restores or signs in. A dev build opens the agent channel on the
# `cobalt.test` pipe (COBALT_PIPE=cobalt.test for the scripts/agent-*.sh drivers).
# Writes the new process id to target/uia.pid for `--pid`.
# Set COBALT_SLOT=<name> for a copy with its own pipe (cobalt.test.<name>), data folder and pid file
# (target/uia-<name>.pid), so several can run at once (scripts/gpui-all.sh).
# Usage: scripts/uia/fresh.sh [exe]   (default target/debug/cobalt.exe)
set -eu
cd "$(dirname "$0")/../.."
exe="${1:-target/debug/cobalt.exe}"
slot="${COBALT_SLOT:-}"
tag="uia${slot:+-$slot}"
home="$PWD/target/uia-home${slot:+-$slot}"
src="$APPDATA/Cobalt/Cobalt SQL Works"
# a copy that has only now been stopped can still hold its files
for _ in $(seq 30); do rm -rf "$home" 2>/dev/null; [ -e "$home" ] || break; sleep 0.5; done
mkdir -p "$home/config" "$home/data"
cp "$src/config/settings.toml" "$home/config/" 2>/dev/null || true
cp "$src/config/snippets.toml" "$home/config/" 2>/dev/null || true
if [ -f "$src/data/cobalt.db" ]; then
  python -I - "$src/data/cobalt.db" "$home/data/cobalt.db" <<'PY'
import sqlite3, sys
src = sqlite3.connect(f"file:{sys.argv[1]}?mode=ro", uri=True)
dst = sqlite3.connect(sys.argv[2])
src.backup(dst)
for t in ["tab_snapshots", "history", "fabric_cache", "fabric_recent", "fabric_pins", "catalog_cache", "recent_connections"]:
    dst.execute(f"DELETE FROM {t}")
dst.execute("DELETE FROM kv WHERE key IN ('layout', 'window', 'window.plan', 'window.cell', 'fabric.account_profile')")
dst.commit()
PY
fi
home_w=$(cygpath -w "$home"); exe_w=$(cygpath -w "$PWD/$exe"); log_w=$(cygpath -w "$PWD/target")
powershell -NoProfile -Command "\$env:COBALT_HOME='$home_w'; \$env:COBALT_AGENT='1'; \$env:COBALT_NO_OPEN='1'; \$env:COBALT_AGENT_PIPE='cobalt.test${slot:+.$slot}'; (Start-Process -FilePath '$exe_w' -PassThru -RedirectStandardOutput '$log_w\\${tag}_out.log' -RedirectStandardError '$log_w\\${tag}_err.log').Id | Out-File -Encoding ascii '$log_w\\$tag.pid'" </dev/null >/dev/null 2>&1
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/uia/size.ps1 -ProcessId "$(tr -d '\r\n' < "target/$tag.pid")" </dev/null >/dev/null 2>&1 || true
tr -d '\r\n' < "target/$tag.pid"
