# Configuration

## Create a system

Run `impctl init` to set up a system in `data`, relative to the current
directory. Setup refuses to overwrite existing installation files or an
existing system. Use `impctl init <directory>` to target a different new or
empty directory, or `impctl --system . init` to use the current directory.
If you omit the positional directory, setup uses `--system` when supplied
and `data` otherwise. Setup asks for
the BBS name, sysop account and password, node count, and listener addresses.
For scripted installs, use `--non-interactive` and pass the password on
standard input with `--password-stdin`. See `impctl init --help` for all
settings. `--sysop-password` is also available, but exposes the password in
process arguments.

The listeners default to loopback addresses on ports 2323 (Telnet), 5130
(RLogin), and 2222 (SSH). Pass an explicit IP and port or `off` for each one.
Start the default system with `impd`, or select another with
`impd --system <directory>`. Callers can sign
in or register, then use the lobby to reach the message, file, account,
offline reader (`O`), and chat (`/`) menus. The operator desk (`#`) and
MEX samples (`$`) are restricted to the `Sysop` class. Use `?` for help
and `B` in the lobby for bulletins.
RIP clients get a graphical lobby heading and the same access-filtered menu
options as ANSI and TTY clients.

In **Account settings**, `T` toggles hotkeys. With hotkeys off, press Enter
after a menu choice. `E` switches between the line and full-screen message
editors. TTY sessions always use the line editor; the full-screen preference
takes effect in ANSI or AVATAR mode. If an existing installation's
`menus.ctl` doesn't expose hotkeys, add `Chg_Hotkeys "" "T Toggle hotkeys"`
to `Menu CHANGE` (or choose another unused key).

The starter areas are `GENERAL` for local discussion, `SYSOP` for private
comments to the operator, and `UPLOADS` under `File\Uploads`. The message and
file desks offer reading, posting, browsing, and transfers using the installed
areas. The installed `protocol.ctl` lists the built-in transfer protocols
for reference; only external drivers need active `Protocol` sections.

The starter assets are editable. `menus.ctl` and `language.ctl` select the
menus and `Lang\english.mad` directly; neither needs a legacy compiler.
`Misc\Bad_Pwd` is the default final failed-sign-in screen, supplied as
`.mec` and `.mer` with compiled TTY, ANSI, and RIP versions. Setup
preserves the source bytes and compiles the bundled MECCA and MEX files.
For example, the **Access classes** option runs `M\Class.vm`, compiled
from the installed `M\Class.mex`. To rebuild an edited script, use
`imp-tools mex`. To rebuild the login logo, run
`imp-tools mecca data\Misc\Logo.mec` from the installation directory.
It updates `.bbs` and `.gbs` from `.mec`, and `.rbs` if the matching `.mer`
is present. See [MECCA source compilation](v3-reference/mecca-source.md) and
[Maximus layout](v3-reference/install-layout.md#stock-menu-and-display-entry-points)
for the legacy content roles and the assets that have no default counterpart.

To keep an existing Maximus system instead, follow the
[guided upgrade](migration-guide.md#guided-upgrade-with-impctl-init).

Imperator reads `max.ctl` directly; SILT-generated `.prm` files are not
required. The [Maximus keyword inventory](v3-reference/config-keywords.md)
covers accepted, ignored, and Imperator-specific spellings. The syntax page
explains sections, includes, quoting, and diagnostics.

| Control file | Reference and example |
|---|---|
| `max.ctl` | [Keyword inventory](v3-reference/config-keywords.md), [syntax and include example](v3-reference/config-syntax.md), and Imperator settings below. |
| `access.ctl` | [Access classes and fields](v3-reference/access.md); includes class, flag, and ACS examples. |
| `msgarea.ctl`, `filearea.ctl` | [Areas and their keywords](v3-reference/areas.md); includes area, division, and style examples. |
| `menus.ctl` | [Menu settings, modifiers, commands, and aliases](v3-reference/menu-commands.md); includes menu and option-line examples. |
| `language.ctl` | [Language entries](v3-reference/language-files.md); includes source and include examples. |
| `protocol.ctl`, `reader.ctl` | [Transfer configuration](v3-reference/transfer-config.md); includes protocol and reader examples. |
| `colors.ctl` | [Status colours](v3-reference/events.md#colorsctl); lists the available slots. |

## Edit configuration offline

The Windows and Linux packages include `impcfg`. See the [installed-system
workflow](../README.md#configure-an-installed-system) for commands, a BBS,
FTN and binkp walkthrough, and recovery. You can also build it with
`cargo build -p impcfg`, or run `cargo run -p impcfg -- --system data`.
`--system` accepts a fresh or upgraded system directory, or the entry `.CTL`
file itself. It defaults to `data` and does not connect to `impd`. The editor
requires an interactive terminal for both input and output.

`impcfg` is a menu-driven editor in the style of Synchronet's SCFG. Each menu
opens as a pop-up window over the previous one, and each row shows a setting
and its current value. You edit settings, not control-file lines.

For scripts or quick edits, `impctl config ban set` changes `rate`,
`rate-window`, `attempts`, `window`, or `duration`; for example,
`impctl --system data config ban set attempts 8`. Add or remove address
entries with `impctl --system data config ban add deny 192.0.2.0/24` and
`impctl --system data config ban remove deny 192.0.2.0/24` (use `allow`
instead of `deny` for the allow list). The command validates the resulting
configuration, preserves unrelated file contents, and refuses to overwrite a
control file changed concurrently. Restart `impd` to apply the changes.
If the same list entry is defined in multiple control files, consolidate those
entries first; the command refuses to make a split-file removal.

| Menu | Settings |
|---|---|
| System | BBS and sysop names, task number, logging, default charset, local snoop, plain password storage, admin socket and debug log. **Maximus compatibility settings** holds settings Imperator retains but does not act on. |
| Paths and Files | System, miscellaneous, language, temporary, inbound, outbound, IPC and database paths, path remaps, and the password, access and callers files. |
| Nodes and Logon | Nodes, idle timeout, logon time limit, new-user class, preregistered-only logon, first menu, and the alias, real-name, phone and single-word-name questions. |
| Servers and Security | Telnet, RLogin and SSH listeners, SSH host keys, guest and auto-login, failed-login bans, and denied and allowed addresses. |
| Access Classes | Add, copy, edit or remove `Access` classes: level, key, description, alias, time and call limits, baud limits, file limits and ratios, login file, and flags. See [access and ACS](v3-reference/access.md). |
| Message Areas | Add, copy, edit, reorder or remove message areas and divisions: description, access, message base, style, EchoMail tag, origin, renumbering, attachment path, owner, menu replacements, overrides and barricades. A copy gets its own message base and no EchoMail tag. |
| Message Options | Comment area, message size, private-mail visibility, control and SEEN-BY lines, netmail attributes, private-mail and attachment deletion, file attaches, unique message IDs, message tracking and the EchoMail log. |
| File Areas | Add, copy, edit, reorder or remove file areas and divisions: description, access, download and upload paths, file list, type, menu replacements, overrides and barricades. |
| File Options | Transfer protocols, archivers in `compress.cfg`, the offline reader, file dates, upload space, log, duplicate and virus checks, and the staging path. |
| Doors and External Programs | Add, edit or remove door profiles: name, mode (`stdio`, `socket`, `telnet` or `dosbox`), drop file, program, arguments, and the caller details shared with the door. A `dosbox` door also has a DOS directory, COM port, DOS command and FOSSIL driver. Only the drop files the mode supports are offered. See [doors](doors.md). |
| Events | Scheduled events in `eventsNN.bbs` (for the task number) and the `Event Action` lines that their `exit=` levels run. An event's exit level must have an action. |
| Display and Menus | BBS menus (title, header, menu and header files, length, option width, colour, and the option lines themselves), display files, list formats, RIP graphics, the editor menu, and the first message and file areas. |
| Mail Networks | Matrix and EchoMail settings, Squish statements, FTN links and subscriptions, and the binkp listener and peers. |
| Configuration Check | Errors and warnings from the same checks as `impctl config check`. |

FileFix/TIC and QWK networking are planned post-launch (M14 and M15).

| Key | Action |
|---|---|
| **Up/Down**, **PgUp/PgDn**, **Home/End** | Move the highlight. A letter jumps to the next row starting with it. |
| **Enter** or **Right** | Open a menu or edit a setting. Yes/No settings switch immediately; choices, classes and flags open a pick list (**Space** marks flags). |
| **Esc**, **Left** or **Backspace** | Go back. |
| **Ins** or **+** | Add a list entry, class, area, division, protocol, archiver, menu, door or event. |
| **Del** or **-** | Restore a setting's default, or remove a list entry, record, division, door, event or password. |
| **[** and **]**, or **Ctrl+Up/Down** | Move the highlighted area-list row or list entry, such as a menu option. |
| **F5** | Copy the highlighted class, area, protocol or archiver. |
| **F1** or **?** | Help for the highlighted item. |

In an area list, divisions show as `[name]` with their areas indented, and
`[end name]` closes them. **Ins** adds an area or a division after the
highlighted row, **Ctrl+Up/Down** or **[** and **]** move a row (moving an area
past a division line moves it into or out of that division), and removing a
division keeps its areas. Area, protocol and archiver names must be unique. A
new block starts from a working template, such as a local Squish area or a
batch protocol, that you then edit. The first row of every record is its name.

A menu's **Options** row lists its option lines, such as
`Goodbye Normal "Goodbye"`, in display order. Quote descriptions and key-poke
text. A line Imperator would ignore, such as an unknown command, is refused.
A new door asks for its name and program and starts as a `stdio` door with no
drop file. Renaming a door updates its shared-data and FOSSIL lines, but not
menus that run it, so a door still in use cannot be renamed. Events are entered as they appear after `Event`, such as
`wkday 02:00 03:00 exit=7`. Configuration Check warns about events whose exit
level has no `Event Action`.

In a text field, **Ctrl+U** clears the input and a blank value restores the
default. Each change is checked immediately. A change that would add a
configuration error, such as removing a class that `Logon Level` or an access
expression still uses, is refused and the reason is shown. Passwords are never
displayed. Parser text is hidden in Configuration Check because it can contain
values. No commands run in the editor.

When you leave a top-level menu, or quit, with unsaved changes, `impcfg` asks
**Save changes?** **Yes** saves, **No** discards and **Cancel** keeps editing.
Saving changed control files requires restarting `impd`. A saved AreaFix
password is read from SQLite on subsequent requests and does not need a
restart.

Saved FTN links and subscriptions also need no restart. `impctl reload`
records a request but does not apply changed configuration.

Saves change only the edited values, lines and blocks, in their original
files, without flattening includes or rewriting comments, unknown directives,
or encoding. New settings go at the end of their existing section; a missing
section is added to the entry file. If a control file or the selected credential
changed since you opened the system, reopen it and review the new state before
retrying. Do not save concurrently with an external file editor; the
`.impcfg.lock` file coordinates `impcfg` instances but cannot lock out other
tools.

Each replacement reports the private `.impcfg-backup-*` directory
holding the exact prior file. If replacement fails, the error reports where
to look for that backup. When several files change, they are saved one at a
time and an error lists the files already saved. To undo a completed save,
stop the daemon, verify that there are no intervening edits to keep, and
restore the backed-up file to its original location. Restart the daemon
afterward. Do not copy backups to a public location: they may contain
credentials. On Linux, run as the account that owns the board files;
replacements are owner-only. On Windows, replacement preserves the existing
DACL and backup access is limited to the editing account and SYSTEM.

The SQLite save is a separate transaction: it never creates or migrates a
database, and a failure does not roll back a control-file save you already
confirmed. FTN links and subscriptions can be edited while `impd` and other
database clients are running. The editor reads a consistent SQLite snapshot
and detects conflicting changes before saving. SQLite may create or update
journal sidecars during preview, even if changes are discarded. Do not delete
sidecars by hand; if recovery is required, use Imperator's normal database open
and clean shutdown. Like `impctl`, `impcfg` uses the existing database permissions.
Keep the database, its parent directory (including SQLite journal/WAL files),
and any site-managed database backups restricted to trusted accounts.

## Imperator additions to `max.ctl`

Place these settings in `System Section`. Values may be quoted when they
contain spaces. The existing Maximus `Path System` and DOS path conventions remain
in effect.

| Setting | Default | Description |
|---|---|---|
| `Listen Telnet <address:port>` | `0.0.0.0:23` | Telnet listener; use `off` to disable. |
| `Listen RLogin <address:port>` | off | RLogin listener; use `off` to disable. |
| `Listen SSH <address:port>` | off | SSH listener; use `off` to disable. An enabled SSH listener requires `SSH HostKey`. |
| `SSH HostKey <path>` | unset | Host-key path, relative to the system directory. If the file is missing, `impd` generates an Ed25519 key there on first run (owner-only permissions on Unix). An existing OpenSSH-format key of any supported type (Ed25519, ECDSA, RSA) is used as is. |
| `SSH ECDSAHostKey <path>` | unset | Additional ECDSA P-256 host key for clients such as SyncTERM 1.9. A missing file is generated with the same permissions as the primary host key. This does not replace `SSH HostKey`. |
| `SSH Guest <name>` | unset | Reserves one SSH username, such as `new`, for guest access with no password or any password. It always opens the normal BBS sign-in; it never grants access to a BBS account with that name. `impctl init` sets `SSH Guest new` when SSH is enabled. |
| `SSH AutoLogin [on\|off]` | on | Allows a successfully authenticated SSH account to bypass the BBS login prompt. A bare directive means on. |
| `RLogin AutoLogin [on\|off]` | off | Deprecated compatibility keyword; it never authenticates a caller. The unauthenticated server-user field only prefills the name prompt, and a password is always required. Setting this to `on` is ignored with a startup warning. |
| `Path Database <path>` | `Imperator.db` | SQLite database path. |
| `Path Remap <DOS-prefix> <native-prefix>` | none | Maps a Maximus path prefix to a Windows or Linux path. Longest source prefixes take precedence. |
| `Nodes <positive integer>` | `32` | Maximum simultaneous nodes. |
| `Idle Timeout <duration>` | `15m` | Idle-session timeout. Durations accept seconds (`s`), minutes (`m`), hours (`h`), or bare seconds. |
| `Ban Rate <positive integer>` | `10` | Connections admitted per IP address in the connection window. |
| `Ban RateWindow <duration>` | `1m` | Sliding window for counting connections. |
| `Ban Attempts <positive integer>` | `5` | Failed logins before a temporary ban. |
| `Ban Window <duration>` | `15m` | Window for counting failed logins. |
| `Ban Duration <duration>` | `1h` | Default temporary-ban length. |
| `Ban Deny <address-or-CIDR>` | none | Adds an IP address or network to the deny list; repeatable. |
| `Ban Allow <address-or-CIDR>` | none | Adds an IP address or network to the allow list; repeatable. When the list is not empty, only addresses on it may connect. |
| `Proxy Allow <address-or-CIDR>` | none | Trusts this proxy address or network to send PROXY protocol v2 headers; repeatable. |
| `Admin Socket <path>` | platform default | Overrides the local admin endpoint. Unix relative paths are confined to the system directory and use mode `0600`; Windows accepts a full `\\.\pipe\<name>` or derives a per-system pipe name. See [admin-protocol.md](admin-protocol.md). |
| `Charset Default <CP437\|CP850\|Latin-1\|UTF-8>` | `CP437` | Default charset for legacy/display text. |
| `Debug Log <path\|off> [filter]` | off | Appends diagnostic events to a file, relative to the system directory, as well as the console or Windows event log. The optional filter uses `MAX_LOG` syntax and defaults to `info,imp=debug` (debug for every Imperator component). For example, `Debug Log logs\binkp.log info,imp_ftn=debug` traces binkp sessions frame by frame. Session passwords are never written. Restart `impd` to apply changes. |

Listener addresses use standard socket syntax: IPv4 `127.0.0.1:2323` or IPv6
`[::1]:2323`. `*:port` (for example `*:23`) listens on every IPv4 and IPv6
address through one dual-stack socket; `[::]:port` does the same. On a host
without IPv6, both fall back to IPv4 only (`0.0.0.0:port`). Callers using IPv4 are
logged and checked against `Ban` lists by their IPv4 address. `off` disables an individual transport. SSH remains disabled
when loading a Maximus file with no Imperator keywords, so migration does not unexpectedly
expose a new network service.

`Proxy Allow` applies to Telnet, RLogin, SSH and BinkP TCP listeners, not the
local administration socket. Only list proxies that prevent clients from
supplying forged headers: a trusted proxy can assert any source address, and
interactive BBS bans and rate limits use that address. BinkP logs it but does
not use the interactive admission gate. With no entries, PROXY
headers are not interpreted. Headers from other peers remain ordinary protocol
bytes and may cause the connection to fail.

Trusted peers may connect without a header; server-first protocols wait up to
one second for a signature. A partial signature that does not complete in that
time is treated as application data; after a complete signature, the rest of
the header must arrive within five seconds. Version 2
TCP/IPv4, TCP/IPv6, unspecified-address and LOCAL headers are supported;
malformed or unsupported headers are rejected. Source and destination
addresses and raw TLVs are available to BBS session code, but TLVs are not
interpreted as authentication or transport security. PROXY v1 is not supported.

`Path Remap` accepts a DOS-style source and native target, for example
`Path Remap C:\Max\ /opt/max`. It is applied by the same confined path
resolver used for existing Maximus paths. A remap does not itself authorize paths
outside the configured system and data roots.

The Maximus System-section defaults are preserved where applicable: snoop is off,
the log mode is `Terse`, the task number is `0`, password encryption is on,
and no system log is written unless `Log File` is set. Maximus defaults the
nodelist format to version `6` and the login time limit to 10 minutes.

### Scheduled events

The configured `Task` selects a system-directory `events%02x.bbs` file
(`events00.bbs` by default). Keep the existing event lines and add a mapping
in `System Section` for each nonzero `exit=` value you want to use:

```text
Event Action 10 backup shared command bin/backup.exe --mode daily
Event Action 20 inbound exclusive maxtoss in
Event Action 21 outbound exclusive maxtoss out bin/my-tosser
Event Action 30 pack exclusive maintenance
```

Errorlevels and action names must be unique (names are case-insensitive).
Shared jobs do not limit call time. Exclusive jobs cap calls at their start.
Use a later end time to keep the system closed to callers for a fixed window
(for example `Event All 03:00 03:30 exit=30`); `24:00` means midnight ending
that day. Calls warn of the event within their last five minutes at a prompt.
Unmapped errorlevels are logged but do not limit calls. `bells=` paging
windows continue to work independently. See
[ADR-0014](decisions/0014-named-scheduled-actions.md).

Jobs run one at a time in start order, in the system directory under the
daemon's account. Commands receive literal arguments and no stdin. Use an
executable resolved through the system's configured paths (`.exe` on Windows;
use the native filename on Linux). Commands that do not exit within one hour
are terminated and failures are logged. Exclusive jobs prevent new calls
throughout their configured window, and until the job finishes even if it runs
longer. Keep the executable in the foreground until its work is done; the
scheduler does not track detached processes. The local admin endpoint remains
available.

The Maximus `maxtoss` event action invokes the `imp-tools` executable installed
beside `impd`, or the specified compatible replacement, with
`imptoss <in|out> --system <entry-control-file>`. The scheduler supports both
directions now; the built-in FTN tosser is tracked in
[M11-E03-S03](https://github.com/mikehodgson/imperator/issues/138).

`maintenance` packs configured SQLite message areas and renumbers messages
without changing UIDs or last-read pointers. `Renum Max` keeps the newest
messages by number, and `Renum Days` prunes older messages by arrival time
(or written time if no arrival time is available). Zero or omitted limits
disable that kind of pruning. Undated messages are not expired by age.

On startup, only still-open windows are eligible for catch-up. Existing
SQLite run claims prevent repeats on the same local date, including after
a failed job. Avoid reordering event lines mid-day: their positions identify
run claims. Review the daemon log before manually retrying an action. Restart
`impd` after editing the event file or mappings.

### Native doors

Define `Door Profile <name> <stdio|socket|telnet> <format> <exe> [args...]` and
refer to it from a menu by `@name`. For example:

```text
Door Profile trivia socket doordrop.ini bin/trivia.exe "%{dropfile}"
Door Profile goodbye stdio none bin/goodbye.exe
Door Share trivia location

Menu Main
Xtern_Run "@trivia" Normal "Trivia"
Xtern_Chain "@goodbye" Normal "Goodbye door"
End Menu
```

Use the native executable (an `.exe` on Windows). The executable is resolved
with the system path rules. Format choices are `none`, `door.sys`, `dorinfo`,
`chain.txt`, `door32.sys`, `bbsdev.drp`, `doordrop.ini`, and `doordrop-utf8`.
DOOR32 uses `telnet` framing even when the caller uses SSH or RLogin. INI
`telnet` mode is only for a Telnet caller; use `socket` for decoded bytes on
any transport. BBSDEV uses `stdio` or decoded `socket`. Use a DOSBox profile
to supply a virtual COM port in DOOR.SYS or DORINFO for a remote caller.

A door with a drop file starts in its private invocation directory under
`Path Temp` (default `Temp`). It is removed after the process is reaped. Pass
separate persistent data paths to games that need to retain state. BBSDEV
and INI also provide `BBSDEV_DRP` and `DOORDROP_INI`, respectively. An
explicit `Door Share` permits `realname`, `location`, `birthdate`, `gender`
or `ip`; none are disclosed by default. `%r` also requires `realname`.
`%{dropfile}` passes an absolute path as a single argument; neither legacy
substitutions nor caller names can add command arguments.

Inline `Xtern_Run` and `Xtern_Dos` launch a native executable via stdio,
with legacy underscores treated as spaces. Use a profile for paths or
arguments needing literal underscores or spaces. There is no implicit
shell, `Ctl`-generated command file, DOS batch restart, or change to the
daemon's working directory. `Xtern_Erlvl` accepts a shared `Event Action`
of kind `command`, by numeric level or name; it does not dispatch exclusive
jobs. `Uses Leaving Door @profile` and `Uses Returning Door @profile` in
the Session section run that profile before or after a door, without
recursing. Ordinary `Uses Leaving` and `Uses Returning` display files
remain supported. A successful chain ends the call instead of returning.

### DOSBox doors

Use `Door Profile <name> dosbox <format> <emulator> <data-directory> <port>
<guest-program> [args...]` and refer to it in a menu by `@name`. Formats are
`door.sys`, `dorinfo`, and `chain.txt`; ports are `1` through `4`. For example:

```text
Door Profile game dosbox door.sys "Tools/dosbox-x.exe" "Door Games/Game" 1 START.BAT "%{dropfile}"
Xtern_Run @game Normal "Play game"
```

Use the native DOSBox-X executable (`dosbox-x` on Linux) and resolve both the
emulator and game directory with the system path rules. The guest command
is a relative DOS 8.3 `.EXE`, `.COM`, or `.BAT` path on `C:`. DOSBox-X runs
headless in a private host directory. The guest's `C:` drive is the configured
game directory and persists across calls. `D:` is a separate private
invocation directory containing the legacy drop file. `%{dropfile}` supplies
the DOS path on `D:`, not a Windows or Linux host path. The file reports the
configured COM port and a virtual line speed of 38400 baud. Caller terminal
bytes pass unchanged between the session and UART over private loopback TCP.

For a FOSSIL door, add `Door Fossil <profile> <wwivfoss.exe>` after its
`Door Profile`. The path is resolved like the emulator's, and the driver is
loaded in the guest on the configured port. Omit this setting for doors that
use the UART directly. See the [DOSBox door guide](dosbox-doors.md) for
tested versions, setup, permissions, and troubleshooting.

### External file transfers

Include `protocol.ctl` with an active `Protocol` block to make it available
from the file desk and the caller's protocol preference. See the
[SEXYZ example](v3-reference/transfer-config.md#protocolctl). Install a
native executable within the system tree (or an explicit `Path Remap`).
The daemon does not invoke a shell or search `PATH` for file-menu drivers.

Configure `LogFile`, `FilenameWord`, and the appropriate direction keywords.
An exit status alone does not credit any files. `Type Errorlevel` also
requires exit code zero; `Type Bi` can report both directions. A Bi download
must run in an upload-enabled area. `%v` and `%V` point to an invocation's
private receive directory, not the public area. Only files reported in the
log pass to the usual upload validation and accounting.

The daemon serializes external transfers to keep shared legacy log and
control files from colliding. `%K` and `%k` still use the configured `Task`.
Every `%P`/`%p` program gets its own Telnet-framed socket regardless of how
the caller connected. Programs without a socket token get binary pipes.

## EchoMail export notices

Set `Log EchoMail echotoss.log` inside the `Matrix` section to notify a
legacy external scanner of new local network posts. The filename is
resolved relative to the system root and honors path remaps. Without it,
posts still enter the SQLite export queue. See the [echotoss log
reference](v3-reference/echotoss.md) for retry and rotation behavior.

## FidoNet mail jobs

Put `squish.cfg` in the system directory. Its `Address` entries identify
the local FTN AKAs; use the same addresses in the BBS `Matrix` section
for locally authored mail. Set `NetFile` for inbound mail, `Outbound`
for the BSO, `EchoArea` and `NetArea` for routing, and `Password` for
links using packet authentication. The CLI matches echomail areas to
the BBS by tag and opens its `Path Database`. Paths in `squish.cfg`
and its sidecars resolve from the system root via `Path Remap`.

Configure these settings offline with `impcfg --system max.ctl` under
**Mail Networks**. The Squish configuration list edits complete `squish.cfg`
statements, including AKAs, echo/netmail areas, inbound and BSO paths, and
routing rules. **AreaFix policy** edits the `AreaFix` directives in
`max.ctl`. **FTN Links** manages link credentials, access groups, delivery
flavours, and auto-create permission; **FTN Echo Subscriptions** edits
initialized subscriptions directly in SQLite. Passwords are masked, and
subscription changes never edit an AreaFix-generated include.

The same menu configures the binkp listener, Squish file and automatic jobs.
In **Binkp peers**, Ins adds an FTN address and `host:port` (or `-` for an
inbound-only peer), Enter edits those fields, and **p** sets or clears the
separately masked session password. A new peer starts unsecured and is marked
`UNSECURED` until a password is set; a blank password makes it unsecured again.
This password is independent of packet and AreaFix credentials. The listener
accepts incoming sessions; dial-out peers require an explicit `imp-tools binkp`
poll. Restart `impd` after saving. Before saving any source, the editor checks
the selected Squish file and staged changes, its referenced sidecars, and, for
configured peers, the inbound and outbound spool paths and peer BSO routes.
If the Squish selection changes while that file has staged edits, restore the
selection before saving or discard the edits. Squish `Password` statements are
masked while other statements remain readable.

```text
imp-tools imptoss in --system max.ctl
imp-tools imptoss out --system max.ctl
imp-tools imptoss squash --system max.ctl
imp-tools imptoss link --system max.ctl
```

`--system` also accepts a directory and defaults to `data` in the current
directory. A direct invocation can override the default `squish.cfg`
with `--squish`. Use `Compress` to select an alternate archiver
definition file; otherwise `compress.cfg` in the system root is read if
present. Built-in ZIP needs no external archiver.

Schedule `in` and `out` using the [event actions above](#scheduled-events).
`out` includes netmail, while `squash` routes netmail only. The tosser
leaves input files in place; exact packet replays are skipped. Inspect
the exit code and stderr before rotating the inbox. See the
[`maxtoss` reference](v3-reference/maxtoss.md) for exit codes and
links to the mail-processing behavior.

### AreaFix link administration

`AreaFix Enable On` in `System Section` opts in to the robot and imports
link state the first time `imptoss` or the automatic mailer starts. You can
also import and edit the state explicitly with `impctl area-fix`:

```text
impctl --system max.ctl area-fix list
impctl --system max.ctl area-fix set 2:244/1 --groups LOCAL --robot-password
impctl --system max.ctl area-fix subscribe 2:244/1 TEST
impctl --system max.ctl area-fix subscribe 2:244/1 TEST --remove
```

The database becomes authoritative for echo recipients once initialized.
The first import combines `EchoArea` and `AREAS.BBS` links and imports
Squish `Password` as the **packet** password only. Set a separate robot
password to grant remote subscription management. Password options
prompt without echo and `list` reports only whether each is set.
Protect the database, mail spool and their backups: they may hold
FTN passwords. See the [link reference](v3-reference/areafix.md).

`AreaFix Names AreaFix AreaMgr` sets the accepted robot names (these
are the defaults). `AreaFix Group <echo-tag> <group>` limits subscription
and discovery to links granted that group. `AreaFix Help <path>` replaces
the built-in `%HELP` text with a system-relative UTF-8 file. By default
requests are not copied to the message base; `AreaFix Kill-Requests Off`
retains a received netmail stub without the subject, command body or
control lines. Standalone `imptoss in` retains the original packets in the inbox.
`AreaFix Change-Passwords On` allows remote `%PWD` and `%PKTPWD`;
they are off by default. Packet-password changes take effect after the
request packet; the reply will use the new packet password on a direct route.

To let a hub acquire and create echoes, configure:

```text
AreaFix Enable On
AreaFix Auto-Create On
AreaFix Include msgarea-areafix.ctl
AreaFix Uplink 2:244/9 uplink-echoes.txt
```

In `impctl area-fix set`, grant the uplink `--auto-create true`, a
nonempty `--packet-password`, and the `--robot-password` it expects in
outbound requests. Uplinks are tried in configuration order; the optional
list restricts which echoes each offers (one tag per line, optionally
followed by a description; `;` and `#` start comment lines). Without
a list the uplink is eligible for any valid tag. Set `AreaFix Group`
and grant that group to the relevant uplinks and downlinks where needed.

Run `imptoss in` to initialize the generated file, then add
`Include msgarea-areafix.ctl` at the top level of `max.ctl`. Restart
`impd` to show the new BBS areas. Do not edit the generated file. A
subsequent inbound pass will refresh it from the database, and the
tosser and scanner can use the generated areas before the daemon restarts.

### Optional binkp mailer

Add these Imperator directives to `System Section` to exchange BSO mail without an
external mailer:

```text
Binkp Listen 127.0.0.1:24554
Binkp Peer 2:244/1@fidonet mail.example.net:24554 replace-with-a-unique-session-secret
```

`Binkp Listen <address:port|off>` defaults to off; `*:port` listens on every IPv4 and IPv6 address. `Binkp Peer` is repeatable;
give each peer its full address and a separate, case-sensitive session
password. Use `-` for the endpoint if the peer only calls you. Use `-` for
the password to make the peer unsecured (see below). Use `Binkp
Squish <path>` to override `squish.cfg`. The mailer uses the Squish `Address`
and `Outbound` entries and delivers to the first unrestricted `NetFile`
directory. Use a dedicated, trusted inbound directory, and protect the
control file containing the session passwords. Squish `Password` still
controls packet authentication; it is not used to log in to binkp.

Call a configured peer once with:

```text
imp-tools binkp 2:244/1@fidonet --system max.ctl
```

`Binkp Auto-Toss On` is the default. On both listener and poll calls, the
mailer scans outgoing echomail and netmail after authentication, before
opening the peer's BSO queue. After the exchange it tosses complete packets
and bundles from the mailer's `NetFile` directory, even if the transfer
failed after receiving some files. Successfully processed inputs are removed
from that inbox; failed inputs and other file types stay in place. Mail job
failures are logged separately from transfer failures. Mail forwarded or
generated by a toss is available to scan on the next call.

Set `Binkp Auto-Toss Off` to keep the mailer transport-only and use the
scheduled mail jobs above instead. If you use `Binkp Squish`,
schedule those as command actions and pass the same file with `--squish`. Set up a
scheduler if you want regular polling: automatic tossing does not initiate
calls. Files the remote skips remain in the BSO; check the log for retained items.
When `Log File` is configured, incoming and outgoing BinkP connections and
their outcomes are recorded in the system log. Summaries include the peer IP,
FTN address, advertised system name (when supplied), authentication status,
whether the configured peer is secured, duration, and counts and full sizes of successfully transferred files (not
wire-byte counts, which can differ for resumed transfers). An FTN
address advertised before authentication and the system name are unverified;
an unsecured peer can claim its configured address. BinkP sessions do not
occupy BBS nodes. Normal log-mode filtering applies.
Inbound sessions are limited to eight at a time, with a two-minute inactivity
timeout and a 15-minute total timeout. Transfers are limited to 64 MiB per
file and 256 MiB inbound per call. An inbound filename collision never
overwrites existing mail. If the collision persists on retry, inspect and
rotate the retained file before trying again.

CRAM-MD5 is required for peers with a session password; plaintext password
authentication is never used. It does not
encrypt the exchange or authenticate the listener to the polling client.

A peer configured with a `-` password is unsecured. Imperator sends
`M_PWD -` when calling it and accepts `OK non-secure`. When it calls in,
Imperator accepts `M_PWD -` only if the caller presents that peer's address,
and answers `OK non-secure`. Anyone who can reach the listener can then
claim that address and collect its queued mail, so use unsecured peers only
on trusted networks. Rely on the Squish packet `Password` to protect inbound
packets. Secured and unsecured settings must match on both sides: a secured
peer never accepts a non-secure session.
Use a trusted/private connection or tunnel, or use an external BSO mailer
if you need additional binkp features. See the
[wire and spool reference](v3-reference/binkp.md).

## Native package installation

Install the x64 MSI on Windows, or use `apt install ./imperator_..._amd64.deb`
on Debian-family systems or `dnf install ./imperator-...x86_64.rpm` on
RPM-based systems. Release packages are not signed. Verify downloaded packages
against the release's `SHA256SUMS`; if your RPM policy requires a signature,
install the verified local RPM with `rpm --install --nosignature <package>`
after installing its required dependencies. Do not change global RPM policy.

The MSI installs binaries in `%ProgramFiles%\Imperator` and
the board in its `Board` subdirectory, writable by the service account but
not by ordinary Windows users. Linux uses `/usr/bin` and `/var/lib/imperator`;
the dedicated `imperator` account owns the board.

The packages create a `Sysop` account with no known password and leave the
registered service stopped. Before starting it, use `impctl --system <board>
set-password Sysop` at an elevated Windows terminal or as the dedicated Linux
account. This prompts without echoing the password; automation may pass it on
standard input using `--password-stdin`. Do not put passwords in install
arguments. Stop the service before changing a password this way.

The starter listeners bind only to loopback. Edit the board's `max.ctl` to
choose different addresses, then start with `Start-Service Imperator` or
`sudo systemctl enable --now imperator.service`. A native install over a board
containing Maximus `max.ctl` or `max.prm` refuses to overwrite it. Use the archive
tools to run `impctl init --upgrade <board> --dry-run` first. The packages
only inspect the destination; boards in other directories are untouched.
Uninstall removes the binaries and service registration, not the board,
SQLite database, or Linux service account. Reinstalling keeps the existing
Imperator board, including its credentials.

## Windows Service

After initializing a board, run these commands from an elevated PowerShell:

```powershell
icacls.exe 'C:\ProgramData\Imperator\Board' /grant '*S-1-5-19:(OI)(CI)M'
impd service install --system 'C:\ProgramData\Imperator\Board'
Start-Service Imperator
Stop-Service Imperator
impd service uninstall
```

The service starts automatically on subsequent boots and runs as the
low-privilege LocalService account. Grant it access to the board and any
additional configured directories, not to the executable directory.
Keep the executable and control files writable only by trusted operators
and accounts that need access. For service status and stop, use Windows
service tools. To connect to the running board's admin pipe, run `impcon`
or `impctl` from an elevated PowerShell and pass the same `--system` path
used to install the service:

```powershell
impcon --system 'C:\ProgramData\Imperator\Board'
impctl --system 'C:\ProgramData\Imperator\Board' status
```

The Application log uses the `Imperator` source. Stops run the same
graceful shutdown as console mode; set `--grace` at installation to
override the default 30 seconds. Removing the service preserves the
board and the log source. Keep the executable available to render old
Application events.

To verify on a clean Windows machine, build `impd` and `impctl`, then
run `.\scripts\TestWindowsService.ps1 -Bin .\target\debug` in an elevated
PowerShell. It creates a disposable board at a path containing spaces,
checks admin pipe access, service transitions, and event messages, removes
the service, and verifies that the control file and database remain.

## systemd service

The sample [`imperator.service`](../packaging/systemd/imperator.service) runs `impd`
as a dedicated, unprivileged user. For an archive installation on a systemd
host, install the release binaries on your PATH, then run:

```sh
sudo install -m 0755 ./impd /usr/bin/impd
sudo useradd --system --user-group --home-dir /var/lib/imperator --shell /usr/sbin/nologin imperator
sudo install -d -m 0750 -o imperator -g imperator /var/lib/imperator
sudo -u imperator /usr/local/bin/impctl init /var/lib/imperator
sudo install -m 0644 ./imperator.service /etc/systemd/system/imperator.service
sudo systemd-analyze verify /etc/systemd/system/imperator.service
sudo systemctl daemon-reload
sudo systemctl enable --now imperator.service
```

Skip `useradd` if the dedicated account already exists; adjust the `impctl`
path to match where you installed it. For an existing board, use a copy
owned by `imperator` rather than running `init` over its files. The unit makes
the system read-only outside its state directory; use a systemd drop-in to
grant explicit access to any additional paths you configure.

`systemctl start` waits until the daemon has opened its listeners and admin
socket. Use `journalctl -u imperator.service` for logs and
`systemctl stop imperator.service` for graceful shutdown. To run admin commands
against the service, run `impctl` as the dedicated user. Socket activation is
not supported: `impd` binds the addresses in `max.ctl` itself.

## Example

The [sample Imperator `max.ctl`](../examples/max.ctl) keeps the Imperator settings
commented so it remains safe to enable them deliberately.

## Checking a configuration

`impctl config check [PATH]` validates a system offline, without starting the
BBS or opening any data files for writing. `PATH` is the entry control file
or a directory that contains `max.ctl`; the default is the `--system`
directory, which defaults to `data` in the current directory.

The check loads `max.ctl` and every included control file. It then parses the
System, access, area, menu, colour, protocol, language, and reader settings,
compiles each language's `.mad` (falling back to its `.ltf`), and loads the
reader's archiver file and the `events%02x.bbs` file for the configured
`Task`. Each part is checked independently, so one malformed file does not hide
problems in the others.

Output lists diagnostics grouped by file and ordered by line, then a summary
of areas, divisions, menus, access classes, languages, protocols, archivers,
and events. Each diagnostic has one of three levels:

| Level | Meaning |
|---|---|
| `error` | The file cannot be used, for example a syntax error, a missing include, or a missing language file. |
| `warning` | Accepted but probably not what was intended, for example an unknown keyword or a `Display_Menu` pointing at an undefined menu. |
| `ignored` | A Maximus feature Imperator does not use, for example modem settings or `Xtern_Concur` menu options. |

The command exits with status `1` when any error is reported and `0` when
there are only warnings or ignored features. Paths are resolved with the same
confined resolver as the server, including `Path Remap`. When `Path System` is
a DOS path that no remap covers (such as `C:\Max\` in an unmodified Maximus
`max.ctl`), it is treated as the directory that contains `max.ctl`.

## Maintain file catalogues

The file desk reads its catalogue from SQLite. Put files intended for callers
in an area's configured `Download` directory, then run:

```text
imp-tools impfb --system my-bbs --area GENERAL
```

Omit `--area` to scan all configured download areas. For an area inside a
division, use its full tag (for example, `SOFTWARE.UTILS`). Rescanning adds
new files, refreshes file sizes and dates, and marks missing files offline
without deleting their entries. When a missing file returns, a rescan marks
it available again. Rescanning does not read or write a legacy listing.

To merge a Maximus text listing or write a legacy copy:

```text
imp-tools impfb --system my-bbs --area GENERAL --import-files-bbs
imp-tools impfb --system my-bbs --area GENERAL --export-files-bbs
```

Both commands use the area's `FileList` path if configured, or `FILES.BBS`
in its `Download` directory. Import merges descriptions, comments, free
time/byte flags, and counters without replacing a larger stored counter.
Export refuses to overwrite an existing listing unless `--replace` is
given, and rejects names or text that would be corrupted in the legacy
format. Keep SQLite backups: `FILES.BBS` does not preserve access rules,
passwords, upload history, or dates. See [ADR-0013](decisions/0013-file-catalog-authority.md).

In an `Access` block, `FileLimit` caps download KB per day. Add
`FileCountLimit 20`, for example, to cap the class at 20 downloads per
day, including free-size files. Omit it to leave the file count unlimited.

## Run a local transfer

`imp-tools transfer` runs the built-in protocols with a local peer connected
to binary stdin/stdout. Pair those two streams with a terminal emulator or
protocol program that supports a redirected connection. Do not pipe the
bytes through a shell that converts text. Progress goes to stderr, not
stdout.

```text
imp-tools transfer --protocol zmodem send manual.zip
imp-tools transfer --protocol ymodem-g receive downloads
imp-tools transfer --protocol xmodem-crc receive downloads --name manual.zip
```

Protocol values are `xmodem`, `xmodem-crc`, `xmodem-1k`, `ymodem`, `ymodem-g`,
and `zmodem`. The receiver requests the Ymodem variant. The output directory
must already exist. Receives are capped at 64 MiB total; Ymodem accepts at
most 100 files and Zmodem receives one file. Xmodem preserves padding because
its wire format does not give the true length. No output file is overwritten,
and each batch member is saved separately. This tool is for local transfers;
it does not update BBS catalogues or caller statistics.

## Pre-login artwork and RIP

```text
Session Section
    Check RIP
    Uses Logo Misc\Logo
End Session Section
```

`Check RIP` enables the login probe and offer. It is not required for
ANSI or plain displays. When the caller accepts RIP, a `.rbs` or `.rip`
logo takes priority over non-RIP variants. `Uses Logo` is optional;
without it the server displays its built-in welcome. If the default
language file cannot be loaded, the server logs a warning and uses its
built-in prompt. See the [display
lookup order](v3-reference/mecca.md#display-lookup) for file and language
variants.

## Login

The login prompt takes a full name or handle, asking for a last name when
needed. Use `Single` in `Session Section` to disable the second prompt.
`Uses Welcome`, `Uses NotFound`, and `Uses BadLogon` select optional displays.
The [legacy name-file rules](v3-reference/login.md) describe `baduser.bbs`
and `names.max`. Passwords are masked and never written to `Log File`.
