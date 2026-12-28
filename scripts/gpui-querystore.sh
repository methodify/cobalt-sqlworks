#!/usr/bin/env bash
# Query Store checks: both views from a database's menu, a plan and two plans side by side from
# their rows, a database with Query Store off, and the switch.
# It uses the database cobalt_querystore (tests/seed_query_store.sql) and makes it when it isn't
# there or is older than 20 hours. That takes up to a minute, for a second interval.
# On Azure SQL: set COBALT_TEST_AZURE_SQL, _USER, and _PASSWORD, and make cobalt_querystore there
# first with the seed's script (without its CREATE DATABASE and USE).
# Start a test copy first: bash scripts/uia/fresh.sh
# Usage: COBALT_PASSWORD=… bash scripts/gpui-querystore.sh
set -u
. "$(dirname "$0")/lib.sh"
export UI_PICK=last
azure="${COBALT_TEST_AZURE_SQL:-}"
need_password; profile=local
[ -n "$azure" ] && { pw="$COBALT_TEST_AZURE_PASSWORD"; profile=azure-check; }

rows() { of results '{"set":0}' "[($1) for n in [[c['name'] for c in d['columns']]] for r in [[dict(zip(n, x)) for x in d['rows']]]][0]" 2>/dev/null; }
plan() { of plan_view '' "$1" 2>/dev/null; }
menu() { click "name=database: $1" rclick; seen "name=Copy name" 5 >/dev/null; }
escape() { key '{"key":"Escape"}'; }
shown() { until_ '"plan" in t["title"]'; sleep 0.5; }

[ -n "$azure" ] && A add_profile --args "{\"name\":\"$profile\",\"server\":\"$azure\",\"user\":\"$COBALT_TEST_AZURE_USER\"}" >/dev/null
if [ -z "$azure" ]; then
connect "$profile" master
run "SELECT CASE WHEN create_date > DATEADD(hour, -20, SYSDATETIME()) THEN 1 ELSE 0 END FROM sys.databases WHERE name = 'cobalt_querystore'"
[ "$(value)" = 1 ] || run "$(cat tests/seed_query_store.sql)"
fi
connect "$profile" cobalt_querystore
run "SELECT CONVERT(varchar(40), MAX(i.start_time), 127) FROM sys.query_store_runtime_stats_interval i JOIN sys.query_store_runtime_stats s ON s.runtime_stats_interval_id = i.runtime_stats_interval_id JOIN sys.query_store_plan p ON p.plan_id = s.plan_id JOIN sys.query_store_query q ON q.query_id = p.query_id WHERE q.object_id > 0"
slow=$(value)

click "name=server: $profile"; seen 'name=database: cobalt_querystore' 10 >/dev/null
settings '"features.query_store":false'
menu cobalt_querystore
check "Turned off, the menu doesn't have it" "$(count 'role=menuitem;name=Query Store')" "0"
escape
settings '"features.query_store":true'
menu cobalt_querystore
click "role=menuitem;name=Query Store"; sleep 0.4
check "The menu offers both views" "$(count 'role=menuitem;name=Top queries') $(count 'role=menuitem;name=Regressed queries')" "1 1"
click "role=menuitem;name=Top queries"; finish
check "Top queries has the procedure, by name" "$(rows '[(x["plans"], x["other_plan_id"] is not None) for x in r if x["module"] == "dbo.site_time"]')" "[(2, True)]"
check "The most time is first" "$(rows '(lambda v: v == sorted(v, reverse=True))([float(x["total_ms"]) for x in r])')" "True"
click "name=dbo.site_time" rclick
check "A row offers its plans" "$(count 'role=menuitem;name=Open plan') $(count 'role=menuitem;name=Compare plans')" "1 1"
click "role=menuitem;name=Open plan"; shown
check "Open plan shows it in the viewer" "$(plan '(d["operators"] > 1, d["compare"])')" "(True, None)"
check "The tab has what Query Store measured" "$(tab '"estimated plan" in t["text"] and "logical reads" in t["text"]')" "True"

connect "$profile" cobalt_querystore
cmd query.query_store_regressed; finish
check "The palette's command opens the view" "$(tab 't["title"]') $(rows 'len(r)')" "Regressed queries · cobalt_querystore 0"
text=$(tab 't["text"]')
run "${text/DATEADD(hour, -24, SYSUTCDATETIME())/\'$slow\'}"
check "The procedure got slower, with another plan" "$(rows '[(x["module"], x["plans"], float(x["avg_ms_now"]) > 5 * float(x["avg_ms_before"]), x["plan_id"] != x["plan_id_before"]) for x in r]')" "[('dbo.site_time', 2, True, True)]"
click "name=dbo.site_time" rclick; click "role=menuitem;name=Compare plans"; shown
check "Compare shows the plan from before beside it" "$(plan '(d["compare"]["label"].endswith(", before"), any(o["status"] != "same" for o in d["compare"]["operators"]))')" "(True, True)"

if [ -z "$azure" ]; then # Azure SQL doesn't let you turn it off
connect "$profile" cobalt_awlt
cmd query.query_store_top; finish
check "Off in the database, it says how to turn it on" "$(tab 't["run"]["state"]') $(A messages | grep -c 'SET QUERY_STORE = ON')" "failed 1"
fi
if [ -n "$azure" ]; then
  # the server's own session is on master, and Azure SQL doesn't reach from there to another database
  connect "$profile" cobalt_querystore
  check "Completion has the names of another database" "$(for _ in $(seq 40); do n=$(tab 't["catalog_objects"]'); [ "$n" = None ] || [ "$n" = 0 ] || break; sleep 0.25; done; [ "${n:-0}" -ge 2 ] 2>/dev/null && echo yes || echo "$n")" yes
fi
finished
