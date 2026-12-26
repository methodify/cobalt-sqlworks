title: Troubleshooting
tile: help
summary: Fix common problems with connecting, results, and Fabric, and report what you can't fix.

---

## Connecting

### The server doesn't trust the certificate

A test server often makes its own certificate. If you know the server, edit the connection and turn on **Trust server certificate** under **Advanced**. For a production server, ask its administrator for a certificate that your computer trusts.

### The server can't be reached

- Check the name. A named instance needs the SQL Server Browser service, or its port under **Port**.
- Check that the server allows TCP/IP connections, and that a firewall or VPN isn't in the way.
- On Azure SQL, Cobalt offers to [add a firewall rule](connections#find-an-azure-sql-database) if your address isn't allowed.

### The browser doesn't open, or the sign-in doesn't finish

Choose **Open browser again**, or **Copy sign-in link**, and open the link in the browser where you use your work account. The link works for 15 minutes. If your computer has no browser, use **Microsoft Entra ID (device code)**.

### Your organization doesn't allow the app

See [If your organization asks for approval](sign-in#if-your-organization-asks-for-approval).

### It stays on "connecting"

The tab shows which step is taking the time. A serverless Azure SQL database that is paused can take a minute to start. To give up, choose **Stop connecting**.

## Queries and results

### The result stops at 10,000 rows

That is the row cap. Choose **Fetch 10,000 more** or **Fetch all**, or [change the cap](running#large-results).

### Suggestions don't show a new table

Press {key:connection.refresh_intellisense}. Cobalt reads names once and keeps them.

### A temporary table is gone

The server closed the session, and Cobalt opened a new one. To be told when this happens, clear [Reconnect automatically](connections#change-a-tabs-connection).

### The pencil for Edit Data is off

The result needs to come from one table, with its primary key. See [What you can edit](edit-data#what-you-can-edit).

## Fabric

### A new table isn't in the SQL endpoint

The endpoint follows the lakehouse with a delay. Right-click the lakehouse, and choose **Check SQL endpoint drift** to see what is missing.

### A semantic model refuses the query

You need **Build** permission, and the model's workspace has to be on a Fabric or Premium capacity.

### A banner asks for permissions

A newer version of Cobalt can need a permission that your earlier sign-in didn't have. Choose **Grant permissions**.

## Something is slow

1. Choose **Help > Collect Diagnostics**, then **Start**.
2. Do the slow thing.
3. Open the dialog again. It says which step took the time.

The report has steps, times, counts, sizes, and error numbers. It has no names, queries, values, or accounts, so you can attach it to an issue. Cobalt doesn't send it anywhere.

## Report a problem

Choose **Help > Send Feedback**. On Windows, you get a picture of the Cobalt window to draw on. On Linux and macOS, take one with your system's tool, and choose **Open picture**. Cover private data with **Redact**: what you cover is removed from the picture. Then choose **Open GitHub issue**, paste the picture, and submit. Nothing is public until you submit.

You can also [open an issue yourself](https://github.com/methodify/cobalt-sqlworks/issues). It helps to say:

- Your version, from **Help > About Cobalt SQL Works**.
- What kind of server you use.
- What you did, what happened, and what you expected.

The log is `cobalt.log`, in the folder that **Settings > Advanced** shows. Read it before you share it, because it can have the names of servers, files, and accounts, and error messages that quote your data.

## Known limits

- macOS gets less testing than Windows and Linux, and the app isn't notarized.
- On Linux and macOS, Windows Authentication, LocalDB, and named pipes aren't available.
