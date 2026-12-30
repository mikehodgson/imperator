# Maximus 3.02 → Imperator compatibility matrix

This is the living record of how Imperator treats every Maximus 3.02 artifact and feature. **Update it in the same PR as the code.** The final audit (M12-E03-S03) requires that no row is left as `TODO`.

The M12-E04 product rename changes v4-facing names only. The Maximus 3.02 filenames, configuration keywords and meanings, formats, protocol values, path behavior, and imported data recorded here remain compatibility contracts.

The original fresh-install screens identify the product as Imperator. Their
branding does not change the Maximus 3.02 control-file names or formats used
when operating an existing system.

The Imperator product name, `imp` Rust namespace, and `imp*` executables and
release artifacts do not change any v3.02 data, configuration, path, or
protocol contract. The [migration guide](migration-guide.md) covers the optional
upgrade, verification, and rollback of existing Maximus systems.

## Retained Maximus identifiers

These names are retained only where they identify v3.02 formats, historical
artifacts, or existing installations and commands; they are not Imperator
product branding.

| Identifier | Compatibility reason |
|---|---|
| `max.ctl`, `max.prm`, `max.mh`, and other v3 filenames and `.CTL` keywords | Existing v3 system directories must be read in place with their original filenames and syntax. |
| `MAXIMUS` in QWK packet IDs and `MAXIMUS.QWK` / `MAXIMUS.REP` | These are legacy packet identifiers and filenames consumed by QWK clients. |
| `Family::Maximus`, Maximus language IDs, and the Maximus MECCA/MEX family | These values select v3 display, language, and script behavior when interpreting existing artifacts. |
| `maxfb` and `maxtoss` utility subcommands | Legacy aliases remain available for sysop scripts and scheduled jobs; the preferred commands are `imp-tools impfb` and `imp-tools imptoss`. |
| `Maximus 3.01` / `3.02` names and `MAXIMUS.*` fixture records | They accurately identify the historical release, provenance, or synthetic v3 test data used to verify import and format compatibility. |
| `MAXIMUS` in the DOSBox v3 lab | The authentic v3 executable reads this environment variable to locate its compiled configuration; it is confined to the compatibility lab. |

The status column uses these values:

| Status | Meaning |
|---|---|
| `TODO` | Not yet implemented. |
| `PARSED` | v4 reads it live, in its v3 format (config). |
| `IMPORTED` | `imp-import` converts it to SQLite once. After import, v4 stops reading the v3 file. |
| `RENDERED` | v4 displays or executes it live, in its v3 format. |
| `REPLACED` | The feature exists, implemented differently (see the notes). |
| `IGNORED` | Accepted, with a warning; not applicable to v4. |
| `UNSUPPORTED` | Not supported, and documented as such. |

## 1. Files and artifacts

The [offline configuration editor](configuration.md#edit-configuration-offline)
edits system, path, logon, server and access-class settings in their
original CTL sources, including included files. It does not convert or modify the compiled artifacts or content those
settings reference.

| v3 artifact | Typical path | v4 treatment | Story | Status |
|---|---|---|---|---|
| `max.ctl` (+ `Include`d files) | `C:\Max\max.ctl` | [Lexer and loader](v3-reference/config-syntax.md) read blocks and follow includes; the [keyword reference](v3-reference/config-keywords.md) inventories accepted, ignored, and Imperator-specific spellings, with a test for parser-keyword coverage. | M1-E01, M1-E02-S01..S03 | PARSED |
| IP bans and connection limits (v4 only) | `Ban Rate`, `Ban RateWindow`, `Ban Attempts`, `Ban Window`, `Ban Duration`, `Ban Deny`, `Ban Allow` | `impctl config ban` edits per-IP connection limits, CIDR lists and cross-transport failed-login bans. | M12-E02-S01 | IMPLEMENTED |
| `msgarea.ctl` | `C:\Max\msgarea.ctl` | Parsed into typed message-area/division trees ([keyword and style reference](v3-reference/areas.md)); runtime use remains a later story. | M1-E03-S01 | PARSED |
| `filearea.ctl` | `C:\Max\filearea.ctl` | Parsed into typed file-area/division trees ([keyword and flag reference](v3-reference/areas.md)); runtime use remains a later story. | M1-E03-S02 | PARSED |
| `access.ctl` | `C:\Max\access.ctl` | Parsed into typed access-class records and v3-compatible access/mail flag masks ([access reference](v3-reference/access.md)); runtime use remains a later story. | M1-E04-S01 | PARSED |
| `menus.ctl` | `C:\Max\menus.ctl` | Parsed into typed menus, options, modifiers, and `MenuCommand` values ([menu command reference](v3-reference/menu-commands.md)); execution is M5. | M1-E04-S02 | PARSED |
| Fresh-install starter configuration | `max.ctl` and included control files | Original menus and RIP lobby art, Normal/Sysop classes, local `GENERAL`/`SYSOP` and `UPLOADS` areas, and a built-in protocol catalog. Starter menus only bind implemented commands, including the bundled `M\Class` script and file transfers. Final stock workflow parity is covered by the M12 audit. | M5-E03-S01, M12-E03-S03 | IMPLEMENTED |
| `language.ctl`, `*.mad` | `Lang\` | `language.ctl` is parsed into the ordered language list (first = default). `.mad` sources, including `#include`d `.lh`/`.mh` headers, are compiled into the same string numbering, heaps, and RIP alternates as v3 MAID (NT platform lines by default); see [language files](v3-reference/language-files.md). Fresh installs include an original English source preserving the v3 symbol/parameter ABI and adding v4 prompts. | M1-E04-S03, M4-E03-S01 | PARSED |
| `*.ltf` compiled language | `Lang\` | Read with bounds checks into the same string table as the `.mad` compiler; the shipped `english.ltf` matches `english.mad` exactly. Used as the fallback when no `.mad` exists ([layout](v3-reference/language-files.md#compiled-language-table-ltf)). | M1-E04-S04 | PARSED |
| `protocol.ctl` | | The file menus offer configured external and built-in protocols together. `imp-xfer` supports control files, `DSZLOG`, `Bi`, `Opus`, and `Errorlevel` without exiting the daemon. Socket drivers see a private Telnet-framed stream over all three transports; other drivers use binary stdio pipes. Only eligible files confirmed in the log are credited ([reference](v3-reference/transfer-config.md#protocolctl)). | M1-E04-S05, M10-E01-S05 | IMPLEMENTED |
| `compress.cfg` | | Parsed with v3 `DOS`/`OS2`/`NT` line prefixes (NT by default) into archivers with add/extract/view templates and signature detection. QWK downloads can use a configured `Add` command ([reference](v3-reference/transfer-config.md#compresscfg)). | M1-E04-S05, M6-E03 | IMPLEMENTED |
| `reader.ctl` | | QWK uses the configured archiver file, packet name (8 characters), work directory, phone, and max messages ([reference](v3-reference/transfer-config.md#readerctl)). | M1-E04-S05, M6-E03 | IMPLEMENTED |
| `colors.ctl` | | Parsed into PC text attributes for the 18 status, pop-up, and WFC slots, with v3 colour names, `on` backgrounds, and `blink`; obsolete v3.0 statements warn ([reference](v3-reference/events.md#colorsctl)). | M1-E04-S06 | PARSED |
| Events files (`events*.bbs`) | `events%02x.bbs` per task | Paging uses `bells` windows and `maxyell` limits, without legacy tunes. Nonzero `exit=` values map to named [scheduled actions](configuration.md#scheduled-events). Exclusive events cap calls and block admission. A SQLite claim replaces the legacy `.dat` cache. | M1-E04-S06, M8-E02-S05, M8-E03 | IMPLEMENTED |
| `*.prm` (SILT output) | | IGNORED. v4 reads the `.ctl` sources. | M1-E02-S01 | TODO |
| `*.mnu` (compiled menus) | | IGNORED; v4 reads `menus.ctl` directly. | M1-E04-S02 | IGNORED |
| `marea.dat/idx`, `farea.dat/idx` | | IGNORED; v4 reads `msgarea.ctl` and `filearea.ctl` directly. | M1-E03-S01..S02 | IGNORED |
| `ACCESS.DAT` | | IGNORED (rebuilt from `access.ctl`) | M1-E04-S01 | TODO |
| `USER.BBS` + `USER.IDX` | `File Password` | Every named record becomes a `users` row (deleted users are kept soft-deleted; a duplicate name gets the v3 record number appended and a clashing alias is dropped, both reported). The index is only checked; MD5 digests are immediately wrapped in salted Argon2id (including existing rows at database open) and upgraded to a hash of the supplied password on next login, without requiring a reset. Imported plaintext passwords become case-sensitive immediately. See the [migration guide](migration-guide.md). | M2-E02-S01, M2-E03-S02 | IMPORTED |
| `LASTREAD.BBS` / Squish `.SQL` / SDM lastread | | Mapped through each user's last-read slot into `last_read` (uids, so pointers survive renumbering). | M2-E03-S03 | IMPORTED |
| Squish bases `.SQD/.SQI/.SQL` | area paths | Messages keep their UMSGIDs as uids, with reply links, the high-water mark, and kludges/SEEN-BY/PATH; out-of-order ids are renumbered and reported. | M2-E02-S02, M2-E03-S03 | IMPORTED |
| `*.MSG` (SDM) areas | area paths | The file number becomes the uid; reply links, the `1.MSG` high-water marker, and INTL/FMPT/TOPT addressing are kept. | M2-E02-S03, M2-E03-S03 | IMPORTED |
| Legacy local file-attach index and archives | `Attach Base`, `AttachPath` / `Attach Path` | Not imported yet. The upgrade leaves the legacy files in place; v4 stores new local attachments in SQLite. | [#241](https://github.com/mikehodgson/imperator/issues/241) | TODO |
| `FILES.BBS` | area paths | Imported in listing order, comments included. `imp-tools maxfb` reconciles disk files with the authoritative SQLite catalogue, with optional legacy import/export. See [ADR-0013](decisions/0013-file-catalog-authority.md). | M2-E02-S04, M2-E03-S04, M7-E01-S04 | IMPORTED |
| `FILES.DAT/IDX/DMP` (FB index) | | Merged with `FILES.BBS`: download counters, uploader, dates, explicit paths, and access strings. A stale index is matched by name and reported. | M2-E02-S04, M2-E03-S04 | IMPORTED |
| `CALLERS.BBS` | `File Callers` | One `callers` row per call, linked to the user by name or alias. | M2-E02-S05, M2-E03-S05 | IMPORTED |
| `BBSTAT??.BBS`, `LASTUS??.BBS` | | Each node's statistics become a `node_stats` row; `LASTUS??.BBS` (or `LASTUSER.BBS`) is only cross-checked, because the newest call is the last caller. | M2-E02-S05, M2-E03-S05 | IMPORTED |
| DOS `stamp_combo` and FTS-0001 dates | USER.BBS, messages, file records | Decoded as local civil time; v4 uses jiff for civil/zoned conversions. Invalid stamps import as unknown. | M0-E03-S01, M2-E03 | IMPORTED |
| CP437 text and FTN `CHRS` charset | users, messages, file descriptions | Decoded to UTF-8 on import (a message's `CHRS` kludge selects CP437/CP850/Latin-1/UTF-8; unknown charsets fall back to CP437 with a warning). Session output is converted back to CP437 (or sent as UTF-8) per caller by `imp-term`. | M0-E03-S02, M2-E03, M3-E01-S02 | IMPORTED |
| DOS-style paths and drive remaps | `.CTL` and `.CFG` paths | Resolved through confined, case-insensitive `SysPath` | M0-E03-S03, M1-E02 | TODO (resolver exists; config integration pending) |
| `access.ctl` classes and ACS | `access.ctl`, `menus.ctl`, area files | Core evaluator handles privilege, class, key, and name/alias terms | M0-E03-S04, M1-E04 | TODO (evaluator exists; config/session integration pending) |
| FTN address text | `Address` lines, message kludges, `squish.cfg` | Core type parses 2D–5D, partial forms, and v3 `-1`/`All`/`World` wildcards | M0-E03-S05, M11-E01 | Core type and packet integration verified |
| FTN packets (`.PKT`) | | [Type-2, Type-2+, and Type-2.2 codec](v3-reference/ftn-packets.md), including routing metadata | M11-E01-S01 | Codec verified; tossing separate |
| ARCmail bundles (`*.MO?`–`*.SU?`) | Inbound/spool | [Built-in ZIP and `compress.cfg` archivers](v3-reference/ftn-bundles.md) | M11-E01-S02 | Pack/unpack verified |
| BSO (`*.?UT`, `*.?LO`, `*.BSY`) | Outbound/spool | [Zone and point paths, flows, busy flags](v3-reference/bso.md) | M11-E01-S03 | Paths and locking verified |
| `MAX.LOG` system log | `Log File` | REPLACED. v4 writes the same line format (UTF-8), plus tracing logs. Writer and format: [logging.md](v3-reference/logging.md) (M0-E01-S03). `MaxCtlSettings` now exposes `Log File`/`Log Mode`; runtime sink wiring remains pending. | M0-E01-S03, M1-E02 | TODO |
| Display files `*.bbs` (compiled MECCA) | `Misc\`, `Hlp\` | RENDERED. Fresh installs ship original TTY/ANSI screens plus RIP variants for login, signup, help, and session notices. | M4-E01-S01..S03, M4-E03-S02 | Decoder, interpreter, and confined mode/language lookup |
| MECCA sources `*.mec`, `*.mer` | `Hlp\`, `Misc\`, `Rip\` | RENDERED after compilation. Setup installs and compiles original counterparts at most [stock display paths](v3-reference/install-layout.md#stock-menu-and-display-entry-points). | M4-E01-S04 | Reference byte parity for all 84 fixture sources |
| Language strings | `Lang\` | RENDERED | M4-E01-S05 | Checked IDs, default fallback, RIP variants and formatted AVATAR text |
| `*.ans`, `*.avt`, `*.rip`, plain text | | RENDERED. ANSI files may also use v4 256-colour and 24-bit SGR, downsampled per session; SAUCE records are honoured and never shown ([ADR-0011](decisions/0011-extended-colour-and-rip.md)). | M4-E01-S03, M4-E01-S06 | RENDERED |
| RIPscrip (`Check RIP`, `.rbs`, RIP language alternates, `RIP`/`NoRIP` menu modifiers) | | Login detection and opt-in, `.rbs`/`.rip`, language alternates, ordinary button input, and reset at logoff ([rip.md](v3-reference/rip.md)). Menu dispatch and remote icon transfers are separate from login. | M3-E01-S08, M4-E01-S07 | RENDERED at login |
| RIP icons and scenes | `RIP Path` | RENDERED: [cache-aware Zmodem delivery](v3-reference/rip.md#icon-and-scene-delivery) before the artwork displays | M7-E03-S04 | IMPLEMENTED |
| MEX `*.vm` | `M\` | [Packed v3 images](v3-reference/mex-vm.md) execute through [menu, display and login hooks](v3-reference/mex-runtime.md), with credential-safe globals, authorized services and confined I/O. The optional [local corpus](v3-reference/mex-corpus.md) checks all 25 shipped scripts without redistributing legacy code or text. Disassembly remains available through `imp-tools mex --disasm`. | M9-E01..E02 | IMPLEMENTED |
| MEX `*.mex`, `max.mh` | `M\` | [`imp-tools mex`](v3-reference/mex-codegen.md) compiles v3 source and headers into the packed `.VM` format; existing compiled scripts still run unchanged. Setup compiles the [original starter scripts](v3-reference/install-layout.md#stock-menu-and-display-entry-points). | M9-E03 | IMPLEMENTED |
| `ACTIVE??.BBS`, `IPC??.BBS` (multinode IPC) | `Path IPC` | Replaced by the in-process [ChatHub](v3-reference/multinode.md); legacy IPC files are not read or written. | M8-E01-S01 | REPLACED |
| `echotoss.log` | | REPLACED (DB export queue; the file is also written if configured) | M11-E02-S03 | TODO |
| `squish.cfg`, `AREAS.BBS`, `ROUTE.CFG` | System root | [Squish settings, route and area parsing, BBS tag linkage](v3-reference/squish-config.md) | M11-E01-S04 | Core settings parsed; unsupported directives warn |
| Inbound echomail | Configured `NetFile` directories | [Authenticated packet transactions, bad mail and dupes](v3-reference/ftn-toss.md) | M11-E02-S01 | SQLite toss; legacy dupe files are not reused |
| Inbound netmail | Configured `NetFile` directories | [AKA delivery and durable transit queue](v3-reference/ftn-toss.md) | M11-E02-S02 | Queues transit mail; routing is separate |
| `echotoss.log` | `Matrix` / `Log EchoMail` | [Local SQLite export queue and optional legacy area-tag notifications](v3-reference/echotoss.md) | M11-E02-S03 | New local network posts tracked |
| Echomail scan and forwarding | `squish.cfg`, outbound BSO | [Per-link bundles, routing metadata, and retryable export](v3-reference/ftn-scan.md) | M11-E03-S01 | Verified with local and forwarded messages |
| Netmail route and pack | `ROUTE.CFG`, outbound BSO | [Direct, hub, host and zone-gate routing with BSO flavours](v3-reference/ftn-routing.md) | M11-E03-S02 | Verified with local and transit messages |
| Squish mail jobs | `IN`, `OUT`, `SQUASH`, `LINK` | [`imp-tools maxtoss` verbs](v3-reference/maxtoss.md), scheduled `in`/`out` | M11-E03-S03 | CLI and scheduler verified |
| External BSO mail exchange | binkp/1.1 | [Optional CRAM-MD5 listener and CLI poll](v3-reference/binkp.md), with automatic or scheduled mail processing | M11-E04-S01 | Transport verified against Linux binkd; both processing modes covered by loopback tests |
| Fresh installation (new in v4; v3 had its own installer) | `impctl init` | Creates a runnable server skeleton, default caller class, sysop account, original control files, English language, and original TTY/ANSI/RIP display content in the v3 layout. Detects existing systems and offers an explicit [guided upgrade](migration-guide.md#guided-upgrade-with-impctl-init). Menus and areas follow in M5-E03. | M3-E04, M4-E03, M5-E03 | TODO (skeleton, upgrade, language, and screens done) |
| AreaFix (new in v4; v3 relied on external tools) | netmail to `AreaFix` | [Link, subscription and robot protocol](v3-reference/areafix.md) | M11-E05 | Implemented; optional upstream unlink not implemented |
| `DOOR.SYS`, `DORINFOx.DEF`, `CHAIN.TXT` | Per-node temporary directory; `D:` in DOSBox | [Legacy writers](v3-reference/door-files.md); DOSBox profiles advertise an emulated COM port. | M10-E01-S01, M10-E02-S02 | Writer and DOSBox launch verified |
| `DOOR32.SYS` | `door32.sys` on case-sensitive systems | Revision 1 writer; type 2 receives a Telnet-framed socket even for a non-Telnet caller. | M10-E01-S01, M10-E01-S03 | Writer and handoff verified |
| 16-bit DOS serial and FOSSIL doors | `Xtern_*` menu entry with [DOSBox door configuration](dosbox-doors.md) | External DOSBox-X on Windows and Linux; guest `C:` persists, `D:` holds a private legacy drop file, and UART or `INT 14h` uses per-invocation loopback TCP. | M10-E02 | Verified over Telnet, RLogin, and SSH |
| `BBSDEV.DRP` (new in v4) | `BBSDEV_DRP` environment variable | Version 1.0 writer; socket mode carries decoded terminal bytes. | M10-E01-S01, M10-E01-S03 | Writer and handoff verified |
| `DOORDROP.INI` (new in v4) | `DOORDROP_INI` environment variable or command-line path | Version 1.0 writer; distinguishes decoded `socket` and Telnet-framed `telnet` mode. | M10-E01-S01, M10-E01-S03 | Writer and handoff verified |
| QWK `.QWK` / `.REP` | | RENDERED | M6-E03 | IMPLEMENTED: [QWK downloads and ZIP REP uploads](v3-reference/qwk.md) over Zmodem and authenticated SFTP |
| Built-in transfer protocols | byte stream | [Xmodem and Ymodem](v3-reference/block-modems.md), and [Zmodem with resume](v3-reference/zmodem.md). File-desk commands and accounting remain in M7-E03. | M7-E02 | IMPLEMENTED |
| Modem/FOSSIL settings, `Answer`, `Baud`, `Busy`, … | `max.ctl` | IGNORED with an informational diagnostic | M1-E02-S02 | IGNORED |
| Errorlevel exits | events and menus | REPLACED by named actions (ADR) | M8-E03-S01, M10-E01-S04 | TODO |
| OS/2 and DOS-only features (swap, DLL) | | UNSUPPORTED | — | TODO |

## 2. Menu commands (`menus.ctl`)

Source: the `option` enum and keyword table in v3 `max/option.h`. Aliases are noted in the keyword column.
`IMPLEMENTED` commands have a runtime handler; `TODO` and `UNSUPPORTED` commands
use a localized unavailable handler if selected. A test checks every keyword and alias against this table.

### Misc block

| Keyword | Story | Status | Notes |
|---|---|---|---|
| `display_menu` | M5-E01-S02 | IMPLEMENTED | |
| `display_file` | M5-E01-S02 | IMPLEMENTED | |
| `message` | M5-E01-S02 | IMPLEMENTED | Go to the message menu |
| `file` | M5-E01-S02 | IMPLEMENTED | Go to the file menu |
| `other` | M5-E01-S02 | IMPLEMENTED | Return to the configured initial menu |
| `press_enter` | M5-E01-S02 | IMPLEMENTED | |
| `key_poke` | M5-E01-S02 | IMPLEMENTED | |
| `clear_stacked` | M5-E01-S02 | IMPLEMENTED | |
| `if` | M5-E01-S02 | IMPLEMENTED | ACS condition for `Then` and `Else` options |
| `menupath` | M5-E01-S02 | IMPLEMENTED | Alternate `menus.ctl`; does not load compiled `.mnu` |
| `cls` | M5-E01-S02 | IMPLEMENTED | |
| `mex` | M9-E02-S06 | IMPLEMENTED | Confined VM worker with deadline-bound live terminal/services bridge; see [runtime](v3-reference/mex-runtime.md). |
| `link_menu` | M5-E01-S02 | IMPLEMENTED | Seven nested links |
| `return` | M5-E01-S02 | IMPLEMENTED | |

### Xtern block

| Keyword | Story | Status | Notes |
|---|---|---|---|
| `xtern_erlvl` | M10-E01-S04 | IMPLEMENTED | Runs a shared `Event Action` command by name or number without exiting the daemon. |
| `xtern_dos` (aliases `xtern_os2`, `xtern_shell`) | M10-E01-S04 | IMPLEMENTED | Runs an explicit executable, with no implicit DOS or host shell. |
| `xtern_run` | M10-E01-S04 | IMPLEMENTED | Runs a profile or supervised inline executable and returns to the menu. |
| `xtern_chain` | M10-E01-S04 | IMPLEMENTED | Ends the current call on successful exit; does not replace the daemon. |
| `xtern_concur` | M10-E01-S04 | TODO | Not in the keyword table; the enum value exists only |

### Main block

| Keyword | Story | Status | Notes |
|---|---|---|---|
| `goodbye` | M5-E02-S02 | IMPLEMENTED | Confirms logoff |
| `statistics` | M5-E02-S02 | IMPLEMENTED | Accepted in v4; commented out of the v3 keyword table |
| `yell` | M8-E02-S05 | IMPLEMENTED | Pages the sysop in configured hours, records attempts and after-hours flags, and lets `impcon` answer in audited chat. |
| `userlist` | M5-E02-S02 | IMPLEMENTED | Excludes hidden and deleted callers |
| `version` | M5-E02-S02 | IMPLEMENTED | |
| `user_editor` | M5-E02-S03 | IMPLEMENTED | Sysop-class account edits are audited |
| `leave_comment` | M5-E02-S02 | IMPLEMENTED | Private message to the configured local comment area |
| `climax` | M5-E01-S03 | UNSUPPORTED | Legacy command has no v3 behaviour |

### Message block

| Keyword | Story | Status |
|---|---|---|
| `msg_area` | M6-E01-S01 | IMPLEMENTED | Division navigation, direct names, next/previous, and barricades |
| `same_direction`, `read_next`, `read_previous`, `read_nonstop`, `read_original`, `read_reply`, `read_individual`, `msg_current` | M6-E01-S02 | IMPLEMENTED |
| `msg_list`, `msg_scan`, `msg_inquire`, `msg_checkmail`, `msg_tag`, `msg_browse` | M6-E01-S03, M6-E03-S03 | IMPLEMENTED | Browse pack mode generates and sends QWK packets |
| `msg_upload_qwk` | M6-E03-S02, M6-E03-S03 | IMPLEMENTED | Upload a ZIP REP over Zmodem; invalid replies are reported and not posted |
| `msg_restrict` | M6-E01-S05 | IMPLEMENTED | Session-wide inclusive browse date filter |
| `msg_track` | M6-E01-S05 | UNSUPPORTED | Recognized in menus; no tracker database or owner/status workflow |
| `msg_enter` | M6-E02-S01 | IMPLEMENTED | Local, echomail, and netmail drafts |
| BORED line editor | M6-E02-S02 | IMPLEMENTED | Numbered input, wrapping, `EDIT` commands, and `Uses BoredHelp` |
| MaxEd full-screen editor | M6-E02-S03 | IMPLEMENTED | ANSI and AVATAR, quote pane, control keys, and `Uses MaxedHelp` |
| `msg_reply`, `msg_kill`, `msg_hurl`, `msg_forward`, `msg_change`, `msg_unreceive`, `msg_reply_area` | M6-E02-S04 | IMPLEMENTED | Reply chains, authenticated ownership, and same-mail-type moves |
| `msg_upload`, `msg_xport`, `msg_download_attach` | M6-E02-S05 | IMPLEMENTED | Native Zmodem message text and local attachments; sysop-only append export to `MsgText` |
| `msg_edit_user` | M5-E02-S03 | IMPLEMENTED | Targets the selected message's author or asks for a number when no message is selected |
| `msg_kludges` | M6-E01-S02 | IMPLEMENTED | Sysop only |

### File block

| Keyword | Story | Status |
|---|---|---|
| `file_area`, `file_titles`, `file_raw`, `file_newfiles`, `file_contents` | M7-E01-S01 | IMPLEMENTED | Division and ACS navigation, paged catalogue and directory listings, new-file scan, and ZIP contents |
| `file_locate`, `file_view`, `file_type` | M7-E01-S02 | IMPLEMENTED | ACS-scoped search and paged text or archive inspection |
| `file_tag` | M7-E01-S03 | IMPLEMENTED | Session queue across areas, with add, list, remove/clear, and size and time estimates |
| `file_download` | M7-E03-S01 | IMPLEMENTED | Prompts for files or downloads the session queue; honours the caller's protocol, daily KB and optional file-count limits, ratios, and free-byte flags. Zmodem files skipped by the client are not charged. |
| `file_upload` | M7-E03-S02 | IMPLEMENTED | Receives built-in Xmodem, Ymodem, or Zmodem uploads into the active area's staging directory. [SFTP uploads](network.md#ssh) share the same duplicate checks, `FILE_ID.DIZ` extraction, scan and quarantine, and upload/reward accounting. |
| `file_kill`, `file_hurl`, `file_override` | M7-E03-S03 | IMPLEMENTED | Sysop-only catalogue and filesystem operations; paths are confined through `SysPath` and each successful change is audited. |

### Change block

| Keyword | Story | Status | Notes |
|---|---|---|---|
| `chg_city`, `chg_password`, `chg_help`, `chg_nulls`, `chg_width`, `chg_length`, `chg_tabs`, `chg_more`, `chg_video`, `chg_editor`, `chg_clear`, `chg_ibm`, `chg_phone`, `chg_realname` (alias `chg_alias`), `chg_hotkeys`, `chg_language`, `chg_userlist`, `chg_protocol`, `chg_fsr`, `chg_archiver`, `chg_rip` | M5-E02-S01 | IMPLEMENTED | `chg_nulls` stores the preference without transmitting NUL padding; `chg_ibm` controls CP437 vs. UTF-8 output; the starter account menu exposes `chg_hotkeys` and `chg_editor`, which confirm the selected setting and explain the editor's TTY fallback |
| `chg_charset`, `chg_colour`, `chg_ssh_keys` | M5-E02-S01 | IMPLEMENTED | v4 extensions for charset, ANSI depth, and SSH public keys |

### Edit block

| Keyword | Story | Status |
|---|---|---|
| `edit_save`, `edit_abort`, `edit_list`, `edit_edit`, `edit_insert`, `edit_delete`, `edit_continue`, `edit_to`, `edit_from`, `edit_subj`, `edit_handling`, `read_diskfile`, `edit_quote` | M6-E02-S01 | IMPLEMENTED | In the draft editor; disk import is sysop-only |

### Chat block

| Keyword | Story | Status |
|---|---|---|
| `who_is_on` | M8-E01-S01 | IMPLEMENTED | Lists visible online nodes with activity and chat availability. |
| `chat_page`, `chat_pvt`, `chat_toggle` | M8-E01-S02 | IMPLEMENTED | Pages a visible available node, answers pending pages in line-mode chat, and saves availability. |
| `chat_cb` | M8-E01-S03 | IMPLEMENTED | Line-mode chat in channels 1–255; current channel roster and isolated delivery. |

## 3. MEX intrinsics

All **135 v3 import names** have an explicit binding in the
[`imp-session` registry](../crates/imp-session/src/mex/registry.rs). The
VM-level registry test invokes every entry and rejects unhandled imports.
Implementations use checked references and per-invocation resources; the
session adapter remains responsible for authorization and cooperative deadlines.

| Imports | Treatment | Reference |
|---|---|---|
| `__printCHAR`, `__printINT`, `__printLONG`, `__printSTRING`, `__printUNSIGNED_CHAR`, `__printUNSIGNED_INT`, `__printUNSIGNED_LONG`, `display_file`, `do_more`, `getch`, `input_ch`, `input_list`, `input_str`, `iskeyboard`, `issnoop`, `kbhit`, `keyboard`, `localkey`, `menu_cmd`, `reset_more`, `set_output`, `snoop`, `vidsync` | Implemented terminal bindings | [Terminal ABI](v3-reference/mex-terminal.md) |
| `itostr`, `long_to_stamp`, `ltostr`, `stamp_string`, `stamp_to_long`, `strfind`, `stridx`, `strlen`, `strlower`, `strpad`, `strpadleft`, `strridx`, `strtoi`, `strtok`, `strtol`, `strupper`, `substr`, `time`, `timestamp`, `strtrim`, `uitostr`, `ultostr` | Implemented; byte strings and validated local timestamps. Custom board timestamp formats are not applied by the standalone adapter. | [String/clock ABI](v3-reference/mex-scalars.md) |
| `close`, `filecopy`, `filedate`, `fileexists`, `filefindclose`, `filefindfirst`, `filefindnext`, `filesize`, `open`, `read`, `readln`, `remove`, `rename`, `seek`, `tell`, `write`, `writeln` | Implemented, strictly confined to the actual system tree; no native handles | [File ABI and limitations](v3-reference/mex-files.md) |
| `class_abbrev`, `class_info`, `class_loginfile`, `class_name`, `class_to_priv`, `file_area`, `fileareafindclose`, `fileareafindfirst`, `fileareafindnext`, `fileareafindprev`, `fileareaselect`, `hstr`, `language_num_to_name`, `lstr`, `msg_area`, `msgareafindclose`, `msgareafindfirst`, `msgareafindnext`, `msgareafindprev`, `msgareaselect`, `privok`, `prm_string`, `tag_dequeue_file`, `tag_get_name`, `tag_queue_file`, `tag_queue_size`, `usercreate`, `userfilesize`, `userfindclose`, `userfindnext`, `userfindopen`, `userfindprev`, `userfindseek`, `userremove`, `userupdate` | Implemented over authorized service context and SQLite; credentials remain inaccessible | [Service ABI](v3-reference/mex-services.md) |
| `ansi_detect`, `call_close`, `call_numrecs`, `call_open`, `call_read`, `carrier`, `chat_querystatus`, `chatstart`, `compressor_num_to_name`, `create_static_data`, `create_static_string`, `destroy_static_data`, `destroy_static_string`, `get_static_data`, `get_static_string`, `log`, `protocol_num_to_name`, `rip_detect`, `rip_hasfile`, `rip_send`, `screen_length`, `screen_width`, `set_static_data`, `set_static_string`, `set_textsize`, `sleep`, `term_length`, `term_width`, `timeadjust`, `timeadjustsoft`, `timeleft`, `timeon`, `xfertime` | Implemented session-service bindings and bounded explicitly shared objects | [Miscellaneous ABI](v3-reference/mex-misc.md) |
| `mdm_command` | UNSUPPORTED: consumes command, warns and returns -1; no physical modem | [Miscellaneous ABI](v3-reference/mex-misc.md) |
| `mdm_flow` | IGNORED with warning: network transports manage flow control | [Miscellaneous ABI](v3-reference/mex-misc.md) |
| `dcd_check`, `time_check` | Compatibility toggles return previous state; warn that disconnect detection, call limits and VM budgets cannot be disabled | [Miscellaneous ABI](v3-reference/mex-misc.md) |
| `shell` | UNSUPPORTED until M10's allowlisted door runner: consumes arguments, warns and returns -1, never launches arbitrary commands | M10-E01 |

The v4-only colour and capability imports are described separately in
[MEX extensions](mex-extensions.md); they do not alter any v3 signature.
Live time adjustments retain access/event/subscription caps; transfer estimates
use v3's deterministic 38,400-baud fallback, not measured network speed.
