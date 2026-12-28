#!/usr/bin/env bash
# DuckDB server checks: start two DuckDB servers on this computer, connect through the dialog,
# browse, run, and cancel. Nothing here leaves this computer, unless DuckDB's `quack` and `httpfs`
# extensions aren't in target/duckdb-server-test yet: the first run downloads them from DuckDB.
# Start a test copy first: bash scripts/uia/fresh.sh
# Usage: bash scripts/gpui-quack.sh
set -u
. "$(dirname "$0")/lib.sh"
export UI_PICK=last
token="it's-a-test"
root=target/duckdb-server-test
lib="${COBALT_TEST_DUCKDB:-$LOCALAPPDATA/Cobalt/Cobalt SQL Works/data}/duckdb"
version=$(sed -n 's/^pub const VERSION: &str = "\(.*\)";/\1/p' crates/cobalt-duckdb/src/lib.rs)
[ -d "$root/duckdb/$version" ] || { mkdir -p "$root/duckdb"; cp -r "$(cygpath -u "$lib")/$version" "$root/duckdb/" || exit 1; }
cargo +1.100.0 build --offline -q -p cobalt-duckdb --example serve || exit 1
# a server ends when its input closes, so both end with this script
serve() { # port, words
  exec {fd}> >(exec target/debug/examples/serve.exe "$root" "$1" "$token" ${2:-} > "target/quack-$1.log" 2>&1)
  for _ in $(seq 80); do grep -q listening "target/quack-$1.log" 2>/dev/null && return; sleep 0.25; done; echo "FAIL  no server on $1"; exit 1; }
rm -f target/quack-1949?.log
serve 19494; serve 19495 fk

dlg="print(d['dialog'])"
sets="print([(s['rows'], [c['type'] for c in s['columns']]) for s in r.get('result_sets', [])])"

# ---- the connection
data=$home/data; [ -d "$data/duckdb/$version" ] || { mkdir -p "$data/duckdb"; cp -r "$root/duckdb/$version" "$data/duckdb/"; }
cmd connection.new
click "name=Engine"; click "role=menuitem;name~=DuckDB server"
check "The form asks for a server, a port, and a token" "$(count 'name=Server;role=edit') $(count 'name=Port;role=edit') $(count 'name=Token;role=edit') $(count 'name=Password;role=edit') $(count 'name=Database;role=edit') $(count 'name=Authentication') $(count 'name~=coding agents')" "1 1 1 0 0 0 0"
fill Server "quack:localhost:19494"; fill Name quack-check; fill Token "wrong-token"
click "name=Test connection"
# the first connection downloads the extensions
for _ in 1 2 3 4; do [ "$(seen 'name~=refused the token')" = 0 ] || break; done
check "A wrong token is refused" "$(count 'name~=refused the token')" 1
click "name=Token;role=edit"; key '{"key":"A","ctrl":true}'; typ "$token"
click "name=Test connection"
check "The right one connects" "$(seen "name~=$version")" 1
[ -n "${SHOT:-}" ] && shot "$SHOT"
click "name=Save & Connect"; until_is "$dlg" none
[ "$(tab "$dlg")" = password ] && A password --args "{\"password\":\"$token\"}" >/dev/null
until_is "print(t.get('catalog_objects'))" 3
check "The tab connects and loads the catalog" "$(tab "print(t.get('catalog_objects'))")" 3
[ "$(tab "print(t.get('catalog_objects'))")" = 3 ] || { echo "FAIL  Not connected: the rest needs it"; exit 1; }

# ---- run
text "select * from shop.customers order by id; select count(*) from shop.names"
key '{"key":"F5"}'; finish
check "A script shows each result" "$(tab "print(r['state'], [s['rows'] for s in r['result_sets']])")" "done [2, 1]"
text "begin; insert into notes values (1, 'a'); rollback; select * from notes"
key '{"key":"F5"}'; finish
check "A transaction holds, and rolls back" "$(tab "print(r['state'], [s['rows'] for s in r['result_sets']][-1])")" "done 0"
text $'select 1;\n\nselect nope from notes'
key '{"key":"F5"}'; finish
check "An error is the server's, on the script's line" "$(tab "print(r['state'], any('nope' in m['text'] and 'quack_query' not in m['text'] for m in r['messages'] if m['error']))")" "failed True"
text "create temp table big as select range::int as n from range(60000000); select n, list_sum(list_transform(range(60), lambda x: x * n)) from big"
key '{"key":"F5"}'; until_is "print(sum(s['rows'] for s in r.get('result_sets', [])) > 0)" True
A cancel >/dev/null; finish
check "Cancel stops a query" "$(tab "print(r['state'])")" cancelled
text "select count(*) from range(200000) a, range(200000) b where (a.range * b.range) % 7 = 3"
key '{"key":"F5"}'; until_is "print(r.get('state'))" running; sleep 0.5
A cancel >/dev/null; finish
check "Cancel stops one that has no rows yet, on the server too" "$(tab "print(r['state'], any('may go on' in m['text'] for m in r['messages']))")" "cancelled False"
text "select count(*) from big"; key '{"key":"F5"}'; finish
check "The tab keeps its session after a cancel" "$(tab "print(r['state'], len(r['result_sets']), *[m['text'] for m in r['messages'] if m['error']])")" "done 1"

# ---- browse
click "name=Collapse all"; click "name~=server: quack-check"
seen 'name~=database: memory' >/dev/null; [ "$(count 'name~=folder: Tables')" = 0 ] && click "name~=database: memory"
click "name~=folder: Tables"
check "The tree lists the tables" "$(seen 'name~=able: shop.customers') $(count 'name~=able: notes')" "1 1"
click 'name~=able: shop.customers' rclick
[ -n "${SHOT:-}" ] && shot "${SHOT%.png}-menu.png"
check "A table's menu has no Edit Data" "$(count 'role=menuitem;name~=Select') $(count 'role=menuitem;name~=Edit Data')" "1 0"
key '{"key":"Escape"}'

# ---- a server with a foreign key
cmd connection.new
click "name=Engine"; click "role=menuitem;name~=DuckDB server"
fill Server localhost; fill Port 19495; fill Name quack-fk; fill Token "$token"
click "name=Save & Connect"; until_is "$dlg" none
[ "$(tab "$dlg")" = password ] && A password --args "{\"password\":\"$token\"}" >/dev/null
until_is "print(t.get('catalog_objects'))" 4
text "select * from shop.customers"; key '{"key":"F5"}'; finish
check "A server with a foreign key browses and runs too" "$(tab "print(t.get('catalog_objects'), r['state'], [s['rows'] for s in r['result_sets']])")" "4 done [2]"
text "begin; delete from shop.customers; rollback; select * from shop.customers"; key '{"key":"F5"}'; finish
check "A transaction works there too" "$(tab "print(r['state'], [s['rows'] for s in r['result_sets']])")" "done [2]"

# ---- the switch
cmd connection.new
settings '"features.duckdb_servers":false'
click "name=Engine"
check "Switched off in Settings, the engine isn't offered" "$(count 'role=menuitem;name~=DuckDB server') $(count 'role=menuitem;name~=Kusto')" "0 1"
key '{"key":"Escape"}'; A dismiss_dialog >/dev/null
settings '"features.duckdb_servers":true'
[ "$(tab "$dlg")" = none ] || click "name=Cancel;role=button"
for p in quack-check quack-fk; do A remove_profile --args "{\"profile\":\"$p\"}" >/dev/null; done
finished
