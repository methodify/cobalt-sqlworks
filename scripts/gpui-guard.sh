#!/usr/bin/env bash
# Read-only guard checks: on a guarded connection a script that writes asks first, on SQL Server
# and PostgreSQL, words in strings and comments do not, and a dashboard tile that writes is refused.
# Start a test copy first: bash scripts/uia/fresh.sh
# Usage: COBALT_PASSWORD=… bash scripts/gpui-guard.sh
set -u
. "$(dirname "$0")/lib.sh"
need_password

asks() { # name, sql, the statement the dialog shows
  start "$2"; sleep 0.8
  check "$1 asks" "$(tab 'd["dialog"]') $(count "name~=${3%%;*}")" "confirm_write 1"
  A dismiss_dialog >/dev/null; sleep 0.2
}
runs() { # name, sql
  start "$2"; finish
  check "$1 runs" "$(tab 'd["dialog"]') $(tab 't["run"]["state"]')" "none done"
}

A guard_profile --args '{"profile":"local"}' >/dev/null
connect local
asks "DELETE and a line break" $'delete\nfrom dbo.big where 1 = 0' "delete from dbo.big where 1 = 0"
asks "SELECT INTO" $'select 1 as a\ninto dbo.guard_check' "into dbo.guard_check"
asks "A procedure without EXEC" "sp_who" "sp_who"
asks "DBCC" "dbcc useroptions" "dbcc useroptions"
runs "Words in a string and a comment" $'/* delete from t */ select \'drop table t\' as a -- truncate table t'
runs "A temporary table" $'select 1 as a into #t; delete from #t; drop table #t'
start "delete from dbo.big where 1 = 0"; sleep 0.8
click "name=Run anyway;role=button"; finish
check "Run anyway runs it" "$(tab 'd["dialog"]') $(tab 't["run"]["state"]')" "none done"

A add_profile --args '{"engine":"postgres","name":"pg guard","server":"localhost","port":5433,"database":"cobalt_test","user":"postgres"}' >/dev/null
A guard_profile --args '{"profile":"pg guard"}' >/dev/null
connect "pg guard"
asks "PostgreSQL DELETE and a tab" $'delete\tfrom no_such_table' "delete from no_such_table"
asks "PostgreSQL COPY" "copy (select 1) to stdout" "copy (select 1) to stdout"
asks "PostgreSQL after an E string" $'select E\'\\\'\'; drop table no_such_table --\'' "select E'\\''; drop table no_such_table --'"
runs "PostgreSQL words in a string and a comment" $'/* delete from t */ select $$ drop table t $$ as a -- truncate t'

# ---- dashboard tiles
tile() { of dashboard '{"action":"state"}' "[$2 for t in [d['tiles'][$1]]][0]"; }
connect local
A dashboard --args '{"action":"new","title":"guard"}' >/dev/null
A dashboard --args '{"action":"add_tile","profile":"local","database":"cobalt_test","kind":"grid","interval_secs":300,"title":"writes","sql":"delete from dbo.big where 1 = 0"}' >/dev/null
for _ in $(seq 40); do [ "$(tile 0 't["error"] or t["run"]')" != "None" ] && break; sleep 0.3; done
check "A tile that writes is refused" "$(tile 0 't["error"]') $(tile 0 't["run"]')" 'Read-only connection: this tile would run `delete from dbo.big where 1 = 0`. None'
A dashboard --args '{"action":"add_tile","profile":"local","database":"cobalt_test","kind":"number","interval_secs":2,"title":"reads","sql":"select datediff(second, 0, cast(getdate() as time)) as s"}' >/dev/null
for _ in $(seq 40); do [ "$(tile 1 't["run"]')" = "done" ] && break; sleep 0.3; done
first=$(tile 1 't["value"]'); check "A tile that reads runs" "$(tile 1 't["run"]')" "done"
sleep 4
check "It refreshes on its interval, and the app answers" "$([ -n "$first" ] && [ "$(tile 1 't["value"]')" != "$first" ] && echo yes)" "yes"
A dashboard --args '{"action":"remove_tile","tile":1}' >/dev/null

finished
