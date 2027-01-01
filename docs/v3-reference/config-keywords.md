# `max.ctl` keyword reference

**Status: VERIFIED** by [`maxctl.rs`](../../crates/imp-config/tests/maxctl.rs). The keyword inventory is based on the shipped sample and
Maximus control-file behavior. Imperator parses these sections into typed
keyword families, preserves their source tokens, and validates System and
Imperator-specific values.

Keywords are case-insensitive. Values retain their spelling. All settings
below are inside their named section unless noted. `App` and `Application` are
SILT annotations and do not change runtime settings.

## System

| Keyword | Imperator interpretation |
|---|---|
| `Name <text>` | BBS display name. |
| `SysOp <text>` | SysOp display name. |
| `Snoop` | Enables the local snoop display; off when omitted. |
| `Path System <path>` | Root of the Maximus system tree. Relative Maximus paths are based here. |
| `Path Misc <path>` | Miscellaneous display-file path. |
| `Path Language <path>` | Language path. |
| `Path Temp <path>` | Temporary-file path. |
| `Path Outbound <path>` | Legacy FTN outbound path. |
| `Path Inbound <path>` | Legacy inbound path. |
| `Path IPC <path>` | Legacy IPC path; Imperator uses in-process coordination instead. |
| `File Password <path>` / `Uses Password <path>` | Maximus user database filename. |
| `File Access <path>` / `Uses Access <path>` | Access-class filename. |
| `File Callers <path>` / `Uses Callers <path>` | Optional caller-log filename. |
| `Log File <path>` | Legacy-format system log filename; omitted means no log file. |
| `Log Mode <Terse\|Verbose\|Trace\|0..255>` | Verbosity; defaults to `Terse`. `Log Level` is an alias. |
| `Task <0..255>` | Legacy task number; defaults to `0`. |
| `No Password Encryption` | Disables Maximus-compatible password encryption. |
| `No Share[.Exe]` | Accepted legacy setting; Imperator relies on operating-system file locking. |
| `AreaFix <policy>` | Imperator robot switches, names, help, uplinks, include path, and echo access groups; see [AreaFix](areafix.md). |

These Maximus System settings are obsolete on 64-bit Windows/Linux and produce an
informational diagnostic: `Video`, `MCP` (including `Pipe`/`Sessions`),
`Multitasker`, `Swap`, `Reboot`, and `DOS` (including `Close Standard Files`).
They do not change Imperator operation. Unknown settings are retained by the
structural loader and reported as warnings. Unknown subkeywords under a known
System family (such as `Path <category>`) are kept in `SystemSettings::other`
and reported in `MaxCtlSettings::diagnostics`.

## Equipment

The whole serial/modem section is ignored by Imperator. Its legacy keywords include
`Output`, `Baud`, `Busy`, `Init`, `Ring`, `Answer`, `Connect`, `Mask`,
`Handshaking`, `FOSSIL`, `Modem`, `Local`, `Send`, and `No Critical Handler`.
They are not mapped to network listener settings; use the Imperator `Listen`
directives instead.

## Matrix and EchoMail

| Keyword family | Values retained by the typed parser |
|---|---|
| `Address <FTN address>` | Each configured FTN address, in order. |
| `Gate NetMail` | Legacy zone-gate flag. |
| `Path NetInfo <path>` | Nodelist directory. |
| `FidoUser <path>` | SysOp lookup-list path. |
| `Nodelist Version <5\|6\|7\|FD>` | Nodelist format; defaults to version `6`. |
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
| `Logon` | `Level`, `Preregistered`, `Timelimit`. The login time limit defaults to 10 minutes. |
| `Uses` / `File` | Display-file key followed by a path; see the catalog below. |
| `File Date` | `Automatic`/`Manual`/`None` with optional `mm-dd-yy`, `dd-mm-yy`, `yy-mm-dd`, or `yymmdd` style; alternatively `mm-dd-yy`, `mm/dd/yy`, `dd`, or `none`. |
| `Kill` | `Private`, `Attach`. |
| `FileList` | File-list display settings. |
| `After Call Exit <number>` | Legacy exit-level hook. |
| `Edit` | `Disable UserList`, `Disable Magnet`/`Maxed`, `Menu`. |
| `Format` | `Time`, `Date`, `MsgHeader`, `MsgFormat`, `MsgFooter`, `FileHeader`, `FileFormat`, `FileFooter`. |
| `Define` | `Cume`, `Time`, `Logon`, `File`. |
| `Ratio` | `Threshold`. |
| `Upload` | `Check Virus <command>` runs the configured executable on a staged file before publication; a failed check leaves it quarantined. Other Maximus upload subkeywords are not yet interpreted. |
| `MailChecker` | `Kill`, `Reply`. |
| `Local` | `Editor`, `Input`. |
| `Comment` | Log-off comment settings. |
| `UserList` | `Minimum`, `Maximum`. |
| `No` | `RealName`, `Hogging`, `FilesBBS Download` (the last is not active in the Maximus parser). |
| `Ask` | `Phone`, `Alias`, `Real`. |
| `Alias` | `System`. |
| `Chat` | `External`, `Capture`. |
| `External` | `Protocol`, `BatchProtocol`, `BatchExitProtocol`, `ExitProtocol Errorlevel`. |
| `Yell` | `Off`; Maximus moved yell events to event files. |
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
| `MaxMsgSize` | `Msg_Upload` wire byte limit (Imperator default 8192; capped at the 65536-byte draft limit). |
| `Use` | `UMSGIDs`. |
| `Check` | `ANSI`, `RIP`. |

The parser maps each `Uses`/`File` key to a `DisplayFileKeyword` variant. The
Session parser recognizes:
`Logo`, `Application`, `NewUser1`, `NewUser2`, `Welcome`, `Rookie`, `Quote`,
`DayLimit`, `TimeWarn`, `TooSlow`, `LocateHelp`, `ContentsHelp`, `XferBaud`,
`FileAreas`, `MsgAreas`, `OpedHelp`, `MagnetHelp`, `MaxedHelp`, `LoreHelp`,
`BoredHelp`, `ReplaceHelp`, `InquireHelp`, `Leaving`, `Returning`, `ByeBye`,
`Barricade`, `BadLogon`, `NoSpace`, `BeginChat`, `EndChat`, `Shell_Leaving`,
`Shell_Returning`, `NoMail`, `NotFound`, `Cant_Enter_Area`, `Filename_Format`,
`ScanHelp`, `ProtocolDump`, `Tunes`, `ListHelp`, `HeaderHelp`, `EntryHelp`,
and `Configure`. The shipped `max.ctl` uses a subset of this list.

## Imperator-specific settings

`Ban Rate` and `Ban RateWindow` configure Imperator's per-address connection rate
limit. `Ban Attempts`, `Ban Window`, and `Ban Duration` configure temporary
bans after failed logins. Repeat `Ban Deny <address-or-CIDR>` to reject
addresses and `Ban Allow <address-or-CIDR>` to restrict access to an allow
list. `impctl config ban` can edit these settings offline. They have no Maximus
equivalent.

Imperator-specific keywords are documented with defaults and examples in
[`docs/configuration.md`](../configuration.md). They are all valid within the
System section and are deliberately new names, so a Maximus configuration keeps
its original meaning.

## Additional recognized spellings

Keyword matching is case-insensitive. This inventory names the parser spellings
that are not always shown as standalone keywords in the detailed references
linked below. Unknown spellings are retained and reported; the listed spellings
are recognized by the structural parser. The detailed pages describe their
section-specific meaning and examples.

| Section or file | Additional recognized spellings |
|---|---|
| Top level | `areafix`, `filedata`, `filedivisionbegin`, `filedivisionend`, `max20area`, `messagedata`, `msgdivisionbegin`, `msgdivisionend` |
| System | `admin`, `areafix`, `ban`, `binkp`, `debug`, `door`, `idle`, `name`, `nodes`, `rlogin`, `ssh`, `task` |
| Ignored System or top-level spellings | `version14`, `version17` |
| Matrix | `address`, `after`, `assume`, `fidouser`, `gate`, `log`, `netinfo`, `nodelist`, `seenby`, `show` |
| Session | `calls`, `chg_charset`, `chg_colour`, `chg_ssh_keys`, `disable`, `filecountlimit`, `fileratio`, `logonbaud`, `mail`, `ratiofree`, `uploadreward`, `user`, `virus`, `xfer` |
| Colors | `popup`, `status`, `wfc` |
| Reader | `max`, `packet`, `work` |
| Access | `key`, `oldpriv`, `reward` |
| Message and file areas | `division`, `filesbbs`, `owner` |
| Menu | `chg_charset`, `chg_colour`, `chg_ssh_keys`, `menucolor`, `menucolour`, `menulength`, `optionwidth`, `silentmenuheader` |

See [access classes](access.md), [areas](areas.md), [menu commands](menu-commands.md),
[transfer configuration](transfer-config.md), [language files](language-files.md),
and [colours](events.md#colorsctl) for section details and examples.
