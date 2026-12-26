title: Coding agents
tile: agent
summary: Let Claude Code or another coding agent read the databases you choose. Changes wait for you to run them.

---

A coding agent writes better SQL when it can see the tables. Cobalt can be the way it does that: the agent asks Cobalt, and Cobalt runs queries that only read, on the connections that you allow. The agent never sees a password.

This is off until you turn it on.

## Turn it on

1. In **Settings > Agents**, turn on **Let coding agents use Cobalt**.
2. Right-click a connection, choose **Edit connection**, and turn on **Let coding agents query this connection**. Do this for each connection that the agent may use. It can't see that others exist. Bacpac files and DuckDB servers can't be allowed.
3. Copy the command from **Settings > Agents**, and run it once in a terminal. For Claude Code, it looks like this:

```bash
claude mcp add --transport stdio cobalt -- "C:\path\to\cobalt.exe" mcp
```

![The switch and command in the Agents settings](settings-agents.webp "Settings has the command with the right path for your computer.")

Other agents that support the Model Context Protocol work too. They need the same program, with the argument `mcp`, over standard input and output.

Cobalt has to be open while the agent works. An agent can't sign in, so if a connection asks you for a password or a browser sign-in, connect to it in Cobalt first.

> **What a query returns goes to the agent, and from there to the company that runs its model.** Allow only connections whose data may go there.

## What an agent can do

- List the connections you allow, and their tables, views, and procedures.
- See a table's columns, keys, and indexes, and the definition of a view or procedure.
- Run one query at a time that only reads.
- Get a query's estimated plan, with [Cobalt's findings](plans).
- Propose a script for you to run.

## Changes are yours to run

When an agent wants to change something, it proposes a script. The script opens in a new tab behind the one you're in, with the agent's reason above it, and a notification tells you. Read it, change it if you like, and choose **Run** or **Dismiss**.

![A proposed script in a tab, with the agent's reason and the Run and Dismiss buttons](agent-proposal.webp "Nothing runs until you choose Run.")

The agent learns how many rows changed, or the error. It doesn't get rows from the script unless you turn on **Return a proposal's rows**.

## See and stop it

While an agent is connected, the status bar shows **Agent connected**. Click it to see what the agent did.

![The list of what an agent did](agent-activity.webp "Stop disconnects the agent, and turns off the setting."){.narrow}

An agent's queries are also in your [history](history), under its name.

## How reading only is kept

Cobalt checks each query before it sends it, and refuses anything that isn't clearly a read. Then it runs the query where the database itself refuses or undoes changes: a read-only transaction on PostgreSQL, a file opened as read-only for SQLite and DuckDB, a request marked as read-only for Kusto, and a transaction that is always rolled back on SQL Server.

This doesn't replace permissions. For a production server, allow a connection whose login can only read.

## Limits

**Settings > Agents** also has the limits: 200 rows for a query unless the agent asks for more, 1,000 rows at most, 40,000 characters for an answer, 1,000 characters for one value, and 30 seconds for a query.
