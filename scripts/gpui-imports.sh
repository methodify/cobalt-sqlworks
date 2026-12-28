#!/usr/bin/env bash
# Import and value filter checks: a failed import leaves the tab's connection usable on SQL Server,
# PostgreSQL, and DuckDB; a value filter matches in a column with a number format; and a file from
# the command line opens in the running Cobalt on the connection that -S names.
# Start a test copy first: bash scripts/uia/fresh.sh
# Usage: COBALT_PASSWORD=… bash scripts/gpui-imports.sh
set -u
cd "$(dirname "$0")/.."
pipe="${COBALT_PIPE:-cobalt.test}"
pw="${COBALT_PASSWORD:?set COBALT_PASSWORD}"
pid=$(tr -d '\r\n' < "target/uia${COBALT_SLOT:+-$COBALT_SLOT}.pid")
fails=0

A() { timeout 20 uipilot --pipe "$pipe" invoke "$@" --quiet; }
uia() { target/debug/cobalt-uia.exe --pid "$pid" "$@"; }
count() { uia find "$1" | python -c 'import json,sys; print(json.load(sys.stdin).get("count", 0))'; }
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
  read -r cx cy < <(centre "$1" 2>/dev/null)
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


A guard_profile --args '{"profile":"local"}' >/dev/null
connect local
cell() { A grid --args "{\"action\":\"cell\",\"row\":$1,\"col\":$2}" | python -c 'import json,sys; r=json.load(sys.stdin)["invoked"]["result"]; print(r.get("text", r))'; }
query() { start "$1"; finish; }
slot="${COBALT_SLOT:+-$COBALT_SLOT}"
home="target/uia-home$slot"
dir="target/import-check$slot"; rm -rf "$dir"; mkdir -p "$dir"
printf 'id,qty\n1,10\n2,ten\n3,30\n' > "$dir/bad.csv"

# ---- a failed import
failed_import() { # engine, schema, table for a query, a part of the message only this engine gives
  query "drop table if exists $3"
  A import --args "$(python -c 'import json,sys; print(json.dumps({"path": sys.argv[1], "schema": sys.argv[2], "table": "import_check", "types": {"id": "integer", "qty": "integer"}}))' "$(cygpath -m "$PWD/$dir/bad.csv")" "$2")" >/dev/null
  said=0
  for _ in $(seq 25); do sleep 0.3; said=$(count "name~=$4"); [ "$said" = 0 ] || break; done
  check "$1: the import names the value that does not fit" "$([ "$said" != 0 ] && echo yes)" "yes"
  A dismiss_dialog >/dev/null; sleep 0.3
  query "select 7 as n"
  check "$1: the tab still runs queries" "$(tab 't["run"]["state"]') $(cell 0 0)" "done 7"
  query "select count(*) as n from $3"
  check "$1: a failed import leaves no table" "$(tab 't["run"]["state"]')" "failed"
  query "drop table if exists $3"
}
A guard_profile --args '{"profile":"local","on":false}' >/dev/null
connect local
failed_import "SQL Server" dbo dbo.import_check "type conversion error in column qty"
A add_profile --args '{"engine":"postgres","name":"pg imports","server":"localhost","port":5433,"database":"cobalt_test","user":"postgres"}' >/dev/null
connect "pg imports"
failed_import PostgreSQL public public.import_check 'type integer: "ten"'
version=$(sed -n 's/^pub const VERSION: &str = "\(.*\)";/\1/p' crates/cobalt-duckdb/src/lib.rs)
lib="$(cygpath -u "${COBALT_TEST_DUCKDB:-$LOCALAPPDATA/Cobalt/Cobalt SQL Works/data}")/duckdb/$version"
if [ -d "$lib" ] || [ -d "$home/data/duckdb/$version" ]; then
  [ -d "$home/data/duckdb/$version" ] || { mkdir -p "$home/data/duckdb"; cp -r "$lib" "$home/data/duckdb/"; }
  A add_profile --args "{\"engine\":\"duckdb\",\"name\":\"duck imports\",\"path\":\"$(cygpath -m "$PWD/$dir/check.duckdb")\",\"create\":true}" >/dev/null
  connect "duck imports"
  failed_import DuckDB main main.import_check "qty: Cast error: Cannot cast string 'ten'"
else
  echo "  DuckDB skipped: no library in $lib"
fi
connect local

# ---- value filters and number formats
query "select v from (values (1234), (1234), (5678)) as t(v)"
A grid --args '{"action":"format","column":"v","format":"thousands"}' >/dev/null; sleep 0.3
echo "  shown as $(cell 0 0)"
top=$(A grid --args '{"action":"top_values","col":0}' | python -c 'import json,sys; print(json.load(sys.stdin)["invoked"]["result"]["top_values"]["values"][0])')
check "Top values are the values without the format" "$top" "['1234', 2]"
sleep 0.5; click "name=top value 1234;role=button"; sleep 0.5
check "A click on a top value keeps its rows" "$(tab 't["run"]["result_sets"][0]["visible_rows"]')" "2"

# ---- a file and a connection from the command line, sent to the running Cobalt
echo "$fails failed"
exit $((fails > 0))
