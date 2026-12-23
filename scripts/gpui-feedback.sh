#!/usr/bin/env bash
# Help > Send Feedback: the picture of the window, drawing and redacting on it, the draft that
# survives closing, what is copied and saved, and the switch that turns it off.
# Start a test copy first: bash scripts/uia/fresh.sh
# Uses the clipboard. Needs no server.
# Usage: bash scripts/gpui-feedback.sh
set -u
cd "$(dirname "$0")/.."
pipe="${COBALT_PIPE:-cobalt.test}"
tag="uia${COBALT_SLOT:+-$COBALT_SLOT}"
pid=$(tr -d '\r\n' < "target/$tag.pid")
png="target/$tag-feedback.png"
fails=0

A() { egui-agent-cli --pipe "$pipe" invoke "$@" --quiet; }
uia() { target/debug/cobalt-uia.exe --pid "$pid" "$@"; }
count() { uia find "$1" | python -c 'import json,sys; print(json.load(sys.stdin).get("count", 0))' | tr -d '\r'; }
rect() { uia find "$1" | python -c 'import json,sys; print(*json.load(sys.stdin)["elements"][0]["rect"])' | tr -d '\r'; }
pointer() { A pointer --args "$1" >/dev/null; sleep 0.4; }
click() {
  local x y w h
  read -r x y w h < <(rect "$1" 2>/dev/null)
  if [ -n "${h:-}" ]; then pointer "{\"action\":\"click\",\"x\":$((x + w / 2)),\"y\":$((y + h / 2)),\"screen\":true}"; else echo "  (nothing matches $1)"; fi
}
check() { # name, got, want
  if [ "$2" = "$3" ]; then echo "ok    $1"; else echo "FAIL  $1 (got '$2', want '$3')"; fails=$((fails + 1)); fi
}
wait_for() { for _ in $(seq 40); do [ "$(count "$1")" -ge 1 ] && return; sleep 0.25; done; echo "  (never saw $1)"; }
clip() { powershell -NoProfile -Command 'Get-Clipboard -Raw' | tr -d '\r'; }
send() { A command --args '{"id":"help.feedback"}' >/dev/null; sleep 0.8; }
picture="name~=feedback picture, "
drag() { # from and to, as percentages of the picture's box
  local x y w h
  read -r x y w h < <(rect "$picture")
  pointer "{\"action\":\"drag\",\"x\":$((x + w * $1 / 100)),\"y\":$((y + h * $2 / 100)),\"x2\":$((x + w * $3 / 100)),\"y2\":$((y + h * $4 / 100)),\"screen\":true}"
}
marks() { uia find "$picture" | python -c 'import json,sys; print(json.load(sys.stdin)["elements"][0]["name"].split(", ")[1])' | tr -d '\r'; }

# a white 800 x 500 picture, so the checks don't depend on the screen: Windows gives no pictures of
# a window while it is locked, and Cobalt then says so
send; sleep 0.5
shown=$(($(count "$picture") + $(count "name~=take a picture of its window")))
check "A picture of the window, or why there is none" "$shown" "1"
[ "$(count "$picture")" = 1 ] || echo "  (no picture of the window: is the screen locked?)"
python -I - "$png" <<'PY'
import struct, sys, zlib
part = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d))
raw = (b"\0" + b"\xff" * 2400) * 500
open(sys.argv[1], "wb").write(b"\x89PNG\r\n\x1a\n" + part(b"IHDR", struct.pack(">IIBBBBB", 800, 500, 8, 2, 0, 0, 0)) + part(b"IDAT", zlib.compress(raw)) + part(b"IEND", b""))
PY
A feedback_open --args "{\"path\":\"$(cygpath -m "$PWD/$png")\"}" >/dev/null; wait_for "$picture"
check "An opened picture has no marks" "$(marks)" "0 marks"
drag 20 60 40 70
check "A drag draws" "$(marks)" "1 mark"
click "name=feedback box"; drag 50 60 60 70
click "name=feedback redact"; drag 40 40 60 50
check "A box and a redaction" "$(marks)" "3 marks"
rm -f "$png"; A feedback_save --args "{\"path\":\"$(cygpath -m "$PWD/$png")\"}" >/dev/null; sleep 0.8
# the middle of the picture is at 50 % whatever its shape, so the redaction's lower half is at 45-50 %
pixels() { python -I - "$png" <<'PY'
import struct, sys, zlib
d = open(sys.argv[1], "rb").read()
w, h, depth, kind = struct.unpack(">IIBB", d[16:26])
i, raw = 8, b""
while i < len(d):
    n, t = struct.unpack(">I4s", d[i:i + 8])
    if t == b"IDAT": raw += d[i + 8:i + 8 + n]
    i += 12 + n
raw, bpp = zlib.decompress(raw), {2: 3, 6: 4}[kind]
stride, prev, rows, p = w * bpp, bytes(w * bpp), [], 0
for _ in range(h):
    f, line = raw[p], bytearray(raw[p + 1:p + 1 + stride]); p += 1 + stride
    if f:
        for x in range(stride):
            a = line[x - bpp] if x >= bpp else 0
            b, c = prev[x], prev[x - bpp] if x >= bpp else 0
            if f == 1: q = a
            elif f == 2: q = b
            elif f == 3: q = (a + b) // 2
            else:
                e = a + b - c; q = min((abs(e - a), 0, a), (abs(e - b), 1, b), (abs(e - c), 2, c))[2]
            line[x] = (line[x] + q) & 255
    rows.append(bytes(line)); prev = rows[-1]
px = lambda x, y: tuple(rows[y][x * bpp:x * bpp + 3])
solid = all(px(x, y) == (0, 0, 0) for y in range(h * 46 // 100, h * 49 // 100) for x in range(w * 45 // 100, w * 55 // 100))
red = sum(px(x, y) == (0xe5, 0x3e, 0x3e) for y in range(h) for x in range(w))
print("solid" if solid else "not solid", "ink" if red > 100 else "no ink", w, h)
PY
}
check "The saved picture: size, ink, a solid redaction" "$(pixels | tr -d '\r')" "solid ink 800 500"

click "name=feedback undo"
check "Undo takes the last mark" "$(marks)" "2 marks"
click "name=feedback note"
A type_text --args '{"text":"it broke"}' >/dev/null; sleep 0.5
click "name=feedback copy note"
check "The copied note" "$(clip | head -1)" "it broke"
check "It ends with the version" "$(clip | LC_ALL=C grep -c '^Cobalt [0-9].* theme .* scale [0-9]*%')" "1"
click "name=feedback copy picture"
check "The copied picture" "$(powershell -NoProfile -Command 'Add-Type -AssemblyName System.Windows.Forms; if ([Windows.Forms.Clipboard]::ContainsData("PNG")) { "image" }' | tr -d '\r')" "image"

powershell -NoProfile -Command 'Set-Clipboard x'
click "name=feedback open github issue"
check "An issue copies the picture and says what to do" "$(powershell -NoProfile -Command 'Add-Type -AssemblyName System.Windows.Forms; if ([Windows.Forms.Clipboard]::ContainsData("PNG")) { "image" }' | tr -d '\r') $(A state | grep -c "The issue opens in your browser. The picture is copied")" "image 1"

A press --args '{"key":"Escape"}' >/dev/null; sleep 0.5
check "Escape closes it" "$(count "$picture")" "0"
send; wait_for "$picture"
check "Opened again, the draft is back" "$(marks)" "2 marks"
click "name=feedback retake"; sleep 1.2
check "Retake drops the marks" "$(count "name~=feedback picture, 2")" "0"
check "Retake comes back with the note" "$(uia find "name=feedback note" | grep -c "it broke")" "1"
A press --args '{"key":"Escape"}' >/dev/null; sleep 0.5

menu_has() { click "name=menu help"; count "role=menuitem;name~=Send Feedback"; A press --args '{"key":"Escape"}' >/dev/null; sleep 0.3; }
check "It is in the Help menu" "$(menu_has)" "1"
A settings --args '{"set":{"features.feedback":false}}' >/dev/null; sleep 0.6
check "Turned off, it is not in the menu" "$(menu_has)" "0"
send
check "Turned off, the command opens nothing" "$(count "$picture")" "0"
A settings --args '{"set":{"features.feedback":true}}' >/dev/null
rm -f "$png"
echo "$fails failed"
[ "$fails" = 0 ]
