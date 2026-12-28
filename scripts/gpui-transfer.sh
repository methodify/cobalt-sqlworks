#!/usr/bin/env bash
# Bacpac export and import checks: export a database, import the file as a new one, compare the
# rows, stop an import, and see what the server refuses. Works in databases it makes and drops:
# cobalt_transfer_a, _b, _c. The file dialogs are the system's, so the `bacpac` verb gives the paths.
# Start a test copy first: bash scripts/uia/fresh.sh
# Usage: COBALT_PASSWORD=… bash scripts/gpui-transfer.sh
set -u
. "$(dirname "$0")/lib.sh"
export UI_PICK=last
need_password
work="$(native "$PWD")/target/transfer-check"; rm -rf target/transfer-check; mkdir -p target/transfer-check

# what the job says (an expression over `d`)
job() { of bacpac '{"action":"state"}' "$1"; }
ready() { for _ in $(seq 200); do case "$(job 'd["phase"]')" in reading|running|stopping) sleep 0.25 ;; *) break ;; esac; done; sleep 0.3; }
do_() { A bacpac --args "{\"action\":\"$1\",\"profile\":\"local\",\"path\":\"$work/$2\"${3:+,\"database\":\"$3\"}}" >/dev/null; }

drop=""
for x in a b c; do drop+="IF DB_ID('cobalt_transfer_$x') IS NOT NULL BEGIN ALTER DATABASE cobalt_transfer_$x SET SINGLE_USER WITH ROLLBACK IMMEDIATE; DROP DATABASE cobalt_transfer_$x END
"; done
connect local master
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
key '{"key":"Escape"}'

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

settings '"features.bacpac_transfer":false'
click "name=server: local" rclick
check "Turned off, the menu has no import" "$(count 'role=menuitem;name=New Query') $(count 'role=menuitem;name=Import bacpac…')" "1 0"
key '{"key":"Escape"}'
settings '"features.bacpac_transfer":true'

run "USE master
GO
$drop"
rm -rf target/transfer-check
finished
