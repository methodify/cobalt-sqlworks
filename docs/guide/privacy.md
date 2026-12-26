title: Privacy
tile: shield
summary: What Cobalt keeps, where it keeps it, and every reason it uses the network.

---

Cobalt has no telemetry. It doesn't count what you do, and it doesn't report errors by itself. Your queries and data go between your computer and the servers you connect to.

## When Cobalt uses the network

| When | Where | What is sent |
|---|---|---|
| You connect or run a query | Your server | Your sign-in and your queries |
| You sign in with Microsoft Entra, or browse Azure or Fabric | Microsoft | Your sign-in and your requests |
| Cobalt starts, or you check for updates | GitHub | A request for the latest version, with the version you have. You can [turn it off](install#update). |
| You install an update | GitHub | A download |
| You open **What's New** | GitHub | A request for the changelog |
| You first open a DuckDB file or server | DuckDB | A download |
| You install Spark or its libraries, or start a session that uses Maven packages | The sites that publish them | Downloads |
| You download a font, or refresh the list of fonts | The fonts' publishers, or cobaltsql.org | A download |

If you let [a coding agent](agents) use Cobalt, what its queries return goes to the agent, and from there to the company that runs its model. This is off until you turn it on.

**Send Feedback** and **Collect Diagnostics** make something that you can share. Cobalt sends neither. If you choose **Open GitHub issue**, your browser opens GitHub with your note, your Cobalt version, and your system's name filled in. The picture stays on your clipboard until you paste it.

## Where Cobalt keeps things

| What | Windows |
|---|---|
| Settings, snippets | `%APPDATA%\Cobalt\Cobalt SQL Works\config` |
| Connections, history, and open tabs | `%APPDATA%\Cobalt\Cobalt SQL Works\data` |
| Log, Spark | `%LOCALAPPDATA%\Cobalt\Cobalt SQL Works` |
| Results that are too large for memory | Your temporary folder. Cobalt deletes them. |

For the folders on your computer, look in **Settings > Advanced**. On Linux they are under `~/.config` and `~/.local/share`, and on macOS under `~/Library/Application Support`.

Passwords and sign-ins are in [your system's own store](sign-in#where-passwords-are-kept), not in these files. A Linux desktop without a keyring is the exception.

## What to think about on a shared computer

These have your data in them, and anyone who can read your files can read them:

- **History** has the text of your queries. [You can turn it off](history#keep-less-or-nothing).
- **Open tabs** are saved, including ones that you never saved to a file.
- **Notebooks** have the rows of their results.
- **Local tables that you keep**, and the **Scratch** database, have rows in them.
- **Open in Excel** puts a workbook in your temporary folder. Cobalt deletes it when you use **Open in Excel** a day or more later.

The log doesn't record your results. It can have the names of servers, databases, files, and accounts, and error messages from a server, which can quote a value.

## This website

cobaltsql.org has no cookies and no analytics. Its fonts and scripts come from the site itself. The download section asks GitHub which version is the latest.
