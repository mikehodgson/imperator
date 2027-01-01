# Local administration protocol

`impd` exposes its administrative API only over a local operating-system
endpoint. It is not a TCP listener and is not reachable through Telnet,
RLogin, or SSH.

## Endpoint and permissions

On Linux, the default endpoint is `<system>/imp-admin.sock`. `impd` creates
the socket with mode `0600`; only the account running `impd` can connect.
An `Admin Socket` setting may select another path. A relative path is
resolved beneath the system directory and is confined by the same `Path
Remap` policy as other configured paths.

On Windows, the default endpoint is a per-system named pipe beneath
`\\.\pipe\`. `Admin Socket` may provide a full `\\.\pipe\<name>` override;
other values are used to derive a per-system pipe name. The pipe has a
protected DACL granting full access to its owner and LocalSystem. When `impd`
runs as a Windows service, the pipe also allows elevated members of the local
Administrators group. The pipe rejects remote clients in both modes.

If the endpoint already exists or its permissions cannot be secured,
`impd` fails to start rather than exposing an unsecured control channel.

## Framing and versions

Each message is UTF-8 JSON preceded by a four-byte unsigned big-endian
payload length. A frame must contain at least one byte and may not exceed
1 MiB. The JSON envelope has a `type` (`request`, `response`, or `event`)
and a `body`. The protocol version is `1`; clients include it on every
request and the server rejects unsupported versions.

A request contains a monotonically chosen client request `id` and one
command. The response echoes the `id` and contains either the result or a
human-readable error. Clients should not assume that future protocol
versions preserve the JSON representation.

## Commands

| Command | Result |
|---|---|
| `status` | Server version, uptime, listener addresses, and node use/capacity. |
| `nodes` | Active node number, transport, peer address, connected duration, caller name/location, activity, remaining time, and `sysop_page` when waiting for a sysop answer. Caller information is absent during sign-in. |
| `log_tail` | Up to 40 recent lines of the configured system log, bounded to its last 16 KiB, or `null` if no log is configured. |
| `log_page` | Up to 40 lines within a 16 KiB range of the configured system log, oldest first. Pass the returned `before` byte offset to read the preceding page; omit it for the newest page. Returns `null` if no log is configured. |
| `snoop` | Subscribe a dedicated connection to an authenticated terminal node. Returns a live call identity (`session`). Emits `snoop` output/key events and `snoop_lagged` when old frames are dropped. Closes when the caller disconnects; close the viewer connection to unsubscribe. |
| `operate` | Apply an audited `kick`, `lockout`, `time`, or `privilege` action to a `node` and matching `session`. This prevents a reused node from receiving a stale action. |
| `operator_chat` | Connect an audited operator chat to a `node` and matching `session` at a safe prompt. On this connection, send `chat_line` requests and receive `operator_line` events; close the connection to leave. |
| `accept_page` | Open the same audited chat channel for a `node` and its matching pending `page` ID. Expired, canceled, already answered, or stale pages are rejected. |
| `broadcast` | Queues a plain-text message for active sessions and reports the number that accepted the request. Signed-in terminal callers see it at the next safe menu or chat prompt, with unfinished input restored. Messages are limited to 1024 UTF-8 bytes. |
| `kick` | Disconnects one active node; an inactive node is an error. |
| `reload` | Records a reload request and emits an event. Runtime listener/configuration changes still require restarting `impd`; the response says so explicitly. |
| `shutdown` | Sends a caller-facing warning, then requests a graceful shutdown with the supplied grace period. |
| `subscribe` | Keeps the connection open and streams subsequent administrative events. |

Events include accepted broadcasts, node kicks, reload requests, and
shutdown requests. Each event carries a server-local increasing sequence
number and the request ID that established its subscription. Subscribers
that cannot keep up are logged and may miss events; reconnect and query
`status`/`nodes` to resynchronize.

## CLI

Use `impctl` to issue commands to the local `impd` endpoint. By default it
reads `max.ctl` from `data` in the current directory; `--system` accepts either a
system directory or its `max.ctl` file:

```text
impctl --system /srv/imperator status
impctl --system /srv/imperator nodes
impctl --system /srv/imperator broadcast "Scheduled maintenance"
impctl --system /srv/imperator kick 3
impctl --system /srv/imperator reload
impctl --system /srv/imperator shutdown --message "Maintenance" --grace 30
impctl --system /srv/imperator events
```

`events` streams administrative events until Ctrl-C. `reload` currently
records a request but does not apply runtime configuration changes; restart
`impd` to apply them.
