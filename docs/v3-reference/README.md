# v3 reference notes

These pages are clean-room descriptions of Maximus v3.02 file formats and behaviour, written in our own words. v4 code is implemented from them (see the clean-room rule in [AGENTS.md](../../AGENTS.md)). Each page has a **Status** line: UNVERIFIED (from reading the source) or VERIFIED (proved by fixture tests, which the page links to).

Conventions: all integers are **little-endian**. Sizes assume v3's 16-bit `int` for DOS/OS2 builds, and the 32-bit layouts that SILT/Max wrote on Win32 where they differ (note any difference explicitly). Strings are fixed-size, NUL-padded, CP437.

| Page | Topic |
|---|---|
| [stamp.md](stamp.md) | DOS date/time stamps |
| [install-layout.md](install-layout.md) | Directory layout of an installed v3 system |
| [fixture-generation.md](fixture-generation.md) | How v3 fixtures are obtained (authentic and synthetic) |
| [user-file.md](user-file.md) | USER.BBS, USER.IDX, last-read |
| [squish.md](squish.md) | Squish message bases |
| [sdm.md](sdm.md) | *.MSG (Fido/Opus) message bases |
| [msg-attributes.md](msg-attributes.md) | Message attribute bits |
| [file-areas.md](file-areas.md) | FILES.BBS and the FB index files |
| [callers-stats.md](callers-stats.md) | CALLERS.BBS, BBSTAT, LASTUSER |
| [logging.md](logging.md) | System log (MAX.LOG) line format and `Log Mode` |
| [mecca.md](mecca.md) | Compiled display (.BBS) token format |
| [mex-vm.md](mex-vm.md) | MEX .VM image format and runtime model |
| [access.md](access.md) | Privilege levels, classes, keys |
