#!/usr/bin/env bash
# What Cobalt tells a screen reader (Windows): names, roles, values, and states through UI Automation,
# and the actions a screen reader takes. It uses tools/cobalt-uia, not uipilot, because uipilot reads
# the same tree inside the app and never goes through Windows.
# Start a test copy first: bash scripts/uia/fresh.sh
# Usage: COBALT_PASSWORD=… bash scripts/gpui-screenreader.sh
set -u
. "$(dirname "$0")/lib.sh"
need_password

uia() { timeout 20 target/debug/cobalt-uia.exe --pid "$pid" "$@"; }
# an expression over e, the elements that match
seen_as() { uia find "$1" | python -c 'import json,sys; e=json.load(sys.stdin).get("elements", []); print(eval(sys.argv[1]))' "$2" | tr -d '\r'; }

# ---- the window
check "The window has a name" "$(uia tree | grep -c 'Cobalt SQL Works')" 1
check "Buttons have a role and a name" "$(seen_as 'name=Run;role=button' 'len(e)') $(seen_as 'name=New connection;role=button' 'len(e)')" "1 1"
check "No button is without a name" "$(seen_as 'role=button' '[x["rect"] for x in e if not x["name"]]')" "[]"
check "The sidebar's tabs say which one is open" "$(seen_as 'name^=sidebar ;role=tabitem' '[x["name"] for x in e if x["selected"]]')" "['sidebar Servers']"
check "A button that can't work is disabled" "$(seen_as 'name=Cancel;role=button' 'e[0]["enabled"]')" False

# ---- values, and setting them
uia set 'name=Filter servers;role=edit' zzz-none >/dev/null; sleep "$settle"
check "A box takes a value, and the list follows" "$(seen_as 'name=Filter servers;role=edit' 'e[0]["value"]') $(seen_as 'name=server: local' 'len(e)')" "zzz-none 0"
uia set 'name=Filter servers;role=edit' "" >/dev/null; sleep "$settle"
check "... and gives it up" "$(seen_as 'name=server: local' 'len(e)')" 1

# ---- a query and its result
connect local cobalt_test
text "select 1 as id, 'ann' as name union all select 2, 'bob'"
check "The editor's text is its value" "$(seen_as 'name=editor;role=edit' 'e[0]["value"][:14]')" "select 1 as id"
uia invoke 'name=Run;role=button' >/dev/null; finish
check "Invoking Run runs the query" "$(tab 'r.get("state")')" "done"
check "The result is a grid, with its rows and cells" "$(seen_as 'role=datagrid' 'len(e)') $(seen_as 'name=2, 2, bob;role=dataitem' 'len(e)') $(seen_as 'name=ann;role=dataitem' 'len(e)')" "1 1 1"
check "The status bar says how many rows" "$(seen_as 'name=2 rows;role=statusbar' 'len(e)')" 1

# ---- a dialog
cmd query.options
box='name=SET NOCOUNT ON;role=checkbox'
check "A dialog is a window with a name" "$(seen_as 'name=Execution options for this tab;role=window' 'len(e)')" 1
was=$(seen_as "$box" 'e[0]["toggled"]')
uia toggle "$box" >/dev/null; sleep "$settle"
check "A checkbox says whether it is on, and turns" "$was $(seen_as "$box" 'e[0]["toggled"]')" "False True"
key '{"key":"Escape"}'
check "Escape closes the dialog" "$(seen_as 'name=Execution options for this tab;role=window' 'len(e)')" 0

finished
