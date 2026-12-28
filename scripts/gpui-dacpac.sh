#!/usr/bin/env bash
# Dacpac checks: extract a database, preview publishing it to another, publish it, and see a failed
# publish undo itself. Works in two databases it makes and drops: cobalt_dacpac_a, cobalt_dacpac_b.
# The file dialogs are the system's, so the `dacpac` verb gives the paths.
# Start a test copy first: bash scripts/uia/fresh.sh
# Usage: COBALT_PASSWORD=… bash scripts/gpui-dacpac.sh
set -u
. "$(dirname "$0")/lib.sh"
export UI_PICK=last
need_password
work="$(native "$PWD")/target/dacpac-check"; rm -rf target/dacpac-check; mkdir -p target/dacpac-check

# what the open dialog shows (an expression over `d`)
dac() { of dacpac '{"action":"state"}' "$1"; }
ready() { for _ in $(seq 80); do case "$(dac 'd["phase"]')" in reading|writing) sleep 0.25 ;; *) break ;; esac; done; sleep 0.3; }
open() { A dacpac --args "{\"action\":\"$1\",\"profile\":\"local\",\"database\":\"$2\",\"path\":\"$work/$3\"}" >/dev/null; ready; }
said() { A messages | grep -c "$1"; }

drop="IF DB_ID('cobalt_dacpac_a') IS NOT NULL BEGIN ALTER DATABASE cobalt_dacpac_a SET SINGLE_USER WITH ROLLBACK IMMEDIATE; DROP DATABASE cobalt_dacpac_a END
IF DB_ID('cobalt_dacpac_b') IS NOT NULL BEGIN ALTER DATABASE cobalt_dacpac_b SET SINGLE_USER WITH ROLLBACK IMMEDIATE; DROP DATABASE cobalt_dacpac_b END"
connect local master
run "$drop
GO
CREATE DATABASE cobalt_dacpac_a
GO
CREATE DATABASE cobalt_dacpac_b
GO
USE cobalt_dacpac_a
GO
CREATE TABLE dbo.customer (id int NOT NULL CONSTRAINT PK_customer PRIMARY KEY, name nvarchar(80) NOT NULL, code int NOT NULL CONSTRAINT UQ_code UNIQUE)
GO
CREATE VIEW dbo.names AS SELECT id, name FROM dbo.customer
GO
USE cobalt_dacpac_b
GO
CREATE TABLE dbo.customer (id int NOT NULL CONSTRAINT PK_customer PRIMARY KEY, name nvarchar(40) NOT NULL, code int NOT NULL, old int NULL)
CREATE TABLE dbo.leftover (id int)
INSERT dbo.customer VALUES (1, N'Ada', 7, 1), (2, N'Bo', 7, 2)
GO
USE master"

# ---- the menu
click "name=server: local"; for _ in $(seq 40); do [ "$(count 'name=database: cobalt_dacpac_a')" = 1 ] && break; sleep 0.25; done
click "name=database: cobalt_dacpac_a" rclick; seen "name=Publish dacpac…" 5 >/dev/null
check "The database's menu has both" "$(count 'name=Extract dacpac…') $(count 'name=Publish dacpac…')" "1 1"
key '{"key":"Escape"}'
settings '"features.dacpac":false'
click "name=database: cobalt_dacpac_a" rclick; seen "name=Copy name" 5 >/dev/null
check "Without the feature it has neither" "$(count 'name=Extract dacpac…') $(count 'name=Copy name')" "0 1"
key '{"key":"Escape"}'
settings '"features.dacpac":true'

# ---- extract
open extract cobalt_dacpac_a a.dacpac
check "Extract says what it wrote" "$(dac 'd["phase"], d["tables"], d["modules"], d["left_out"]')" "('done', 1, 1, [])"
check "The file is a package" "$(python -I -c 'import sys,zipfile; print(sorted(zipfile.ZipFile(sys.argv[1]).namelist()))' "$work/a.dacpac" | tr -d '\r')" "['DacMetadata.xml', 'Origin.xml', '[Content_Types].xml', 'model.xml']"
check "The dialog says it too" "$(count 'name~=a.dacpac has the schema of cobalt_dacpac_a: 1 table')" 1
click "name=Close;role=button"
check "Close closes it" "$(tab 'd["dialog"]')" none

# ---- preview
echo nonsense > target/dacpac-check/bad.dacpac
open publish cobalt_dacpac_b bad.dacpac
check "A file that is no package says so" "$(dac 'd["phase"]') $(count 'name~=could not be read')" "failed 1"
click "name=Cancel;role=button"
open publish cobalt_dacpac_b a.dacpac
check "The preview counts the steps" "$(count "name=$(dac 'd["summary"]')") $(dac 'len(d["steps"])')" "1 3"
check "Nothing is dropped" "$(dac 'd["kept"]')" "['column [dbo].[customer].[old]', 'table [dbo].[leftover]']"
click "name~=step 2: Create unique constraint"
check "A step shows its SQL" "$(count 'name~=ADD CONSTRAINT [UQ_code] UNIQUE')" 1
click "name=Only steps with a risk"
check "Only steps with a risk" "$(dac 'd["shown"]')" 1
click "name=Only steps with a risk"
click "name=Drop what only the database has"; ready
check "Drops are asked for" "$(dac '[s for s in d["steps"] if s.startswith("Drop")]')" "['Drop table [dbo].[leftover]: Loses data', 'Drop column [dbo].[customer].[old]: Loses data']"
before=$(tab 'len(d["tabs"])')
key '{"key":"Enter"}'
check "Enter publishes nothing" "$(tab 'd["dialog"]') $(tab 'len(d["tabs"])')" "publish_dacpac $before"

# ---- a publish that fails: two rows have the same code
click "name=Publish;role=button"; sleep 1; finish
check "The error shows, and everything is undone" "$(tab 'd["dialog"]') $(said 'Stopped at an error') $(said 'Published')" "none 1 0"
run "SELECT CONCAT(COL_LENGTH('dbo.customer', 'name'), ' ', COL_LENGTH('dbo.customer', 'old'), ' ', OBJECT_ID('dbo.names'), ' ', IIF(OBJECT_ID('dbo.leftover') IS NULL, 'gone', 'there'), ' ', @@TRANCOUNT)"
check "The database is as it was, and the tab still runs" "$(value)" "80 4  there 0"
run "UPDATE dbo.customer SET code = id"

# ---- one that works
open publish cobalt_dacpac_b a.dacpac
click "name=Drop what only the database has"; ready
click "name=Publish;role=button"; sleep 1; finish
check "It publishes" "$(tab 't["run"]["state"]') $(said 'Published')" "done 1"
run "SELECT CONCAT(COL_LENGTH('dbo.customer', 'name'), ' ', COL_LENGTH('dbo.customer', 'old'), ' ', (SELECT COUNT(*) FROM dbo.names), ' ', IIF(OBJECT_ID('dbo.leftover') IS NULL, 'gone', 'there'))"
check "The rows stay" "$(value)" "160  2 gone"
open publish cobalt_dacpac_b a.dacpac
check "Then there is nothing to do" "$(count 'name=The database already has everything in the package.') $(dac 'len(d["steps"]), d["kept"]')" "1 (0, [])"
click "name=Cancel;role=button"

# ---- the script, and the read-only guard
connect local cobalt_dacpac_b
run "DROP VIEW dbo.names"
open publish cobalt_dacpac_b a.dacpac
click "name=Open script;role=button"; sleep 1.5
check "Open script runs nothing" "$(tab 't["title"]') $(tab 't["run"] is None')" "Publish a.dacpac True"
A guard_profile --args '{"profile":"local"}' >/dev/null
open publish cobalt_dacpac_b a.dacpac
click "name=Publish;role=button"; sleep 2
check "A guarded connection asks first" "$(tab 'd["dialog"]')" confirm_write
A dismiss_dialog >/dev/null; sleep 0.3
A guard_profile --args '{"profile":"local","on":false}' >/dev/null

connect local master
run "$drop"
check "The test databases are gone" "$(tab 't["run"]["state"]')" done
finished
