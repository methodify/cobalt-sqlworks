#!/usr/bin/env bash
# Coding agents (docs/design/mcp_server.md): `cobalt mcp` as an agent starts it, the settings page,
# the switch on a connection, proposals, the status bar, and Stop.
# Start a test copy first: bash scripts/uia/fresh.sh
# Usage: COBALT_PASSWORD=… bash scripts/gpui-agents.sh
set -u
. "$(dirname "$0")/lib.sh"
need_password
export COBALT_HOME; COBALT_HOME=$(cygpath -w "$PWD/$home")

agents() { of agents '' "$1"; }
ask() { printf '%s\n' "$1" >&"${M[1]}"; IFS= read -r -t 70 reply <&"${M[0]}"; }
# an expression over the last answer: `ok`, `text`
said() { python -c 'import json,re,sys; d=json.loads(sys.argv[1]); ok,text=(d["ok"],d["text"]) if isinstance(d,dict) else (True,d); print(eval(sys.argv[2]))' "$reply" "$1" | tr -d '\r'; }

settings '"agents.enabled":false'
coproc M { python -I scripts/mcp_client.py "$(cygpath -w "$PWD/target/debug/cobalt.exe")" "Check agent"; }

ask tools
check "The tools" "$(said 'len(text), "query" in text')" "(7, True)"
ask 'list_connections'
check "Turned off, it says so" "$(said 'ok, "Settings > Agents" in text')" "(False, True)"

# ---- the settings page
A command --args '{"id":"view.settings"}' >/dev/null
sleep 0.6; click "name=settings tab Agents"
click "name=Let coding agents use Cobalt"
click "name=Save;role=button"
check "The settings page turns it on" "$(agents 'd["enabled"], d["problem"]')" "(True, None)"
for _ in $(seq 30); do [ "$(agents 'd["present"]')" = "['Check agent']" ] && break; sleep 0.3; done
check "The status bar shows the agent" "$(count 'name=Agent connected')" "1"
ask 'list_connections'
check "No connection is allowed at first" "$(said 'ok, "allowed any connection" in text')" "(True, True)"

# ---- queries
A connect --args '{"profile":"local","database":"cobalt_test"}' >/dev/null
for _ in $(seq 40); do
  sleep 0.3
  [ "$(tab 'd["dialog"]')" = "password" ] && password
  [ "$(tab 'isinstance(t["connection"], dict) and "engine" in t["connection"]')" = "True" ] && break
done
ask 'query {"connection":"local","sql":"select 1 as a"}'
check "A connection that isn't allowed doesn't exist" "$(said 'ok, "no connection named local" in text')" "(False, True)"
A agents --args '{"allow":"local"}' >/dev/null; sleep 0.3
ask 'list_connections'
check "An allowed one does" "$(said '[c["name"] for c in json.loads(text)]')" "['local']"
ask 'query {"connection":"local","database":"cobalt_test","sql":"select top 3 id from dbo.big order by id"}'
check "A query returns rows" "$(said 'ok, json.loads(text)["row_count"]')" "(True, 3)"
ask 'query {"connection":"local","sql":"delete from dbo.big"}'
check "A DELETE is refused" "$(said 'ok, "SELECT" in text')" "(False, True)"
ask 'explain {"connection":"local","database":"cobalt_test","sql":"select count(*) from dbo.big where amount > 5"}'
check "A plan" "$(said 'ok, "Operators" in text')" "(True, True)"

# ---- proposals
tabs=$(tab 'len(d["tabs"])'); before=$(tab 'd["active_tab"]')
propose() { ask "propose_script {\"connection\":\"local\",\"database\":\"cobalt_test\",\"reason\":\"Checks proposals\",\"script\":\"$1\"}"; id=$(said 're.search(r"[0-9a-f-]{36}", text).group(0)' 2>/dev/null || true); }
propose "update dbo.big set note = note where id <= 2"; sleep 0.8
check "A proposal opens a tab and leaves yours in front" "$(tab 'len(d["tabs"])') $(tab 'd["active_tab"]')" "$((tabs + 1)) $before"
ask "proposal_status {\"id\":\"$id\"}"
check "It waits, and nothing ran" "$(said '"Nothing has run" in text')" "True"
A activate_tab --args "{\"tab\":$tabs}" >/dev/null; sleep 0.6
check "The bar gives the reason" "$(count 'name~=Checks proposals')" "1"
click "name=Run the proposed script;role=button"
ask "proposal_status {\"id\":\"$id\",\"wait_seconds\":30}"
check "Run tells the agent the rows affected" "$(said '"succeeded" in text, "Rows affected: 2" in text')" "(True, True)"
sleep 0.5
check "The bar goes away" "$(count 'name=Run the proposed script;role=button')" "0"
propose "select 42 as answer"; sleep 0.8
A activate_tab --args "{\"tab\":$((tabs + 1))}" >/dev/null; sleep 0.6
click "name=Run the proposed script;role=button"
ask "proposal_status {\"id\":\"$id\",\"wait_seconds\":30}"
check "The rows stay with the user" "$(said '"succeeded" in text, "42" in text')" "(True, False)"
settings '"agents.proposal_rows":true'
propose "select 42 as answer"; sleep 0.8
A activate_tab --args "{\"tab\":$((tabs + 2))}" >/dev/null; sleep 0.6
click "name=Run the proposed script;role=button"
ask "proposal_status {\"id\":\"$id\",\"wait_seconds\":30}"
check "Unless the setting says otherwise" "$(said '"[42]" in text')" "True"
propose "drop table dbo.big"; sleep 0.8
A activate_tab --args "{\"tab\":$((tabs + 3))}" >/dev/null; sleep 0.6
click "name=Dismiss the proposed script;role=button"
ask "proposal_status {\"id\":\"$id\"}"
check "Dismiss says so, and closes the tab" "$(said '"dismissed" in text') $(tab 'len(d["tabs"])')" "True $((tabs + 3))"

# ---- a proposal is for its own connection: on another, what the user runs is theirs
rm -f $home/elsewhere.sqlite
A open_database --args "{\"path\":\"$(native "$PWD/$home")/elsewhere.sqlite\",\"create\":true}" >/dev/null; sleep 0.8
tabs=$(tab 'len(d["tabs"])')
propose "select 43 as answer"; sleep 0.8
A activate_tab --args "{\"tab\":$tabs}" >/dev/null; sleep 0.6
cmd connection.change
A type_text --args '{"text":"elsewhere"}' >/dev/null; sleep 0.5
click "name^=elsewhere;role=button"; sleep 1
check "The tab is on the other connection" "$(tab '"elsewhere" in str(t.get("profile"))')" "True"
ask "proposal_status {\"id\":\"$id\"}"
check "On another connection, the agent hears no more" "$(said '"dismissed" in text') $(count 'name=Run the proposed script;role=button')" "True 0"
propose "select 44 as answer"; sleep 0.8
A agents --args '{"allow":"local","on":false}' >/dev/null; sleep 0.6
ask "proposal_status {\"id\":\"$id\"}"
check "Nor once its connection isn't allowed" "$(said '"dismissed" in text')" "True"
A agents --args '{"allow":"local"}' >/dev/null; sleep 0.3

# ---- the switch in the connection dialog
cmd connection.new
click "name=Let coding agents query this connection;role=checkbox"
check "The dialog's switch turns on" "$(el 'name=Let coding agents query this connection;role=checkbox' 'e["value"]')" "True"
A dismiss_dialog >/dev/null; sleep 0.4

# ---- the status bar and Stop
click "name=Agent connected"
check "The list shows the refused query" "$(count 'name~=Refused')" "1"
check "The list names the agent" "$(count 'name~=Check agent · query · local · Refused')" "1"
click "name=Stop agents;role=button"
ask 'list_connections'
check "Stop ends it" "$(said 'ok') $(agents 'd["enabled"], d["present"]')" "False (False, [])"
exec {M[1]}>&-

finished
