#!/usr/bin/env bash
# A visual tour: drives a test Cobalt (scripts/uia/fresh.sh) through each area with agent verbs and
# saves a screenshot at every stop, for a person (or an agent) to look at.
# Usage: scripts/uia/tour.sh <out dir> [only-these-stops regex]
# Needs the Docker SQL Server (cobalt_test) and a test copy on the cobalt.test pipe.
set -u
cd "$(dirname "$0")/../.."
OUT="${1:?out dir}"; ONLY="${2:-.}"
mkdir -p "$OUT"
PID=$(tr -d '\r\n' < target/uia.pid)
A() { egui-agent-cli --pipe cobalt.test "$@"; }
J() { local verb="$1"; local args; args="$(cat)"; A invoke "$verb" --quiet --args "$args" >/dev/null 2>&1; }
V() { A invoke "$1" --quiet --args "${2:-{\}}" >/dev/null 2>&1; }
cmd() { A invoke command --quiet --args "{\"id\":\"$1\"}" >/dev/null 2>&1; }
key() { A invoke press --quiet --args "$1" >/dev/null 2>&1; }
uia() { target/debug/cobalt-uia.exe --pid "$PID" "$@"; }
pause() { powershell -NoProfile -Command "Start-Sleep -Milliseconds ${1:-600}" </dev/null; }
# cobalt-uia shot draws the window's own pixels (PrintWindow), so a window in front does not matter
shot() { pause "${2:-700}"; uia shot "$OUT/$1.png" | grep -q '"ok":true' && echo "shot $1" || echo "SHOT FAILED $1"; }
# wait for the active tab's run to finish (up to 20 s)
wait_run() { sleep 0.4; for _ in $(seq 80); do
  s=$(A invoke state --quiet | python -c "import json,sys; d=json.load(sys.stdin)['invoked']['result']; r=(d['tabs'][d['active_tab']].get('run') or {}); print(r.get('state', 'none'))" 2>/dev/null)
  case "$s" in running|cancelling|'') sleep 0.25 ;; *) return ;; esac; done; }
size() { powershell -NoProfile -Command "
Add-Type -Namespace W -Name U -MemberDefinition '[DllImport(\"user32.dll\")] public static extern bool MoveWindow(System.IntPtr h,int x,int y,int w,int ht,bool r); [DllImport(\"user32.dll\")] public static extern bool ShowWindow(System.IntPtr h,int c);'
\$h=(Get-Process -Id $PID).MainWindowHandle; [W.U]::ShowWindow(\$h,1)|Out-Null; [W.U]::MoveWindow(\$h,40,40,$1,$2,\$true)|Out-Null" </dev/null; }
stop() { [[ "$1" =~ $ONLY ]]; }
query() { J set_query <<<"{\"text\":$(python -c 'import json,sys; print(json.dumps(sys.argv[1]))' "$1")}"; }
connect() { J connect <<<'{"profile":"local","database":"cobalt_test"}'; pause 400; A invoke password --quiet --args '{"password":"Cobalt!Dev2026pw"}' >/dev/null 2>&1; pause 2500; }

size 1416 939
if stop 01; then shot 01_start; fi
connect
if stop 02; then
  query "SELECT TOP (40) id, category, amount, created, note FROM dbo.big ORDER BY id"
  V run; wait_run; shot 02_results
fi
if stop 03; then
  uia expand "name=server: local" >/dev/null; pause 1500
  uia expand "name=database: cobalt_test" >/dev/null; pause 1500
  uia expand "name~=folder: Tables;within=database: cobalt_test" >/dev/null; pause 1200
  shot 03_tree
fi
if stop 04; then
  query "SELECT * FROM dbo.all_types;
SELECT TOP 5 id, category, amount, created, note FROM dbo.big ORDER BY id;"
  V run; wait_run; shot 04_stacked
  uia click "name=column c_int" >/dev/null; shot 05_sorted
  query "SELECT TOP 30 id, category, amount, note FROM dbo.big ORDER BY id"
  V run; wait_run
  uia click "name=filter category" >/dev/null; shot 06_filter_popup; key '{"key":"Escape"}'
  # past runs: show an earlier one; the chips keep their order and the highlight moves
  uia click "name=run past 1" >/dev/null; shot 06b_history_moved
  uia click "name=run past 0" >/dev/null; pause 300
fi
if stop 07; then
  query "SELECT c_json, c_xml, c_nvarcharmax FROM dbo.all_types WHERE id = 1"
  V run; wait_run; uia click "name^=<root>" >/dev/null; pause 300; cmd results.cell_viewer; shot 07_cell_viewer; key '{"key":"Escape"}'
fi
if stop 08; then
  query "SELECT category, COUNT(*) AS n, SUM(amount) AS total FROM dbo.big GROUP BY category ORDER BY n DESC"
  V run; wait_run
  J grid <<<'{"action":"totals","kind":"Sum"}'; shot 08_totals
  J grid <<<'{"action":"totals"}'
  J grid <<<'{"action":"profile"}'; shot 09_profile; key '{"key":"Escape"}'; pause 300
  J grid <<<'{"action":"chart","kind":"bar","x":"category","y":"n"}'; shot 10_chart
  J grid <<<'{"action":"chart","off":true}'
  J grid <<<'{"action":"find","text":"a"}'; shot 11_find
fi
if stop 12; then
  query "SELECT category, COUNT(*) AS n FROM dbo.big WHERE id < 50000 GROUP BY category ORDER BY n DESC"
  J run <<<'{"mode":"all","actual_plan":true}'; wait_run; uia click "name=results tab Plan" >/dev/null; shot 12_actual_plan 1200
  cmd query.estimated_plan; pause 2000; shot 13_estimated_plan 800
fi
if stop 14; then
  query "SELECT 1/0 AS boom; PRINT 'after';"
  V run; wait_run; shot 14_error
fi
if stop 15; then
  for i in 1 2 3 4 5 6 7; do connect; done
  shot 15_many_tabs
fi
if stop 16; then cmd view.split_right; pause 800; shot 16_split_right; cmd file.new_query; pause 500; cmd view.split_down; pause 800; shot 17_split_down; cmd view.equalize_groups; fi
if stop 18; then size 900 700; shot 18_narrow 1200; size 1416 939; pause 800; fi
if stop 19; then
  cmd view.toggle_theme; shot 19_dark 1000
  cmd view.history; shot 20_dark_history
  cmd view.servers; cmd view.toggle_theme; pause 600
fi
if stop 21; then
  cmd view.history; shot 21_history
  cmd view.local; shot 22_local
  cmd view.files; shot 23_files
  cmd view.fabric; shot 24_fabric
  cmd view.lakehouse; shot 25_lakehouse
  cmd view.servers; pause 300
fi
if stop 26; then cmd view.palette; shot 26_palette; key '{"key":"Escape"}'; fi
if stop 27; then cmd connection.new; shot 27_new_connection 1000; key '{"key":"Escape"}'; pause 400; fi
if stop 28; then cmd connection.change; shot 28_change_connection; key '{"key":"Escape"}'; pause 400; fi
if stop 29; then
  cmd view.settings; shot 29_settings 1000
  n=0; uia find "role=tabitem;within=Settings" >/dev/null 2>&1
  for t in $(uia rows "name=Settings" 80 2>/dev/null | python -c "
import sys,json
try: r=json.load(sys.stdin)
except Exception: sys.exit()
for x in r.get('rows',[]):
  if isinstance(x,str) and x.startswith('settings tab '): print(x.replace(' ','~'))" 2>/dev/null); do
    n=$((n+1)); uia click "name=${t//\~/ }" >/dev/null; shot "29_settings_$n"
  done
  key '{"key":"Escape"}'; pause 400
fi
if stop 30; then cmd file.new_notebook; shot 30_notebook 1000; fi
if stop 31; then cmd file.new_dashboard; shot 31_dashboard 1000; fi
if stop 32; then cmd file.new_local_query; shot 32_local_query; fi
if stop 33; then cmd help.welcome; shot 33_welcome; cmd help.shortcuts; shot 34_shortcuts; key '{"key":"Escape"}'; cmd help.about; shot 35_about; key '{"key":"Escape"}'; fi
if stop 36; then
  uia click "role=tabitem;name~=SQLQuery" right >/dev/null; shot 36_tab_menu; key '{"key":"Escape"}'
fi
echo done
