"""Find, click and wait for elements of a running dev Cobalt by label, through uipilot.

The check scripts call this through scripts/lib.sh. The app is the one on the pipe COBALT_PIPE.

A selector is `key=value` pairs joined by `;`, as in tools/cobalt-uia: `name=Run`, `name^=tab `
(starts with), `name~=rows` (contains, any case), `role=button` (uipilot's roles, with `edit`,
`window` for a dialog, `statusbar`, and `progressbar` as other names), `nth=1`.

  ui.py count|names|find|rect|centre SEL   rect is x y w h, and centre x y, in window pixels
  ui.py seen SEL [seconds]                 waits for a match, then counts
  ui.py gone SEL [seconds]                 waits until nothing matches; prints yes or no
  ui.py click SEL [action] [args]          waits for a match; the action is click, dblclick, rclick or hover
  ui.py drag SEL SEL                       from the middle of one element to the middle of another
  ui.py state EXPR                         EXPR over d (the state), t (the active tab), r (its run),
                                           and c (a notebook's selected cell)
  ui.py until EXPR [seconds]               waits until EXPR over the state is true; prints yes or no
  ui.py until_is CODE WANT [seconds]       waits until what `state CODE` prints is WANT
  ui.py el SEL EXPR                        EXPR over e, the element as `find` gives it; "" if there is none
  ui.py of VERB ARGS EXPR                  EXPR over d, what a Cobalt verb returns

Set UI_WINDOW to look in one window, by how its title starts. Set UI_PICK=last to take the last
enabled match, not the first: a dialog's own elements come after those behind it.
"""

import contextlib
import io
import json
import os
import re
import subprocess
import sys
import time

PIPE = os.environ.get("COBALT_PIPE", "cobalt.test")
WINDOW = os.environ.get("UI_WINDOW")
LAST = os.environ.get("UI_PICK") == "last"
ROLES = {"edit": ("text_input", "passwordinput"), "window": ("dialog",), "statusbar": ("status",), "progressbar": ("progressindicator",)}
CLICKS = {"click": "mouse_click", "dblclick": "double_click", "rclick": "right_click", "hover": "hover"}


def call(*args):
    p = subprocess.run(["uipilot", "--pipe", PIPE, *args], stdin=subprocess.DEVNULL, capture_output=True, encoding="utf-8", timeout=20)
    if p.returncode:
        raise RuntimeError((p.stderr or p.stdout).strip())
    return json.loads(p.stdout) if p.stdout.strip() else {}


def invoke(verb, args=None, target=None):
    extra = (["--target", json.dumps(target)] if target else []) + (["--args", json.dumps(args)] if args else [])
    return (call("invoke", verb, *extra, "--quiet").get("invoked") or {}).get("result")


def find(selector):
    parts = {}
    for part in selector.split(";"):
        m = re.fullmatch(r"(name|role|nth)([~^]?)=(.*)", part, re.S)
        if not m:
            sys.exit(f"ui.py: can't read the selector part {part!r}")
        parts[m[1] + m[2]] = m[3]
    role = parts.get("role")
    roles = ROLES.get(role, (role,)) if role else ()
    # uipilot has one test for the label or the role; the rest is checked here
    if "name" in parts:
        tests = [{"label": parts["name"]}]
    elif "name^" in parts:
        tests = [{"label_starts": parts["name^"]}]
    elif "name~" in parts:
        tests = [{"label_contains": parts["name~"]}]
    else:
        tests = [{"role": {"role": r}} for r in roles]
    if WINDOW:
        tests = [{"within": {"scope": {"label_starts": WINDOW}, "target": t}} for t in tests]
    out = []
    for n in [n for t in tests for n in call("query", json.dumps(t))["nodes"]]:
        name = n.get("label") or ""
        if (roles and n["role"] not in roles) or not name.startswith(parts.get("name^", "")):
            continue
        x, y, x2, y2 = n.get("rect") or (0, 0, 0, 0)
        out.append({"name": name, "role": n["role"], "value": n.get("value"), "enabled": n.get("enabled", True), "focused": n.get("focused", False), "rect": [round(x), round(y), round(x2 - x), round(y2 - y)], "node": n.get("node_id"), **(n.get("attrs") or {})})
    if "nth" in parts:
        out = out[int(parts["nth"]):][:1]
    return out


def poll(probe, seconds):
    until = time.monotonic() + seconds
    while True:
        got = probe()
        if got or time.monotonic() > until:
            return got
        time.sleep(0.1)


def pick(selector, seconds=5):
    def one():
        found = [e for e in find(selector) if e["enabled"]] if LAST else find(selector)
        return found[-1 if LAST else 0] if found else None

    e = poll(one, seconds)
    if not e:
        print(f"  (nothing matches {selector})", file=sys.stderr)
        sys.exit(1)
    return e


def state():
    d = invoke("state")
    i = d.get("active_tab")
    t = d["tabs"][i] if i is not None and i < len(d["tabs"]) else {}
    cells = t.get("cells") or []
    return {"d": d, "t": t, "r": t.get("run") or {}, "cells": cells, "c": cells[t["selected_cell"]] if cells else None, "json": json, "re": re}


def show(code, names):
    """Print an expression's value, or run statements that print."""
    try:
        value = None if code.lstrip().startswith("print(") else compile(code, "check", "eval")
    except SyntaxError:
        value = None
    if value:
        print(eval(value, names))
    else:
        exec(code, names)


def main(verb, *a):
    if verb == "count":
        print(len(find(a[0])))
    elif verb == "names":
        for e in find(a[0]):
            print(e["name"])
    elif verb == "find":
        found = find(a[0])
        print(json.dumps({"count": len(found), "elements": found}, ensure_ascii=False))
    elif verb == "rect":
        print(*pick(a[0], float(a[1]) if len(a) > 1 else 0)["rect"])
    elif verb == "centre":
        x, y, w, h = pick(a[0])["rect"]
        print(x + w // 2, y + h // 2)
    elif verb == "seen":
        print(len(poll(lambda: find(a[0]), float(a[1]) if len(a) > 1 else 5)))
    elif verb == "gone":
        print("yes" if poll(lambda: not find(a[0]), float(a[1]) if len(a) > 1 else 5) else "no")
    elif verb == "click":
        invoke(CLICKS[a[1] if len(a) > 1 and a[1] else "click"], json.loads(a[2]) if len(a) > 2 else None, {"node": pick(a[0])["node"]})
    elif verb == "drag":
        invoke("drag", {"to": {"node": pick(a[1])["node"]}}, {"node": pick(a[0])["node"]})
    elif verb == "state":
        show(a[0], state())
    elif verb == "until":
        print("yes" if poll(lambda: eval(a[0], state()), float(a[1]) if len(a) > 1 else 10) else "no")
    elif verb == "until_is":
        def same():
            with contextlib.redirect_stdout(io.StringIO()) as out:
                show(a[0], state())
            return out.getvalue().strip() == a[1]

        print("yes" if poll(same, float(a[2]) if len(a) > 2 else 10) else "no")
    elif verb == "el":
        found = find(a[0])
        print(eval(a[1], {"e": found[-1 if LAST else 0], "re": re}) if found else "")
    elif verb == "of":
        show(a[2], {"d": invoke(a[0], json.loads(a[1]) if a[1] else None), "json": json, "re": re})
    else:
        sys.exit(f"ui.py: no verb {verb!r}")


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8", newline="\n")
    sys.stderr.reconfigure(encoding="utf-8", newline="\n")
    try:
        main(*sys.argv[1:])
    except (RuntimeError, subprocess.TimeoutExpired) as e:
        sys.exit(f"  (uipilot: {e})")
