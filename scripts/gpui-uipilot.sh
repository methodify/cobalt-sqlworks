#!/usr/bin/env bash
# The agent channel's own commands (uipilot): find, click, fill, and wait by label or role, with no
# screen coordinates; Cobalt's verbs beside them; and the errors a script relies on.
# Start a test copy first: bash scripts/uia/fresh.sh
# Usage: COBALT_PASSWORD=… bash scripts/gpui-uipilot.sh
set -u
. "$(dirname "$0")/lib.sh"
need_password

# uipilot's own selectors and predicates here, not scripts/ui.py's
U() { timeout 20 uipilot --pipe "$COBALT_PIPE" "$@"; }
click() { A click --target "$1" 2>&1 >/dev/null; }
# waits for a predicate, and prints ok or the error
wait_for() { U wait-for "$1" --timeout "${2:-5000}" --quiet 2>&1 >/dev/null | grep . || echo ok; }
count() { U query "$1" | python -c 'import json,sys; print(len(json.load(sys.stdin)["nodes"]))'; }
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
tabs=$(tab 'len(d["tabs"])')
A mouse_click --target '{"label":"new tab"}' >/dev/null
check "A mouse click opens a tab" "$(tab 'len(d["tabs"])')" "$((tabs + 1))"
check "wait-for sees the state change" "$(wait_for "{\"data_eq\":{\"pointer\":\"/active_tab\",\"value\":$tabs}}")" ok
U set-value '{"label":"Filter servers"}' '"zzz-none"' --quiet >/dev/null
check "set-value fills a box, and the list follows" "$(wait_for '{"not_exists":{"label":"server: local"}}')" ok
U set-value '{"label":"Filter servers"}' '""' --quiet >/dev/null
check "Clearing it brings the list back" "$(wait_for '{"exists":{"label":"server: local"}}')" ok

# ---- with Cobalt's own verbs: connect, then run with a click on the button
connect local
n=$(tab 'd["active_tab"]') # connect opens a tab
U set-value '{"label":"editor"}' '"select 41 + 1 as answer"' --quiet >/dev/null
check "set-value fills the editor" "$(tab 't["text"]')" "select 41 + 1 as answer"
click '{"label":"Run"}'
check "Run, by its label, runs the query" "$(wait_for "{\"data_eq\":{\"pointer\":\"/tabs/$n/run/state\",\"value\":\"done\"}}" 15000)" ok
check "The answer is there" "$(A results --args '{"set":0}' | grep -c 42)" 1

# ---- keys
A key --args '{"keys":"ctrl-shift-p"}' >/dev/null
check "A key opens the command palette" "$(wait_for '{"exists":{"role":{"role":"dialog"}}}')" ok
A key --args '{"keys":"escape"}' >/dev/null
check "Escape closes it" "$(wait_for '{"not_exists":{"role":{"role":"dialog"}}}')" ok

# ---- errors
has "A label that is not there" "$(click '{"label":"no such thing"}')" "no node matches"
has "A selector that matches several" "$(click '{"role":{"role":"button"}}')" "more than one"
has "A verb nobody knows" "$(A no_such_verb 2>&1 >/dev/null)" "unknown action"
has "Cobalt's own refusals come through" "$(A connect 2>&1 >/dev/null)" "bad arguments"
has "A wait that ends" "$(wait_for '{"exists":{"label":"no such thing"}}' 300)" "timed out"

finished
