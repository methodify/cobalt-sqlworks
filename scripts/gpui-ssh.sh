#!/usr/bin/env bash
# SSH tunnel checks for the GPUI Cobalt: fill in the connection dialog, trust the server's key,
# query SQL Server and PostgreSQL through the tunnel, and read the errors for a changed key and a
# dropped tunnel. Prints "skipped" when the test SSH server isn't running.
# Start both first: bash scripts/test-sshd.sh; bash scripts/uia/fresh.sh
# Usage: COBALT_PASSWORD=… bash scripts/gpui-ssh.sh
set -u
. "$(dirname "$0")/lib.sh"
export UI_PICK=last
need_password
[ "$(docker inspect -f '{{.State.Running}}' cobalt-sshd 2>/dev/null)" = true ] || { echo "skipped (bash scripts/test-sshd.sh starts the SSH server)"; echo "0 failed"; exit 0; }

engine="c=t.get('connection'); print(c['engine'] if isinstance(c, dict) and 'engine' in c else 'failed' if isinstance(c, dict) else c)"
query() { A set_query --args "{\"text\":\"$1\"}" >/dev/null; A run >/dev/null; sleep 0.5; until_is "print((t.get('run') or {}).get('state') in ('running', None))" False; }

add() { # name, engine, port, user
  cmd connection.new
  if [ "$2" != 0 ]; then click "name=Engine"; click "role=menuitem;name=PostgreSQL"; fi
  fill Server host.docker.internal; fill Port "$3"; fill "User name" "$4"; fill Password "$pw"; fill Database cobalt_test; fill Name "$1"
  click "name=Connect through an SSH server"
  fill "SSH server" 127.0.0.1; fill "SSH port" "";  key '{"key":"a","ctrl":true}'; typ 2262; fill "SSH user" cobalt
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
check "Cancel goes back to the form" "$(tab "print(d['dialog'])")" connection
click "name=Test connection"; until_is "print(d['dialog'])" host_key
click "name=Trust and connect"; until_is "print(d['dialog'])" connection; sleep 2
check "The test connects" "$(count 'name~=Connected: PostgreSQL')" "1"
check "The form shows the trusted key" "$(count 'name~=trusted key ssh-ed25519')" "1"
click "name=Save & Connect"
until_is "$engine" PostgreSQL
check "PostgreSQL connects without asking again" "$(tab "print(d['dialog'], end=' '); $engine")" "none PostgreSQL"
query "SELECT 41 + 1 AS n"
check "…and runs a query" "$(tab "print(t['run']['state'])")" done

add ssh-ms 0 1433 sa
click "name=SSH sign-in"; click "role=menuitem;name=Key file"
fill "SSH key file" "$(pwd -W 2>/dev/null || pwd)/target/sshd/id_locked"; fill "SSH key passphrase" "open sesame"
click "name=Advanced"
# the form scrolls now: bring the box up from behind the buttons
read -r x y <<< "$(centre "name=SSH user;role=edit")"
pointer "{\"action\":\"wheel\",\"x\":$x,\"y\":$y,\"dy\":-200}"
click "name=Trust server certificate"
click "name=Save & Connect"
until_is "print(d['dialog'])" host_key
click "name=Trust and connect"; sleep 3
check "SQL Server connects with a key file" "$(tab "c=t.get('connection'); print(isinstance(c, dict) and c.get('database'))")" cobalt_test

# the tunnel drops while a query runs
A set_query --args "{\"text\":\"WAITFOR DELAY '00:00:20'\"}" >/dev/null; A run >/dev/null; sleep 1
docker exec cobalt-sshd sh -c "pkill -f 'sshd.*cobalt'" >/dev/null; sleep 2
check "A dropped tunnel says so" "$(tab "print(any('SSH tunnel through 127.0.0.1:2262 dropped' in m['text'] for m in t['run']['messages']))")" True
query "SELECT 1 AS n"
A connect --args '{"profile":"ssh-ms"}' >/dev/null; sleep 3
query "SELECT 1 AS n"
check "Connecting again works" "$(tab "print(t['run']['state'])")" done

for p in ssh-pg ssh-ms; do A remove_profile --args "{\"profile\":\"$p\"}" >/dev/null; done
check "The test connections are gone" "$(tab "print(sum(p['name'].startswith('ssh-') for p in d['profiles']))")" 0
finished
