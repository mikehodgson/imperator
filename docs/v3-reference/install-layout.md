# Installed Maximus system layout

**Status: VERIFIED** against the fixture tree in `tests/fixtures/v3/system/` (layout test in `crates/imp-config/tests/fixture_tree.rs`).

Maximus pointers: `install/install.c` (directories the installer creates), `ctl/max.ctl` (`Path`, `File`, `Uses`, `Menu Path`, `MessageData`/`FileData`), `ctl/msgarea.ctl`, `ctl/filearea.ctl`, `ctl/reader.ctl`, `util/silt.c` and `util/s_*.c` (files SILT writes).

## Base directory (`Path System`)

The installer asks for one base directory, `C:\Max\` by default, and puts the subdirectories below inside it. The base directory holds:

For moving an existing Maximus system and preserving these paths, see the
[migration guide](../migration-guide.md). For a new Imperator board, see the
[fresh installation guide](../installation-guide.md).

- The control files: `max.ctl` and the files it `Include`s (`access.ctl`, `colors.ctl`, `reader.ctl`, `language.ctl`, `msgarea.ctl`, `filearea.ctl`, `menus.ctl`, `protocol.ctl`), plus `compress.cfg`, `mexbank.ctl`, `events*.bbs`, `baduser.bbs`, `names.max`, and `tunes.bbs`.
- The files SILT compiles from them: `max.prm` (named after the control file), `colours.dat`, `access.dat`, `marea.dat`/`.idx`, and `farea.dat`/`.idx`. The `MessageData` and `FileData` keywords name the area files, without an extension.
- The runtime data files named by `File Password` (`user.bbs` and `user.idx`), `File Callers` (`callers.bbs`), and `Log File` (`max.log`).

A relative path anywhere in the configuration is relative to `Path System`. So `Misc\Logo` means `C:\Max\Misc\Logo`. A display-file reference has no extension, and Maximus adds `.bbs` (or a graphics-specific variant).

## Stock content is part of the install

The DOS release supplies editable MECCA displays and help, English language
source and support headers, `menus.ctl`, RIP artwork, and MEX source and
headers. The stock menus refer to MEX by basename, for example `M\Class`
for access-class information and `M\Stats` for statistics. The installed
`.MNU` menus and `.LTF` language table are build products of SILT and MAID.
Imperator reads the menu and language sources directly, so it does not need to
generate those two binary formats for its own installation. The Imperator
starter screens are original content; they are not copies of Maximus stock screens.

### Stock menu and display entry points

The Maximus 3.02 reference tree contains 77 `.mec`, seven `.mer`, and 25 `.mex`
files. These counts include examples and helper fragments, not just files
run by the default caller menus. The Maximus 3.01 DOS release in the lab has the
same display inventory but does not install every script in the 3.02 tree.

The Maximus menus use `?` for contextual help, `B` for bulletins from the main
menu, `O` for the offline reader, `/` for chat, and `$` for a sysop-only
MEX sample menu. The MEX menu numbers and letters select user and caller
lists, profile edits, sample utilities, access classes, time banking,
chat, and the download queue. The message and file menus use MEX headings
and offer the normal area chooser through MEX for RIP callers. The RIP
variants of the main, message, and file menus are distinct scenes.
These are functional entry points; the original art, text, and scripts
are not specifications for the replacements.

A fresh Imperator install provides counterparts at 71 of 77 MECCA text
paths, 6 of 7 RIP source paths, and 20 of 25 MEX source paths. The
installation test compares its inventory with the reference tree and
checks the compiled outputs. Matching a path does not imply identical
screens or every legacy side effect. For example, the original MEX
directory sample is replaced by the normal access-filtered file-area
listing, the chat sample uses native private chat, and the RIP headings
leave the access-filtered options visible. Additional Imperator commands remain
on the starter menus.

| Stock paths not installed | Fresh-install treatment |
|---|---|
| `M\PStat.mex` | OS/2 process-list sample; the OS/2 `PSTAT` utility is not available on Imperator's supported platforms. |
| `Misc\CallInfo.mec`, `Misc\DoorSys.mec`, `Misc\Dorinfo.mec`, `Misc\WWIV.mec`, `M\Dorinfo.mex`, `Misc\Outside.mec` | Use a configured [native door profile](door-files.md). There are no default DOS door commands, drive letters, serial parameters, or password exports. |
| `Misc\Mexbank.mec`, `Misc\Mexbank.mer`, `M\Mexbank.mex` | No default time bank. Scripts cannot extend Imperator's independent call limits. |
| `M\ForcePwd.mex` | Change passwords via the native account menu; no stock script forces a password change. |
| `M\Regress.mex` | Compiler regression program, not a caller feature. Imperator has its own compiler, VM, and corpus tests. |

### Stock menu commands

The installation test compares every stock menu with the installed one.
A stock `Display_Menu` is met by `Link_Menu` or `Return`. Only these differ:

| Stock menu and command | Fresh-install treatment |
|---|---|
| `EDIT` menu | The editor shows its built-in command list when there is no `Menu EDIT`. |
| `MAIN` `Who_Is_On` | On the chat menu. |
| `MAIN` and `FILE` `Press_Enter` | The starter menus redraw after statistics without pausing. |
| `MESSAGE`, `FILE`, and `CHAT` `Goodbye` | Return to the lobby to sign off. |
| `CHANGE` `Chg_Alias` | Hidden in the stock menu too; a sysop can add it. |
| `SYSOP` `Xtern_Run` | No default OS shell for remote or local callers. |

The stock DOS scan-code aliases, such as Alt and arrow keys, are not copied.

### Other stock assets

| Stock assets | Fresh-install treatment |
|---|---|
| `menus.ctl`, `language.ctl`, `max.ctl`, area, access, and protocol control files | Imperator originals. |
| `english.mad` | Imperator original with the same symbols, numbers, and parameter formats. |
| `english.ltf`, `.lth`, `.lh`, `.mh`, and compiled `.MNU` menus | Build products of MAID and SILT; Imperator reads the sources. |
| MEX headers (`max.mh` and others) | Imperator originals `M\starter.mh` and `M\impv4.mh`. An existing system keeps its own headers. |
| MECCA `.inc` fragments | Only used by stock MECCA sources, which have original replacements. |
| RIP scene files (`Rip\*.rip`, `.j`, `.lst`) and `.icn` icon references | Not supplied; the starter `.mer` screens do not use them. |
| `colors.ctl`, `reader.ctl`, `compress.cfg` | Not installed; built-in defaults apply, and existing files are read. |
| `events00.bbs`, `events01.bbs` | No events are scheduled by default. |
| `tunes.bbs`, `names.max`, `baduser.bbs` | No default tunes or name lists. |
| `mexbank.ctl` | No default time bank. |

The stock `max.ctl` also sets `Uses` screens that the starter file leaves out.
Imperator shows its built-in message for `Filename_Format`. The others
(`Quote`, `TooSlow`, `NoSpace`, `NoMail`, `XferBaud`,
`ReplaceHelp`, `HeaderHelp`, `EntryHelp`, `Shell_Leaving`, `Shell_Returning`,
`Tunes`, and `Barricade`) are never displayed; see the
[compatibility matrix](../compatibility.md). `LocateHelp` is displayed when
the caller requests help at the file locate prompt.

The supplied `MISC\BAD_PWD.MEC` is a retry-exhaustion screen, not the
`Uses BadLogon` file Maximus presents on a later successful call. The Maximus
retry-exhaustion path looks for `bad_pwd` under `Path Misc` (`max/max_log.c`);
the sample screen offers to send an account-recovery note before disconnecting.
Imperator's starter configuration points its failed-login display at an original
`Misc\Bad_Pwd` and directs the caller to contact the operator separately.
It does not ask an unauthenticated caller to submit passwords or personal
information. See [login](login.md) for the retry and authentication behavior.

These are observations about the original release, not files to redistribute.
See [installation requirements](../requirements.md#2-installation-and-upgrade-inst)
for the Imperator 1.0 release content and its verification.

## Subdirectories

| Directory | Set by | Contents |
|---|---|---|
| `Misc\` | `Path Misc` | Display files (`.mec` source, compiled `.bbs`) for logon, new-user, and other `Uses` screens. |
| `Hlp\` | (`Uses ...Help` entries) | Help display files. |
| `Lang\` | `Path Language` | Language sources (`.mad`, `.lh`, `.mh`, `.lth`) and compiled `.ltf` files. |
| `M\` | (MEX references such as `:M\Logo`) | MEX scripts (`.mex`), headers (`.mh`, `.lh`), and compiled `.vm` files. |
| `Rip\` | `RIP Path` | RIP scenes and icons (`.rip`, `.j`, `.mer`). |
| `Menus\` | `Menu Path` | Compiled menus (`.mnu`) written by SILT from `menus.ctl`. |
| `Temp\` | `Path Temp` | Scratch files. |
| `IPC\` | `Path IPC` | Inter-node files (multi-line systems). Imperator replaces these with in-process channels. |
| `Stage\` | `Stage Path` | Copies of files from slow (CD-ROM) areas before download. |
| `Olr\` | `Work Directory` in `reader.ctl` | Off-line reader (QWK) packet work area. |
| `Msg\Private`, `Msg\Public`, `Msg\Muffin`, `Msg\Net` | `Path` lines in `msgarea.ctl` | The sample message areas. |
| `File\Uncheck`, `File\NewUp`, `File\Util`, `File\Max` | `Download`/`Upload` in `filearea.ctl` | The sample file areas. |

## Case

Maximus ran on case-insensitive filesystems. Configuration and installed names do not agree on case: `max.ctl` says `Misc\Logo`, but the file is `logo.mec` (later `logo.bbs`). Imperator must resolve each path component case-insensitively on Linux (see `imp-paths`, architecture section 5).

## Product naming

Imperator uses `imp` for its tools and retains Maximus filenames and layouts
where needed to read existing systems. See the [migration guide](../migration-guide.md)
for the upgrade and data-preservation workflow.

Fresh native installations use `%ProgramFiles%\Imperator\Board` on Windows
and `/var/lib/imperator` on Linux. An in-place upgrade continues to use the
existing Maximus system directory and its compatibility filenames; it does not
move the board into either fresh-install location.
