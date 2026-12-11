# Installed v3 system layout

**Status:** VERIFIED against the fixture tree in `tests/fixtures/v3/system/` (layout test in `crates/max-config/tests/fixture_tree.rs`).

v3 pointers: `install/install.c` (directories the installer creates), `ctl/max.ctl` (`Path`, `File`, `Uses`, `Menu Path`, `MessageData`/`FileData`), `ctl/msgarea.ctl`, `ctl/filearea.ctl`, `ctl/reader.ctl`, `util/silt.c` and `util/s_*.c` (files SILT writes).

## Base directory (`Path System`)

The installer asks for one base directory, `C:\Max\` by default, and puts the subdirectories below inside it. The base directory holds:

- The control files: `max.ctl` and the files it `Include`s (`access.ctl`, `colors.ctl`, `reader.ctl`, `language.ctl`, `msgarea.ctl`, `filearea.ctl`, `menus.ctl`, `protocol.ctl`), plus `compress.cfg`, `mexbank.ctl`, `events*.bbs`, `baduser.bbs`, `names.max`, and `tunes.bbs`.
- The files SILT compiles from them: `max.prm` (named after the control file), `colours.dat`, `access.dat`, `marea.dat`/`.idx`, and `farea.dat`/`.idx`. The `MessageData` and `FileData` keywords name the area files, without an extension.
- The runtime data files named by `File Password` (`user.bbs` and `user.idx`), `File Callers` (`callers.bbs`), and `Log File` (`max.log`).

A relative path anywhere in the configuration is relative to `Path System`. So `Misc\Logo` means `C:\Max\Misc\Logo`. A display-file reference has no extension, and Maximus adds `.bbs` (or a graphics-specific variant).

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

v3 ran on case-insensitive filesystems. Configuration and installed names do not agree on case: `max.ctl` says `Misc\Logo`, but the file is `logo.mec` (later `logo.bbs`). v4 must resolve each path component case-insensitively on Linux (see `max-paths`, architecture section 5).
