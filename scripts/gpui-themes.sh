#!/usr/bin/env bash
# Themes (w-cc0d): each one in Settings > Appearance, what the editor, the grid, the plan, and
# charts draw with, the toggle command, and the fonts and scale a change of theme must keep.
# Start a test copy first: bash scripts/uia/fresh.sh
# Usage: bash scripts/gpui-themes.sh
set -u
. "$(dirname "$0")/lib.sh"

look() { tab "[($1) for l in [d['look']]][0]"; }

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
toggle() { set_to appearance.theme "\"$1\""; cmd view.toggle_theme; look 'l["name"]'; }
check "The toggle turns high contrast around" "$(toggle high_contrast_dark) / $(toggle high_contrast_light)" "High Contrast Light / High Contrast Dark"
check "... and Solarized" "$(toggle solarized_dark)" "Solarized Light"
check "A theme with one side goes to Cobalt's" "$(toggle nord)" "$(set_to appearance.theme '"light"'; look 'l["name"]')"

# from the Settings dialog
cmd view.settings
check "Settings lists every theme" "$(for t in 'Follow system' 'Cobalt Light' 'Cobalt Dark' 'High Contrast Light' 'High Contrast Dark' 'Catppuccin Latte' 'Solarized Light' 'Solarized Dark' Dracula 'Gruvbox Dark' Nord; do count "name=$t;role=button"; done | grep -vc '^0')" "11"
click "name=High Contrast Dark;role=button"; click "name=Save;role=button"
check "Choosing one there turns it on" "$(look 'l["name"]')" "High Contrast Dark"

# back to Cobalt's, nothing of another theme stays
set_to fonts.ui_font '""'; set_to fonts.mono_font '""'; set_to appearance.ui_scale 1.0
set_to appearance.theme '"dracula"'; set_to appearance.theme '"light"'
check "Cobalt Light is as it was" "$(look 'sorted(l.items())')" "$light"
set_to appearance.theme '"high_contrast_dark"'; set_to appearance.theme '"dark"'
check "Cobalt Dark is as it was" "$(look 'sorted(l.items())')" "$dark"

finished
