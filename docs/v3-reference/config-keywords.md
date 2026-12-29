# `max.ctl` keyword reference

**Status: SURVEYED.** The keyword inventory is based on the shipped sample and
the v3 parsers `util/s_system.c`, `util/s_equip.c`, `util/s_matrix.c`,
`util/s_sessio.c`, and `util/s_parse.c`. v4 parses the v3 sections into typed
keyword families, preserves their source tokens, and validates the System and
v4-specific values. It does not yet execute the BBS behavior associated with
these settings.

Keywords are case-insensitive. Values retain their spelling. All settings
below are inside their named section unless noted. `App` and `Application` are
SILT annotations and do not change runtime settings.

## System

| Keyword | v4 interpretation |
|---|---|
| `Name <text>` | BBS display name. |
| `SysOp <text>` | SysOp display name. |
| `Snoop` | Enables the local snoop display; off when omitted. |
| `Path System <path>` | Root of the v3 system tree. Relative v3 paths are based here. |
| `Path Misc <path>` | Miscellaneous display-file path. |
| `Path Language <path>` | Language path. |
| `Path Temp <path>` | Temporary-file path. |
| `Path Outbound <path>` | Legacy FTN outbound path. |
| `Path Inbound <path>` | Legacy inbound path. |
| `Path IPC <path>` | Legacy IPC path; v4 uses in-process coordination instead. |
| `File Password <path>` / `Uses Password <path>` | v3 user database filename. |
| `File Access <path>` / `Uses Access <path>` | Access-class filename. |
| `File Callers <path>` / `Uses Callers <path>` | Optional caller-log filename. |
| `Log File <path>` | v3-format system log filename; omitted means no log file. |
| `Log Mode <Terse\|Verbose\|Trace\|0..255>` | Verbosity; v3 defaults to `Terse`. `Log Level` is an alias. |
| `Task <0..255>` | Legacy task number; v3's zero-initialized default is `0`. |
| `No Password Encryption` | Disables v3-compatible password encryption. |
| `No Share[.Exe]` | Accepted legacy setting; v4 relies on operating-system file locking. |

These v3 System settings are obsolete on 64-bit Windows/Linux and produce an
informational diagnostic: `Video`, `MCP` (including `Pipe`/`Sessions`),
`Multitasker`, `Swap`, `Reboot`, and `DOS` (including `Close Standard Files`).
They do not change v4 operation. Unknown settings are retained by the
structural loader and reported as warnings. Unknown subkeywords under a known
System family (such as `Path <category>`) are kept in `SystemSettings::other`
and reported in `MaxCtlSettings::diagnostics`.

## Equipment

The whole serial/modem section is ignored for v4. Its legacy keywords include
`Output`, `Baud`, `Busy`, `Init`, `Ring`, `Answer`, `Connect`, `Mask`,
`Handshaking`, `FOSSIL`, `Modem`, `Local`, `Send`, and `No Critical Handler`.
They are not mapped to network listener settings; use the v4 `Listen`
directives instead.

## Matrix and EchoMail

| Keyword family | Values retained by the typed parser |
|---|---|
| `Address <FTN address>` | Each configured FTN address, in order. |
| `Gate NetMail` | Legacy zone-gate flag. |
| `Path NetInfo <path>` | Nodelist directory. |
| `FidoUser <path>` | SysOp lookup-list path. |
| `Nodelist Version <5\|6\|7\|FD>` | Nodelist format; v3 defaults to version `6`. |
| `Log EchoMail <path>` | Optional [legacy export notification file](echotoss.md). |
| `After Edit\|EchoMail\|Local Exit <number>` | Legacy exit-level hooks. |
| `Message Show Ctl_A\|Seenby\|Private to <privilege>` | Message display access. `Private` lets that privilege (and callers with the `ShowPvt` mail flag) read, kill, and hurl other users' private messages; when omitted, no class has that access. |
| `Message Send Unlisted <privilege> <cost>` | Unlisted netmail access and cost. |
| `Message Edit Ask\|Assume <attribute> <privilege>` | Netmail attribute defaults. Attributes include `Private`, `Crash`, `FileAttach`, `KillSent`, `Hold`, `FileRequest`, `UpdateRequest`, `LocalAttach`, and `FromFile`. |

## Session

| Keyword family | Supported forms / values |
|---|---|
| `Min` | `Logon Baud`, `NonTTY Baud`, `RIP Baud`. |
| `Track` | `Base`, `Exclude`, `View`, `Modify`. |
| `Attach` | `Base`, `Path`, `Archiver`. |
| `Logon` | `Level`, `Preregistered`, `Timelimit`. v3's login time limit defaults to 10 minutes. |
| `Uses` / `File` | Display-file key followed by a path; see the catalog below. |
| `File Date` | `Automatic`/`Manual`/`None` with optional `mm-dd-yy`, `dd-mm-yy`, `yy-mm-dd`, or `yymmdd` style; alternatively `mm-dd-yy`, `mm/dd/yy`, `dd`, or `none`. |
| `Kill` | `Private`, `Attach`. |
| `FileList` | File-list display settings. |
| `After Call Exit <number>` | Legacy exit-level hook. |
| `Edit` | `Disable UserList`, `Disable Magnet`/`Maxed`, `Menu`. |
| `Format` | `Time`, `Date`, `MsgHeader`, `MsgFormat`, `MsgFooter`, `FileHeader`, `FileFormat`, `FileFooter`. |
| `Define` | `Cume`, `Time`, `Logon`, `File`. |
| `Ratio` | `Threshold`. |
| `Upload` | `Check Virus <command>` runs the configured executable on a staged file before publication; a failed check leaves it quarantined. Other v3 upload subkeywords are not yet interpreted. |
| `MailChecker` | `Kill`, `Reply`. |
| `Local` | `Editor`, `Input`. |
| `Comment` | Log-off comment settings. |
| `UserList` | `Minimum`, `Maximum`. |
| `No` | `RealName`, `Hogging`, `FilesBBS Download` (the last is not active in v3's parser). |
| `Ask` | `Phone`, `Alias`, `Real`. |
| `Alias` | `System`. |
| `Chat` | `External`, `Capture`. |
| `External` | `Protocol`, `BatchProtocol`, `BatchExitProtocol`, `ExitProtocol Errorlevel`. |
| `Yell` | `Off`; v3 moved yell events to event files. |
| `Highest` | `MsgArea`, `FileArea`. |
| `Single` | Single-word names. |
| `ProtocolCtl`, `MessageData`, `FileData` | Legacy control/data filenames. |
| `Area` | `Change Keys`. |
| `Global` | Global high-bit behavior. |
| `RIP`, `Menu`, `Stage` | `Path`. |
| `First` | `Menu`, `File Area`, `Message Area`. |
| `Compatible`, `StatusLine`, `Arrow`, `Strict` | Legacy session behavior flags. |
| `Charset` | `Chinese`, `Swedish`. |
| `Input` | Input timeout. |
| `Save` | `Directories`. |
| `MaxMsgSize` | `Msg_Upload` wire byte limit (v4 default 8192; capped at the 65536-byte draft limit). |
| `Use` | `UMSGIDs`. |
| `Check` | `ANSI`, `RIP`. |

The parser maps each `Uses`/`File` key to a `DisplayFileKeyword` variant. The
v3 Session parser recognizes:
`Logo`, `Application`, `NewUser1`, `NewUser2`, `Welcome`, `Rookie`, `Quote`,
`DayLimit`, `TimeWarn`, `TooSlow`, `LocateHelp`, `ContentsHelp`, `XferBaud`,
`FileAreas`, `MsgAreas`, `OpedHelp`, `MagnetHelp`, `MaxedHelp`, `LoreHelp`,
`BoredHelp`, `ReplaceHelp`, `InquireHelp`, `Leaving`, `Returning`, `ByeBye`,
`Barricade`, `BadLogon`, `NoSpace`, `BeginChat`, `EndChat`, `Shell_Leaving`,
`Shell_Returning`, `NoMail`, `NotFound`, `Cant_Enter_Area`, `Filename_Format`,
`ScanHelp`, `ProtocolDump`, `Tunes`, `ListHelp`, `HeaderHelp`, `EntryHelp`,
and `Configure`. The shipped `max.ctl` uses a subset of this list.

## v4-only settings

`Ban Rate` and `Ban RateWindow` configure v4's per-address connection rate
limit. `Ban Attempts`, `Ban Window`, and `Ban Duration` configure temporary
bans after failed logins. Repeat `Ban Deny <address-or-CIDR>` to reject
addresses and `Ban Allow <address-or-CIDR>` to restrict access to an allow
list. `impctl config ban` can edit these settings offline. They have no v3
equivalent.

v4-only keywords are documented with defaults and examples in
[`docs/configuration.md`](../configuration.md). They are all valid within the
System section and are deliberately new names, so a v3 configuration keeps
its original meaning.
