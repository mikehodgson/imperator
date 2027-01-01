# Callers, statistics, and the system log

> **Status: VERIFIED** for CALLERS.BBS, BBSTATnn.BBS and LASTUSnn.BBS by `crates/imp-legacy/tests/callers.rs`. It reads the authentic files in `tests/fixtures/v3/data/dosbox-lab/`: three calls, with node statistics whose `msgs_written` and `lastuser` agree with the log, and a LASTUS01 that matches a USER.BBS record. It also reads the synthetic edge cases. The [system log line format](logging.md) is checked against the Maximus sources only.
>
> This page is a clean-room description of the format, written in our own words. Do not paste Maximus source here.

Maximus pointers: `max/callinfo.h`, `max/max.h` (bbstat), `max/max_v.h` (file names and log format).

## CALLERS.BBS (caller log)

The file is optional, and its path is configured in `max.ctl`. It holds one 128-byte record per call, appended at logoff, with no header.

| Offset | Size | Type | Field | Notes |
|---|---|---|---|---|
| 0 | 36 | str | name | name or alias as shown |
| 36 | 36 | str | city | |
| 72 | 4 | stamp | login | |
| 76 | 4 | stamp | logoff | |
| 80 | 2 | u16 | task | node number |
| 82 | 2 | u16 | flags | see below |
| 84 | 2 | u16 | logon_priv | |
| 86 | 2 | u16 | logoff_priv | |
| 88 | 4 | u32 | logon_xkeys | |
| 92 | 4 | u32 | logoff_xkeys | |
| 96 | 2 | u16 | filesup | |
| 98 | 2 | u16 | filesdn | |
| 100 | 2 | u16 | kbup | |
| 102 | 2 | u16 | kbdn | |
| 104 | 2 | u16 | calls | the user's call count, including this call |
| 106 | 2 | u16 | read | messages read |
| 108 | 2 | u16 | posted | messages posted |
| 110 | 2 | u16 | paged | times the caller paged the sysop |
| 112 | 2 | i16 | added | minutes added during the call |
| 114 | 14 | bytes | reserved | 0 |

Flags:

| Bit | Meaning |
|---|---|
| 0x0001 | lost carrier |
| 0x0002 | ejected |
| 0x0004 | paged after hours |
| 0x0008 | tried to exceed the download limit |
| 0x0010 | subscription expired |
| 0x0020 | hit the time limit |
| 0x0040 | made a "nerd" |
| 0x0080 | barricade password failure |
| 0x8000 | completed logon |

## BBSTATnn.BBS (per-node statistics), 67 bytes

The file is `bbstat<nn>.bbs` in the system directory. `<nn>` is the node number as **two lower-case hex digits**, so node 10 is `bbstat0a.bbs`.

| Offset | Size | Type | Field | Notes |
|---|---|---|---|---|
| 0 | 1 | u8 | version | 1 |
| 1 | 4 | u32 | num_callers | total callers |
| 5 | 4 | u32 | quote_pos | offset into the quotes file |
| 9 | 4 | u32 | msgs_written | |
| 13 | 4 | i32 | online_date | Unix seconds when stats began |
| 17 | 4 | u32 | total_dl | |
| 21 | 4 | u32 | total_ul | |
| 25 | 2 | i16 | today_callers | |
| 27 | 4 | stamp | date | date that `today_callers` applies to |
| 31 | 36 | str | lastuser | name of the last caller |

The `time_t` width question is settled. Every Maximus compiler (Watcom 16- and 32-bit, IBM C Set/2) uses a 32-bit `time_t`, so `online_date` is 4 bytes.

## LASTUSnn.BBS / LASTUSER.BBS

These files hold a copy of one USER.BBS record (460 bytes; see [user-file.md](user-file.md)):

- `lastus<nn>.bbs` is per node, with the same hex `<nn>` convention.
- `lastuser.bbs` is the single-node name.

## System log line

Each line is:

1. a priority character, then a space;
2. the 2-digit day, a space, the month abbreviation, a space, and `HH:MM:SS`, then a space;
3. the task/program id, then a space;
4. the message.

Example (illustrative): `+ 05 Jan 14:03:22 MAX  Mike Hodgson calling (1st call today)`. The two spaces come from the tag `MAX ` and its trailing space. Full details are in [logging.md](logging.md).

## Imperator storage mapping

Imperator keeps this data in SQLite (`crates/imp-store/migrations/0005_callers.sql`, repositories `imp_store::callers` and `imp_store::security`). The importer (M2-E03) maps it as follows.

| Maximus data | Imperator table | Notes |
|---|---|---|
| CALLERS.BBS record | `callers` | One row per call. The 16-bit counters are widened to 32 bits, and `added` to a signed 32-bit `minutes_added`. `task` becomes `node`. Imperator adds `user_id` (set to NULL if the user is deleted), `remote_addr`, and `transport` |
| callinfo flags | `callers.flags` | Every `CALL_*` bit is a `CallerFlags` constant; unknown bits are preserved |
| BBSTATnn.BBS | `node_stats` | One row per node. `online_date` (Unix seconds) becomes the `online_since` timestamp, and `date` becomes the `today` date |
| LASTUSnn.BBS / LASTUSER.BBS | `callers` | The last caller on a node, or on any node, is the newest `callers` row. Imperator does not keep a copy of the user record |
| (none) | `sessions` | Imperator only: who is online on each node |
| (none) | `bans`, `login_failures` | Imperator only: IP/CIDR deny list with optional expiry, and failed logins for rate limiting (REQ-NET-07) |
| (none) | `audit_log` | Imperator only: sysop actions |
