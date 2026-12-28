#!/usr/bin/env bash
# The agent channel's own commands (uipilot): find, click, fill, and wait by label or role, with no
# screen coordinates; Cobalt's verbs beside them; and the errors a script relies on.
# Start a test copy first: bash scripts/uia/fresh.sh
# Usage: COBALT_PASSWORD=… bash scripts/gpui-uipilot.sh
set -u
cd "$(dirname "$0")/.."
pipe="${COBALT_PIPE:-cobalt.test}"
pw="${COBALT_PASSWORD:?set COBALT_PASSWORD}"
fails=0

U() { timeout 20 uipilot --pipe "$pipe" "$@"; }
A() { U invoke "$@" --quiet; }
click() { A click --target "$1" 2>&1 >/dev/null; }
# waits for a predicate, and prints ok or the error
until_() { U wait-for "$1" --timeout "${2:-5000}" --quiet 2>&1 >/dev/null | grep . || echo ok; }
count() { U query "$1" | python -c 'import json,sys; print(len(json.load(sys.stdin)["nodes"]))'; }
# a value of the active tab (an expression over `t`)
tab() { A state | python -c 'import json,sys; d=json.load(sys.stdin)["invoked"]["result"]; t=d["tabs"][d["active_tab"]]; print(eval(sys.argv[1]))' "$1"; }
check() { # name, got, want
  if [ "$2" = "$3" ]; then echo "ok    $1"; else echo "FAIL  $1 (got '$2', want '$3')"; fails=$((fails + 1)); fi
}
has() { # name, text, part
  case "$2" in *"$3"*) echo "ok    $1" ;; *) echo "FAIL  $1 (got '$2', want a part '$3')"; fails=$((fails + 1)) ;; esac
}

# ---- reading
check "A label finds one element" "$(count '{"label":"new tab"}')" 1
check "A role and a name find it too" "$(count '{"role":{"role":"button","name":"new tab"}}')" 1
check "A part of a label finds it, in any case" "$(count '{"nth":{"target":{"label_starts":"NEW TAB"},"index":0}}')" 1
check "A window has its title, and holds its elements" "$(count '{"within":{"scope":{"role":{"role":"window","name":"Cobalt SQL Works"}},"target":{"label":"new tab"}}}')" 1
check "A snapshot carries Cobalt's state" "$(U snapshot | python -c 'import json,sys; s=json.load(sys.stdin)["snapshot"]; print(len(s["nodes"]), "tabs" in s["data"])')" "1 True"

# ---- acting on elements
tabs=$(A state | python -c 'import json,sys; print(len(json.load(sys.stdin)["invoked"]["result"]["tabs"]))')
A mouse_click --target '{"label":"new tab"}' >/dev/null
check "A mouse click opens a tab" "$(A state | python -c 'import json,sys; print(len(json.load(sys.stdin)["invoked"]["result"]["tabs"]))')" "$((tabs + 1))"
check "wait-for sees the state change" "$(until_ "{\"data_eq\":{\"pointer\":\"/active_tab\",\"value\":$tabs}}")" ok
U set-value '{"label":"Filter servers"}' '"zzz-none"' --quiet >/dev/null
check "set-value fills a box, and the list follows" "$(until_ '{"not_exists":{"label":"server: local"}}')" ok
U set-value '{"label":"Filter servers"}' '""' --quiet >/dev/null
check "Clearing it brings the list back" "$(until_ '{"exists":{"label":"server: local"}}')" ok

# ---- with Cobalt's own verbs: connect, then run with a click on the button
A connect --args '{"profile":"local"}' >/dev/null
for _ in $(seq 40); do
  sleep 0.3
  [ "$(tab 'd["dialog"]')" = "password" ] && A password --args "$(python -c 'import json,sys; print(json.dumps({"password": sys.argv[1]}))' "$pw")" >/dev/null
  [ "$(tab 'isinstance(t["connection"], dict) and "engine" in t["connection"]')" = "True" ] && break
done
n=$(tab 'd["active_tab"]') # connect opens a tab
U set-value '{"label":"editor"}' '"select 41 + 1 as answer"' --quiet >/dev/null
check "set-value fills the editor" "$(tab 't["text"]')" "select 41 + 1 as answer"
click '{"label":"Run"}'
check "Run, by its label, runs the query" "$(until_ "{\"data_eq\":{\"pointer\":\"/tabs/$n/run/state\",\"value\":\"done\"}}" 15000)" ok
check "The answer is there" "$(A results --args '{"set":0}' | grep -c 42)" 1

# ---- keys
A key --args '{"keys":"ctrl-shift-p"}' >/dev/null
check "A key opens the command palette" "$(until_ '{"exists":{"role":{"role":"dialog"}}}')" ok
A key --args '{"keys":"escape"}' >/dev/null
check "Escape closes it" "$(until_ '{"not_exists":{"role":{"role":"dialog"}}}')" ok

# ---- errors
has "A label that is not there" "$(click '{"label":"no such thing"}')" "no node matches"
has "A selector that matches several" "$(click '{"role":{"role":"button"}}')" "more than one"
has "A verb nobody knows" "$(A no_such_verb 2>&1 >/dev/null)" "unknown action"
has "Cobalt's own refusals come through" "$(A connect 2>&1 >/dev/null)" "bad arguments"
has "A wait that ends" "$(until_ '{"exists":{"label":"no such thing"}}' 300)" "timed out"

echo "$fails failed"
exit $((fails > 0))
