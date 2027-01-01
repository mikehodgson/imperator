# Network transports

Imperator accepts callers over Telnet, RLogin, and SSH instead of modems
and FOSSIL drivers. The `imp-net` crate implements the transports. Each one
turns an accepted socket into a `Connection`, which gives the session:

- a plain duplex byte stream with all protocol framing removed;
- a `ConnectionInfo` describing what the transport learned while
  connecting: the transport, the peer address, the terminal type, the SSH
  `COLORTERM` value, and any remote user name;
- a `Control` handle for the window size and its changes, binary mode for
  file transfers, and idle tracking.

A small pump (two tasks) moves bytes between the network and the session
stream. When the session drops its stream, the socket is closed. When the
caller disconnects, the session reads end-of-file.

## Telnet (REQ-NET-01)

On connect the server sends:

| Request | Meaning |
| --- | --- |
| `WILL ECHO` | the server echoes input (the caller's terminal must not) |
| `WILL SGA`, `DO SGA` | character-at-a-time, no go-ahead |
| `WILL BINARY`, `DO BINARY` | 8-bit clean in both directions (CP437, UTF-8, transfers) |
| `DO NAWS` | ask for the window size (RFC 1073) |
| `DO TTYPE` | ask for the terminal type (RFC 1091) |

The server then waits up to one second (`TelnetOptions::negotiation_timeout`)
for the answers, the window size, and the terminal type. It starts the
session as soon as everything has arrived, or when the time is up.

- A raw TCP client that never sends a Telnet command is served anyway (the
  raw fallback). Anything it typed during the wait is passed to the session.
- Options the server does not support are refused (`WONT`/`DONT`).
  Acknowledgements of the server's own requests are not answered again, so
  negotiation cannot loop.
- The server keeps tracking NAWS updates for the whole call, so a session
  sees window resizes.
- `IAC IAC` in input is a literal 0xFF. Every 0xFF in output is doubled.
- Outside binary mode, the Telnet end-of-line forms `CR NUL` and `CR LF`
  reach the session as a single `CR`. In binary mode (set by the session
  around file transfers) input passes through untouched.
- Are-you-there (`IAC AYT`) is answered with `[Yes]`.
- Subnegotiations are capped at 256 bytes and terminal names at 40
  characters, so a hostile client cannot grow server memory.

## RLogin (REQ-NET-02)

The client opens with `\0client-user\0server-user\0terminal/speed\0` and
has 10 seconds to do so. Each field is limited to 256 bytes, and a
malformed or slow handshake closes the connection. The server replies with
`\0`, then sends the urgent (out-of-band) byte `0x80` to ask for
window-size messages. It waits up to 250 ms for the first one, so the
session normally starts with a known window size.

- The terminal type is the part before `/`, for example `ansi` from
  `ansi/38400`.
- The user names reach the session as `RemoteUser::RLogin`; they are untrusted
  client input and only prefill the login prompt. RLogin carries no password,
  so the caller must always authenticate interactively. The deprecated
  `RLogin AutoLogin` setting is ignored.
- Window-size messages (`FF FF 's' 's'` followed by rows, columns, and
  pixel sizes as big-endian 16-bit numbers) are removed from the input and
  reported as window changes. In binary mode (file transfers) input passes
  through untouched, so transferred data is never mistaken for a window
  message.

## SSH (REQ-NET-03)

SSH is provided by the [`russh`](https://crates.io/crates/russh) library,
built with its pure-Rust `ring` backend, so no C toolchain or CMake is
needed on Windows. The server identifies itself as `SSH-2.0-Imperator_<version>`.

**Host key.** `SSH HostKey` names the key file. When the file does not
exist, an Ed25519 key is generated and written in OpenSSH format:

- on Unix the file is created with mode `0600`, and an existing key that
  other users can read triggers a warning in the log;
- on Windows the file inherits the permissions of its directory, so keep
  the key in a directory that only the BBS account and administrators can
  read.

Existing Ed25519, ECDSA, and RSA keys (for example ones generated with
`ssh-keygen`) are used as they are. Encrypted keys are not supported.

For clients that do not negotiate an Ed25519 host key, such as SyncTERM
1.9, configure a second host key in `System Section`:

```text
SSH HostKey Keys\ssh_host_ed25519_key
SSH ECDSAHostKey Keys\ssh_host_ecdsa_key
```

After restarting `impd`, the server offers both keys. The ECDSA key must
be P-256 (`ecdsa-sha2-nistp256`); Imperator generates it if the file is
missing. Keep the original host key in place for clients that already
trust it. Verify the second key's fingerprint before trusting it in a client.

**Authentication.** Account passwords and registered public keys authenticate
an active BBS user by name or alias. By default that caller goes straight to
the BBS session; `SSH AutoLogin off` keeps the terminal login prompt. Set
`SSH Guest new` (or another reserved SSH username) to allow sign-in with
no SSH password or any SSH password. That opens the regular BBS login and
application flow, not an account, even if the guest name matches an account.
When upgrading an older configuration, add `SSH Guest new` explicitly if
guest access is wanted. A client gets at most six SSH attempts per connection.

Administrators can use `impctl --system <dir> user-keys add "<name>" <file.pub>`,
`user-keys list "<name>"`, and `user-keys remove "<name>" <SHA256:fingerprint>`.
Only the fingerprint of a parsed public key is stored; the caller must still
prove possession of its private key at SSH authentication.

**Session.** The first session channel that requests a shell becomes the
caller's connection. Its PTY terminal type (or a `TERM` environment
variable), its `COLORTERM` variable, and its window size are reported like
the other transports, and `window-change` requests update the size. A
caller has 60 seconds to authenticate and start a shell or file session.
When the session ends, the channel is closed and the client is disconnected.
Arbitrary exec requests and unknown subsystems are refused.

**SFTP.** Password- and key-authenticated BBS accounts can use the `sftp`
subsystem; guests cannot. The root lists accessible file divisions and
areas. For example, a file in `EXTRA.SECOND` is under `/EXTRA/SECOND/`,
and a top-level area such as `PUBLIC` is under `/PUBLIC/`. Hidden and
barricaded areas are not exposed. The catalogue does not expose raw host
directories or unindexed files; area, division, and filename lookup is
case-insensitive. `/qwk` retains the account's [QWK and REP workflow](v3-reference/qwk.md),
and `/upload` is reserved for upload destinations.

The catalogue is read-only. Download one catalogue file at a time,
starting at byte zero; resuming from a later offset is not supported.
The BBS checks daily file and byte limits and the upload/download ratio
before opening a file. Complete downloads update the file counter, user
totals, caller record, and system log. Disconnecting without closing a
fully read file does not skip accounting; incomplete reads are not counted.

Upload new files to `/upload/<area>/<filename>`, using the qualified area
tag for a nested area (for example, `/upload/EXTRA.SECOND/file.zip`).
`/upload` lists the areas that accept uploads; the area directories are
write-only destinations, not another download catalogue. A successful
close publishes a sequential upload of at most 64 MiB within 120 seconds.
The terminal upload rules also apply here: duplicates and restricted
file types are rejected, `FILE_ID.DIZ` supplies the description when
available, and `Upload Check Virus` failures are quarantined. If there
is no DIZ, the catalogue gets a `Description pending.` placeholder.
The uploader can replace it once by putting a nonempty UTF-8 text file
(up to 16 KiB) at `/upload/<area>/descriptions/<filename>`. Use the
uploaded file's name, including its extension, for `<filename>`.

**SCP.** Current OpenSSH `scp` uses SFTP by default. Clients using
`scp -O` can also get individual files and put files into upload
directories (or to a named upload target) using the same absolute
virtual paths. For example, `scp -O -P 2222 /local/demo.zip caller@bbs:/upload/PUBLIC/`
uploads to `PUBLIC`. Legacy mode does not run a shell or support remote
wildcard expansion, recursive copies, or preserving filesystem metadata.
It counts a download only after the receiving client acknowledges it.

## Nodes, limits, and bans (REQ-NET-04, REQ-NET-07)

Each caller who completes the transport handshake gets the lowest free
node number from 1 to `Nodes`. The node is freed when the session ends,
however it ends. When every node is in use the caller sees
"All lines are busy. Please try again later." and is disconnected.

Every accepted connection is checked against the admission gate before
any bytes are exchanged, in this order:

1. An address on the `Ban Deny` list is dropped.
2. If a `Ban Allow` list is configured, an address not on it is dropped.
3. An address under a temporary ban is dropped. A ban starts once an
   address fails `Ban Attempts` logins within `Ban Window` and lasts for
   `Ban Duration`; a successful login clears the count. Administrators can
   also ban and unban addresses directly.
4. An address that has connected 10 times in the last minute is dropped.

Refused connections are closed without a banner. Wrong passwords and
rejected SSH credentials count towards a temporary ban.

Callers idle for `Idle Timeout` are disconnected by the session.

## System log

When `Log File` is set, connection and session activity is written to the
[system log](v3-reference/logging.md), which `impcon` shows in its System log
area. `Log Mode Verbose` records everything below; quieter modes keep only
the entries their priority allows.

| Priority | Entries |
|---|---|
| `!` (always) | Wrong password (with the attempt number), password retry limit, rejected caller name or unknown account, rejected SSH password, login refused because the account is unavailable or already online, PROXY header failure (including BinkP), session and accounting failures. |
| `+` (mode 1 and up) | Login requested, logged in, logged off (with the reason and duration), address banned, ban expired or lifted, all nodes busy, refused for a scheduled event, BinkP session limit. |
| `~` (`Verbose`) | Connection opened and closed, connection refused by the admission gate, handshake failure, disconnect before login, accepted SSH authentication, rejected SSH public key. |

Logoff reasons include the caller logging off, a lost connection, idle or time
limits, a SysOp disconnect, and system shutdown. A caller disconnected by a ban
is shown as closed by the server. BinkP connections and their outcomes are
described with the [mailer settings](configuration.md).
Passwords, keys, and other authentication material are never logged.

## Shutdown (REQ-NET-10)

On shutdown the server stops accepting callers and sends every session a
warning. Sessions show the warning and log the caller off. Any session
still running after the grace period is closed.

## Running impd

```text
impd --system <dir> [--grace <seconds>]
```

`--system` is the system directory holding `max.ctl` (or the control file
itself) and defaults to `data` in the current directory. On start `impd`:

1. loads `max.ctl` and logs its warnings; an error stops it;
2. opens (and migrates) the database at `Path Database`, relative to the
   system directory, creating its folder if needed;
3. loads the SSH host key at `SSH HostKey`, generating one if it is
   missing, when SSH is enabled;
4. binds every enabled `Listen` address and logs
   `listening transport=<name> address=<address>` for each, then `ready`.

`impd` refuses to start when no listener is enabled. Ctrl-C (and SIGTERM
on Unix, Ctrl-Break on Windows) starts a shutdown: sessions are warned and
get `--grace` seconds (default 30) to finish. Logging goes to standard
error; set `MAX_LOG` (for example `MAX_LOG=debug`) to change the level.
To also keep a diagnostic file, add `Debug Log <path> [filter]` to
`max.ctl` (see [Configuration](configuration.md#imperator-additions-to-maxctl)).

Alternatively, run `impd --local --system <dir>` from an interactive
ANSI/UTF-8 terminal with the regular daemon stopped. This starts one
local caller node, with no Telnet, RLogin or SSH listeners. The protected
admin endpoint is still available. See [Sysop console](v3-reference/sysop-console.md).
