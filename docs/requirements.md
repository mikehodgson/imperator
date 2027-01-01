# Imperator — Requirements

Each requirement has a stable ID (`REQ-<AREA>-<NN>`). Stories in
[roadmap/](../roadmap/) cite these IDs, and tests should name them
where practical. Priority: **M** = must, **S** = should, **C** = could.

## 1. Goals and non-goals

**Goals**

1. Implement the Maximus 3.02 BBS functionality in Rust as Imperator for
   64-bit Windows and Linux (x86_64 first; aarch64 Linux should build).
2. A fresh installation is the default. A new sysop can install Imperator and run a
   working BBS with no Maximus files, using Imperator's own default configuration and
   content in the familiar Maximus layout and formats.
3. Upgrading is an option: a Maximus 3.02 sysop can switch to Imperator
   without losing data or rewriting configuration. The `.CTL` files, display
   files, menus, language files, MEX scripts, and directory layout keep working.
4. Replace modem/FOSSIL I/O with Telnet, RLogin, and SSH listeners.
5. Keep FidoNet echomail and netmail processing (Squish-tosser equivalent).
6. Support the terminals callers use today as well as classic ones:
   RIPscrip graphics, ANSI with 256-colour and 24-bit colour, and the
   widely supported extensions of modern BBS terminals such as SyncTERM.

**Non-goals**

- Physical modems, dial-up, and host serial/FOSSIL caller connections.
  The virtual serial interface for emulated DOS doors is in scope.
- DOS/OS2 platform layers: overlays, swapping, MCP named pipes, Watcom
  specifics.
- Native execution of 16-bit DOS programs or building a DOS emulator.
  Running doors under a sysop-installed DOSBox is required (REQ-DOOR-08).
- Writing data back into Maximus formats (no Imperator → Maximus round trip).
- Binary compatibility of Imperator's own database with any Maximus tool.

## 2. Installation and upgrade (INST)

| ID | Pri | Requirement |
|---|---|---|
| REQ-INST-01 | M | Fresh installation is the default. Every Windows and Linux distribution includes the tools and original default content needed for `impctl init <dir>` to produce a runnable system offline, without a Maximus installation, source checkout, or extra downloads. It installs `max.ctl`, its control files and menus, editable MECCA sources and compiled displays/help, RIP art and its referenced assets, the default language source and its includes, MEX sources and headers with runnable `.VM` images, and the database. Imperator may compile these at install time or read their sources directly, as with `menus.ctl` and `.MAD`. |
| REQ-INST-02 | M | All default content that Imperator ships is original and MIT licensed (no Maximus files). It uses the Maximus directory layout and file formats, so a fresh system and an upgraded one are configured, customised, and documented the same way. |
| REQ-INST-03 | M | Setup asks for the BBS name, sysop name and password, the listeners and ports, and the node count, and creates the sysop account. Every answer can also be given as a command-line option for scripted, non-interactive installs. |
| REQ-INST-04 | M | A fresh system works out of the box. Stock Maximus caller and sysop workflows in scope have working Imperator defaults, including login success and failure, help, account settings, message and file areas, and shipped menu scripts. Equivalent native commands may replace stock scripts. It has TTY, ANSI, and RIP screens, and a caller can register, read and post messages, and list and download files without further setup. Document exceptions for out-of-scope platforms, optional examples, and deliberate security differences; do not silently omit a default workflow or bind a missing asset. |
| REQ-INST-05 | M | Upgrading from Maximus is optional. When `impctl init` finds an existing Maximus system in the target directory, it never overwrites it. Instead it offers the upgrade path: add the Imperator-only keywords to `max.ctl` and run the importer (REQ-COMPAT-10). |
| REQ-INST-06 | M | The Windows installer and the Linux packages perform a fresh installation by default, register the service, and offer the upgrade path when they find a Maximus system. |

## 3. Compatibility (COMPAT)

The COMPAT requirements apply when an existing Maximus system is upgraded (REQ-INST-05). They also keep fresh systems in the same formats, so Maximus knowledge, tools, and content keep applying.

| ID | Pri | Requirement |
|---|---|---|
| REQ-COMPAT-01 | M | When upgrading, Imperator runs from the existing Maximus system directory. Paths in `.CTL` files (`Path System`, `Path Misc`, `Uses ...`, area paths) resolve the same way Maximus resolved them. |
| REQ-COMPAT-02 | M | DOS-style paths work on Linux: backslashes become separators, lookups are case-insensitive, and a configurable drive-letter remap (for example `C:\Max\` → `/opt/max/`) applies. |
| REQ-COMPAT-03 | M | All Maximus `.CTL` files (`max.ctl`, `msgarea.ctl`, `filearea.ctl`, `menus.ctl`, `access.ctl`, `language.ctl`, `protocol.ctl`, `colors.ctl`, `reader.ctl`, `compress.cfg`, event files) are parsed directly at startup. No SILT compile step. |
| REQ-COMPAT-04 | M | Unknown or obsolete Maximus keywords (modem, FOSSIL, swap, MCP, and so on) are accepted and ignored with one warning each. They never stop startup. |
| REQ-COMPAT-05 | M | Imperator-only settings are new keywords in `max.ctl` (for example listeners, SSH keys, database path). Maximus keyword semantics are unchanged. |
| REQ-COMPAT-06 | M | Compiled MECCA display files (`*.BBS`, `*.RBS`), and ANSI, AVATAR, and RIP files render like Maximus. |
| REQ-COMPAT-07 | M | MECCA sources (`*.MEC`, `*.MER`) can be compiled by an Imperator `mecca` tool into the same compiled format. |
| REQ-COMPAT-08 | M | Language files: `.MAD` sources (and their `.LH`/`.MH` headers) are read directly. Compiled `.LTF` files are readable when the source is missing. |
| REQ-COMPAT-09 | M | MEX: Imperator executes existing compiled `.VM` files unchanged. It also ships a MEX compiler that builds `.mex` sources into the same `.VM` format. |
| REQ-COMPAT-10 | M | An optional one-time importer moves Maximus data into the Imperator database: users, last-read pointers, message areas (Squish and `*.MSG`), file-area databases and `FILES.BBS`, caller log, and statistics. Nothing is lost that Imperator can represent. Anything it cannot represent is reported. |
| REQ-COMPAT-11 | M | The importer never modifies Maximus files. It is safe to re-run against a fresh copy, and it produces a report of counts, warnings, and skipped items. |
| REQ-COMPAT-12 | M | Imported Maximus passwords (MD5 digest or plaintext) still work. Each upgrades to a modern hash on the next successful login. |
| REQ-COMPAT-13 | S | Third-party MEX scripts that keep their own data files under the system directory keep working (file I/O intrinsics honour the path rules). |
| REQ-COMPAT-14 | M | Text stored by Maximus is CP437 (or the area's charset). Imperator stores UTF-8 internally and converts losslessly on import. |
| REQ-COMPAT-15 | M | The privilege, class, key, and lock model (`access.ctl`, priv levels, xkeys, `ACS` strings in areas and menus) behaves as in Maximus. |

## 4. Networking and sessions (NET)

| ID | Pri | Requirement |
|---|---|---|
| REQ-NET-01 | M | A Telnet listener supports BINARY, ECHO, SGA, NAWS, and TTYPE negotiation, IAC escaping, CR/NUL and CR/LF handling, and a raw/no-negotiation fallback. |
| REQ-NET-02 | M | An RLogin listener (RFC 1282) takes the client user name to pre-fill or auto-login (configurable), and reads the terminal type and window size. |
| REQ-NET-03 | M | An SSH listener supports password and public-key authentication, PTY and window-change requests, and host keys loaded or generated on first run. |
| REQ-NET-04 | M | SSH authentication: credentials that match a BBS account log straight in, skipping the BBS login. A configurable guest/"new" SSH user (any password) drops into the normal BBS login and new-user flow. |
| REQ-NET-05 | M | Each listener's address and port are configurable (IPv4 and IPv6). Any listener can be disabled. |
| REQ-NET-06 | M | Node allocation: each connection gets the lowest free node number up to a configured maximum. When the system is full, the caller sees a "system busy" display and is disconnected. |
| REQ-NET-07 | S | Per-IP connection rate limiting, a deny list, and an optional allow list. Failed logins can trigger a temporary ban. |
| REQ-NET-08 | M | Idle (inactivity) timeout and per-call time limits, as in Maximus. |
| REQ-NET-09 | S | Detect the terminal: ANSI cursor-position probe, TTYPE/SSH term, and UTF-8 probe; offer them as defaults to the user (see REQ-TERM-12 for the full set of capability probes). |
| REQ-NET-10 | M | A clean shutdown warns online users, finishes writes, and disconnects within a bounded time. |

## 5. Terminal and display (TERM)

| ID | Pri | Requirement |
|---|---|---|
| REQ-TERM-01 | M | Video modes TTY, ANSI, AVATAR, and RIP, matching the user's `video` setting. Colour depth (16, 256, or 24-bit) is a separate per-session setting (REQ-TERM-08). |
| REQ-TERM-02 | M | Output charset per session is CP437 or UTF-8. The UTF-8 output is translated from CP437 internally. |
| REQ-TERM-03 | M | AVATAR codes are translated to ANSI or TTY for callers without AVATAR, and colour attributes are honoured (`colors.ctl`). |
| REQ-TERM-04 | M | The "More [Y,n,=]" pager, screen length and width, hotkeys, nulls, tabs, and clear-screen behaviour follow the user settings. |
| REQ-TERM-05 | M | The MECCA token interpreter supports conditionals, user/system variables, menu and file commands, `[onexit]`, links, and MEX calls (`:script`). |
| REQ-TERM-06 | M | RIPscrip 1.54 at least to the Maximus level. Callers can be detected at login (the RIPscrip `ESC[!` query; Maximus used a RIP file query, see `v3-reference/rip.md`), or they can choose RIP. RIP callers get RIP display files (`.rip`, `.rbs`), RIP language-string alternates, and RIP menus (the `RIP`/`NoRIP` modifiers). Output is RIP-safe: lines that carry RIP commands (`!|` at the start of a line, or after `^A`/`^B`) are never wrapped, paged, or charset-translated. Text-window commands set the usable screen size, and RIP windows are reset when leaving RIP or logging off. Commands sent by RIP mouse fields and buttons are accepted as normal input. Later RIPscrip versions (2.x and 3.0) pass through unchanged. |
| REQ-TERM-07 | M | Input decoding handles ANSI/VT arrow, function, and navigation keys, plus backspace/delete variants from Telnet and SSH clients. |
| REQ-TERM-08 | M | Extended ANSI colour: 256-colour (`SGR 38;5`/`48;5`) and 24-bit truecolour (`SGR 38;2`/`48;2`) foregrounds and backgrounds. Each session has a colour depth of 16, 256, or 24-bit. It is detected from the terminal type, the SSH `COLORTERM` environment, and capability probes, and the user can change it. Colours a session cannot show are mapped to the nearest colour it can, so any content displays on any terminal. |
| REQ-TERM-09 | M | Authoring extended colour: ANSI display files may use 256 and 24-bit colour. MECCA sources, language strings, `colors.ctl`, and MEX get an Imperator colour syntax for them. The syntax is an Imperator extension that Maximus files never contain, so Maximus content keeps its meaning. |
| REQ-TERM-10 | S | ANSI art conventions: SAUCE records in display files are read and never shown. Their iCE-colour, font, and width hints are applied when the terminal supports them. iCE colour (bright backgrounds instead of blinking, `CSI ?33h` on SyncTERM and CTerm) is supported. |
| REQ-TERM-11 | S | Modern terminal extensions, sent only to terminals that report support for them: SyncTERM/CTerm font selection, the window title (`OSC 0`/`OSC 2`), hyperlinks (`OSC 8`), and bracketed paste in the editors. ANSI music is passed to terminals that support it and removed otherwise. |
| REQ-TERM-12 | M | Terminal capabilities are detected at connect time: the Telnet TTYPE or SSH `TERM`, the cursor-position probe, DA1/DA2, the CTerm version query (`CSI < c`), XTVERSION, and the RIP query. Every probe has a short timeout, so terminals that do not answer are never stalled. The results set the session's defaults for video mode, charset, colour depth, and extensions (REQ-NET-09). |

## 6. Users and login (USER)

| ID | Pri | Requirement |
|---|---|---|
| REQ-USER-01 | M | The login sequence follows Maximus: logo, name prompt, alias handling, password with retry limit, bad-user and name lists (`baduser.bbs`, `names.max`), and the `Uses` display files (welcome, newuser1/2, application, and so on). |
| REQ-USER-02 | M | New-user application: prompts and settings configured in `max.ctl`, default class and priv, and an optional questionnaire or MEX hook. |
| REQ-USER-03 | M | Per-class and per-day limits: time per call and day, calls per day, download KB and files per day, ratios, and expiry (date or minutes) with demotion or hang-up. |
| REQ-USER-04 | M | The user editor (`Chg_*` commands) changes every user setting Maximus exposes. |
| REQ-USER-05 | M | A sysop user editor (local console and `Msg_Edit_User`/`User_Editor`) can find, edit, delete, and undelete users. |
| REQ-USER-06 | M | The user list and Who's On (`Userlist`, `Who_Is_On`) honour the "hide from list" flag. |
| REQ-USER-07 | M | The caller log records the same data as Maximus `callinfo`. Statistics (BBSTAT-equivalent) and last-caller data are kept and shown by MECCA tokens. |
| REQ-USER-08 | M | The system log uses the Maximus line format (`%c %02d %s %02d:%02d:%02d %s %s`) and honours `Log Mode`. |

## 7. Menus and commands (MENU)

| ID | Pri | Requirement |
|---|---|---|
| REQ-MENU-01 | M | Menus are loaded from `menus.ctl`: titles, header and footer files, menu files, hotkey letters, priv/ACS per option, `NoDsp`/`NoRIP`/`RIP`/`Local`/`UsrLocal`/`UsrRemote` modifiers, and argument strings. |
| REQ-MENU-02 | M | Every Maximus menu command is implemented or explicitly mapped (see the command matrix in [compatibility.md](compatibility.md)). |
| REQ-MENU-03 | M | `Display_File`, `Display_Menu`, `MEX`, `Xtern_*`, `Link_Menu`/`Return` semantics, and menu stacking match Maximus. |

## 8. Messages (MSG)

| ID | Pri | Requirement |
|---|---|---|
| REQ-MSG-01 | M | Message areas and divisions come from `msgarea.ctl`: local, echomail, netmail, conference; public/private; alias, anonymous, and real-name rules; read-only; access strings. |
| REQ-MSG-02 | M | Read: next/previous/original/reply chains, nonstop, current, kludge display (sysop), and `Msg_Browse` (new/your/search, list or read, all areas or tagged). |
| REQ-MSG-03 | M | Enter, reply (quoting), forward, kill, change, hurl, and unreceive. Upload a message from a file. Export to a file (`Msg_Xport`). Download attaches. |
| REQ-MSG-04 | M | Full-screen editor (ImpEd, compatible with Maximus MaxEd) and line editor (BORED), with the Maximus commands and help files. |
| REQ-MSG-05 | M | Per-user, per-area last-read and high-water pointers. Tagged areas. |
| REQ-MSG-06 | M | Netmail: address entry, crash/hold/file-attach and request flags per privilege, and matrix credit/debit. |
| REQ-MSG-07 | M | QWK offline reader: build `.QWK` packets (control.dat, messages.dat, ndx), upload `.REP`, and honour `reader.ctl` limits. |
| REQ-MSG-08 | M | Message storage is the Imperator SQLite schema: reply links, kludges, SEEN-BY/PATH, FTN origin, and attributes (MsgAPI flag set) are kept. |
| REQ-MSG-09 | C | After Imperator 1.0: QWK networking. Exchange conference mail with a QWK network hub as a node, and optionally serve QWK network nodes as a hub, mapping network conferences to message areas. |

## 9. Files (FILE)

| ID | Pri | Requirement |
|---|---|---|
| REQ-FILE-01 | M | File areas and divisions come from `filearea.ctl`: download/upload paths, access, `FILES.BBS` location, free download, and no-new-scan flags. |
| REQ-FILE-02 | M | File listing (titles, raw, new files since date, contents), search (`File_Locate`), view (text and archive listing), tagging, and download queue. |
| REQ-FILE-03 | M | Built-in transfer protocols: Xmodem (checksum, CRC, 1K), Ymodem batch, Ymodem-G, and Zmodem (with resume). They work over Telnet (IAC-escaped binary) and SSH. |
| REQ-FILE-04 | M | SFTP and SCP on the SSH listener expose the files a user may download (read-only, honouring access), and an upload area. Every transfer is counted against limits and logged. |
| REQ-FILE-05 | M | Upload: duplicate check, description prompt and `FILE_ID.DIZ` extraction, an optional upload-scan command hook, upload reward, and offline-file handling. |
| REQ-FILE-06 | M | Download accounting: ratios, daily limits, free files and areas, times-downloaded counters. |
| REQ-FILE-07 | M | Sysop maintenance (`File_Kill`, `File_Hurl`, `File_Override`, `File_Raw`) and an FB-equivalent `imp-tools impfb` CLI to rescan files into the SQLite catalogue with explicit `FILES.BBS` import and export. |
| REQ-FILE-08 | S | Archive handling via `compress.cfg` (external archivers), with built-in ZIP listing and extraction for `FILE_ID.DIZ`. |
| REQ-FILE-09 | M | External transfer protocols from `protocol.ctl` (for example SEXYZ or lrzsz) are offered alongside the built-ins over Telnet, RLogin, and SSH. They are launched with a socket handle (`%P`) or stdio pipes, and their Maximus control and log files are honoured for transfer accounting. |
| REQ-FILE-10 | M | RIP icon and scene files in `Path RIP` are sent to RIP callers when a display file needs them and the client's cache does not already have them, as in Maximus. |

## 10. Chat and multinode (CHAT)

| ID | Pri | Requirement |
|---|---|---|
| REQ-CHAT-01 | M | Who's on, with per-node status and activity. |
| REQ-CHAT-02 | M | Node-to-node paging, private chat, and multinode chat rooms (`Chat_CB`, `Chat_Pvt`, `Chat_Page`, `Chat_Toggle` availability). |
| REQ-CHAT-03 | M | Sysop page (yell) with paging hours, and sysop break-in chat from the console. |
| REQ-CHAT-04 | S | Inter-node messages delivered between prompts (Maximus IPC equivalent), without files. |

## 11. External programs and doors (DOOR)

| ID | Pri | Requirement |
|---|---|---|
| REQ-DOOR-01 | M | Write `DOOR.SYS`, `DORINFOx.DEF`, and `CHAIN.TXT`, and fully support [DOOR32.SYS Revision 1][door32]: all 11 fields in order, DOS text line endings, and lowercase `door32.sys` on case-sensitive systems. File contents describe the actual door session. |
| REQ-DOOR-02 | M | Run external programs with stdio bridged to the caller (a PTY on Linux, ConPTY on Windows). Session time and carrier loss are enforced. |
| REQ-DOOR-03 | M | Support socket-mode doors on Windows and Linux over Telnet, RLogin, and SSH. Pass a valid inherited socket to the selected door without exposing other nodes' sockets. Use the framing required by the selected format and mode: Telnet framing for DOOR32 type `2` (bridged for non-Telnet callers), and a decoded terminal byte stream for the modern formats' `socket` mode. `DOORDROP.INI` may advertise `telnet` only for an actual Telnet caller with a Telnet-framed door socket. |
| REQ-DOOR-04 | M | Maximus `Xtern_*` command semantics and filename substitutions (`%` codes, task number) are supported. |
| REQ-DOOR-05 | S | `Uses` hooks and events can run external commands (for example a nightly maintenance event). |
| REQ-DOOR-06 | M | Fully support [BBSDEV.DRP 1.0][bbsdev-drp] as a host: write all 19 positional lines in UTF-8 without a BOM, with CRLF including the final terminator. Map the actual door I/O, terminal capabilities, stable non-reused user key and applicable UTC logoff deadline. Set `BBSDEV_DRP` in the door's environment to the absolute file path. |
| REQ-DOOR-07 | M | Fully support [DOORDROP.INI 1.0][doordrop-ini] as a host: emit every applicable mandatory key and support defined optional keys when data is available and disclosure is allowed. Follow the specification's sections, value types, defaults, sanitization, line lengths and CRLF rules. Default to CP437 for text; enable UTF-8 only when the door is known to support it. Pass the absolute path as the door sees it via `DOORDROP_INI` where possible, and support a configured command-line argument for the path. |
| REQ-DOOR-08 | M | On 64-bit Windows and Linux, a sysop can configure a 16-bit DOS door to run unmodified under DOSBox from an `Xtern_*` menu entry. The door sees a DOS-accessible working directory, its persistent game data, and a per-node legacy drop file with guest paths and the emulated COM port, not a host socket handle. Missing emulator or driver must produce an actionable diagnostic without taking down the node. |
| REQ-DOOR-09 | M | Over Telnet, RLogin, or SSH, both direct-COM and FOSSIL (DOS `INT 14h`) doors exchange binary-safe caller data through a virtual COM-to-TCP bridge private to the invocation. Support carrier/status, disconnect and time limits. Reuse compatible DOSBox serial facilities and a guest driver where verified; implement missing bridge or guest FOSSIL functions if necessary. No physical COM port or publicly reachable serial listener is required. |

Allow the sysop to select the drop-file format per external program. Write
and close drop files before launch in a private per-node directory, then
remove them when the invocation ends, including failed launches. Do not write
credentials or use a drop file to authenticate a user or accept account
changes. Optional caller information in modern drop files follows the
format's privacy rules and the sysop's disclosure settings.

Full format support covers local runs and the applicable door-facing I/O
modes for the supported network transports. It does not add native modem,
serial, UART, or FOSSIL support, and writers must not advertise an I/O mode
the door is not actually given.

[door32]: https://github.com/NuSkooler/ansi-bbs/blob/master/docs/dropfile_formats/door32_sys.txt
[bbsdev-drp]: https://realdeuce.github.io/bbsdev.drp/
[doordrop-ini]: https://github.com/SynchronetBBS/sbbs/blob/master/docs/doordrop_ini.md

## 12. MEX (MEX)

| ID | Pri | Requirement |
|---|---|---|
| REQ-MEX-01 | M | A VM executes Maximus `.VM` images: the quad instruction set, the data/stack/heap model, strings, and function import fix-ups. |
| REQ-MEX-02 | M | Every intrinsic in the Maximus intrinsic table is implemented, or stubbed with a documented reason (for example modem-only calls return sensible values). |
| REQ-MEX-03 | M | The global structs (`usr`, `marea`, `farea`, `msg`, `id`, `sys`, `input`) are populated from Imperator state before a call and written back afterwards, as in Maximus. |
| REQ-MEX-04 | M | A `mex` compiler CLI compiles the shipped `m\*.mex` scripts into `.VM` files the VM runs identically. |
| REQ-MEX-05 | S | A sandbox: file I/O is restricted to the system tree, and there are time and instruction limits per run. |

## 13. FidoNet (FTN)

| ID | Pri | Requirement |
|---|---|---|
| REQ-FTN-01 | M | FTN addressing (5D), with multiple AKAs from `max.ctl` `Address` lines. |
| REQ-FTN-02 | M | Toss inbound packets (Type-2, 2+, 2.2) and ARCmail/ZIP bundles from the inbound directory into echomail and netmail areas, handling dupes and bad mail. |
| REQ-FTN-03 | M | Scan outbound: export new local echomail and netmail into packets and bundles in a BinkleyTerm-Style Outbound (BSO), with SEEN-BY/PATH, origin, tearline, and the MSGID/REPLY kludges. |
| REQ-FTN-04 | M | Netmail routing (route definitions), and flavours crash, hold, direct, normal. |
| REQ-FTN-05 | M | Read the Squish configuration (`squish.cfg`, `AREAS.BBS`) so existing setups keep working; Imperator-only settings go in `max.ctl`. |
| REQ-FTN-06 | M | An AreaFix echo manager. Downlinks send netmail to `AreaFix` with their password to list, link (`+TAG`), and unlink (`-TAG`) echo areas, and to query (`%LIST`, `%QUERY`, `%UNLINKED`, `%HELP`). Every request gets a reply. Uplink forwarding and the sysop's settings (per-link access groups, area creation) are configured in `max.ctl` and `squish.cfg`. This goes beyond Maximus and is required for Imperator 1.0. |
| REQ-FTN-07 | C | A built-in binkp mailer. Otherwise sysops use an external BSO mailer such as binkd. |
| REQ-FTN-08 | C | After Imperator 1.0: file echoes. Toss inbound TIC files into file areas, hatch and forward files to linked nodes, and provide a FileFix manager so downlinks can link and unlink file echoes by netmail, like AreaFix. |

## 14. Sysop console and administration (SYSOP)

| ID | Pri | Requirement |
|---|---|---|
| REQ-SYSOP-01 | M | A TUI console (`impcon`) attaches to the running server locally (Unix socket or Windows named pipe). It shows nodes, the current user, activity, and time left. |
| REQ-SYSOP-02 | M | Snoop (watch a node's output live), break into chat, kick, add or remove time, and change privilege. |
| REQ-SYSOP-03 | M | Local login: the sysop can use the BBS from the console as a local node (Maximus `-k` equivalent). |
| REQ-SYSOP-04 | M | Event scheduler: the Maximus events files' semantics (time windows, errorlevel-style actions become named actions or external commands), and "time until event" limits on users. |
| REQ-SYSOP-05 | M | CLI tools: `impctl` (status, broadcast, shutdown, user admin), `imp-import`, `mecca`, `mex`, `impfb` (file index), and `imptoss` (FTN). |
| REQ-SYSOP-06 | C | After Imperator 1.0: `impcfg` is a keyboard-driven Ratatui and Crossterm configuration tool for the entire Imperator BBS, including messaging networks and the built-in binkp server. It edits the existing configuration sources, validates changes before saving, and works on Windows and Linux without replacing `impctl` or requiring `impd` to be running. |

## 15. Non-functional (NFR)

| ID | Pri | Requirement |
|---|---|---|
| REQ-NFR-01 | M | Platforms: Windows 10+/Server 2019+ x64 (MSVC) and Linux x86_64 (glibc; musl static build should work). Stable Rust, edition 2024. |
| REQ-NFR-02 | M | One server process hosts all nodes on an async runtime (tokio). Supports at least 64 concurrent sessions on modest hardware. |
| REQ-NFR-03 | M | Durability: SQLite in WAL mode. No data loss on crash beyond in-flight edits. Writes are transactional. |
| REQ-NFR-04 | M | Security: no plaintext password storage (argon2id), constant-time comparison, SSH key storage permissions, input length limits on every prompt, and path-traversal protection for every file access. |
| REQ-NFR-05 | M | Observability: structured `tracing` logs alongside the Maximus-format system log. Optional log-file rotation. |
| REQ-NFR-06 | M | Packaging: a Windows Service and a systemd unit, a Windows installer and Linux packages (REQ-INST-06), and release artifacts built by GitHub Actions. |
| REQ-NFR-07 | M | Tests: unit tests and golden-fixture tests for every parser and codec, scripted end-to-end session tests over Telnet and SSH, and CI on Windows and Linux. |
| REQ-NFR-08 | M | Clean room: Imperator code is MIT. It must not copy or line-by-line translate GPL-licensed Maximus source (see [AGENTS.md](../AGENTS.md)). |
| REQ-NFR-09 | S | Internationalisation follows the Maximus language-file mechanism. Imperator adds new prompts as new language-file entries, never hard-coded English. |

## 16. Product identity (PROD)

| ID | Pri | Requirement |
|---|---|---|
| REQ-PROD-01 | M | The product is named Imperator. New Imperator-only crates, Rust library identifiers, commands, package and service identifiers, install defaults, generated content, documentation, and release artifacts use Imperator or `imp` as the short form. Replace Maximus/Maximus4 when they name this project; retain Maximus only for historical references or identifiers required to interoperate with Maximus 3.02. Do not change Maximus 3.02 filenames, `.CTL` keywords or their meanings, file formats, protocol values, path-resolution behavior, or imported data. Document each retained Maximus/Max identifier with its compatibility reason, and test that rebranding leaves those interfaces unchanged. |
| REQ-PROD-02 | M | Do not use "v3" or "v4" as product names. Write "Maximus" (or "Maximus 3.02" where the release matters) instead of "v3", and "Imperator" instead of "v4", in documentation, user-facing text, help and diagnostics, comments, and new identifiers. Replace existing uses as they are found. Literal paths and existing names that contain them (`v3/`, `v4/`, `docs/v3-reference/`, `tests/fixtures/v3/`) may stay until they are renamed, and version numbers of other software or protocols are unaffected. |
