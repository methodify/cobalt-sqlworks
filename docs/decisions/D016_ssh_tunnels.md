# D016 — SSH tunnels: in-process with russh, a session per connection, the host key pinned to the connection

**Status:** decided by Claude while building w-7822, 2026-12-23 · **Revisit when:** someone needs a
jump host behind a jump host, a certificate authority for host keys, or a second sign-in step

## Context

A database behind a bastion needs an SSH tunnel. Cobalt could start the system's `ssh -L`, or speak
SSH itself. Starting `ssh` means a program that may be missing, a local port any other program on
the computer can use, prompts that no window shows, and error text to parse.

## Decision

- **`russh` (Apache-2.0) in `cobalt-driver`, with the `ring` backend.** `ring` is already in the app.
  The other backend, `aws-lc-rs`, needs NASM when the driver crate builds on its own.
- **No local port.** A `direct-tcpip` channel is the database's socket: a `Transport` for TDS,
  `connect_raw` for PostgreSQL. The PostgreSQL cancel request and the TDS routing redirect go
  through the same tunnel.
- **An SSH session per database connection.** Connections don't share a session, so one dropped
  session ends one connection, and closing the connection closes the session. The cost is a sign-in
  for each connection.
- **The host key is pinned to the connection.** Before the first connection, Cobalt reads the
  server's key without sending anything about the user. A key in the user's `known_hosts` is
  accepted; one that contradicts `known_hosts` is refused; any other is shown for the user to
  accept. Cobalt never writes to `known_hosts`. Later connections accept only the pinned key, and
  ask the server for that algorithm, so a server with several keys doesn't look changed.
- **The SSH password or key passphrase is always kept in the OS keychain** (`{profile}:ssh`), because
  a session reconnects without a window to ask in. Exported libraries leave it out.
- **Names are looked up by the SSH server.** The certificate is still checked against the database
  server's own name.
- **A dropped tunnel is told apart from a database that hung up.** Both end the channel. The stream
  waits up to 300 ms for the SSH session to end too, and then reports the reason it ended. Three
  unanswered keepalives, 15 seconds apart, count as a drop.

## Consequences

- A named instance needs its port, because SQL Browser answers over UDP and SSH forwards only TCP.
  Named pipes and LocalDB can't be used with a tunnel.
- There is one hop, no `~/.ssh/config`, no host certificates, and no second sign-in step. The error
  message says so when a server asks for a second step.
- OpenSSH 9.8 and later refuse an address for a while after repeated failed sign-ins. The hint under
  the error says so.
