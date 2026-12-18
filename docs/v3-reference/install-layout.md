# Installed v3 system layout

**Status:** VERIFIED against the fixture tree in `tests/fixtures/v3/system/` (layout test in `crates/imp-config/tests/fixture_tree.rs`).

v3 pointers: `install/install.c` (directories the installer creates), `ctl/max.ctl` (`Path`, `File`, `Uses`, `Menu Path`, `MessageData`/`FileData`), `ctl/msgarea.ctl`, `ctl/filearea.ctl`, `ctl/reader.ctl`, `util/silt.c` and `util/s_*.c` (files SILT writes).

## Base directory (`Path System`)

The installer asks for one base directory, `C:\Max\` by default, and puts the subdirectories below inside it. The base directory holds:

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
v4 reads the menu and language sources directly, so it does not need to
generate those two binary formats for its own installation. The Imperator
starter screens are original content; they are not copies of v3 stock screens.

The supplied `MISC\BAD_PWD.MEC` is a retry-exhaustion screen, not the
`Uses BadLogon` file v3 presents on a later successful call. The v3
retry-exhaustion path looks for `bad_pwd` under `Path Misc` (`max/max_log.c`);
the sample screen offers to send an account-recovery note before disconnecting.
v4's starter configuration points its failed-login display at an original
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
| `IPC\` | `Path IPC` | Inter-node files (multi-line systems). v4 replaces these with in-process channels. |
| `Stage\` | `Stage Path` | Copies of files from slow (CD-ROM) areas before download. |
| `Olr\` | `Work Directory` in `reader.ctl` | Off-line reader (QWK) packet work area. |
| `Msg\Private`, `Msg\Public`, `Msg\Muffin`, `Msg\Net` | `Path` lines in `msgarea.ctl` | The sample message areas. |
| `File\Uncheck`, `File\NewUp`, `File\Util`, `File\Max` | `Download`/`Upload` in `filearea.ctl` | The sample file areas. |

## Case

v3 ran on case-insensitive filesystems. Configuration and installed names do not agree on case: `max.ctl` says `Misc\Logo`, but the file is `logo.mec` (later `logo.bbs`). v4 must resolve each path component case-insensitively on Linux (see `imp-paths`, architecture section 5).
