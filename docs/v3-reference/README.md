# v3 reference notes

These pages are clean-room descriptions of Maximus v3.02 file formats and behaviour, written in our own words. v4 code is implemented from them (see the clean-room rule in [AGENTS.md](../../AGENTS.md)). Each page has a **Status** line:

The project is named Imperator. Maximus names and spellings on these pages are retained when they identify v3.02 artifacts, behavior, or compatibility interfaces; the product rename does not change those formats or contracts.

- **UNVERIFIED**: seeded from a quick source survey. Offsets may be incomplete.
- **SURVEYED**: a complete format or behaviour description derived from v3 headers/source and shipped configuration, and exercised by synthetic fixtures or focused tests. Not yet confirmed against files or runtime behaviour from a real v3 installation (see [fixture-generation.md](fixture-generation.md)).
- **VERIFIED**: proved by fixture tests against authentic v3 output, which the page links to.

Conventions: all integers are **little-endian**. v3 compiles every on-disk structure with 1-byte packing (no padding). The on-disk types are fixed width on every v3 target: `byte` is 8 bits, `word`/`sword` are 16 bits and `dword`/`sdword` are 32 bits (the typedefs switch C types between 16- and 32-bit compilers to keep these widths). So DOS, OS/2 and Win32 builds write identical layouts unless a page says otherwise. Strings are fixed-size, NUL-padded, CP437.

| Page | Topic |
|---|---|
| [stamp.md](stamp.md) | DOS date/time stamps |
| [timestamps.md](timestamps.md) | DOS stamp and FTS-0001 conversion semantics |
| [install-layout.md](install-layout.md) | Directory layout of an installed v3 system |
| [config-syntax.md](config-syntax.md) | SILT control-file syntax and include handling |
| [config-keywords.md](config-keywords.md) | `max.ctl` System, Matrix, Session, obsolete, and v4 keyword inventory |
| [areas.md](areas.md) | Message/file area keywords, divisions, and style/type flags |
| [fixture-generation.md](fixture-generation.md) | How v3 fixtures are obtained (authentic and synthetic) |
| [user-file.md](user-file.md) | USER.BBS, USER.IDX, last-read |
| [message-reading.md](message-reading.md) | Reading, browse, tags, pointers, and date restriction |
| [message-writing.md](message-writing.md) | Message entry, editing, and netmail policy |
| [squish.md](squish.md) | Squish message bases |
| [sdm.md](sdm.md) | *.MSG (Fido/Opus) message bases |
| [msg-attributes.md](msg-attributes.md) | Message attribute bits |
| [file-areas.md](file-areas.md) | FILES.BBS and the FB index files |
| [callers-stats.md](callers-stats.md) | CALLERS.BBS, BBSTAT, LASTUSER |
| [logging.md](logging.md) | System log (MAX.LOG) line format and `Log Mode` |
| [mecca.md](mecca.md) | Compiled display (.BBS) token format |
| [terminal-output.md](terminal-output.md) | TTY, ANSI, and AVATAR output operations |
| [avatar.md](avatar.md) | AVATAR/0 and AVATAR/0+ command table and translation |
| [rip.md](rip.md) | RIPscrip framing, text windows, resets, and detection |
| [mex-vm.md](mex-vm.md) | MEX .VM image format and runtime model |
| [access.md](access.md) | Privilege levels, classes, keys |
| [menu-commands.md](menu-commands.md) | `menus.ctl` settings, option modifiers, and every menu command |
| [language-files.md](language-files.md) | `language.ctl`, MAID `.mad` sources, and compiled `.ltf` tables |
| [transfer-config.md](transfer-config.md) | `protocol.ctl`, `compress.cfg` archivers, and `reader.ctl` |
| [qwk.md](qwk.md) | QWK packet and REP reply records, Zmodem and SFTP workflow |
| [block-modems.md](block-modems.md) | Xmodem and Ymodem packet framing and handshakes |
| [events.md](events.md) | Scheduled `events*.bbs` files and `colors.ctl` attributes |
| [multinode.md](multinode.md) | Who's On, node status, chat, and the replacement for legacy IPC |
| [sysop-console.md](sysop-console.md) | Local operator console and node management |
