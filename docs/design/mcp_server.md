# MCP server: coding agents query through Cobalt

*Status: agreed 2026-12-23, built 2026-12-24 (w-a852). `cobalt mcp` and the pipe are `crates/cobalt-mcp`;
the rules are `cobalt_workbench::agents`; the checker is `cobalt_sql::readonly::agent_may_run`. Checks:
`crates/cobalt-workbench/tests/agents.rs` and `scripts/gpui-agents.sh`.*

A coding agent such as Claude Code can list the connections you allow, look at their tables, and run
read-only queries. It never sees a password. When it wants to change data, it proposes a script,
which opens in Cobalt for you to run or dismiss.

D014 and D015 settled the outline: the server ships in release builds, is off by default, and reads
only. The development build's `agent` feature is a separate channel, and stays out of releases.

## 1. How an agent connects

```
Claude Code  ── stdio ──  cobalt mcp  ── local pipe ──  the Cobalt window you have open
```

The agent starts `cobalt mcp`, the same program as the app. It opens no window and holds no
credentials. It passes requests to the running Cobalt, which checks the rules and runs the queries.

- **Why stdio.** The MCP specification (2026-07-28) recommends it for local servers. A local web
  server would need a port, a token, and a check of each request's origin, because web pages can
  reach local ports.
- **Why one program.** There is nothing more to install or update. A test on Windows confirmed that
  a program without a console can still talk over standard input and output.
- **When Cobalt isn't open**, the tools answer "Open Cobalt first". They don't start it.

**Settings > Agents** shows the command to copy, for example:
`claude mcp add --transport stdio cobalt -- "C:\…\cobalt.exe" mcp`

## 2. Who can connect

The pipe accepts only your user account, set explicitly, because the Windows default lets other
accounts read. There is no token: a program running as you could read the token from the agent's
settings file, so it would add a step without adding protection.

What protects you is what a connected program can do: read the connections you allowed, and nothing
else.

## 3. Which connections

- **Settings > Agents > Let coding agents use Cobalt** turns the server on. It is off by default.
- Each connection has **Let coding agents query this connection**, in the connection dialog. It is
  off by default, and an agent can't see that other connections exist.
- The switch explains that query results go to the agent, and from there to the company that runs
  its model.

An agent uses only a sign-in that already works without you: a saved password, or an Entra sign-in
that renews silently. If it needs a prompt, the tool answers "Connect to *name* in Cobalt first". An
agent can never open a password prompt or a browser.

Agent queries run in their own database sessions, named `Cobalt SQL Works (agent)` on the server, so
they don't touch your tabs' transactions or temporary tables. A session closes after 10 idle minutes.

## 4. Tools

| Tool | What it does |
|---|---|
| `list_connections` | The allowed connections: name, engine, version, default database |
| `list_objects` | Tables, views, and procedures in a database, with a name filter |
| `describe_object` | Columns, keys, indexes, and the definition |
| `query` | Runs one read-only statement and returns columns and rows |
| `explain` | The estimated plan, with Cobalt's findings, without running the query |
| `propose_script` | Opens a script in Cobalt for you to decide on, with the agent's reason |
| `proposal_status` | Waiting, dismissed, or run: with the rows affected or the error |

**Limits.** These are settings, and an agent can ask for less but never for more:

| Limit | Default |
|---|---|
| Rows | 200, up to 1,000 if the agent asks |
| Response size | 40,000 characters. Claude Code moves text over 50,000 to a file. |
| Text in one cell | 1,000 characters |
| Time | 30 seconds |
| At once | One query per connection |

A cut result says so, and by which limit.

## 5. What "read-only" means

**The read-only guard isn't strict enough for this.** It asks a person, so it lets through what
only looks harmless, such as a temporary table or a `COMMIT`. Agents get a stricter check that
refuses what it doesn't know.

Agent queries get two layers:

1. **A check before sending.** Cobalt's own lexer reads the statement. It must be a single `SELECT`
   or `WITH`, and must not contain a word that writes or runs something, such as `INTO`, `INSERT`,
   `EXEC`, `DROP`, or `COMMIT`, outside quotes and comments. Functions that reach other servers or
   files, such as `OPENROWSET`, are refused. In T-SQL the words matter as much as the first one:
   `SELECT 1 EXEC …` is two statements with nothing between them.
2. **A barrier in the database.**

| Engine | Barrier |
|---|---|
| PostgreSQL | A `READ ONLY` transaction. The server refuses writes. |
| SQLite, DuckDB | The file is opened read-only. DuckDB also gets `enable_external_access = false`, because its queries can read other files. |
| SQL Server, Azure SQL, Fabric | A transaction that is always rolled back |

SQL Server has no read-only transaction, and there the check carries most of the weight. In a test, a
rollback undid `SELECT … INTO`, but a script that committed first got its table through. That is why
`COMMIT` never passes the check.

**DuckDB opens a file once per program**, and both of its settings hold for all of it. So an agent can
query a DuckDB file only while you aren't connected to it, and is told so otherwise. Its session closes
after each query, so that you can write to the file again.

A false alarm costs little: the agent is told why, and can propose the script instead.

**Neither layer replaces permissions.** A heavy query still loads the server, and a function on
PostgreSQL can act outside the transaction. For production, the settings page recommends a login that
can only read.

## 6. Proposals

A proposal opens a new query tab on that connection. A bar above the editor gives the agent's reason
and offers **Run** and **Dismiss**. Nothing runs until you choose.

- You can edit the script first. The agent is told that you did, and gets the text that ran.
- On a connection with the read-only guard, the guard asks as it always does.
- The agent learns the rows affected or the error. To also give it the rows a script returns, turn on
  **Settings > Agents > Return a proposal's rows**. It is off by default.
- A proposal is for its own connection. If you move its tab to another one, or stop allowing agents on
  that connection, the agent is told that you dismissed it, and learns nothing about what you run there.
- The tab doesn't take the focus. A notification says it arrived. At most five can wait at a time.
- There is no "always allow".

## 7. What you see

- The status bar shows **Agent connected** while one is. Click it for the queries it ran, and for
  **Stop**, which disconnects it, cancels its query, and turns off the switch in **Settings > Agents**.
- Agent queries appear in the history, marked with the agent's name. The agent supplies that name,
  so it is a label and not proof.

Text in a database can contain instructions meant for an agent. Cobalt marks results as data, but
can't stop an agent from following them. The limits above are what hold in that case.

## 8. How it is built

- **`rmcp`, the official Rust SDK** (3.17.0, Apache-2.0), in a new crate, `cobalt-mcp`. The 2026-07-28
  specification dropped the opening handshake that earlier versions need, and the SDK speaks both.
- The rules live in the app, not in `cobalt mcp`, so a different client on the pipe meets them too.
- The checker goes in `cobalt-sql`, with a test for every way around it that we can think of.

Order: the checker; the pipe, settings, and connection switch; the reading
tools; proposals; then a test with Claude Code against the Docker databases.

**Not in the first version:** Spark and DAX, local tables, exports, and choosing which schemas an
agent sees.

## 9. Decisions

The founder decided on 2026-12-23:

1. **Connections** are allowed one at a time.
2. **Proposals** give the agent the outcome only. A setting, off by default, also returns the rows.
3. **Sign-ins.** An agent can never cause a sign-in prompt.
4. **Limits.** 200 rows and 30 seconds are the defaults, and the limits are settings.
