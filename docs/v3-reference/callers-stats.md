# Callers, statistics, and the system log

> **Status: UNVERIFIED** — seeded from a source survey. Confirm every offset against fixtures (M0-E02) and set the status to VERIFIED in the PR that proves it.
>
> This page is a clean-room description of the format, written in our own words. Do not paste v3 source here.

v3 pointers: `max/callinfo.h`, `max/max.h` (bbstat), `max/max_v.h` (log format).

- **CALLERS.BBS:** 128-byte records per call (user name, node, login/logoff stamps, flags, and counters such as messages read and written, files transferred, and KB). List the offsets here.
- **BBSTAT??.BBS:** per-node statistics. The width of `time_t` is uncertain (16-bit vs 32-bit builds); verify.
- **LASTUS??.BBS:** a copy of the last user's record, per node.
- **System log line:** a priority character, a space, the 2-digit day, a space, the month abbreviation, a space, `HH:MM:SS`, a space, the task/program id, a space, the message. Example (illustrative): `+ 05 Jan 14:03:22 MAX  Mike Hodgson calling (1st call today)` (two spaces: the tag is `MAX ` with a trailing space). Full details are in [logging.md](logging.md).
