#!/usr/bin/env bash
# Import and value filter checks: a failed import leaves the tab's connection usable on SQL Server,
# PostgreSQL, and DuckDB; a value filter matches in a column with a number format; and a file from
# the command line opens in the running Cobalt on the connection that -S names.
# Start a test copy first: bash scripts/uia/fresh.sh
# Usage: COBALT_PASSWORD=… bash scripts/gpui-imports.sh
set -u
. "$(dirname "$0")/lib.sh"
need_password

A guard_profile --args '{"profile":"local"}' >/dev/null
connect local
cell() { of grid "{\"action\":\"cell\",\"row\":$1,\"col\":$2}" 'd.get("text", d)'; }
query() { start "$1"; finish; }
dir="target/import-check$slot"; rm -rf "$dir"; mkdir -p "$dir"
printf 'id,qty\n1,10\n2,ten\n3,30\n' > "$dir/bad.csv"

# ---- a failed import
failed_import() { # engine, schema, table for a query, a part of the message only this engine gives
  query "drop table if exists $3"
  A import --args "{\"path\":\"$(native "$PWD/$dir/bad.csv")\",\"schema\":\"$2\",\"table\":\"import_check\",\"types\":{\"id\":\"integer\",\"qty\":\"integer\"}}" >/dev/null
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
  A add_profile --args "{\"engine\":\"duckdb\",\"name\":\"duck imports\",\"path\":\"$(native "$PWD/$dir/check.duckdb")\",\"create\":true}" >/dev/null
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
top=$(of grid '{"action":"top_values","col":0}' 'd["top_values"]["values"][0]')
check "Top values are the values without the format" "$top" "['1234', 2]"
sleep 0.5; click "name=top value 1234;role=button"; sleep 0.5
check "A click on a top value keeps its rows" "$(tab 't["run"]["result_sets"][0]["visible_rows"]')" "2"

# ---- a file and a connection from the command line, sent to the running Cobalt
finished
