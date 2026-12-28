# shellcheck shell=bash
# What the check scripts (scripts/gpui-*.sh) share. Source it first: `. "$(dirname "$0")/lib.sh"`.
# It goes to the repository's root, and works on the test copy whose pipe is COBALT_PIPE. Elements are
# found by label or role with uipilot; scripts/ui.py has the selector's syntax and the verbs.
# A script that needs SQL Server reads its password with `need_password`, and each ends with `finished`.
cd "$(dirname "${BASH_SOURCE[0]}")/.." || exit 2
export COBALT_PIPE="${COBALT_PIPE:-cobalt.test}"
slot="${COBALT_SLOT:+-$COBALT_SLOT}"
home="target/uia-home$slot" # the test copy's data
pid=$(cat "target/uia$slot.pid" 2>/dev/null | tr -d '\r\n') # none for a headless copy
fails=0
settle=0.4 # after a key or a click, for the frame that shows what it did

headless() { [ "${COBALT_SLOT:-}" = headless ]; } # GPUI has no clipboard without a display
need_password() { pw="${COBALT_PASSWORD:?set COBALT_PASSWORD}"; }
native() { cygpath -m "$1" 2>/dev/null || printf %s "$1"; } # a path as the app reads it
finished() { echo "$fails failed"; exit $((fails > 0)); }
context() { # what the app was doing, for a failure nobody can watch (CI)
  headless || return 0
  tab '"      dialog %s, connection %s\n      run %s" % (d["dialog"], json.dumps(t.get("connection")), json.dumps(r)[:1500])' 2>&1
}
check() { # name, got, want
  if [ "$2" = "$3" ]; then echo "ok    $1${TIMES:+ ($SECONDS s)}"; else echo "FAIL  $1 (got '$2', want '$3')"; fails=$((fails + 1)); context; fi
}

# ---- the app
A() { timeout 20 uipilot --pipe "$COBALT_PIPE" invoke "$@" --quiet </dev/null; }
ui() { python scripts/ui.py "$@" </dev/null; }
quoted() { # a JSON string
  local s=${1//\\/\\\\}; s=${s//\"/\\\"}; s=${s//$'\n'/\\n}; s=${s//$'\r'/\\r}; s=${s//$'\t'/\\t}; printf '"%s"' "$s"
}
tab() { ui state "$1"; }            # an expression over t, the active tab, and d, the whole state
of() { ui of "$1" "$2" "$3"; }      # a verb, its arguments, and an expression over d, its answer
until_() { ui until "$1" "${2:-10}" >/dev/null; } # waits for an expression over the state

until_is() { ui until_is "$@" >/dev/null; } # what to evaluate, what it should print, [seconds]

# ---- elements
count() { ui count "$1"; }
seen() { ui seen "$@"; }            # how many match, once some do: selector, [seconds]
gone() { ui gone "$@"; }            # "yes" once none do
names() { ui names "$1"; }
click() { ui click "$@" 2>&1; sleep "$settle"; } # selector, [click|dblclick|rclick|hover], [arguments]
el() { ui el "$1" "$2"; }           # an expression over e: its value, enabled, rect, ...
rect() { ui rect "$1"; }            # x y w h, in the window's pixels
centre() { ui centre "$1"; }        # x y
pointer() { A pointer --args "$1" >/dev/null; sleep "$settle"; } # Cobalt's own, at a point in the window
set_box() { uipilot --pipe "$COBALT_PIPE" set-value "{\"role\":{\"role\":\"text_input\",\"name\":\"$1\"}}" "$(quoted "$2")" --quiet </dev/null >/dev/null; sleep 0.6; } # an edit box's label, text; replaces what was there
shot() { uipilot --pipe "$COBALT_PIPE" screenshot </dev/null | python scripts/save_shot.py "$1" >/dev/null; } # needs --features agent-shots
fill() { click "name=$1;role=edit"; typ "$2"; }  # types into it

# ---- the keyboard, and commands
key() { A press --args "$1" >/dev/null; sleep "$settle"; }
typ() { A type_text --args "{\"text\":$(quoted "$1")}" >/dev/null; sleep "$settle"; }
cmd() { A command --args "{\"id\":\"$1\"}" >/dev/null; sleep "${2:-0.8}"; }
settings() { A settings --args "{\"set\":{$1}}" >/dev/null; sleep 0.5; } # '"a.setting":true'
set_to() { settings "\"$1\":$2"; }  # a setting, its JSON value
clip() { powershell -NoProfile -Command 'Get-Clipboard -Raw' | tr -d '\r'; } # the clipboard's text (Windows)

# ---- queries
text() { A set_query --args "{\"text\":$(quoted "$1")}" >/dev/null; sleep 0.2; }
start() { text "$1"; A run --args "${2:-{\"mode\":\"all\"\}}" >/dev/null; } # sql, run arguments
finish() { sleep 0.3; until_ 'r.get("state") not in (None, "running", "cancelling")' "${1:-90}"; sleep 0.2; }
run() { start "$@"; finish; }
value() { of results '{"set":0}' 'd["rows"][0][0]'; }
password() { A password --args "{\"password\":$(quoted "$pw")}" >/dev/null 2>&1; }
connect() { # profile, [database]; answers the password prompt
  local settled='isinstance(t["connection"], dict)'
  A connect --args "{\"profile\":\"$1\"${2:+,\"database\":\"$2\"}}" >/dev/null; sleep 0.3
  until_ "d['dialog'] == 'password' or $settled"
  if [ "$(tab 'd["dialog"]')" = password ]; then password; sleep 0.3; until_ "$settled" 20; fi
  [ "$(tab "$settled and 'engine' in t['connection']")" = True ] || echo "  (no connection to $1 ${2:-})"
}
login() { # answers the password prompt when it comes, and waits for the tab's catalog
  local loaded='(t.get("catalog_objects") or 0) != 0'
  until_ "d['dialog'] == 'password' or $loaded"
  [ "$(tab 'd["dialog"]')" = password ] && password
  until_ "$loaded" 20
}

# ---- completion: the list at the caret, through the saved test case
reports="$home/data/completion-reports"
offered() { # an expression over have, the labels, and items
  rm -f "$reports"/*.json; cmd editor.save_completion_report
  python -c 'import glob,json,sys
items = json.load(open(glob.glob(sys.argv[1] + "/*.json")[0], encoding="utf-8"))["items"]; have = [i["label"] for i in items]; print(eval(sys.argv[2]))' "$reports" "$1" | tr -d '\r'
}
offers() { # words; "yes" when all of them are there
  local w="" x; for x in "$@"; do w+="$(quoted "$x"),"; done
  offered "'yes' if all(w in have for w in [$w]) else have[:8]"
}
