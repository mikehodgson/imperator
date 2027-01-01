# Maximus reference notes

These pages are clean-room descriptions of Maximus 3.02 file formats and behaviour, written in our own words. Imperator code is implemented from them (see the clean-room rule in [AGENTS.md](../../AGENTS.md)). Each page has a **Status** line:

The project is named Imperator. Maximus names and spellings on these pages are retained when they identify Maximus 3.02 artifacts, behavior, or compatibility interfaces; the product rename does not change those formats or contracts.
The [compatibility inventory](../compatibility.md#retained-maximus-identifiers) records retained names and their reasons. Source comments use product names while literal paths and established identifiers remain unchanged.

**VERIFIED** means the page is checked by tests, or a recorded check, against evidence independent of Imperator: output of a real Maximus, files shipped with Maximus, the Maximus sources, or independent tools and published specifications. Behaviour that only Imperator has is checked by Imperator tests. The status line says which evidence applies and what has not been compared with a running Maximus (see [fixture-generation.md](fixture-generation.md)). A test requires the status on every page.

Conventions: all integers are **little-endian**. Maximus compiles every on-disk structure with 1-byte packing (no padding). The on-disk types are fixed width on every Maximus target: `byte` is 8 bits, `word`/`sword` are 16 bits and `dword`/`sdword` are 32 bits (the typedefs switch C types between 16- and 32-bit compilers to keep these widths). So DOS, OS/2 and Win32 builds write identical layouts unless a page says otherwise. Strings are fixed-size, NUL-padded, CP437.

| Page | Topic |
|---|---|
| [stamp.md](stamp.md) | DOS date/time stamps |
| [timestamps.md](timestamps.md) | DOS stamp and FTS-0001 conversion semantics |
| [install-layout.md](install-layout.md) | Directory layout of an installed Maximus system |
| [config-syntax.md](config-syntax.md) | SILT control-file syntax and include handling |
| [config-keywords.md](config-keywords.md) | `max.ctl` System, Matrix, Session, obsolete, and Imperator keyword inventory |
| [areas.md](areas.md) | Message/file area keywords, divisions, and style/type flags |
| [fixture-generation.md](fixture-generation.md) | How Maximus fixtures are obtained (authentic and synthetic) |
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
| [login.md](login.md) | Caller login sequence |
| [menu-runtime.md](menu-runtime.md) | Menu display, help levels, and command execution |
| [user-commands.md](user-commands.md) | Caller preferences and sysop user editing |
| [mecca-source.md](mecca-source.md) | MECCA source compilation |
| [mecca-tokens.md](mecca-tokens.md) | Compiled MECCA tokens |
| [door-files.md](door-files.md) | External program drop files |
| [dosbox-serial.md](dosbox-serial.md) | DOSBox virtual serial interfaces |
| [zmodem.md](zmodem.md) | Zmodem wire compatibility |
| [mex-language.md](mex-language.md) | MEX source syntax |
| [mex-semantics.md](mex-semantics.md) | MEX source semantics |
| [mex-codegen.md](mex-codegen.md) | MEX compiler output |
| [mex-runtime.md](mex-runtime.md) | Live MEX session execution |
| [mex-scalars.md](mex-scalars.md) | MEX string and clock intrinsics |
| [mex-files.md](mex-files.md) | MEX file intrinsics |
| [mex-terminal.md](mex-terminal.md) | MEX terminal intrinsics |
| [mex-services.md](mex-services.md) | MEX user, area, class, queue, and language services |
| [mex-misc.md](mex-misc.md) | Other MEX imports |
| [mex-corpus.md](mex-corpus.md) | Optional local MEX compatibility corpus |
| [squish-config.md](squish-config.md) | `squish.cfg` |
| [ftn-packets.md](ftn-packets.md) | FTN Type-2 packets |
| [ftn-bundles.md](ftn-bundles.md) | ARCmail bundles |
| [ftn-toss.md](ftn-toss.md) | Inbound FTN mail |
| [ftn-scan.md](ftn-scan.md) | Echomail scan and forwarding |
| [ftn-routing.md](ftn-routing.md) | Netmail routing |
| [bso.md](bso.md) | BinkleyTerm-style outbound |
| [binkp.md](binkp.md) | binkp mail exchange |
| [maxtoss.md](maxtoss.md) | `maxtoss` verbs |
| [echotoss.md](echotoss.md) | `echotoss.log` |
| [areafix.md](areafix.md) | AreaFix link management |
