# BinkleyTerm-style outbound

**Status: VERIFIED.** The naming rules are checked by [`bso.rs`](../../crates/imp-ftn/tests/bso.rs) with synthetic data; not checked against a running BinkleyTerm.

The configured base directory serves its primary zone. Another zone uses
the same directory name plus a dot and a three-digit hexadecimal zone
suffix (e.g. `outbound.00a` for zone 10). Zones above `fff` cannot use a
three-digit suffix. Set up separate bases for distinct FTN domains.

Within the zone directory, concatenate four hexadecimal digits for the
network and four for the node. For points, use that basename plus `.pnt`
as a subdirectory and eight hexadecimal digits for the point number.
New files use lowercase. Resolve existing names case-insensitively.

| Flavour | Packet | Flow |
|---|---|---|
| Normal | `.out` | `.flo` |
| Crash | `.cut` | `.clo` |
| Hold | `.hut` | `.hlo` |
| Direct | `.dut` | `.dlo` |
| Immediate | `.iut` | `.ilo` |

A flow file lists one local filename per line. An unprefixed entry leaves
the file alone after transfer; `^` deletes it and `#` truncates it.
Mailer-marked `~` lines and blank lines are inactive. Parsing preserves
path spelling and does not touch the files; the mailer applies actions
only after a successful transfer. Resolve a flow path with `SysPath`
before accessing it. Write new entries with CRLF.

To update a destination, atomically create its `.bsy` flag in the same
directory as the packet and flow files. If the flag exists, return busy
without changing the queue. Close and remove the flag only after the
update, never remove a pre-existing flag, and do not steal stale flags.
This assumes cooperating mailers and a spool on a filesystem that
supports exclusive file creation. binkd's `.csy` call flag is separate
from the `.bsy` outbound lock.

References: [BSO layout and flow examples](https://fidopedia.fido.de/index.php?title=Binkley_Style_Outbound)
and [binkd configuration](https://github.com/pgul/binkd/blob/master/binkd.cfg).
