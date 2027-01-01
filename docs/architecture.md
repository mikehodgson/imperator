# Imperator — Architecture

This is the target architecture. Changes to it go through an ADR in
[decisions/](decisions/).

## 1. Process model

```text
                    +--------------------------- impd (one process, tokio) ---------------------------+
 telnet :23  --->   | listeners --> NodeManager --(node n)--> Session task ---> MenuEngine/Commands    |
 rlogin :513 --->   |   (imp-net)    (alloc/free,            (imp-session)       |  |  |  |            |
 ssh    :22  --->   |                 limits, ban)                               |  |  |  +--> MEX VM  |
                    |                                                            |  |  +-----> Doors    |
                    |   EventScheduler    ChatHub (broadcast/mpsc)   SnoopTap ---+  +--------> Storage  |
                    |   AdminServer (named pipe / unix socket) <---- impcon (TUI), impctl (CLI)       |
                    +---------------------------------------------------------------------------------+
   imp-tools (mecca / mex / impfb / imptoss) / imp-import: separate CLIs that share the library crates and the DB
```

- **impd** is the single long-running server. Each caller is a tokio task
  that owns a `Session`, with a `Terminal` wrapping a transport-agnostic duplex
  byte stream (`AsyncRead + AsyncWrite`). Telnet, RLogin, SSH channels, the
  local console, and test harnesses all supply that stream.
- **Node numbers** keep Maximus semantics (task number 1..N). They appear in
  logs, drop files, MECCA tokens, and MEX `id.task`.
- **Inter-node communication** (who's on, paging, chat, snoop, "user X
  logged in") uses in-process channels on a `ChatHub`. No IPC files.
- **The admin channel** is a local-only endpoint: a Windows named pipe, or a
  Unix domain socket with 0600 permissions. It carries a small
  length-prefixed JSON (or CBOR) protocol for `impcon` and `impctl`.
- **Blocking work** (SQLite, file scanning, archive extraction, the MEX VM,
  and PTY I/O where needed) runs under `spawn_blocking` or on dedicated
  threads. The async reactor never blocks.

## 2. Workspace crates

| Crate | Kind | Responsibility |
|---|---|---|
| `imp-core` | lib | Domain types: user, class/priv/keys, ACS evaluation, FTN address, timestamps (DOS `stamp_combo` ↔ jiff), CP437 tables, error types. |
| `imp-paths` | lib | Maximus path semantics: DOS path parsing, case-insensitive resolution, drive remap, safe joins (no traversal). |
| `imp-config` | lib | Lexer and parsers for every `.CTL`/`.CFG` file, the `.MAD` language source, and `squish.cfg`/`AREAS.BBS`. Produces a typed, validated `SystemConfig`, and reports diagnostics with file and line. |
| `imp-legacy` | lib | **Read-only** codecs for Maximus binary formats: `USER.BBS`/`.IDX`, `LASTREAD`, Squish `.SQD/.SQI/.SQL`, `*.MSG`, `FILES.DAT/.IDX/.DMP`, `CALLERS`, `BBSTAT`, `.LTF`, compiled `.BBS` tokens, `.VM`. Explicit little-endian parsing; no `transmute`/`repr(C)` casting. |
| `imp-store` | lib | SQLite schema, migrations, and repositories (users, areas, messages, last-read, files, callers, stats, sessions, bans). Built on `rusqlite` (bundled). |
| `imp-term` | lib | Terminal layer: output encoder (TTY/ANSI/AVATAR/RIP × CP437/UTF-8 × 16/256/24-bit colour), AVATAR→ANSI translator, colour model with nearest-colour downsampling, RIP-safe output, capability detection, input key decoder, line input with limits, the More pager, and hotkey handling. |
| `imp-display` | lib | Display-file engine: the compiled MECCA token interpreter, plain/ANSI/AVATAR/RIP files (with SAUCE and extended colour), language-string formatting, and the MECCA compiler library. |
| `imp-net` | lib | Listeners and transports: Telnet protocol, RLogin, SSH (via `russh`) including the SFTP/SCP subsystems, node allocation, rate limits, and bans. |
| `imp-admin` | lib | Versioned local admin message protocol, framing, and OS-local socket/named-pipe transports shared by `impd` and `impctl`. |
| `imp-xfer` | lib | Xmodem/Ymodem/Zmodem senders and receivers over a byte stream, plus the transfer-accounting hooks. |
| `imp-door` | lib | Drop-file encoding, private invocation workspaces and native program execution. |
| `imp-mex` | lib | MEX compiler (lexer, parser, code generation to `.VM`) and the VM (loader, interpreter, intrinsic trait). |
| `imp-ftn` | lib | FTN packets, bundles, BSO outbound, tosser, scanner, router, and dupe database. |
| `imp-session` | lib | The BBS itself: login, menu engine, command implementations (messages, files, users, chat), editors, QWK, doors, and MEX intrinsic bindings. |
| `imp-import` | lib+bin | The Maximus → Imperator importer (uses `imp-config` + `imp-legacy` → `imp-store`). |
| `impd` | bin | The server: config load, listeners, scheduler, admin server, Windows Service and systemd integration. |
| `impcon` | bin | The sysop TUI (`ratatui` + `crossterm`). |
| `impcfg` | bin | Offline configuration TUI (`ratatui` + `crossterm`); stages and validates CTL, task events, archiver definitions, and AreaFix credential edits one source at a time (ADR-0018). |
| `impctl` | bin | The admin CLI, including `impctl init` (a fresh installation by default, or the Maximus upgrade path; ADR-0010). |
| `mecca`, `mex`, `impfb`, `imptoss` | bin | Maximus-format utilities exposed as subcommands of one `imp-tools` binary; see ADR-0006. |

Dependency direction:
`core ← paths ← config ← legacy ← store ← term ← display ← (net, xfer, mex, ftn) ← session ← impd`.
`imp-admin` is a leaf shared by `impd` and `impctl`; `impctl` also reads
`max.ctl` to resolve the local endpoint. `import` depends on config,
legacy, and store only. Lower crates never depend on higher ones.

## 3. Storage

- One SQLite database (default `<System>\Imperator.db`, overridable by the
  `Path Database` keyword). WAL mode, `foreign_keys=ON`, migrations embedded
  and versioned.
- Text is stored as UTF-8. The original charset, where relevant (FTN `CHRS`),
  is kept so export can re-encode.
- Message bodies keep kludge lines in a separate column (`kludges` text with
  `\x01` stripped, one per line) plus `seen_by` and `path` columns. The body
  text uses `\r` paragraph semantics, normalised to `\n`.
- Areas are identified by their `.CTL` tag (name). The database keeps per-area
  state (high-water mark, last message number) keyed by tag, so editing
  `msgarea.ctl` stays the source of truth for area definitions.
- Message numbers within an area are stable 1..N ordinals, renumbered only by
  an explicit pack/renumber maintenance task (Maximus semantics). A separate
  immutable `uid` corresponds to UMSGID for reply links and MSGID mapping.
- Users keep Maximus field semantics (priv, xkeys, class, limits, flags) in typed
  columns; nothing is stored as a raw `_usr` blob.

## 4. Configuration

- `.CTL` files are parsed at startup. `impctl reload` records a request but
  does not apply runtime configuration changes; restart `impd` to apply them.
- Parsing has two passes: a **lexer** that reproduces SILT's tokenising
  (comments `%` and `;`, section blocks such as `MsgArea ... End MsgArea`,
  `Include`, case-insensitive keywords), then **semantic** builders per file.
- Imperator-only keywords are added to `max.ctl` (ADR-0004), for example:

  ```text
  Listen Telnet 0.0.0.0:23
  Listen SSH    [::]:22
  Listen RLogin off
  SSH HostKey   Misc\ssh_host_ed25519_key
  SSH Guest     new
  Path Database Imperator.db
  Path Remap    C:\Max\  /opt/max/
  Nodes         32
  ```

  Final syntax is settled in the config stories and documented in
  `docs/v3-reference/config-keywords.md`.

## 5. Paths

`imp-paths::SysPath` resolves a Maximus path string. The steps:

1. Apply the `Path Remap` prefixes (longest first).
2. Make the path absolute relative to `Path System` (Maximus semantics).
3. Split on `\` and `/`.
4. Resolve each component case-insensitively on case-sensitive filesystems.
5. Reject any result outside the allowed roots (the system tree plus
   configured area paths).

Every file access in the session layer goes through `SysPath`.

## 6. Terminal pipeline

```text
Connect: capability probes (TTYPE/TERM, CPR, DA1/DA2, CTerm, XTVERSION, RIP query; bounded timeout)
   -> session capabilities: video mode, charset, colour depth, extensions
Session writes: Display ops (text, colour, cls, goto, AVATAR codes, RIP commands)
   -> imp-term encoder chooses TTY | ANSI | AVATAR | RIP, CP437 | UTF-8, and 16 | 256 | 24-bit colour
      (RIP command lines are never wrapped, paged, or translated)
   -> transport framing (Telnet IAC escaping / SSH channel data)
Input: transport bytes -> Telnet/SSH deframer -> KeyDecoder (ANSI/VT sequences) -> Key events
```

The internal display model is the Maximus one (attribute bytes with DOS colours,
AVATAR semantics, and CP437 glyphs), extended so a colour may also be a
256-palette index or 24-bit RGB (ADR-0011). Encoding happens only at the edge,
where colours a session cannot show are mapped to the nearest one it can.

## 7. MEX

- `imp-mex` loads `.VM` (Maximus layout) into a `Program`. The interpreter
  executes quads, and intrinsics are resolved **by name** through an
  `Intrinsics` trait implemented in `imp-session`.
- Global struct instances (`usr`, `marea`, `farea`, `msg`, `id`, `sys`,
  `input`) are marshalled to and from the VM data segment using layout
  descriptors taken from the `max.mh` struct definitions (the MEX compiler's
  layout rules, not C's).
- The compiler emits the same `.VM` format, so Maximus and Imperator compiled scripts are
  interchangeable.

## 8. Doors

Before launch, the session writes the configured drop file in a private
per-node directory under `<Path Temp>\node<N>\`. Writers cover
the [legacy formats](v3-reference/door-files.md), `DOOR32.SYS` Revision 1, `BBSDEV.DRP` 1.0, and
`DOORDROP.INI` 1.0. The runner passes the file's path as required by the
format and removes the file when the invocation ends.

- **Local** runs attach the door's console to the local Imperator terminal when
  no remote caller is connected.
- **Stdio** runs use a PTY on Linux or ConPTY on Windows, bridged to the
  caller's terminal stream, with stderr kept off that stream. Linux preserves
  terminal bytes; the Windows pseudoconsole boundary uses UTF-8. Linux
  terminates the door's process group; Windows assigns the process and its
  descendants to a kill-on-close Job Object at creation. Doors are trusted
  sysop programs, not a sandbox for untrusted code.
- **Socket** runs inherit a blocking Windows socket handle or Linux file
  descriptor for a private loopback pair, never the caller's actual socket.
  Windows limits inheritance to the selected handle; Linux changes its
  close-on-exec flag only in the child. Process launches in the daemon share
  a lock while an external program's socket is temporarily inheritable.
  DOOR32 type `2` expects a Telnet stream even if Imperator bridges a non-Telnet
  caller. BBSDEV and DOORDROP `socket` mode use decoded terminal bytes.
  DOORDROP `telnet` is distinct and is only for an actual Telnet caller.
- **DOSBox** launches a configured external DOSBox-X process per invocation.
  The persistent game directory is `C:`; `D:` contains the invocation's
  drop file and temporary launch configuration. The selected virtual COM port
  appears in the drop file instead of a host socket handle. DOSBox-X connects
  to a single-use `127.0.0.1` listener in the runner. The caller exchanges
  decoded terminal bytes with that COM port, either directly or via a guest
  FOSSIL driver. On caller hangup, TCP closes before the emulator is reaped
  so the guest can observe carrier loss.

## 9. FidoNet

`imptoss` mirrors Squish's verbs: `in` (toss), `out` (scan and route),
`squash` (netmail only), and `link` (reply chains). It reads FTN links
and routing from `squish.cfg` and its sidecars, and uses `max.ctl` to
locate the same SQLite DB as `impd` and link areas. It uses `BEGIN IMMEDIATE`
transactions so it can run while `impd` is online. The event runner launches
`imp-tools imptoss <in|out> --system <entry-control-file>` (or a compatible
executable) under the daemon's account. This dispatch contract is implemented
in M8-E03. The inbound library authenticates batches and commits one packet
at a time with its replay receipt, echo history, and any transit queue
entries. Local echo and outbound netmail posts are queued in their message
transaction instead. The optional `echotoss.log` is a post-commit
notification for external tools. The outbound worker serializes its passes
per database, uses BSO `.bsy` flags with external mailers, and records
success after publishing. A retry recognizes a delivery still in the
spool; if a mailer consumes it before the database commit, delivery is
at least once rather than exactly once.

The optional binkp listener and `imp-tools binkp` poll use the same
BSO and are separate from interactive nodes. By default they run the
standalone tosser's scan and toss passes before and after the exchange,
respectively. Transport-only mode still hands completed files to the tosser
via the inbound directory without the mailer opening the message database.
See [ADR-0019](decisions/0019-binkp-automatic-mail-jobs.md).

AreaFix updates subscriptions, queues replies and uplink requests, and
creates new echoes in the inbound packet transaction. Once initialized,
SQLite owns FTN links and memberships; Squish remains the source of
static echoes, routing and spools. New echoes work immediately in the
mail jobs and are exported as a derived `MsgArea` include for the daemon.
See [ADR-0017](decisions/0017-areafix-area-authority.md).

## 10. Testing

- **Golden fixtures** in `tests/fixtures/v3/`. Authentic Maximus tools cannot be
  run, so binary data files are generated deterministically by
  `scripts/fixtures/gen_synthetic.py` from the surveyed layouts (see
  `docs/v3-reference/fixture-generation.md`). Codecs and parsers are tested
  against them; authentic files can be added later under `data/`.
- **Session E2E**: an in-memory duplex stream plus a scripted "expect" client
  drives login, menus, and commands, then asserts on the screen output
  (rendered through a small VT emulator such as `vt100` or `avt100`).
- **Protocol tests**: Zmodem and the others against `lrzsz` in CI (Linux) and
  against loopback Imperator sender/receiver pairs.
- **Network tests**: real Telnet/SSH listeners on ephemeral ports using
  `russh` client and raw TCP.
