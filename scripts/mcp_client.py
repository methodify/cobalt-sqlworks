"""A small MCP client over stdio, for the check scripts: it starts `cobalt mcp` as an agent would.

Reads one call per line from standard input, `tool {json arguments}`, and prints one line of JSON per
answer: {"ok": bool, "text": str}. `tools` prints the tools' names. Blank lines are ignored.
Usage: mcp_client.py <cobalt.exe> <agent name>
"""
import json
import subprocess
import sys

p = subprocess.Popen([sys.argv[1], "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8")
n = 0


def ask(method, params):
    global n
    n += 1
    p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": n, "method": method, "params": params}) + "\n")
    p.stdin.flush()
    while True:
        line = p.stdout.readline()
        if not line:
            sys.exit("cobalt mcp ended")
        m = json.loads(line)
        if m.get("id") == n:
            return m


hello = ask("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": sys.argv[2], "version": "1"}})
assert hello["result"]["serverInfo"]["name"] == "cobalt", hello
p.stdin.write(json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}) + "\n")
p.stdin.flush()
for line in iter(sys.stdin.readline, ""):
    line = line.strip()
    if not line:
        continue
    if line == "tools":
        out = [t["name"] for t in ask("tools/list", {})["result"]["tools"]]
    else:
        tool, _, args = line.partition(" ")
        r = ask("tools/call", {"name": tool, "arguments": json.loads(args or "{}")})
        out = {"ok": not r["result"].get("isError", False), "text": r["result"]["content"][0]["text"]} if "result" in r else {"ok": False, "text": r["error"]["message"]}
    print(json.dumps(out), flush=True)
p.stdin.close()
sys.exit(p.wait(10))
