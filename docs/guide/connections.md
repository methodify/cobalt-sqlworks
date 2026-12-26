title: Connections
tile: connect
summary: Create, group, and color connections, and reach databases behind SSH servers, named pipes, and Azure.

---

A connection is saved with its server, sign-in, and options, so you set it up once. Connections live in the **Servers** sidebar and in the picker that opens when you connect a tab.

## Create a connection

Press {key:connection.new}, fill in the fields, and choose **Save & Connect**. To save without connecting, choose **Save**.

![The New connection dialog](connection-new.webp "The fields change with the engine you choose.")

| Field | What to enter |
|---|---|
| **Engine** | The kind of database. See [PostgreSQL, SQLite, DuckDB, and others](other-databases). |
| **Server** | A name or address, such as `sql01`, `sql01\SALES`, or `contoso.database.windows.net` |
| **Port** | Only if the server doesn't use the usual one |
| **Authentication** | How you sign in. See [Sign in](sign-in). |
| **Database** | The database to open first. Leave it empty for your login's default. |
| **Name** | What Cobalt calls the connection. If it is empty, Cobalt shows the server's name. |

If you have a connection string from an application, paste it under **Connection string** and choose **Apply**. Cobalt fills in the fields from it.

### Find an Azure SQL database

To choose from your own subscriptions, choose **Browse Azure**. After you sign in, you see each subscription's servers and databases. Pick a database to fill in the connection.

If a server's firewall refuses your address, Cobalt offers to add a rule for that one address. It adds nothing until you choose **Add firewall rule**.

### Connect to LocalDB or a named pipe

These work on Windows:

- For SQL Server Express LocalDB, enter `(localdb)\MSSQLLocalDB` as the server and choose **Windows Authentication**. Cobalt starts the instance if it isn't running.
- For another SQL Server on a named pipe, enter `np:` and the server, such as `np:.\SQLEXPRESS`, or the pipe's full path.

## Connect through an SSH server

If you can reach a SQL Server or PostgreSQL database only from another computer, let Cobalt go through that computer:

1. In the connection dialog, turn on **Connect through an SSH server**.
2. Enter the SSH server, port, and user.
3. Under **Sign in with**, choose the SSH agent, a key file, or a password.

The SSH server looks up the database server's name, so enter the name that works from there. For a named instance, also enter its port.

The first time, Cobalt shows the SSH server's key and asks whether you trust it. If your `known_hosts` file already has the key, Cobalt doesn't ask. If the key changes later, Cobalt refuses to connect until you choose **Forget** next to **Trusted key**. If the old key is in your `known_hosts` file, remove it there.

## Tell connections apart

Give production a color that you notice. Tabs, the tree, and the picker all show a connection's color.

- **Groups:** choose **Server group** in the connection dialog, or drag a connection onto a group in the sidebar.
- **Colors:** a group has a color, and its connections use it unless you choose another.

![The connection picker, grouped, with a color for each group](connection-change.webp "The picker groups your connections as the sidebar does.")

## Guard a production server

Turn on **Read-only guard (confirm before non-read statements)** for a connection where a mistake is expensive. Before Cobalt runs anything that isn't a read, it shows you the statement and asks.

![Cobalt asks before it runs an UPDATE on a guarded connection](guard.webp "The guard shows what it found, and nothing has run yet.")

The guard looks at the text of your script. It can't see what a function does on the server, so use permissions to protect data, and the guard to catch mistakes.

## Change a tab's connection

A tab keeps its connection until you change it.

- To use another server, choose **Change** on the toolbar.
- To use another database on the same server, choose it from the list on the toolbar.

If the server closes your session, Cobalt opens a new one at the next run. Temporary tables and open transactions went with the old session. To be told instead, clear **Reconnect automatically when a run finds the session closed** in **Settings > Connections**.

## Advanced options

| Option | What it does |
|---|---|
| **Encrypt** | **Mandatory** encrypts everything, **Strict (TDS 8)** also encrypts the start of the conversation, and **Optional** encrypts if the server can |
| **Trust server certificate** | Accepts a certificate that no known authority signed. Use it for a test server. |
| **Host name in certificate** | SQL Server only. The name to look for, if it isn't the server's |
| **Application name** | What the server's administrators see for your session |
| **Connect timeout** | How long to wait for the server, in seconds |
| **Command timeout** | SQL Server only. How long a query can run, in seconds |
| **Application intent** | SQL Server only. **ReadOnly** goes to a readable secondary in an availability group |
| **Multi-subnet failover** | SQL Server only. Tries all the addresses of a listener at the same time |

## Share connections

To give your connections to a colleague, choose **File > Export Connections**. The file has servers, groups, colors, and options, and no passwords. The other person chooses **File > Import Connections**.
