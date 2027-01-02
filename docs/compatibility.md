# Maximus 3.02 → Imperator compatibility matrix

This is the living record of how Imperator treats every Maximus 3.02 artifact and feature. **Update it in the same PR as the code.** The final audit (M12-E03-S03) requires that no row is left as `TODO`.

The M12-E04 product rename changes Imperator-facing names only. The Maximus 3.02 filenames, configuration keywords and meanings, formats, protocol values, path behavior, and imported data recorded here remain compatibility contracts.

The original fresh-install screens identify the product as Imperator. Their
branding does not change the Maximus 3.02 control-file names or formats used
when operating an existing system. Caller-facing editor status and help use
**ImpEd**. Fresh installations explicitly set `Reader` → `Packet Name IMPERATR`
(eight characters), producing `IMPERATR.QWK` and `IMPERATR.REP`. Upgrades preserve
configured packet names and the historical `MAXIMUS` fallback when none is set.
Product references say **Maximus** and **Imperator**, not version shorthand
(REQ-PROD-02); literal paths and existing compatibility identifiers stay intact.

The Imperator product name, `imp` Rust namespace, and `imp*` executables and
release artifacts do not change any Maximus 3.02 data, configuration, path, or
protocol contract. The [migration guide](migration-guide.md) covers the optional
upgrade, verification, and rollback of existing Maximus systems.
The branding and tool names change, not the existing Maximus system's filenames
or data formats; the guide explains which data is imported and how to roll back.

## Retained Maximus identifiers

These names are retained only where they identify Maximus 3.02 formats, historical
artifacts, or existing installations and commands; they are not Imperator
product branding.

| Identifier | Compatibility reason |
|---|---|
| `max.ctl`, `max.prm`, `max.mh`, and other Maximus filenames and `.CTL` keywords | Existing Maximus system directories must be read in place with their original filenames and syntax. |
| [`max.ctl` parser test target](../crates/imp-config/tests/maxctl.rs) | Named after the Maximus `max.ctl` format under test, not an Imperator crate or executable; see [configuration syntax](v3-reference/config-syntax.md). |
| `MAXIMUS` in QWK packet IDs and `MAXIMUS.QWK` / `MAXIMUS.REP` | Existing boards without `Packet Name` retain this fallback for their QWK clients. Fresh installs explicitly use `IMPERATR`. |
| `MaxEd`, `MaxedHelp`, `v4_*` language symbols, `impv4.mh`, `v4_colour_*` MEX intrinsics, `v4color`, and stock `Max_*` help/display filenames | Existing language, MEX, and MECCA sources use these symbols, intrinsics, headers, tokens, and paths. The editor's displayed name is ImpEd; only the text changes. |
| `Maximus v3` import provenance, ` (v3 #N)` imported-name collision suffix, and `max.ctl.v3.bak` | Persisted import metadata and collision handling, and upgrade rollback filenames, remain unchanged to preserve imported data and existing workflows. |
| `Family::Maximus`, Maximus language IDs, and the Maximus MECCA/MEX family | These values select Maximus display, language, and script behavior when interpreting existing artifacts. |
| `max_hash` and `max_hash_str` | Maximus-compatible user and recipient hashes must continue to match the hashes stored in `USER.IDX` and Squish message data. |
| `imp-v3-lab` | The development-only tool reads Maximus compatibility fixtures; it is not an Imperator product version or a shipped executable. |
| `v3_control`, `V4Settings`, `settings.v4`, `--v3`, and `IMP_V3_MEX_SOURCE` | Existing source and fixture-tool interfaces retain their names; they do not change Maximus data or Imperator branding. |
| `maxtoss` event action in `max.ctl` | The Maximus keyword and its arguments remain unchanged; the scheduler runs `imp-tools imptoss`. |
| `Maximus 3.01` / `3.02` names and `MAXIMUS.*` fixture records | They accurately identify the historical release, provenance, or synthetic Maximus test data used to verify import and format compatibility. |
| `MAXIMUS` in the DOSBox Maximus lab | The authentic Maximus executable reads this environment variable to locate its compiled configuration; it is confined to the compatibility lab. |

The rename regression set pins the compatibility boundary directly:

| Contract | Regression checks |
|---|---|
| The original `.CTL` filenames and their keyword meanings | [`fixture_tree.rs`](../crates/imp-config/tests/fixture_tree.rs) locks the shipped control-file names; [parser tests](../crates/imp-config/tests/maxctl.rs) check Maximus settings; [`transfer.rs`](../crates/imp-config/tests/transfer.rs) checks `protocol.ctl` and related configuration values. |
| Representative legacy data and import behavior | [`users.rs`](../crates/imp-legacy/tests/users.rs) decodes authentic and synthetic Maximus user records; [`e2e.rs`](../crates/imp-import/tests/e2e.rs) imports fixture data and verifies that source files remain unchanged. |
| DOS path remapping, case-insensitive lookup, and confinement | [`imp-paths`](../crates/imp-paths/src/lib.rs) tests `SysPath` resolution and rejects traversal or escapes. |
| Retained identifiers and obsolete product branding | [`test_product_identity.py`](../scripts/test_product_identity.py) exercises allowed compatibility references and rejected product names; [`check_product_identity.py`](../scripts/check_product_identity.py) enforces the documented inventory and regression links across tracked files. |

The status column uses these values:

| Status | Meaning |
|---|---|
| `TODO` | Not yet implemented. |
| `PARSED` | Imperator reads it live, in its Maximus format (config). |
| `IMPORTED` | `imp-import` converts it to SQLite once. After import, Imperator stops reading the Maximus file. |
| `RENDERED` | Imperator displays or executes it live, in its Maximus format. |
| `IMPLEMENTED` | The behaviour, command or protocol is supported. |
| `REPLACED` | The feature exists, implemented differently (see the notes). |
| `IGNORED` | Not read by Imperator; not applicable, and leaving it in place is harmless. |
| `UNSUPPORTED` | Not supported, and documented as such. |

Every `PARSED`, `IMPORTED`, `RENDERED`, `IMPLEMENTED` and `REPLACED` entry
links to the tests that exercise it. A test checks this and rejects `TODO`.

## 1. Files and artifacts

The [offline configuration editor](configuration.md#edit-configuration-offline)
edits system, server, access, message and file area, transfer, door, event,
display, menu and mail-network settings in their original sources, including
included CTL files. It does not convert or modify the compiled artifacts or
content those settings reference.

| Maximus artifact | Typical path | Imperator treatment | Story | Status | Tests |
|---|---|---|---|---|---|
| `max.ctl` (+ `Include`d files) | `C:\Max\max.ctl` | [Lexer and loader](v3-reference/config-syntax.md) read blocks and follow includes; the [keyword reference](v3-reference/config-keywords.md) inventories accepted, ignored, and Imperator-specific spellings, with a test for parser-keyword coverage. | M1-E01, M1-E02-S01..S03 | PARSED | [parser](../crates/imp-config/tests/maxctl.rs), [control files](../crates/imp-config/tests/control_files.rs) |
| IP bans and connection limits (Imperator only) | `Ban Rate`, `Ban RateWindow`, `Ban Attempts`, `Ban Window`, `Ban Duration`, `Ban Deny`, `Ban Allow` | `impctl config ban` edits per-IP connection limits, CIDR lists and cross-transport failed-login bans. | M12-E02-S01 | IMPLEMENTED | [config ban](../crates/impctl/tests/config_ban.rs), [server](../crates/imp-net/tests/server.rs) |
| `msgarea.ctl` | `C:\Max\msgarea.ctl` | Parsed into typed message-area/division trees ([keyword and style reference](v3-reference/areas.md)) that drive the message menus, mail tools and MEX. | M1-E03-S01, M6-E01 | PARSED | [areas](../crates/imp-config/tests/areas.rs), [e2e](../crates/impd/tests/e2e.rs) |
| `filearea.ctl` | `C:\Max\filearea.ctl` | Parsed into typed file-area/division trees ([keyword and flag reference](v3-reference/areas.md)) that drive the file menus, SFTP and MEX. | M1-E03-S02, M7-E01 | PARSED | [areas](../crates/imp-config/tests/areas.rs), [e2e](../crates/impd/tests/e2e.rs) |
| `access.ctl` | `C:\Max\access.ctl` | Parsed into typed access-class records and Maximus-compatible access/mail flag masks ([access reference](v3-reference/access.md)), applied to logon limits and every ACS check. | M1-E04-S01 | PARSED | [access](../crates/imp-config/tests/access.rs), [e2e](../crates/impd/tests/e2e.rs) |
| `access.ctl` classes and ACS | `access.ctl`, `menus.ctl`, area files | The evaluator handles privilege, class, key, and name/alias terms in menus, areas and catalogued files. | M0-E03-S04, M1-E04 | PARSED | [evaluator](../crates/imp-core/src/access.rs), [access](../crates/imp-config/tests/access.rs), [e2e](../crates/impd/tests/e2e.rs) |
| `menus.ctl` | `C:\Max\menus.ctl` | Parsed into typed menus, options, modifiers, and `MenuCommand` values ([menu command reference](v3-reference/menu-commands.md)) and run by the menu engine (section 2). | M1-E04-S02, M5-E01 | PARSED | [menus](../crates/imp-config/tests/menus.rs), [menu engine](../crates/impd/src/menu/tests.rs), [e2e](../crates/impd/tests/e2e.rs) |
| Fresh-install starter configuration | `max.ctl` and included control files | Original menus and RIP lobby art, Normal/Sysop classes, local `GENERAL`/`SYSOP` and `UPLOADS` areas, and a built-in protocol catalog. Starter menus only bind implemented commands, including the bundled `M\Class` script and file transfers. See the [stock content audit](v3-reference/install-layout.md). | M5-E03-S01, M12-E03-S03 | IMPLEMENTED | [install](../crates/impctl/tests/install.rs) |
| `language.ctl`, `*.mad` | `Lang\` | `language.ctl` is parsed into the ordered language list (first = default). `.mad` sources, including `#include`d `.lh`/`.mh` headers, are compiled into the same string numbering, heaps, and RIP alternates as Maximus MAID (NT platform lines by default); see [language files](v3-reference/language-files.md). Fresh installs include an original English source preserving the Maximus symbol/parameter ABI and adding Imperator prompts. | M1-E04-S03, M4-E03-S01 | PARSED | [language](../crates/imp-config/tests/language.rs) |
| `*.ltf` compiled language | `Lang\` | Read with bounds checks into the same string table as the `.mad` compiler; the shipped `english.ltf` matches `english.mad` exactly. Used as the fallback when no `.mad` exists ([layout](v3-reference/language-files.md#compiled-language-table-ltf)). | M1-E04-S04 | PARSED | [language](../crates/imp-config/tests/language.rs) |
| `protocol.ctl` | | The file menus offer configured external and built-in protocols together. `imp-xfer` supports control files, `DSZLOG`, `Bi`, `Opus`, and `Errorlevel` without exiting the daemon. Socket drivers see a private Telnet-framed stream over all three transports; other drivers use binary stdio pipes. Only eligible files confirmed in the log are credited ([reference](v3-reference/transfer-config.md#protocolctl)). | M1-E04-S05, M10-E01-S05 | IMPLEMENTED | [config](../crates/imp-config/tests/transfer.rs), [external](../crates/imp-xfer/tests/external.rs), [daemon](../crates/impd/tests/fixtures/external_transfers.rs) |
| `compress.cfg` | | Parsed with Maximus `DOS`/`OS2`/`NT` line prefixes (NT by default) into archivers with add/extract/view templates and signature detection. QWK downloads can use a configured `Add` command ([reference](v3-reference/transfer-config.md#compresscfg)). | M1-E04-S05, M6-E03 | IMPLEMENTED | [config](../crates/imp-config/tests/transfer.rs), [e2e](../crates/impd/tests/e2e.rs) |
| `reader.ctl` | | QWK uses the configured archiver file, packet name (8 characters), work directory, phone, and max messages ([reference](v3-reference/transfer-config.md#readerctl)). | M1-E04-S05, M6-E03 | IMPLEMENTED | [config](../crates/imp-config/tests/transfer.rs), [QWK](../crates/imp-session/tests/qwk.rs) |
| `colors.ctl` | | Parsed into PC text attributes for the 18 status, pop-up, and WFC slots, with Maximus colour names, `on` backgrounds, and `blink`; obsolete Maximus 3.0 statements warn ([reference](v3-reference/events.md#colorsctl)). | M1-E04-S06 | PARSED | [schedule](../crates/imp-config/tests/schedule.rs) |
| `colours.dat` (compiled colours) | | IGNORED; Imperator reads `colors.ctl`. | M1-E04-S06 | IGNORED | — |
| Events files (`events*.bbs`) | `events%02x.bbs` per task | Paging uses `bells` windows and `maxyell` limits, without legacy tunes. Nonzero `exit=` values map to named [scheduled actions](configuration.md#scheduled-events). Exclusive events cap calls and block admission. A SQLite claim replaces the legacy `.dat` cache. | M1-E04-S06, M8-E02-S05, M8-E03 | IMPLEMENTED | [schedule](../crates/imp-config/tests/schedule.rs), [e2e](../crates/impd/tests/e2e.rs) |
| `tunes.bbs` | `MCP`/paging tunes | UNSUPPORTED: there is no local PC speaker; `impcon` shows pages. | M8-E02-S05 | UNSUPPORTED | — |
| `*.prm` (SILT output) | | IGNORED; Imperator reads the `.ctl` sources. | M1-E02-S01 | IGNORED | — |
| `*.mnu` (compiled menus) | | IGNORED; Imperator reads `menus.ctl` directly. | M1-E04-S02 | IGNORED | — |
| `marea.dat/idx`, `farea.dat/idx` | | IGNORED; Imperator reads `msgarea.ctl` and `filearea.ctl` directly. | M1-E03-S01..S02 | IGNORED | — |
| `ACCESS.DAT` | | IGNORED; Imperator reads `access.ctl`. | M1-E04-S01 | IGNORED | — |
| `mexbank.ctl` | | IGNORED. It is data for the stock bank script; Imperator does not read it itself. | M9 | IGNORED | — |
| `baduser.bbs`, `names.max` | System and `Path System` | Names listed there cannot be used for new accounts. | M3-E02 | PARSED | [e2e](../crates/impd/tests/e2e.rs) |
| `Uses` display screens | `max.ctl` | `Logo`, `Application`, `NewUser1`/`2`, `Welcome`, `ByeBye`, `DayLimit`, `TimeWarn`, `NotFound`, `BadLogon`, `Leaving`, `Returning`, `MaxedHelp`, `BoredHelp`, `FilenameFormat`, `ContentsHelp` and `LocateHelp` are displayed. | M4, M5, [#331](https://github.com/mikehodgson/imperator/issues/331) | RENDERED | [e2e](../crates/impd/tests/e2e.rs) |
| Other `Uses` screens | `max.ctl` | Accepted, but not displayed; MEX scripts can still read their names. See [individual limitations](#unsupported-uses-screens). | [#331](https://github.com/mikehodgson/imperator/issues/331) | UNSUPPORTED | — |
| Compiled nodelist (`Path NetInfo`, `Nodelist Version`) | | Settings are accepted, but netmail addresses are not looked up in a nodelist. | M11 | UNSUPPORTED | — |
| `Upload Log`, `Stage Path` | `max.ctl` | Accepted but unused; uploads are recorded in SQLite and staged under each file area. | M7-E03-S02 | UNSUPPORTED | — |
| `USER.BBS` + `USER.IDX` | `File Password` | Every named record becomes a `users` row (deleted users are kept soft-deleted; a duplicate name gets the Maximus record number appended and a clashing alias is dropped, both reported). The index is only checked; MD5 digests are immediately wrapped in salted Argon2id (including existing rows at database open) and upgraded to a hash of the supplied password on next login, without requiring a reset. Imported plaintext passwords become case-sensitive immediately. Maximus's one-based archiver preference is converted to Imperator's zero-based index; zero remains unset. See the [migration guide](migration-guide.md). | M2-E02-S01, M2-E03-S02 | IMPORTED | [users](../crates/imp-import/tests/users.rs), [reader](../crates/imp-legacy/tests/users.rs) |
| `LASTREAD.BBS` / Squish `.SQL` / SDM lastread | | Mapped through each user's last-read slot into `last_read` (uids, so pointers survive renumbering). | M2-E03-S03 | IMPORTED | [messages](../crates/imp-import/tests/messages.rs) |
| Squish bases `.SQD/.SQI/.SQL` | area paths | Messages keep their UMSGIDs as uids, with reply links, the high-water mark, and kludges/SEEN-BY/PATH; out-of-order ids are renumbered and reported. | M2-E02-S02, M2-E03-S03 | IMPORTED | [messages](../crates/imp-import/tests/messages.rs), [reader](../crates/imp-legacy/tests/squish.rs) |
| `*.MSG` (SDM) areas | area paths | The file number becomes the uid; reply links, the `1.MSG` high-water marker, and INTL/FMPT/TOPT addressing are kept. | M2-E02-S03, M2-E03-S03 | IMPORTED | [messages](../crates/imp-import/tests/messages.rs), [reader](../crates/imp-legacy/tests/sdm.rs) |
| Legacy local file-attach index and files | `Attach Base`, `AttachPath` / `Attach Path` | LFA records are linked by area, UID, and recipient; files are resolved under configured attachment roots, copied into SQLite, and the originals remain untouched. Missing or ambiguous records are reported. FTN subject-based attaches are separate. | [#241](https://github.com/mikehodgson/imperator/issues/241) | IMPORTED | [LFA reference](v3-reference/local-attachments.md), [messages](../crates/imp-import/tests/messages.rs) |
| `FILES.BBS` | area paths | Imported in listing order, comments included. `imp-tools impfb` reconciles disk files with the authoritative SQLite catalogue, with optional legacy import/export. See [ADR-0013](decisions/0013-file-catalog-authority.md). | M2-E02-S04, M2-E03-S04, M7-E01-S04 | IMPORTED | [files](../crates/imp-import/tests/files.rs), [impfb](../crates/imp-tools/tests/impfb.rs) |
| `FILES.DAT/IDX/DMP` (FB index) | | Merged with `FILES.BBS`: download counters, uploader, dates, explicit paths, and access strings. A stale index is matched by name and reported. | M2-E02-S04, M2-E03-S04 | IMPORTED | [files](../crates/imp-import/tests/files.rs), [reader](../crates/imp-legacy/tests/files.rs) |
| `CALLERS.BBS` | `File Callers` | One `callers` row per call, linked to the user by name or alias. | M2-E02-S05, M2-E03-S05 | IMPORTED | [callers](../crates/imp-import/tests/callers.rs), [reader](../crates/imp-legacy/tests/callers.rs) |
| `BBSTAT??.BBS`, `LASTUS??.BBS` | | Each node's statistics become a `node_stats` row; `LASTUS??.BBS` (or `LASTUSER.BBS`) is only cross-checked, because the newest call is the last caller. | M2-E02-S05, M2-E03-S05 | IMPORTED | [callers](../crates/imp-import/tests/callers.rs) |
| DOS `stamp_combo` and FTS-0001 dates | USER.BBS, messages, file records | Decoded as local civil time; Imperator uses jiff for civil/zoned conversions. Invalid stamps import as unknown. | M0-E03-S01, M2-E03 | IMPORTED | [timestamps](../crates/imp-core/src/timestamp.rs), [users](../crates/imp-import/tests/users.rs) |
| CP437 text and FTN `CHRS` charset | users, messages, file descriptions | Decoded to UTF-8 on import (a message's `CHRS` kludge selects CP437/CP850/Latin-1/UTF-8; unknown charsets fall back to CP437 with a warning). Session output is converted back to CP437 (or sent as UTF-8) per caller by `imp-term`. | M0-E03-S02, M2-E03, M3-E01-S02 | IMPORTED | [charset](../crates/imp-core/src/charset.rs), [messages](../crates/imp-import/tests/messages.rs) |
| DOS-style paths and drive remaps | `.CTL` and `.CFG` paths | Resolved through confined, case-insensitive `SysPath`, including `Path Remap` and `Path System`. | M0-E03-S03, M1-E02 | PARSED | [paths](../crates/imp-paths/src/lib.rs), [control files](../crates/imp-config/tests/control_files.rs), [upgrade](../crates/impctl/tests/upgrade.rs) |
| FTN address text | `Address` lines, message kludges, `squish.cfg` | Parsed in 2D–5D and partial forms, with the Maximus `-1`/`All`/`World` wildcards. | M0-E03-S05, M11-E01 | PARSED | [address](../crates/imp-core/src/ftn_address.rs), [packet](../crates/imp-ftn/tests/packet.rs) |
| FTN packets (`.PKT`) | | [Type-2, Type-2+, and Type-2.2 codec](v3-reference/ftn-packets.md), including routing metadata. | M11-E01-S01 | IMPLEMENTED | [packet](../crates/imp-ftn/tests/packet.rs) |
| ARCmail bundles (`*.MO?`–`*.SU?`) | Inbound/spool | [Built-in ZIP and `compress.cfg` archivers](v3-reference/ftn-bundles.md). | M11-E01-S02 | IMPLEMENTED | [bundle](../crates/imp-ftn/tests/bundle.rs) |
| BSO (`*.?UT`, `*.?LO`, `*.BSY`) | Outbound/spool | [Zone and point paths, flows, busy flags](v3-reference/bso.md). | M11-E01-S03 | IMPLEMENTED | [BSO](../crates/imp-ftn/tests/bso.rs) |
| `MAX.LOG` system log | `Log File` | Imperator writes the same line format (UTF-8) to `Log File` at `Log Mode`, plus tracing logs ([logging.md](v3-reference/logging.md)). Logins, logoffs, bans and connection events are [listed in the network guide](network.md#system-log). | M0-E01-S03, M1-E02 | REPLACED | [syslog](../crates/imp-core/src/syslog.rs), [e2e](../crates/impd/tests/e2e.rs), [binkp](../crates/imp-tools/tests/binkp.rs) |
| Display files `*.bbs` (compiled MECCA) | `Misc\`, `Hlp\` | Decoded and interpreted with confined mode and language lookup. Fresh installs ship original TTY/ANSI screens plus RIP variants for login, signup, help, and session notices. | M4-E01-S01..S03, M4-E03-S02 | RENDERED | [interpreter](../crates/imp-display/tests/interpreter.rs), [e2e](../crates/impd/tests/e2e.rs) |
| MECCA sources `*.mec`, `*.mer` | `Hlp\`, `Misc\`, `Rip\` | Displayed after compilation (`imp-tools mecca`). Setup installs and compiles original counterparts at most [stock display paths](v3-reference/install-layout.md#stock-menu-and-display-entry-points). | M4-E01-S04 | RENDERED | [compiler](../crates/imp-display/tests/compiler.rs), [mecca tool](../crates/imp-tools/tests/mecca.rs), [reference](../crates/imp-legacy/tests/mecca.rs) |
| Language strings | `Lang\` | Checked string IDs, default fallback, RIP variants and formatted AVATAR text. | M4-E01-S05 | RENDERED | [language](../crates/imp-display/tests/language.rs) |
| `*.ans`, `*.avt`, `*.rip`, plain text | | ANSI files may also use Imperator's 256-colour and 24-bit SGR, downsampled per session; SAUCE records are honoured and never shown ([ADR-0011](decisions/0011-extended-colour-and-rip.md)). | M4-E01-S03, M4-E01-S06 | RENDERED | [interpreter](../crates/imp-display/tests/interpreter.rs) |
| RIPscrip (`Check RIP`, `.rbs`, RIP language alternates, `RIP`/`NoRIP` menu modifiers) | | Login detection and opt-in, `.rbs`/`.rip`, language alternates, ordinary button input, and reset at logoff ([rip.md](v3-reference/rip.md)). | M3-E01-S08, M4-E01-S07 | RENDERED | [e2e](../crates/impd/tests/e2e.rs) |
| RIP icons and scenes | `RIP Path` | [Cache-aware Zmodem delivery](v3-reference/rip.md#icon-and-scene-delivery) before the artwork displays. | M7-E03-S04 | RENDERED | [e2e](../crates/impd/tests/e2e.rs) |
| MEX `*.vm` | `M\` | [Packed Maximus images](v3-reference/mex-vm.md) execute through [menu, display and login hooks](v3-reference/mex-runtime.md), with credential-safe globals, authorized services and confined I/O. The optional [local corpus](v3-reference/mex-corpus.md) checks all 25 shipped scripts without redistributing legacy code or text. Disassembly remains available through `imp-tools mex --disasm`. | M9-E01..E02 | IMPLEMENTED | [images](../crates/imp-mex/tests/images.rs), [VM](../crates/imp-session/tests/mex.rs), [daemon](../crates/impd/tests/mex_runtime.rs) |
| MEX `*.mex`, `max.mh` | `M\` | [`imp-tools mex`](v3-reference/mex-codegen.md) compiles Maximus source and headers into the packed `.VM` format; existing compiled scripts still run unchanged. Setup compiles the [original starter scripts](v3-reference/install-layout.md#stock-menu-and-display-entry-points). | M9-E03 | IMPLEMENTED | [parser](../crates/imp-mex/tests/compiler_parser.rs), [compiler](../crates/imp-tools/tests/mex.rs) |
| `ACTIVE??.BBS`, `IPC??.BBS` (multinode IPC) | `Path IPC` | Replaced by the in-process [ChatHub](v3-reference/multinode.md); legacy IPC files are not read or written. | M8-E01-S01 | REPLACED | [e2e](../crates/impd/tests/e2e.rs) |
| `echotoss.log` | `Matrix` / `Log EchoMail` | [Local SQLite export queue and optional legacy area-tag notifications](v3-reference/echotoss.md). | M11-E02-S03 | REPLACED | [e2e](../crates/impd/tests/e2e.rs), [export](../crates/imp-ftn/tests/export.rs) |
| `squish.cfg`, `AREAS.BBS`, `ROUTE.CFG` | System root | [Squish settings, route and area parsing, BBS tag linkage](v3-reference/squish-config.md); packaged `impcfg` edits main `squish.cfg` statements with parser validation. Unsupported directives warn. | M11-E01-S04, M13-E03-S01, M13-E04-S01 | PARSED | [squish](../crates/imp-config/tests/squish.rs), [route](../crates/imp-ftn/tests/route.rs), [impcfg](../crates/impcfg/src/ui/tests.rs) |
| Inbound echomail | Configured `NetFile` directories | [Authenticated packet transactions, bad mail and dupes](v3-reference/ftn-toss.md). Legacy dupe files are not reused. | M11-E02-S01 | IMPLEMENTED | [toss](../crates/imp-ftn/tests/toss.rs) |
| Inbound netmail | Configured `NetFile` directories | [AKA delivery and durable transit queue](v3-reference/ftn-toss.md). | M11-E02-S02 | IMPLEMENTED | [toss](../crates/imp-ftn/tests/toss.rs) |
| Echomail scan and forwarding | `squish.cfg`, outbound BSO | [Per-link bundles, routing metadata, and retryable export](v3-reference/ftn-scan.md). | M11-E03-S01 | IMPLEMENTED | [scan](../crates/imp-ftn/tests/scan.rs) |
| Netmail route and pack | `ROUTE.CFG`, outbound BSO | [Direct, hub, host and zone-gate routing with BSO flavours](v3-reference/ftn-routing.md). | M11-E03-S02 | IMPLEMENTED | [route](../crates/imp-ftn/tests/route.rs) |
| Squish mail jobs | `IN`, `OUT`, `SQUASH`, `LINK` | [`imp-tools imptoss` verbs](v3-reference/maxtoss.md), scheduled `in`/`out` from the Maximus `maxtoss` event action. | M11-E03-S03 | IMPLEMENTED | [imptoss](../crates/imp-tools/tests/imptoss.rs) |
| External BSO mail exchange | binkp/1.1 | [Optional CRAM-MD5 listener and CLI poll](v3-reference/binkp.md), with automatic or scheduled mail processing; `impcfg` configures the listener and separately masked peer credentials and preflights spool routes. Transport checked against Linux binkd. | M11-E04-S01, M13-E03-S02 | IMPLEMENTED | [binkp](../crates/imp-tools/tests/binkp.rs), [impcfg](../crates/impcfg/src/ui/tests.rs) |
| Fresh installation (Imperator; Maximus had its own installer) | `impctl init` | Creates a starter board with a sysop, control files, menus, areas, language, and original TTY/ANSI/RIP displays. See the [installation guide](installation-guide.md) or the explicit [guided upgrade](migration-guide.md#guided-upgrade-with-impctl-init). | M3-E04, M4-E03, M5-E03, M12-E03-S04 | IMPLEMENTED | [install](../crates/impctl/tests/install.rs), [upgrade](../crates/impctl/tests/upgrade.rs) |
| AreaFix (new in Imperator; Maximus relied on external tools) | netmail to `AreaFix` | [Link, subscription and robot protocol](v3-reference/areafix.md); `impcfg` edits policy and SQLite-backed link/subscription state, including cached per-uplink `%LIST` discovery and staged checkboxes, without editing generated includes. Optional uplink unlink is not implemented. | M11-E05, M13-E03-S01, M13-E03-S04 | IMPLEMENTED | [AreaFix reply/cache tests](../crates/imp-ftn/src/areafix/robot.rs), [impcfg](../crates/impcfg/src/ui/tests.rs) |
| `DOOR.SYS`, `DORINFOx.DEF`, `CHAIN.TXT` | Per-node temporary directory; `D:` in DOSBox | [Legacy writers](v3-reference/door-files.md); DOSBox profiles advertise an emulated COM port. | M10-E01-S01, M10-E02-S02 | IMPLEMENTED | [drop files](../crates/imp-door/tests/dropfiles.rs), [DOSBox](../crates/impd/tests/fixtures/dosbox_doors.rs) |
| `DOOR32.SYS` | `door32.sys` on case-sensitive systems | Revision 1 writer; type 2 receives a Telnet-framed socket even for a non-Telnet caller. | M10-E01-S01, M10-E01-S03 | IMPLEMENTED | [drop files](../crates/imp-door/tests/dropfiles.rs), [daemon](../crates/impd/tests/fixtures/native_doors.rs) |
| 16-bit DOS serial and FOSSIL doors | `Xtern_*` menu entry with [DOSBox door configuration](dosbox-doors.md) | External DOSBox-X on Windows and Linux over Telnet, RLogin and SSH; guest `C:` persists, `D:` holds a private legacy drop file, and UART or `INT 14h` uses per-invocation loopback TCP. | M10-E02 | IMPLEMENTED | [DOSBox](../crates/impd/tests/fixtures/dosbox_doors.rs) |
| `BBSDEV.DRP` (new in Imperator) | `BBSDEV_DRP` environment variable | Version 1.0 writer; socket mode carries decoded terminal bytes. | M10-E01-S01, M10-E01-S03 | IMPLEMENTED | [drop files](../crates/imp-door/tests/dropfiles.rs), [daemon](../crates/impd/tests/fixtures/native_doors.rs) |
| `DOORDROP.INI` (new in Imperator) | `DOORDROP_INI` environment variable or command-line path | Version 1.0 writer; distinguishes decoded `socket` and Telnet-framed `telnet` mode. | M10-E01-S01, M10-E01-S03 | IMPLEMENTED | [drop files](../crates/imp-door/tests/dropfiles.rs), [daemon](../crates/impd/tests/fixtures/native_doors.rs) |
| QWK `.QWK` / `.REP` | | [QWK downloads and ZIP REP uploads](v3-reference/qwk.md) over Zmodem and authenticated SFTP. User archiver indices convert from Maximus's one-based field; conference replies require the caller's current packet map. | M6-E03 | IMPLEMENTED | [QWK](../crates/imp-session/tests/qwk.rs), [user import](../crates/imp-import/tests/users.rs), [e2e](../crates/impd/tests/e2e.rs) |
| Built-in transfer protocols | byte stream | [Xmodem and Ymodem](v3-reference/block-modems.md), and [Zmodem with resume](v3-reference/zmodem.md), used by the file commands with caller accounting. | M7-E02, M7-E03 | IMPLEMENTED | [block modems](../crates/imp-xfer/tests/block_modems.rs), [Zmodem](../crates/imp-xfer/tests/zmodem.rs) |
| Modem/FOSSIL settings, `Answer`, `Baud`, `Busy`, … | `max.ctl` | IGNORED with an informational diagnostic. | M1-E02-S02 | IGNORED | [parser](../crates/imp-config/tests/maxctl.rs) |
| Errorlevel exits | events and menus | Replaced by named actions; the daemon never exits to run them. | M8-E03-S01, M10-E01-S04 | REPLACED | [schedule](../crates/imp-config/tests/schedule.rs), [daemon](../crates/impd/tests/fixtures/native_doors.rs) |
| OS/2 and DOS-only features (swapping, DLLs, OS/2 pipes) | | UNSUPPORTED; no equivalent exists on modern platforms. | — | UNSUPPORTED | — |

### Utility programs

| Maximus program | Imperator equivalent | Status | Tests |
|---|---|---|---|
| `silt` | None needed: `.ctl` files are read directly; `impctl config check` validates them. | REPLACED | [config check](../crates/impctl/tests/config_check.rs) |
| `maid` | None needed: `.mad` sources are compiled at startup. | REPLACED | [language](../crates/imp-config/tests/language.rs) |
| `mecca` | `imp-tools mecca` | IMPLEMENTED | [mecca](../crates/imp-tools/tests/mecca.rs) |
| `mex` compiler | `imp-tools mex` | IMPLEMENTED | [mex](../crates/imp-tools/tests/mex.rs) |
| `fb` | `imp-tools impfb` | IMPLEMENTED | [impfb](../crates/imp-tools/tests/impfb.rs) |
| `squish` | `imp-tools imptoss` | IMPLEMENTED | [imptoss](../crates/imp-tools/tests/imptoss.rs) |
| `mcp` | `impcon` and `impctl` administration over the daemon's local API | REPLACED | [daemon](../crates/impd/tests/admin.rs), [impctl](../crates/impctl/tests/admin.rs) |
| `sqpack`, `sqfix`, `sqreidx`, `sqinfo`, `sstat`, `sqconv`, `sqset` | Not provided: message bases are imported into SQLite. | UNSUPPORTED | — |
| `maxpipe`, `mxpipe32`, `piper` | Not provided (OS/2 only). | UNSUPPORTED | — |
| `accem`, `ansi2bbs`, `copymsg`, `cvt`, `cvtusr`, `editcall`, `fixlr`, `mr`, `oracle`, `scanbld`, `setlr` | Not provided. | UNSUPPORTED | — |

### Unsupported `Uses` screens

These settings are parsed but have no daemon display integration:

- `Rookie`: Returning callers always receive `Welcome`; call-count-based screen selection is not implemented.
- `Quote`: The MECCA random-quote substitution does not read the configured quote file.
- `TooSlow`: Network logins have no modem baud-rate admission check.
- `XferBaud`: Network transfers have no modem baud-rate restriction.
- `FileAreas`: File area selection generates its own list rather than displaying a configured list.
- `MsgAreas`: Message area selection generates its own list rather than displaying a configured list.
- `OpedHelp`, `MagnetHelp`, `LoreHelp`: Their legacy triggers are not established in the available sample, and the daemon has no display integration for them.
- `ReplaceHelp`: The BORED replacement interaction does not invoke the configured help screen.
- `InquireHelp`: Message inquiry does not invoke the configured help screen.
- `BeginChat`, `EndChat`: Imperator's chat implementation does not invoke the legacy internal-chat displays.
- `Shell_Leaving`, `Shell_Returning`: The local sysop DOS-shell transition is not implemented.
- `NoSpace`: The Maximus upload free-space threshold check is not implemented.
- `NoMail`: The mail check does not invoke the configured no-mail display.
- `Cant_Enter_Area`: Message area rejection uses the built-in response, not the configured display.
- `Barricade`: The area password prompt does not invoke the configured display.
- `ScanHelp`: Message scanning does not invoke the configured help screen.
- `ProtocolDump`: Protocol selection uses its generated prompt, not the configured display.
- `Tunes`: Local PC-speaker tunes are not implemented.
- `ListHelp`: Message listing does not invoke the configured help screen.
- `HeaderHelp`: Message header entry does not invoke the configured display.
- `EntryHelp`: Message editor entry does not invoke the configured display.
- `Configure`: New-user configuration does not invoke the configured display or its script-controlled bypass.

## 2. Menu commands (`menus.ctl`)

Source: the `option` enum and keyword table in Maximus `max/option.h`. Aliases are noted in the keyword column.
`IMPLEMENTED` commands have a runtime handler; `UNSUPPORTED` commands use a
localized unavailable handler if selected. A test checks every keyword and alias
against this table. Each block lists the tests that run its commands.

### Misc block

Tests: [e2e](../crates/impd/tests/e2e.rs), [menu engine](../crates/impd/src/menu/tests.rs), [MEX runtime](../crates/impd/tests/mex_runtime.rs).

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

Tests: [native doors](../crates/impd/tests/fixtures/native_doors.rs), [DOSBox doors](../crates/impd/tests/fixtures/dosbox_doors.rs).

| Keyword | Story | Status | Notes |
|---|---|---|---|
| `xtern_erlvl` | M10-E01-S04 | IMPLEMENTED | Runs a shared `Event Action` command by name or number without exiting the daemon. |
| `xtern_dos` (aliases `xtern_os2`, `xtern_shell`) | M10-E01-S04 | IMPLEMENTED | Runs an explicit executable, with no implicit DOS or host shell. |
| `xtern_run` | M10-E01-S04 | IMPLEMENTED | Runs a profile or supervised inline executable and returns to the menu. |
| `xtern_chain` | M10-E01-S04 | IMPLEMENTED | Ends the current call on successful exit; does not replace the daemon. |
| `xtern_concur` | M10-E01-S04 | UNSUPPORTED | Accepted by the parser; `impctl config check` warns. Concurrent doors sharing a node are not supported. |

### Main block

Tests: [e2e](../crates/impd/tests/e2e.rs).

| Keyword | Story | Status | Notes |
|---|---|---|---|
| `goodbye` | M5-E02-S02 | IMPLEMENTED | Confirms logoff |
| `statistics` | M5-E02-S02 | IMPLEMENTED | Accepted in Imperator; commented out of the Maximus keyword table |
| `yell` | M8-E02-S05 | IMPLEMENTED | Pages the sysop in configured hours, records attempts and after-hours flags, and lets `impcon` answer in audited chat. |
| `userlist` | M5-E02-S02 | IMPLEMENTED | Excludes hidden and deleted callers |
| `version` | M5-E02-S02 | IMPLEMENTED | |
| `user_editor` | M5-E02-S03 | IMPLEMENTED | Sysop-class account edits are audited |
| `leave_comment` | M5-E02-S02 | IMPLEMENTED | Private message to the configured local comment area |
| `climax` | M5-E01-S03 | UNSUPPORTED | Legacy command has no Maximus behaviour |

### Message block

Tests: [e2e](../crates/impd/tests/e2e.rs).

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
| ImpEd full-screen editor (Maximus MaxEd-compatible) | M6-E02-S03 | IMPLEMENTED | ANSI and AVATAR, quote pane, control keys, and unchanged `Uses MaxedHelp` |
| `msg_reply`, `msg_kill`, `msg_hurl`, `msg_forward`, `msg_change`, `msg_unreceive`, `msg_reply_area` | M6-E02-S04 | IMPLEMENTED | Reply chains, authenticated ownership, and same-mail-type moves |
| `msg_upload`, `msg_xport`, `msg_download_attach` | M6-E02-S05 | IMPLEMENTED | Native Zmodem message text and local attachments; sysop-only append export to `MsgText` |
| `msg_edit_user` | M5-E02-S03 | IMPLEMENTED | Targets the selected message's author or asks for a number when no message is selected |
| `msg_kludges` | M6-E01-S02 | IMPLEMENTED | Sysop only |

### File block

Tests: [e2e](../crates/impd/tests/e2e.rs), [file desk](../crates/impd/src/menu/file_desk/tests.rs).

| Keyword | Story | Status |
|---|---|---|
| `file_area`, `file_titles`, `file_raw`, `file_newfiles`, `file_contents` | M7-E01-S01 | IMPLEMENTED | Division and ACS navigation, scoped barricades and menu overrides, custom area rows, `DateList` catalogue columns, paged listings, new-file scan, and ZIP contents. SFTP excludes barricaded areas; FILES.BBS list-date columns are not extracted on import. |
| `file_locate`, `file_view`, `file_type` | M7-E01-S02 | IMPLEMENTED | ACS-scoped search and paged text or archive inspection |
| `file_tag` | M7-E01-S03 | IMPLEMENTED | Session queue across areas, with add, list, remove/clear, and size and time estimates |
| `file_download` | M7-E03-S01 | IMPLEMENTED | Prompts for files or downloads the session queue; honours the caller's protocol, daily KB and optional file-count limits, ratios, and free-byte flags. Zmodem files skipped by the client are not charged. |
| `file_upload` | M7-E03-S02 | IMPLEMENTED | Receives built-in Xmodem, Ymodem, or Zmodem uploads into the active area's staging directory. [SFTP uploads](network.md#ssh) share the same duplicate checks, `FILE_ID.DIZ` extraction, scan and quarantine, and upload/reward accounting. |
| `file_kill`, `file_hurl`, `file_override` | M7-E03-S03 | IMPLEMENTED | Sysop-only catalogue and filesystem operations; paths are confined through `SysPath` and each successful change is audited. |

### Change block

Tests: [e2e](../crates/impd/tests/e2e.rs).

| Keyword | Story | Status | Notes |
|---|---|---|---|
| `chg_city`, `chg_password`, `chg_help`, `chg_nulls`, `chg_width`, `chg_length`, `chg_tabs`, `chg_more`, `chg_video`, `chg_editor`, `chg_clear`, `chg_ibm`, `chg_phone`, `chg_realname` (alias `chg_alias`), `chg_hotkeys`, `chg_language`, `chg_userlist`, `chg_protocol`, `chg_fsr`, `chg_archiver`, `chg_rip` | M5-E02-S01 | IMPLEMENTED | `chg_nulls` stores the preference without transmitting NUL padding; `chg_ibm` controls CP437 vs. UTF-8 output; the starter account menu exposes `chg_hotkeys` and `chg_editor`, which confirm the selected setting and explain the editor's TTY fallback |
| `chg_charset`, `chg_colour`, `chg_ssh_keys` | M5-E02-S01 | IMPLEMENTED | Imperator extensions for charset, ANSI depth, and SSH public keys |

### Edit block

Tests: [e2e](../crates/impd/tests/e2e.rs).

| Keyword | Story | Status |
|---|---|---|
| `edit_save`, `edit_abort`, `edit_list`, `edit_edit`, `edit_insert`, `edit_delete`, `edit_continue`, `edit_to`, `edit_from`, `edit_subj`, `edit_handling`, `read_diskfile`, `edit_quote` | M6-E02-S01 | IMPLEMENTED | In the draft editor; disk import is sysop-only |

### Chat block

Tests: [e2e](../crates/impd/tests/e2e.rs).

| Keyword | Story | Status |
|---|---|---|
| `who_is_on` | M8-E01-S01 | IMPLEMENTED | Lists visible online nodes with activity and chat availability. |
| `chat_page`, `chat_pvt`, `chat_toggle` | M8-E01-S02 | IMPLEMENTED | Pages a visible available node, answers pending pages in line-mode chat, and saves availability. |
| `chat_cb` | M8-E01-S03 | IMPLEMENTED | Line-mode chat in channels 1–255; current channel roster and isolated delivery. |

## 3. MEX intrinsics

All **135 Maximus import names** have an explicit binding in the
[`imp-session` registry](../crates/imp-session/src/mex/registry.rs). The
VM-level registry test invokes every entry and rejects unhandled imports.
Implementations use checked references and per-invocation resources; the
session adapter remains responsible for authorization and cooperative deadlines.

Tests: [registry](../crates/imp-session/tests/mex_registry.rs), [terminal](../crates/imp-session/tests/mex_terminal.rs), [scalars](../crates/imp-session/tests/mex_scalars.rs), [files](../crates/imp-session/tests/mex_files.rs), [services](../crates/imp-session/tests/mex_services.rs), [miscellaneous](../crates/imp-session/tests/mex_misc.rs), [extensions](../crates/imp-session/tests/mex_extensions.rs).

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
| `shell` | UNSUPPORTED: consumes arguments, warns and returns -1, never launches arbitrary commands. Use the `Xtern_*` menu commands for doors. | [Miscellaneous ABI](v3-reference/mex-misc.md) |

The Imperator-only colour and capability imports are described separately in
[MEX extensions](mex-extensions.md); they do not alter any Maximus signature.
Live time adjustments retain access/event/subscription caps; transfer estimates
use Maximus's deterministic 38,400-baud fallback, not measured network speed.
