#!/usr/bin/env bash
# Themes (w-cc0d): each one in Settings > Appearance, what the editor, the grid, the plan, and
# charts draw with, the toggle command, and the fonts and scale a change of theme must keep.
# Start a test copy first: bash scripts/uia/fresh.sh
# Usage: bash scripts/gpui-themes.sh
set -u
cd "$(dirname "$0")/.."
pipe="${COBALT_PIPE:-cobalt.test}"
pid=$(tr -d '\r\n' < "target/uia${COBALT_SLOT:+-$COBALT_SLOT}.pid")
fails=0

A() { egui-agent-cli --pipe "$pipe" invoke "$@" --quiet; }
look() { A state | python -c 'import json,sys; d=json.load(sys.stdin)["invoked"]["result"]; l=d["look"]; print(eval(sys.argv[1]))' "$1"; }
set_to() { A settings --args "{\"set\":{\"$1\":$2}}" >/dev/null; sleep 0.5; }
count() { target/debug/cobalt-uia.exe --pid "$pid" find "$1" | python -c 'import json,sys; print(json.load(sys.stdin).get("count", 0))'; }
click() { # the centre of the first element the selector finds
  local at; at="$(target/debug/cobalt-uia.exe --pid "$pid" find "$1" | python -c 'import json,sys
e = json.load(sys.stdin).get("elements") or []
print("" if not e else "\"x\":%d,\"y\":%d" % (e[0]["rect"][0] + e[0]["rect"][2] // 2, e[0]["rect"][1] + e[0]["rect"][3] // 2))')"
  [ -z "$at" ] && { echo "  (nothing matches $1)"; return; }
  A pointer --args "{\"action\":\"click\",$at,\"screen\":true}" >/dev/null; sleep 0.6
}
check() { # name, got, want
  if [ "$2" = "$3" ]; then echo "ok    $1"; else echo "FAIL  $1 (got '$2', want '$3')"; fails=$((fails + 1)); fi
}

set_to appearance.theme '"light"'
light="$(look 'sorted(l.items())')"
check "Cobalt Light" "$(look 'd["theme"], l["plan"], l["chart"]')" "('light', '#f27a6b', '#4c78a8')"
set_to appearance.theme '"dark"'
dark="$(look 'sorted(l.items())')"
check "Cobalt Dark" "$(look 'd["theme"], l["plan"], l["chart"]')" "('dark', '#8a2f2b', '#4c78a8')"

# name in the settings file, dark or light, and the editor's and the grid's background
set_to fonts.ui_font '"Georgia"'; set_to fonts.mono_font '"Courier New"'; set_to appearance.ui_scale 1.25
seen=""
while read -r id side back name; do
  set_to appearance.theme "\"$id\""
  check "$name" "$(look 'l["name"], d["theme"], l["editor"], l["grid"]')" "('$name', '$side', '$back', '$back')"
  check "... keeps the fonts and the scale" "$(look 'l["font"], l["mono"], l["size"]')" "('Georgia', 'Courier New', 20.0)"
  seen="$seen$(look 'l["plan"] + l["chart"] + l["band"]')"$'\n'
done <<'T'
high_contrast_dark dark #000000 High Contrast Dark
high_contrast_light light #ffffff High Contrast Light
solarized_dark dark #002b36 Solarized Dark
solarized_light light #fdf6e3 Solarized Light
nord dark #2e3440 Nord
dracula dark #282a36 Dracula
gruvbox dark #282828 Gruvbox Dark
latte light #eff1f5 Catppuccin Latte
T
check "Each has its own plan, chart, and statement colours" "$(printf %s "$seen" | sort -u | grep -c .)" "8"

# the toggle goes to the same theme's other side, or to Cobalt's
toggle() { set_to appearance.theme "\"$1\""; A command --args '{"id":"view.toggle_theme"}' >/dev/null; sleep 0.5; look 'l["name"]'; }
check "The toggle turns high contrast around" "$(toggle high_contrast_dark) / $(toggle high_contrast_light)" "High Contrast Light / High Contrast Dark"
check "... and Solarized" "$(toggle solarized_dark)" "Solarized Light"
check "A theme with one side goes to Cobalt's" "$(toggle nord)" "$(set_to appearance.theme '"light"'; look 'l["name"]')"

# from the Settings dialog
A command --args '{"id":"view.settings"}' >/dev/null; sleep 0.8
check "Settings lists every theme" "$(for t in 'Follow system' 'Cobalt Light' 'Cobalt Dark' 'High Contrast Light' 'High Contrast Dark' 'Catppuccin Latte' 'Solarized Light' 'Solarized Dark' Dracula 'Gruvbox Dark' Nord; do count "name=$t;role=button"; done | grep -vc '^0')" "11"
click "name=High Contrast Dark;role=button"; click "name=Save;role=button"
check "Choosing one there turns it on" "$(look 'l["name"]')" "High Contrast Dark"

# back to Cobalt's, nothing of another theme stays
set_to fonts.ui_font '""'; set_to fonts.mono_font '""'; set_to appearance.ui_scale 1.0
set_to appearance.theme '"dracula"'; set_to appearance.theme '"light"'
check "Cobalt Light is as it was" "$(look 'sorted(l.items())')" "$light"
set_to appearance.theme '"high_contrast_dark"'; set_to appearance.theme '"dark"'
check "Cobalt Dark is as it was" "$(look 'sorted(l.items())')" "$dark"

echo "$fails failed"
exit $((fails > 0))
