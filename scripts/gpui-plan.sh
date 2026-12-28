#!/usr/bin/env bash
# Plan viewer checks for the GPUI Cobalt, on SQL Server, PostgreSQL and DuckDB plans: findings and
# their fixes, the graph (zoom, pan, minimap, find, heaviest path), the tree, the operations table,
# the properties, comparing with an earlier run, and copying the plan.
# Start a test copy first: bash scripts/uia/fresh.sh (its connection library gets two test
# connections, and a DuckDB file goes in target/).
# Needs the Docker SQL Server and PostgreSQL and a `local` profile; pass the password both use.
# Usage: COBALT_PASSWORD=… bash scripts/gpui-plan.sh [mssql|engines]
set -u
. "$(dirname "$0")/lib.sh"
need_password

run() { # sql, run arguments: then show the plan
  start "$@"; finish
  [ "$(count 'name=results tab Plan')" = 1 ] && click "name=results tab Plan"
}
plan() { of plan_view '' "[($1) for p in [d]][0]"; }

only="${1:-all}"
if [ "$only" != engines ]; then
# ---- SQL Server: an actual plan with a wide read and a missing index
connect local
sql="select b.category, count(*) n, max(o.name) nm from dbo.big b join sys.objects o on o.object_id % 17 = b.id % 17 where b.amount > 14000 and b.note like N'%77%' group by b.category order by n desc"
run "$sql" '{"mode":"all","actual_plan":true}'
f=$(names "name^=finding Scan of dbo.big" | head -1)
check "A finding says its share, evidence and fix" "$(python -c 'import sys; f=sys.argv[1]; print(all(x in f for x in ["observed", "% of the elapsed time", "Fix: "]))' "$f")" "True"
check "The header has the run's figures" "$(names 'name^=plan figures' | python -c 'import sys; f=sys.stdin.read(); print(all(x in f for x in ["DOP", "CPU", "elapsed", "memory grant", "compile", "actual"]))')" "True"
click "name^=finding Scan of dbo.big"
check "A finding selects its operator" "$(names 'name^=properties ' | grep -c 'Clustered Index Scan on dbo.big')" "1"
check "Properties include rows read, mode and output list" "$(names 'name^=property ' | grep -cE '^property (Rows read|Execution mode|Output list):')" "3"
click "name^=insert fix" # findings are ordered by time, so its number varies
check "The missing index goes into the editor" "$(tab '"CREATE NONCLUSTERED INDEX" in t["text"]')" "True"

z=$(plan 'p["zoom"]')
click "name=plan zoom in"
check "Zoom in" "$(plan "p['zoom'] > $z")" "True"
read -r x y < <(centre "name=plan graph")
z=$(plan 'p["zoom"]')
pointer "{\"action\":\"wheel\",\"x\":$x,\"y\":$y,\"dy\":3,\"ctrl\":true}"
check "Ctrl+wheel zooms" "$(plan "p['zoom'] > $z")" "True"
check "The minimap shows for a plan that doesn't fit" "$(count 'name=plan minimap')" "1"
s=$(plan 'p["selected_node"]'); at=$(plan 'p["pan"][0]')
pointer "{\"action\":\"drag\",\"x\":$x,\"y\":$y,\"x2\":$((x + 60)),\"y2\":$((y + 10))}"
check "A drag pans and leaves the selection" "$(plan "round(p['pan'][0] - $at) != 0, p['selected_node']")" "(True, $s)"
read -r x y < <(centre "name=plan minimap")
at=$(plan 'p["pan"][0]')
pointer "{\"action\":\"click\",\"x\":$((x + 60)),\"y\":$y}"
check "A click on the minimap goes there" "$(plan "round(p['pan'][0] - $at) != 0")" "True"
settings '"features.plan_minimap":false,"features.plan_findings":false'
check "The Features switches hide the minimap and the findings" "$(count 'name=plan minimap') $(count 'name=plan findings')" "0 0"
settings '"features.plan_minimap":true,"features.plan_findings":true'
click "name=plan zoom to fit"
check "Zoom to fit shows every operator" "$(count 'name=plan minimap') $(count 'name^=plan node')" "0 $(plan 'p["operators"]')"

click "name=plan heaviest path"
check "Heaviest path" "$(plan 'p["heaviest_path"], len(p["heaviest"]) > 3')" "(True, True)"
set_box "find an operator" big
click "name^=plan find next"
check "Find goes to the operator" "$(names 'name^=properties ' | grep -c 'dbo.big')" "1"
set_box "filter properties" cost
check "The filter narrows the properties" "$(names 'name^=property ' | grep -vic cost)" "0"
click "name^=property Estimated subtree cost"
check "A click copies a property" "$(powershell -NoProfile -Command Get-Clipboard | tr -d '\r' | grep -cE '^[0-9.]+$')" "1"
set_box "filter properties" ""
click "name=plan top operations"
click "name=sort operations by Actual rows"
check "Top operations sorts by a column" "$(plan 'p["top_ops_sort"]')" "[3, True]"
A plan_view --args '{"top_ops":true,"insights":true}' >/dev/null
click "name=plan flame chart"
# the top and the bottom of an element, once it is there
edges() { local x y w h; read -r x y w h < <(ui rect "$1" 5); echo "$y $((y + h))"; }
check "The panels stay above the status bar" "$(o=$(edges 'name=top operations'); st=$(edges 'role=statusbar;name^=local ·'); [ "${o#* }" -le "${st% *}" ] && echo yes)" "yes"
A plan_view --args '{"top_ops":false,"insights":false}' >/dev/null; sleep 0.6   # room for every bar
bars=$(count 'name^=flame bar ')
check "The flame chart has a bar for each operator with a time" "$([ "$bars" -gt 2 ] && [ "$bars" -le "$(plan 'p["operators"]')" ] && echo yes)" "yes"
click "name^=flame bar "
sel=$(plan 'p["selected_node"]')
click "name^=flame bar Clustered Index Scan on dbo.big"
check "A bar selects its operator" "$sel $(names 'name^=properties ' | grep -c 'Clustered Index Scan on dbo.big') $(plan "p['selected_node'] != $sel")" "0 1 True"
settings '"features.plan_flame_chart":false'
check "The Features switch hides the flame chart" "$(count 'name=flame chart') $(count 'name=plan flame chart')" "0 0"
settings '"features.plan_flame_chart":true'
A plan_view --args '{"insights":true}' >/dev/null
click "name=plan flame chart"
click "name=plan tree"
check "The tree lists the operators" "$(count 'name=plan tree;role=tree') $(names 'name^=plan node Sort' | wc -l | tr -d ' ')" "1 1"
click "name=plan tree;role=button"
click "name=copy plan XML"
check "Copy plan XML" "$(powershell -NoProfile -Command '(Get-Clipboard -Raw).Contains("<ShowPlanXML")' | tr -d '\r')" "True"
check "Save plan is on the toolbar" "$(count 'name=save plan')" "1"

# ---- compare with the earlier run
run "$sql option (maxdop 1)" '{"mode":"all","actual_plan":true}'
click "name=compare plans"
click "name^=Earlier run"
check "Compare shows both graphs" "$(count 'name=plan graph') $(count 'name=compared plan graph')" "1 1"
compared() { [ "$(count 'name^=figure Estimated cost')" = 1 ] && [ "$(count 'name^=compared operation')" -gt 4 ] && echo yes; }
for _ in $(seq 20); do [ "$(compared)" = yes ] && break; sleep 0.25; done
check "Compare lists figures and matched operators" "$(compared)" "yes"
click "name=compare plans"
click "name=Stop comparing"
check "Stop comparing" "$(count 'name=compared plan graph')" "0"
run "select count(*) from dbo.big" '{"mode":"estimated_plan"}'
click "name=plan flame chart"
check "An estimated plan says it has no run times" "$(count 'name^=This plan has no run times, because it is an estimate') $(count 'name^=flame bar ')" "1 0"

fi

if [ "$only" != mssql ]; then
# ---- PostgreSQL and DuckDB
duck="$PWD/target/gpui-plan.duckdb"; rm -f "$duck" "$duck.wal"
python - "$(native "$duck")" "$(cygpath -m target/gpui-plan.json)" <<'PY'
import json, sys, uuid
opts = dict(encrypt="optional", trust_server_certificate=True, application_name="Cobalt SQL Works", connect_timeout_secs=30, command_timeout_secs=0, application_intent="read_write", mars=False, multi_subnet_failover=False, read_only=False, create_if_missing=True)
def profile(name, server, port, db, engine, auth):
    return dict(id=str(uuid.uuid4()), name=name, server=server, port=port, database=db, auth=auth, engine=engine, group=None, color=None, options=opts, read_only_guard=False)
json.dump(dict(version=1, exported_at="2026-01-01T00:00:00Z", groups=[], profiles=[
    profile("plan-pg", "localhost", 5433, "cobalt_test", "postgres", dict(kind="sql_login", user="postgres", password=None)),
    profile("plan-duck", sys.argv[1], None, None, "duck_db", dict(kind="none")),
]), open(sys.argv[2], "w"))
PY
A library --args "{\"action\":\"import\",\"path\":\"$(native "$PWD/target/gpui-plan.json")\"}" >/dev/null; sleep 0.5
engine() { # label, a table's name, an operator's name in the plan
  check "$1: the graph" "$([ "$(count "name^=plan node $3")" -ge 1 ] && echo yes)" "yes"
  check "$1: the verdict" "$(count 'name^=plan verdict')" "1"
  click "name^=plan node $3"
  check "$1: properties" "$(names 'name^=property ' | grep -cE '^property (Actual rows|Elapsed|Estimated rows):')" "3"
  click "name=plan flame chart"
  check "$1: the flame chart" "$([ "$(count 'name^=flame bar ')" -ge 2 ] && echo yes)" "yes"
  click "name=copy EXPLAIN JSON"
  check "$1: Copy EXPLAIN JSON" "$(powershell -NoProfile -Command Get-Clipboard | python -c 'import json,sys; json.loads(sys.stdin.read()); print("json")')" "json"
}
connect plan-pg
run "select a.i % 10 as k, count(*) from generate_series(1, 20000) a(i) join generate_series(1, 500) b(i) on a.i = b.i group by 1 order by 2" '{"mode":"all","actual_plan":true}'
engine PostgreSQL series Sort
connect plan-duck
run "select a.i % 10 as k, count(*) from range(20000) a(i) join range(500) b(i) on a.i = b.i group by 1 order by 2" '{"mode":"all","actual_plan":true}'
engine DuckDB range "$(names 'name^=plan node' | grep -i join | head -1 | sed 's/^plan node //')"
fi

finished
