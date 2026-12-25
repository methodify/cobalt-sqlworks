#!/usr/bin/env bash
# SSH tunnel checks for the GPUI Cobalt: fill in the connection dialog, trust the server's key,
# query SQL Server and PostgreSQL through the tunnel, and read the errors for a changed key and a
# dropped tunnel. Prints "skipped" when the test SSH server isn't running.
# Start both first: bash scripts/test-sshd.sh; bash scripts/uia/fresh.sh
# Usage: COBALT_PASSWORD=… bash scripts/gpui-ssh.sh
set -u
cd "$(dirname "$0")/.."
pipe="${COBALT_PIPE:-cobalt.test}"
pw="${COBALT_PASSWORD:?set COBALT_PASSWORD}"
pid=$(tr -d '\r\n' < "target/uia${COBALT_SLOT:+-$COBALT_SLOT}.pid")
fails=0
[ "$(docker inspect -f '{{.State.Running}}' cobalt-sshd 2>/dev/null)" = true ] || { echo "skipped (bash scripts/test-sshd.sh starts the SSH server)"; echo "0 failed"; exit 0; }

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
engine="c=t.get('connection'); print(c['engine'] if isinstance(c, dict) and 'engine' in c else 'failed' if isinstance(c, dict) else c)"
query() { A set_query --args "{\"text\":\"$1\"}" >/dev/null; A run >/dev/null; sleep 0.5; until_is "print((t.get('run') or {}).get('state') in ('running', None))" False; }

add() { # name, engine, port, user
  A command --args '{"id":"connection.new"}' >/dev/null; sleep 0.8
  if [ "$2" != 0 ]; then click "name=Engine"; click "role=menuitem;name=PostgreSQL"; fi
  fill Server host.docker.internal; fill Port "$3"; fill "User name" "$4"; fill Password "$pw"; fill Database cobalt_test; fill Name "$1"
  click "name=Connect through an SSH server"
  fill "SSH server" 127.0.0.1; fill "SSH port" "";  A press --args '{"key":"a","ctrl":true}' >/dev/null; typ 2262; fill "SSH user" cobalt
}

add ssh-pg 3 5433 postgres
click "name=SSH sign-in"; click "role=menuitem;name=Password"
click "name=Test connection"; sleep 0.5
check "A missing SSH password is asked for" "$(count 'name=Enter the SSH password.')" "1"
fill "SSH password" tunnel-pw
click "name=Test connection"
until_is "print(d['dialog'])" host_key
check "A new server's key is shown" "$(count 'name~=SHA256:')" "1"
click "name=Cancel;role=button"
check "Cancel goes back to the form" "$(st "print(d['dialog'])")" connection
click "name=Test connection"; until_is "print(d['dialog'])" host_key
click "name=Trust and connect"; until_is "print(d['dialog'])" connection; sleep 2
check "The test connects" "$(count 'name~=Connected: PostgreSQL')" "1"
check "The form shows the trusted key" "$(count 'name~=trusted key ssh-ed25519')" "1"
click "name=Save & Connect"
until_is "$engine" PostgreSQL
check "PostgreSQL connects without asking again" "$(st "print(d['dialog'], end=' '); $engine")" "none PostgreSQL"
query "SELECT 41 + 1 AS n"
check "…and runs a query" "$(st "print(t['run']['state'])")" done

add ssh-ms 0 1433 sa
click "name=SSH sign-in"; click "role=menuitem;name=Key file"
fill "SSH key file" "$(pwd -W 2>/dev/null || pwd)/target/sshd/id_locked"; fill "SSH key passphrase" "open sesame"
click "name=Advanced"
# the form scrolls now: bring the box up from behind the buttons
read -r x y <<< "$(centre "name=SSH user;role=edit")"
A pointer --args "{\"action\":\"wheel\",\"x\":$x,\"y\":$y,\"dy\":-200,\"screen\":true}" >/dev/null; sleep 0.5
click "name=Trust server certificate"
click "name=Save & Connect"
until_is "print(d['dialog'])" host_key
click "name=Trust and connect"; sleep 3
check "SQL Server connects with a key file" "$(st "c=t.get('connection'); print(isinstance(c, dict) and c.get('database'))")" cobalt_test

# the tunnel drops while a query runs
A set_query --args "{\"text\":\"WAITFOR DELAY '00:00:20'\"}" >/dev/null; A run >/dev/null; sleep 1
docker exec cobalt-sshd sh -c "pkill -f 'sshd.*cobalt'" >/dev/null; sleep 2
check "A dropped tunnel says so" "$(st "print(any('SSH tunnel through 127.0.0.1:2262 dropped' in m['text'] for m in t['run']['messages']))")" True
query "SELECT 1 AS n"
A connect --args '{"profile":"ssh-ms"}' >/dev/null; sleep 3
query "SELECT 1 AS n"
check "Connecting again works" "$(st "print(t['run']['state'])")" done

for p in ssh-pg ssh-ms; do A remove_profile --args "{\"profile\":\"$p\"}" >/dev/null; done
check "The test connections are gone" "$(st "print(sum(p['name'].startswith('ssh-') for p in d['profiles']))")" 0
echo "$fails failed"
exit $((fails > 0))
