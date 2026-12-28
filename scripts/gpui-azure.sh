#!/usr/bin/env bash
# Azure SQL checks: browse a stand-in for Azure (tests/azure_stand_in.py), fill in a connection
# from it, and add a firewall rule when its SQL server refuses the address. Nothing here reaches
# Azure or signs in.
# Start a test copy first: bash scripts/uia/fresh.sh
# Usage: COBALT_PASSWORD=… bash scripts/gpui-azure.sh
set -u
. "$(dirname "$0")/lib.sh"
export UI_PICK=last
need_password
arm=18081; sql=18082
# not through `python` on the path alone: the Windows launcher would leave the real one running
real=$(python -c 'import sys; print(sys._base_executable)')
"$real" tests/azure_stand_in.py $arm $sql 127.0.0.1:1433 & stand_in=$!
trap 'kill $stand_in 2>/dev/null' EXIT

dlg="print(d['dialog'])"
conn="c=t.get('connection'); print(c['database'] if isinstance(c, dict) and 'engine' in c else 'failed' if isinstance(c, dict) and 'failed' in c else c)"
arm() { "$real" -c "import urllib.request; urllib.request.urlopen('http://127.0.0.1:$arm/$1')"; }
rule() { "$real" -c "import json,urllib.request; print(json.load(urllib.request.urlopen('http://127.0.0.1:$arm/rules'))['allowed'])" | tr -d '\r'; }

# ---- browse
A azure_stand_in --args "{\"base\":\"http://127.0.0.1:$arm\",\"token\":\"stand-in\"}" >/dev/null
cmd connection.new
# connecting later needs both, so it also shows that picking a database keeps the options
click "name=Advanced"; click "name=Trust server certificate"
click "name=Encrypt"; click "role=menuitem;name=Optional"
click "name=Browse Azure…"
check "The browser lists subscriptions" "$(tab "$dlg") $(seen 'name=subscription Contoso Dev') $(count 'name=subscription Locked')" "azure_browse 1 1"
click "name=Cancel;role=button"
check "Cancel goes back to the form" "$(tab "$dlg")" connection
click "name=Browse Azure…"; click "name=subscription Locked"
check "A subscription that can't be read says why" "$(seen "name~=read this subscription")" 1
click "name=subscription Contoso Dev"
check "A subscription lists its servers" "$(seen 'name=azure server standin')" 1
click "name=azure server standin"
check "A server lists its databases, without master" "$(seen 'name=azure database cobalt_test') $(count 'name=azure database master')" "1 0"
click "name=azure database cobalt_test"
check "A database fills in the form" "$(tab "$dlg") $(el 'name=Database;role=edit' 'e["value"]') $(el 'name=Server;role=edit' 'e["value"]')" "connection cobalt_test localhost,$sql"

# ---- the firewall. The stand-in's SQL server takes a SQL login, so nothing signs in to Entra
click "name=Authentication"; click "role=menuitem;name=SQL Login"
fill "User name" sa; fill Password "$pw"; fill Name azure-check
click "name=Test connection"; until_is "$dlg" firewall
check "A refused test offers a rule for the address" "$(tab "$dlg") $(count 'name~=address, 203.0.113.7')" "firewall 1"
key '{"key":"Enter"}'
check "Enter adds nothing" "$(rule) $(tab "$dlg")" "False firewall"
click "name=Cancel;role=button"; sleep 0.5
check "Cancel adds nothing and goes back to the form" "$(rule) $(tab "$dlg")" "False connection"
click "name=Save & Connect"; until_is "$dlg" firewall
check "A refused tab offers it too" "$(tab "$dlg") $(tab "$conn")" "firewall failed"
click "name=Cancel;role=button"
# an earlier script may have left a server open, with this row out of view
click "name=Collapse all"; click "name~=server: azure-check"; until_is "$dlg" firewall
check "The server tree offers it" "$(tab "$dlg") $(count 'name=Add firewall rule')" "firewall 1"
click "name=Cancel;role=button"
A connect --args '{"profile":"azure-check"}' >/dev/null; until_is "$dlg" firewall
click "name=Add firewall rule"
added='name=The rule is added. Azure can take up to five minutes to apply it.'
check "The button adds the rule" "$(seen "$added") $(rule)" "1 True"
# Azure hasn't applied it yet
arm refuse; click "name=Connect;role=button"; sleep 2
check "Refused again, the prompt waits instead of adding another" "$(tab "$dlg") $(count "$added") $(count 'name=Add firewall rule')" "firewall 1 0"
arm apply; click "name=Connect;role=button"; until_is "$conn" cobalt_test
check "Then the tab connects" "$(tab "$dlg") $(tab "$conn")" "none cobalt_test"

A remove_profile --args '{"profile":"azure-check"}' >/dev/null
finished
