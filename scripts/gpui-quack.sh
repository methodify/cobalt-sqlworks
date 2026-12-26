#!/usr/bin/env bash
# DuckDB server checks: start two DuckDB servers on this computer, connect through the dialog,
# browse, run, and cancel. Nothing here leaves this computer, unless DuckDB's `quack` and `httpfs`
# extensions aren't in target/duckdb-server-test yet: the first run downloads them from DuckDB.
# Start a test copy first: bash scripts/uia/fresh.sh
# Usage: bash scripts/gpui-quack.sh
set -u
cd "$(dirname "$0")/.."
pipe="${COBALT_PIPE:-cobalt.test}"
slot="${COBALT_SLOT:+-$COBALT_SLOT}"
pid=$(tr -d '\r\n' < "target/uia$slot.pid")
fails=0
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

A() { egui-agent-cli --pipe "$pipe" invoke "$@" --quiet; }
uia() { target/debug/cobalt-uia.exe --pid "$pid" "$@"; }
count() { uia find "$1" | python -c 'import json,sys; print(json.load(sys.stdin).get("count", 0))'; }
centre() { uia find "$1" | python -c 'import json,sys
e = [x for x in json.load(sys.stdin).get("elements") or [] if x["enabled"]]
print("" if not e else "%d %d" % (e[-1]["rect"][0] + e[-1]["rect"][2] // 2, e[-1]["rect"][1] + e[-1]["rect"][3] // 2))'; }
# waits for its element: on a busy computer a dialog can take a moment to show one
click() { local a; for _ in $(seq 20); do a=$(centre "$1"); [ -n "$a" ] && break; sleep 0.25; done; [ -z "$a" ] && { echo "  (nothing matches $1)"; return 1; }; set -- $a
  A pointer --args "{\"action\":\"click\",\"x\":$1,\"y\":$2,\"screen\":true}" >/dev/null; sleep 0.5; }
key() { A press --args "$1" >/dev/null; sleep 0.4; }
typ() { A type_text --args "$(python -c 'import json,sys; print(json.dumps({"text": sys.argv[1]}))' "$1")" >/dev/null; sleep 0.4; }
fill() { click "name=$1;role=edit" && typ "$2"; }
text() { A set_query --args "$(python -c 'import json,sys; print(json.dumps({"text": sys.argv[1]}))' "$1")" >/dev/null; sleep 0.4; }
st() { A state | python -c "import json,sys; d=json.load(sys.stdin)['invoked']['result']; t=(d['tabs'][d['active_tab']] if d['active_tab'] is not None else {}); r=t.get('run') or {}; $1" | tr -d '\r'; }
until_is() { for _ in $(seq 40); do [ "$(st "$1")" = "$2" ] && return; sleep 0.25; done; }
check() { if [ "$2" = "$3" ]; then echo "ok    $1${TIMES:+ ($SECONDS s)}"; else echo "FAIL  $1 (got '$2', want '$3')"; fails=$((fails + 1)); fi; }
seen() { for _ in $(seq 25); do [ "$(count "$1")" != 0 ] && break; sleep 0.25; done; count "$1"; }
ran() { for _ in $(seq 60); do case "$(st "print(r.get('state'))")" in running|cancelling|None) sleep 0.25 ;; *) return ;; esac; done; }
# the labels offered at the caret, through the saved test case; "yes" when all of the words are there
reports=target/uia-home$slot/data/completion-reports
offers() { rm -f "$reports"/*.json; A command --args '{"id":"editor.save_completion_report"}' >/dev/null; sleep 0.7
  python -c 'import glob,json,sys; d=json.load(open(glob.glob(sys.argv[1]+"/*.json")[0],encoding="utf-8")); have=[i["label"] for i in d["items"]]; print("yes" if all(w in have for w in sys.argv[2:]) else have[:8])' "$reports" "$@" | tr -d '\r'; }
dlg="print(d['dialog'])"
sets="print([(s['rows'], [c['type'] for c in s['columns']]) for s in r.get('result_sets', [])])"

# ---- the connection
data=target/uia-home$slot/data; [ -d "$data/duckdb/$version" ] || { mkdir -p "$data/duckdb"; cp -r "$root/duckdb/$version" "$data/duckdb/"; }
A command --args '{"id":"connection.new"}' >/dev/null; sleep 0.8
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
[ -n "${SHOT:-}" ] && uia shot "$SHOT" >/dev/null
click "name=Save & Connect"; until_is "$dlg" none
[ "$(st "$dlg")" = password ] && A password --args "{\"password\":\"$token\"}" >/dev/null
until_is "print(t.get('catalog_objects'))" 3
check "The tab connects and loads the catalog" "$(st "print(t.get('catalog_objects'))")" 3
[ "$(st "print(t.get('catalog_objects'))")" = 3 ] || { echo "FAIL  Not connected: the rest needs it"; exit 1; }

# ---- run
text "select * from shop.customers order by id; select count(*) from shop.names"
key '{"key":"F5"}'; ran
check "A script shows each result" "$(st "print(r['state'], [s['rows'] for s in r['result_sets']])")" "done [2, 1]"
text "begin; insert into notes values (1, 'a'); rollback; select * from notes"
key '{"key":"F5"}'; ran
check "A transaction holds, and rolls back" "$(st "print(r['state'], [s['rows'] for s in r['result_sets']][-1])")" "done 0"
text $'select 1;\n\nselect nope from notes'
key '{"key":"F5"}'; ran
check "An error is the server's, on the script's line" "$(st "print(r['state'], any('nope' in m['text'] and 'quack_query' not in m['text'] for m in r['messages'] if m['error']))")" "failed True"
text "create temp table big as select range::int as n from range(60000000); select n, list_sum(list_transform(range(60), lambda x: x * n)) from big"
key '{"key":"F5"}'; until_is "print(sum(s['rows'] for s in r.get('result_sets', [])) > 0)" True
A cancel >/dev/null; ran
check "Cancel stops a query" "$(st "print(r['state'])")" cancelled
text "select count(*) from range(200000) a, range(200000) b where (a.range * b.range) % 7 = 3"
key '{"key":"F5"}'; until_is "print(r.get('state'))" running; sleep 0.5
A cancel >/dev/null; ran
check "Cancel stops one that has no rows yet, on the server too" "$(st "print(r['state'], any('may go on' in m['text'] for m in r['messages']))")" "cancelled False"
text "select count(*) from big"; key '{"key":"F5"}'; ran
check "The tab keeps its session after a cancel" "$(st "print(r['state'], len(r['result_sets']), *[m['text'] for m in r['messages'] if m['error']])")" "done 1"

# ---- browse
click "name=Collapse all"; click "name~=server: quack-check"
seen 'name~=database: memory' >/dev/null; [ "$(count 'name~=folder: Tables')" = 0 ] && click "name~=database: memory"
click "name~=folder: Tables"
check "The tree lists the tables" "$(seen 'name~=able: shop.customers') $(count 'name~=able: notes')" "1 1"
A pointer --args "{\"action\":\"rclick\",\"screen\":true,$(centre 'name~=able: shop.customers' | sed 's/\([0-9]*\) \([0-9]*\)/"x":\1,"y":\2/')}" >/dev/null; sleep 0.6
[ -n "${SHOT:-}" ] && uia shot "${SHOT%.png}-menu.png" >/dev/null
check "A table's menu has no Edit Data" "$(count 'role=menuitem;name~=Select') $(count 'role=menuitem;name~=Edit Data')" "1 0"
key '{"key":"Escape"}'

# ---- a server with a foreign key
A command --args '{"id":"connection.new"}' >/dev/null; sleep 0.8
click "name=Engine"; click "role=menuitem;name~=DuckDB server"
fill Server localhost; fill Port 19495; fill Name quack-fk; fill Token "$token"
click "name=Save & Connect"; until_is "$dlg" none
[ "$(st "$dlg")" = password ] && A password --args "{\"password\":\"$token\"}" >/dev/null
until_is "print(t.get('catalog_objects'))" 4
text "select * from shop.customers"; key '{"key":"F5"}'; ran
check "A server with a foreign key browses and runs too" "$(st "print(t.get('catalog_objects'), r['state'], [s['rows'] for s in r['result_sets']])")" "4 done [2]"
text "begin; delete from shop.customers; rollback; select * from shop.customers"; key '{"key":"F5"}'; ran
check "A transaction works there too" "$(st "print(r['state'], [s['rows'] for s in r['result_sets']])")" "done [2]"

# ---- the switch
A command --args '{"id":"connection.new"}' >/dev/null; sleep 0.8
A settings --args '{"set":{"features.duckdb_servers":false}}' >/dev/null; sleep 0.5
click "name=Engine"
check "Switched off in Settings, the engine isn't offered" "$(count 'role=menuitem;name~=DuckDB server') $(count 'role=menuitem;name~=Kusto')" "0 1"
key '{"key":"Escape"}'; A dismiss_dialog >/dev/null
A settings --args '{"set":{"features.duckdb_servers":true}}' >/dev/null
[ "$(st "$dlg")" = none ] || click "name=Cancel;role=button"
for p in quack-check quack-fk; do A remove_profile --args "{\"profile\":\"$p\"}" >/dev/null; done
echo "$fails failed"
exit $((fails > 0))
