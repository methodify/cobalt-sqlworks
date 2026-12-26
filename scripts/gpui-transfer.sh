#!/usr/bin/env bash
# Bacpac export and import checks: export a database, import the file as a new one, compare the
# rows, stop an import, and see what the server refuses. Works in databases it makes and drops:
# cobalt_transfer_a, _b, _c. The file dialogs are the system's, so the `bacpac` verb gives the paths.
# Start a test copy first: bash scripts/uia/fresh.sh
# Usage: COBALT_PASSWORD=… bash scripts/gpui-transfer.sh
set -u
cd "$(dirname "$0")/.."
pipe="${COBALT_PIPE:-cobalt.test}"
pw="${COBALT_PASSWORD:?set COBALT_PASSWORD}"
pid=$(tr -d '\r\n' < "target/uia${COBALT_SLOT:+-$COBALT_SLOT}.pid")
work="$(cygpath -m "$PWD" 2>/dev/null || pwd)/target/transfer-check"; rm -rf target/transfer-check; mkdir -p target/transfer-check
fails=0

A() { timeout 20 egui-agent-cli --pipe "$pipe" invoke "$@" --quiet; }
uia() { target/debug/cobalt-uia.exe --pid "$pid" "$@"; }
count() { uia find "$1" | python -c 'import json,sys; print(json.load(sys.stdin).get("count", 0))' | tr -d '\r'; }
tab() { A state | python -c 'import json,sys; d=json.load(sys.stdin)["invoked"]["result"]; t=d["tabs"][d["active_tab"]]; print(eval(sys.argv[1]))' "$1" | tr -d '\r'; }
centre() { uia find "$1" | python -c 'import json,sys
r = json.load(sys.stdin)["elements"][-1]["rect"]
print(r[0] + r[2] // 2, r[1] + r[3] // 2)' 2>/dev/null | tr -d '\r'; }
click() { # selector, action
  local cx cy
  for _ in $(seq 20); do read -r cx cy < <(centre "$1"); [ -n "${cy:-}" ] && break; sleep 0.25; done
  [ -z "${cy:-}" ] && { echo "  (nothing matches $1)"; return; }
  A pointer --args "{\"action\":\"${2:-click}\",\"x\":$cx,\"y\":$cy,\"screen\":true}" >/dev/null; sleep 0.4
}
check() { if [ "$2" = "$3" ]; then echo "ok    $1"; else echo "FAIL  $1 (got '$2', want '$3')"; fails=$((fails + 1)); fi; }
connect() { # database
  A connect --args "{\"profile\":\"local\",\"database\":\"$1\"}" >/dev/null
  for _ in $(seq 40); do
    sleep 0.3
    [ "$(tab 'd["dialog"]')" = password ] && A password --args "$(python -c 'import json,sys; print(json.dumps({"password": sys.argv[1]}))' "$pw")" >/dev/null
    [ "$(tab 'isinstance(t["connection"], dict) and "engine" in t["connection"]')" = True ] && return
  done
  echo "  (no connection to $1)"
}
finish() { for _ in $(seq 160); do sleep 0.25; case "$(tab '(t["run"] or {}).get("state", "none")')" in running|cancelling|none) ;; *) break ;; esac; done; }
run() { A set_query --args "$(python -c 'import json,sys; print(json.dumps({"text": sys.argv[1]}))' "$1")" >/dev/null; sleep 0.2; A run --args '{"mode":"all"}' >/dev/null; finish; }
value() { A results --args '{"set":0}' | python -c 'import json,sys; print(json.load(sys.stdin)["invoked"]["result"]["rows"][0][0])' | tr -d '\r'; }
# what the job says (an expression over `d`)
job() { A bacpac --args '{"action":"state"}' | python -c 'import json,sys; d=json.load(sys.stdin)["invoked"]["result"]; print(eval(sys.argv[1]))' "$1" | tr -d '\r'; }
ready() { for _ in $(seq 200); do case "$(job 'd["phase"]')" in reading|running|stopping) sleep 0.25 ;; *) break ;; esac; done; sleep 0.3; }
do_() { A bacpac --args "{\"action\":\"$1\",\"profile\":\"local\",\"path\":\"$work/$2\"${3:+,\"database\":\"$3\"}}" >/dev/null; }

drop=""
for x in a b c; do drop+="IF DB_ID('cobalt_transfer_$x') IS NOT NULL BEGIN ALTER DATABASE cobalt_transfer_$x SET SINGLE_USER WITH ROLLBACK IMMEDIATE; DROP DATABASE cobalt_transfer_$x END
"; done
connect master
run "$drop
GO
CREATE DATABASE cobalt_transfer_a COLLATE Latin1_General_100_CS_AS
GO
USE cobalt_transfer_a
GO
CREATE TABLE dbo.customer (id int IDENTITY NOT NULL CONSTRAINT PK_customer PRIMARY KEY, name nvarchar(80) NOT NULL, note char(400) NOT NULL DEFAULT 'x')
GO
INSERT dbo.customer (name) SELECT TOP (300000) CONCAT(N'Zoë ', ROW_NUMBER() OVER (ORDER BY (SELECT 1))) FROM sys.all_columns a CROSS JOIN sys.all_columns b
GO
CREATE VIEW dbo.names AS SELECT id, name FROM dbo.customer
GO
USE master"

click "name=server: local" rclick
check "The server's menu offers the import" "$(count 'role=menuitem;name=Import bacpac…')" "1"
A press --args '{"key":"Escape"}' >/dev/null; sleep 0.3

do_ export a.bacpac cobalt_transfer_a; sleep 0.2
check "An export shows how far it is" "$(count 'role=window;name=Export cobalt_transfer_a to a bacpac') $(count 'role=progressbar')" "1 1"
click "role=button;name=Hide"
check "Hidden, it goes on in the status bar" "$(count 'role=window;name^=Export cobalt') $(count 'role=button;name^=Export of cobalt_transfer_a')" "0 1"
ready
check "It is done" "$(job '[d["phase"], d["tables"], d["rows"], d["left_out"]]')" "['done', 1, 300000, []]"
click "role=button;name=Export of cobalt_transfer_a: done"
check "The status bar brings the result back" "$(count 'role=statusbar;name^=a.bacpac has 1 table and 300,000 rows of cobalt_transfer_a.')" "1"
click "role=button;name=Close"
check "Closing it forgets the job" "$(job 'd["phase"]') $(count 'role=button;name^=Export of')" "none 0"

do_ import a.bacpac; ready
check "An import asks for a name" "$(job '[d["phase"], d["database"], d["tables"]]')" "['ask', 'a', 1]"
A bacpac --args '{"action":"hide"}' >/dev/null
do_ import a.bacpac cobalt_transfer_b; ready
check "It says that it makes the database" "$(count 'name^=Cobalt makes this database')" "1"
click "role=button;name=Import"; ready
check "The rows are in" "$(job '[d["phase"], d["tables"], d["rows"], d["failed"]]')" "['done', 1, 300000, []]"
click "role=button;name=New query"; sleep 0.6
for _ in $(seq 40); do [ "$(tab 'isinstance(t["connection"], dict) and "engine" in t["connection"]')" = True ] && break; sleep 0.25; done
run "SELECT CONCAT(DB_NAME(), ' ', CONVERT(varchar(80), DATABASEPROPERTYEX(DB_NAME(), 'Collation')), ' ', (SELECT COUNT(*) FROM dbo.names), ' ', IDENT_CURRENT('dbo.customer'), ' ', (SELECT CHECKSUM_AGG(CHECKSUM(id, name, note)) FROM dbo.customer) - (SELECT CHECKSUM_AGG(CHECKSUM(id, name, note)) FROM cobalt_transfer_a.dbo.customer))"
check "New query opens on it, with the same rows" "$(value)" "cobalt_transfer_b Latin1_General_100_CS_AS 300000 300000 0"

do_ import a.bacpac cobalt_transfer_b; ready
check "A database that is there has to be empty" "$(count 'name^=This database is there already')" "1"
click "role=button;name=Import"; ready
check "One that isn't is left alone" "$(job '[d["phase"], "empty" in d["error"]]')" "['failed', True]"
click "role=button;name=Close"
run "SELECT COUNT(*) FROM cobalt_transfer_b.dbo.customer"
check "Its rows are still there" "$(value)" "300000"

do_ import a.bacpac cobalt_transfer_c; ready
click "role=button;name=Import"
for _ in $(seq 60); do case "$(job 'd["progress"]')" in Importing*) break ;; esac; done
A bacpac --args '{"action":"stop"}' >/dev/null; ready
check "Stopped, the job is gone" "$(job 'd["phase"]') $(count 'role=window;name^=Import')" "none 0"
run "SELECT COUNT(*) FROM sys.databases WHERE name = 'cobalt_transfer_c'"
check "The new database is removed" "$(value)" "0"

A settings --args '{"set":{"features.bacpac_transfer":false}}' >/dev/null; sleep 0.4
click "name=server: local" rclick
check "Turned off, the menu has no import" "$(count 'role=menuitem;name=New Query') $(count 'role=menuitem;name=Import bacpac…')" "1 0"
A press --args '{"key":"Escape"}' >/dev/null
A settings --args '{"set":{"features.bacpac_transfer":true}}' >/dev/null

run "USE master
GO
$drop"
rm -rf target/transfer-check
echo "$fails failed"
exit $((fails > 0))
