# Squish configuration

**Status: VERIFIED.** Checked by [`squish.rs`](../../crates/imp-config/tests/squish.rs) with synthetic files and a published sample.

`squish.cfg` is a line-oriented, case-insensitive control file. Semicolons
introduce comments. Paths retain their case and DOS separators; file
access goes through `SysPath` relative to the configured system root.
Use path remaps for DOS drive letters on a new host.

The packaged `impcfg` > Mail Networks > Squish configuration edits these statements in
place and validates the complete main file before saving. Comments and
unmodified lines are retained; `AREAS.BBS` and `ROUTE.CFG` remain independent
sidecars.

| Statement | Meaning |
|---|---|
| `Address aka [aka ...]` | First address is the primary one; further addresses are AKAs. |
| `NetFile [NoPkt] [NoArc] [NoEcho] path` | One inbound directory, with optional toss restrictions. |
| `Outbound path [zone]` | BSO base for the specified decimal zone (primary zone if omitted or zero). May repeat. |
| `Origin text` | Default echomail origin. |
| `AreasBBS path`, `Routing path`, `Compress path` | Areas, routing, and archiver control files. |
| `EchoArea`, `NetArea`, `BadArea`, `DupeArea` | Each has `tag path [options and link addresses]`. Default storage is SDM; `-$` selects Squish, `-f` selects SDM, `-0` marks passthrough, and `-p<aka>` changes the area AKA. |
| `Duplicates count`, `DupeCheck [MSGID] [Header]`, `KillDupes`, `DupeLongHeader` | Per-area capacity (default 1000), methods (both by default), discard duplicates, and extended header criteria. |
| `Secure`, `CheckZones`, `SaveControlInfo`, `KillBlank` | Incoming mail and metadata options. |
| `DefaultPacker name`, `Pack name pattern ...`, `Password aka secret` | Archive selection and packet passwords. Passwords are redacted from debug output. |
| `GateRoute flavour hub patterns [Except patterns]`, `ZoneGate hub patterns [Except patterns]` | Gateway and zone-gate routing rules. |

`AREAS.BBS` may start with an `origin!sysop` line. The last `!` separates
the sysop name. Other lines use `path tag [options and link addresses]`.
`#` and `$` prefixes on a path mark passthrough and Squish storage,
respectively, and may be separate words. An echo redeclared in the
sidecar can extend the existing link list and replace its path. An echo
cannot replace a netmail, bad-mail, or duplicate-mail definition.
Compare tags without regard to ASCII case when linking echoes to named
or nested `msgarea.ctl` entries. Do not select arbitrarily among duplicate
tags. Passthrough echoes do not need a local area.

`ROUTE.CFG` separates routing from site configuration. Read `Send`,
`Route`, and `HostRoute` with flavour, optional `File`/`NoArc` modifiers,
a hub (for `Route` and `HostRoute`), and destination masks. `Express`
means `Crash`; `Except` introduces excluded patterns. These rules (and
`GateRoute`/`ZoneGate`) can also be declared inline. The outbound mail
job [uses them in source order](ftn-routing.md), with sidecar rules after
the main file. Other statements (including DOS
commands and routing macros) are not executed or expanded; unsupported
directives and area options produce source-located warnings.

References: Maximus `squish/s_config.c`, `squish/s_abbs.c`, `squish/s_squash.c`,
and the [published legacy Squish sample](https://www.synchro.net/files/main/sbbs_arc/SQUISH.CFG).

Verified with synthetic config and sidecar files plus the published sample
(not bundled here). To verify the sample again, set
`IMP_TEST_SQUISH_CFG` to the downloaded file and run
`cargo test -p imp-config --test squish parses_published_squish_sample -- --ignored`.
