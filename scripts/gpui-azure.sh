#!/usr/bin/env bash
# Azure SQL checks: browse a stand-in for Azure (tests/azure_stand_in.py), fill in a connection
# from it, and add a firewall rule when its SQL server refuses the address. Nothing here reaches
# Azure or signs in.
# Start a test copy first: bash scripts/uia/fresh.sh
# Usage: COBALT_PASSWORD=… bash scripts/gpui-azure.sh
set -u
cd "$(dirname "$0")/.."
pipe="${COBALT_PIPE:-cobalt.test}"
pw="${COBALT_PASSWORD:?set COBALT_PASSWORD}"
pid=$(tr -d '\r\n' < "target/uia${COBALT_SLOT:+-$COBALT_SLOT}.pid")
fails=0
arm=18081; sql=18082
# not through `python` on the path alone: the Windows launcher would leave the real one running
real=$(python -c 'import sys; print(sys._base_executable)')
"$real" tests/azure_stand_in.py $arm $sql 127.0.0.1:1433 & stand_in=$!
trap 'kill $stand_in 2>/dev/null' EXIT

A() { egui-agent-cli --pipe "$pipe" invoke "$@" --quiet; }
uia() { target/debug/cobalt-uia.exe --pid "$pid" "$@"; }
count() { uia find "$1" | python -c 'import json,sys; print(json.load(sys.stdin).get("count", 0))'; }
centre() { uia find "$1" | python -c 'import json,sys
e = [x for x in json.load(sys.stdin).get("elements") or [] if x["enabled"]]
print("" if not e else "%d %d" % (e[-1]["rect"][0] + e[-1]["rect"][2] // 2, e[-1]["rect"][1] + e[-1]["rect"][3] // 2))'; }
# waits for its element: on a busy computer a dialog can take a moment to show one
click() { local a; for _ in $(seq 20); do a=$(centre "$1"); [ -n "$a" ] && break; sleep 0.25; done; [ -z "$a" ] && { echo "  (nothing matches $1)"; return 1; }; set -- $a
  A pointer --args "{\"action\":\"click\",\"x\":$1,\"y\":$2,\"screen\":true}" >/dev/null; sleep 0.5; }
typ() { A type_text --args "$(python -c 'import json,sys; print(json.dumps({"text": sys.argv[1]}))' "$1")" >/dev/null; sleep 0.2; }
fill() { click "name=$1;role=edit" && typ "$2"; }
st() { A state | python -c "import json,sys; d=json.load(sys.stdin)['invoked']['result']; t=(d['tabs'][d['active_tab']] if d['active_tab'] is not None else {}); $1"; }
until_is() { for _ in $(seq 25); do [ "$(st "$1")" = "$2" ] && return; sleep 0.25; done; }
check() { if [ "$2" = "$3" ]; then echo "ok    $1"; else echo "FAIL  $1 (got '$2', want '$3')"; fails=$((fails + 1)); fi; }
dlg="print(d['dialog'])"
conn="c=t.get('connection'); print(c['database'] if isinstance(c, dict) and 'engine' in c else 'failed' if isinstance(c, dict) and 'failed' in c else c)"
seen() { for _ in $(seq 25); do [ "$(count "$1")" != 0 ] && break; sleep 0.25; done; count "$1"; }
arm() { "$real" -c "import urllib.request; urllib.request.urlopen('http://127.0.0.1:$arm/$1')"; }
rule() { "$real" -c "import json,urllib.request; print(json.load(urllib.request.urlopen('http://127.0.0.1:$arm/rules'))['allowed'])" | tr -d '\r'; }

# ---- browse
A azure_stand_in --args "{\"base\":\"http://127.0.0.1:$arm\",\"token\":\"stand-in\"}" >/dev/null
A command --args '{"id":"connection.new"}' >/dev/null; sleep 0.8
# connecting later needs both, so it also shows that picking a database keeps the options
click "name=Advanced"; click "name=Trust server certificate"
click "name=Encrypt"; click "role=menuitem;name=Optional"
click "name=Browse Azure…"
check "The browser lists subscriptions" "$(st "$dlg") $(seen 'name=subscription Contoso Dev') $(count 'name=subscription Locked')" "azure_browse 1 1"
click "name=Cancel;role=button"
check "Cancel goes back to the form" "$(st "$dlg")" connection
click "name=Browse Azure…"; click "name=subscription Locked"
check "A subscription that can't be read says why" "$(seen "name~=read this subscription")" 1
click "name=subscription Contoso Dev"
check "A subscription lists its servers" "$(seen 'name=azure server standin')" 1
click "name=azure server standin"
check "A server lists its databases, without master" "$(seen 'name=azure database cobalt_test') $(count 'name=azure database master')" "1 0"
click "name=azure database cobalt_test"
check "A database fills in the form" "$(st "$dlg") $(uia find 'name=Database;role=edit' | grep -c cobalt_test) $(uia find 'name=Server;role=edit' | grep -c "localhost,$sql")" "connection 1 1"

# ---- the firewall. The stand-in's SQL server takes a SQL login, so nothing signs in to Entra
click "name=Authentication"; click "role=menuitem;name=SQL Login"
fill "User name" sa; fill Password "$pw"; fill Name azure-check
click "name=Test connection"; until_is "$dlg" firewall
check "A refused test offers a rule for the address" "$(st "$dlg") $(count 'name~=address, 203.0.113.7')" "firewall 1"
A press --args '{"key":"Enter"}' >/dev/null; sleep 1
check "Enter adds nothing" "$(rule) $(st "$dlg")" "False firewall"
click "name=Cancel;role=button"; sleep 0.5
check "Cancel adds nothing and goes back to the form" "$(rule) $(st "$dlg")" "False connection"
click "name=Save & Connect"; until_is "$dlg" firewall
check "A refused tab offers it too" "$(st "$dlg") $(st "$conn")" "firewall failed"
click "name=Cancel;role=button"
# an earlier script may have left a server open, with this row out of view
click "name=Collapse all"; click "name~=server: azure-check"; until_is "$dlg" firewall
check "The server tree offers it" "$(st "$dlg") $(count 'name=Add firewall rule')" "firewall 1"
click "name=Cancel;role=button"
A connect --args '{"profile":"azure-check"}' >/dev/null; until_is "$dlg" firewall
click "name=Add firewall rule"
added='name=The rule is added. Azure can take up to five minutes to apply it.'
check "The button adds the rule" "$(seen "$added") $(rule)" "1 True"
# Azure hasn't applied it yet
arm refuse; click "name=Connect;role=button"; sleep 2
check "Refused again, the prompt waits instead of adding another" "$(st "$dlg") $(count "$added") $(count 'name=Add firewall rule')" "firewall 1 0"
arm apply; click "name=Connect;role=button"; until_is "$conn" cobalt_test
check "Then the tab connects" "$(st "$dlg") $(st "$conn")" "none cobalt_test"

A remove_profile --args '{"profile":"azure-check"}' >/dev/null
echo "$fails failed"
exit $((fails > 0))
