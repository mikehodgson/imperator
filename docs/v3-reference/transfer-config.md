# Protocols, archivers, and offline-reader settings

This page covers three small v3 control files. The parsers live in [`max-config`](../../crates/max-config/src/).

## `protocol.ctl`

`protocol.ctl` defines external transfer programs, one per SILT block:

```text
Protocol DSZ/Moby
    Type            Batch
    LogFile         DSZ%K.Log
    ControlFile     DSZ%K.Ctl
    DownloadCmd     command.com /c rdsz DSZ%K.Log %P %W ha both sz -m -Z @%x:DSZ%K.Ctl
    UploadCmd       command.com /c rdsz DSZ%K.Log %P %W ha both rz %v
    DownloadString  %s
    UploadString
    DownloadKeyword z
    UploadKeyword   Z
    FilenameWord    10
    DescriptWord    0
End Protocol
```

| Keyword | Meaning |
|---|---|
| `Type` | Repeatable: `Batch`, `Bi` (bidirectional), `Opus` (Opus-style control file), `Errorlevel` (the result comes from the exit code) |
| `LogFile`, `ControlFile` | Log and control file names; `%K` is the node number |
| `DownloadCmd`, `UploadCmd` | Command line, taken from the rest of the line |
| `DownloadString`, `UploadString` | Control-file line written per file (`%s` is the file name) |
| `DownloadKeyword`, `UploadKeyword` | Log-line keyword marking a completed transfer; a quoted value keeps its spaces |
| `FilenameWord` | Position of the file name in the log line, counting the keyword as word 0 |
| `DescriptWord` | Word where the upload description starts (to the end of the line), counting the keyword as word 1; `0` means no description |

v3 accepts at most 16 external protocols. The shipped file has every example commented out.

v3 expands the `%` codes in `LogFile`, `ControlFile`, and both commands with its general outside-command translator. This is the same translator `Xtern_*` doors use: `%K` is the task number in hex, `%v` is the upload path, `%m`/`%z` is the first file, and so on. On Windows NT, `%P` and `%p` became the connection's OS handle rather than a COM port number. Before a run, v3 deleted the old log file. It then wrote one `DownloadString`/`UploadString` line per file to the control file (`%s` is the file name). Afterwards it read the log: each line containing the direction's keyword names a file at `FilenameWord`. For `Bi` protocols, whichever keyword comes first decides the direction. Every file found that way counts as transferred. On success, v3 deleted both files.

**v4 behaviour:** external protocols are offered alongside the built-in ones. They are parsed into [`ExternalProtocol`](../../crates/max-config/src/protocols.rs), and the parser warns when a definition can never work:

- it has no `DownloadCmd` or `UploadCmd`;
- it has no `LogFile` and is not `Type Errorlevel`, so a transfer can never be confirmed;
- it writes control lines (or is `Type Opus`) but has no `ControlFile`.

[`ExternalTransfer`](../../crates/max-xfer/src/external.rs) in `max-xfer` runs a protocol the way v3 did:

1. It expands the `%` codes in `LogFile`, `ControlFile`, and the command. The transfer codes are `%K`/`%k` (task), `%P`/`%p` (handle), `%v`/`%V` (upload path), `%F`, `%Q`, `%m`/`%z` (first file), `%t` (minutes left), and `%b`/`%W` (speed). Any other code comes from the caller's session.
2. It deletes any old log and writes the control file: one `DownloadString`/`UploadString` line per file (`%s` is the name), after the `Port`/`Baud`/`Time`/`Uploads`/`Downloads` header for `Type Opus`.
3. It runs the command from the system directory with `DSZLOG` set to the log. A bare program name found in that directory is used before `PATH`.
4. It reads the log. Only the files the log reports are credited. Both files are deleted when at least one file is reported, and kept for inspection otherwise.

A command containing `%P` or `%p` runs in **socket** mode, and the token expands to an inherited socket handle (Windows) or file descriptor (Linux). The program always sees a Telnet-framed stream. A Telnet caller's own socket is handed over directly. RLogin and SSH callers are bridged through a private loopback socket, with Telnet framing added and removed by v4.

Any other command runs in **stdio** mode: the caller is bridged to the program's standard input and output as plain 8-bit data, with Telnet framing removed and added by v4. A PTY is never used, because transfers need an 8-bit clean channel.

The program is stopped when the caller's time runs out or the caller hangs up. Its standard error is kept for the system log.

`Type Errorlevel` protocols ran from a batch file after v3 exited. v4 simply runs the command and waits for it, so the batch file is not needed.

While a socket-mode program starts, the caller's socket is briefly inheritable. Any other program the BBS starts at that moment could inherit it too, so the server must start programs one at a time. That, and offering these protocols in the file menus, is story M10-E01-S05 (REQ-FILE-09).

For example, [SEXYZ](https://www.synchro.net/docs/sexyz.txt) (Synchronet's socket-based X/Y/Zmodem driver) can be set up like this:

```text
Protocol Zmodem (SEXYZ)
    Type            Batch
    LogFile         %Ksexyz.log
    ControlFile     %Ksexyz.lst
    DownloadCmd     sexyz %P sz @%Ksexyz.lst
    UploadCmd       sexyz %P rz %v
    DownloadString  %s
    DownloadKeyword z
    UploadKeyword   Z
    FilenameWord    10
End Protocol
```

SEXYZ writes a DSZ-style log, where word 10 counts from the direction letter. It runs in Telnet mode by default. v4 gives it a Telnet-framed stream on every transport, so this same entry works for Telnet, RLogin, and SSH callers.

## `compress.cfg`

`compress.cfg` is a plain line file, not a SILT control file. `;` starts a comment. Each line is `keyword value`, and the value is the rest of the line.

A line may start with one or more platform words: `DOS`, `OS2`, or `NT`. A line for another platform is skipped. A line for the selected platform has its prefix removed. v4 applies the `NT` rules by default (`V3Platform`). With these rules, the shipped `PAK` and `ZOO` blocks disappear, and `ARC`, `LH113`, `LHarc`, and `ARJ` have no commands. Add unprefixed or `NT` lines to give them commands.

| Keyword | Meaning |
|---|---|
| `Archiver <name>` | Starts a definition |
| `Extension` | Default extension, such as `ZIP` |
| `Ident offset,hex` | Signature: hex bytes at `offset`. A negative offset counts from the end of the file; `-1` means the last bytes |
| `Add`, `Extract`, `View` | Command templates: `%a` is the archive, `%f` the file list, `%%` a literal `%` |
| `End` | Ends the definition |

Signature detection tries archivers from the last defined to the first, because v3 kept them in a prepend-built list. The shipped `LH113` and `LHarc` share a signature, so `LHarc` wins.

v3 stored a signature as a C string, so a `00` byte in `Ident` cut it short. v4 keeps every byte. v3 ignored unknown keywords silently; v4 warns.

## `reader.ctl`

```text
Reader Section
    Archivers       Compress.Cfg
    Packet Name     MAXIMUS
    Work Directory  Olr\
    Phone Number    (123) 456-7890
    Max Messages    1200
End Reader Section
```

| Keyword | Meaning |
|---|---|
| `Archivers` | Archiver definition file, relative to the system directory |
| `Packet Name` | QWK packet base name; v3 truncates it to 8 characters (v4 warns) |
| `Work Directory` | Parent for external archiver scratch space and source of `HELLO`, `NEWS`, `GOODBYE`, `DOOR.ID`, and `BLT-n`. Built-in ZIP and REP import use memory. |
| `Phone Number` | Written to the QWK `CONTROL.DAT`; the rest of the line |
| `Max Messages` | Most messages in one packet; zero or omitted means no count limit, subject to the packet byte limit |
| `App`, `Application` | Ignored (third-party extensions) |

See [QWK and REP](qwk.md#using-offline-mail-in-v4) for terminal and SFTP usage.
