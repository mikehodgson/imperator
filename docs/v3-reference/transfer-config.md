# Protocols, archivers, and offline-reader settings

**Status: VERIFIED.** Checked by [`transfer.rs`](../../crates/imp-config/tests/transfer.rs) against the shipped control files.

This page covers three small Maximus control files. The parsers live in [`imp-config`](../../crates/imp-config/src/).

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

Maximus accepts at most 16 external protocols. The shipped file has every example commented out.

Maximus expands the `%` codes in `LogFile`, `ControlFile`, and both commands with its general outside-command translator. This is the same translator `Xtern_*` doors use: `%K` is the task number in hex, `%v` is the upload path, `%m`/`%z` is the first file, and so on. On Windows NT, `%P` and `%p` became the connection's OS handle rather than a COM port number. Before a run, Maximus deleted the old log file. It then wrote one `DownloadString`/`UploadString` line per file to the control file (`%s` is the file name). Afterwards it read the log: each line containing the direction's keyword names a file at `FilenameWord`. For `Bi` protocols, whichever keyword comes first decides the direction. Every file found that way counts as transferred. On success, Maximus deleted both files.

**Imperator behaviour:** external protocols are offered alongside the built-in ones. They are parsed into [`ExternalProtocol`](../../crates/imp-config/src/protocols.rs), and the parser warns when a definition can never work:

- it has no `DownloadCmd` or `UploadCmd`;
- it has no `LogFile`, so a transfer can never be confirmed;
- it writes control lines (or is `Type Opus`) but has no `ControlFile`.

[`ExternalTransfer`](../../crates/imp-xfer/src/external.rs) in `imp-xfer` runs a protocol the way Maximus did:

1. It expands the `%` codes in `LogFile`, `ControlFile`, and the command. The transfer codes are `%K`/`%k` (task), `%P`/`%p` (handle), `%v`/`%V` (upload path), `%F`, `%Q`, `%m`/`%z` (first file), `%t` (minutes left), and `%b`/`%W` (speed). Any other code comes from the caller's session.
2. It deletes any old log and writes the control file: one `DownloadString`/`UploadString` line per file (`%s` is the name), after the `Port`/`Baud`/`Time`/`Uploads`/`Downloads` header for `Type Opus`.
3. It runs the command from the system directory with `DSZLOG` set to the log. The file menus resolve the executable through the system resolver, not `PATH`, and expand each argument after tokenization.
4. It reads the log. Only the files the log reports are credited. Both files are deleted when at least one file is reported, and kept for inspection otherwise.

A command containing `%P` or `%p` runs in **socket** mode, and the token expands to an inherited socket handle (Windows) or file descriptor (Linux). In the daemon the program always sees a private Telnet-framed loopback stream: the original Telnet, RLogin or SSH transport remains owned by the daemon.

Any other command runs in **stdio** mode: the caller is bridged to the program's standard input and output as plain 8-bit data, with Telnet framing removed and added by Imperator. A PTY is never used, because transfers need an 8-bit clean channel.

The program is stopped when the caller's time runs out or the caller hangs up. Its standard error is kept for the system log.

`Type Errorlevel` selected the same outside-program exit-and-restart path as `Xtern_Erlvl`; it did not identify files by itself. After resuming, both file menus still read the protocol's log (`max/f_down.c`, `max/f_up.c`, `max/max_prot.c`). Imperator runs the command in place. A zero exit code is required for an `Errorlevel` protocol, but is never a substitute for a file receipt.

The legacy menus write the staged paths (or the receive directory when no name is requested) to the control file. A bidirectional download can report uploads as well as sends. Imperator treats uploads as candidates for its normal staging, scanning, access and accounting checks; it never trusts an external log to make an unoffered file eligible for download credit.

The shared process-launch lock ensures no other child starts while the
protocol socket is inheritable. The file desk uses bounded queues between
the async caller stream and the transfer worker and runs only one external
transfer at a time to protect legacy artifact names such as `%Ksexyz.log`.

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

SEXYZ writes a DSZ-style log, where word 10 counts from the direction letter. It runs in Telnet mode by default. Imperator gives it a Telnet-framed stream on every transport, so this same entry works for Telnet, RLogin, and SSH callers.

## `compress.cfg`

`compress.cfg` is a plain line file, not a SILT control file. `;` starts a comment. Each line is `keyword value`, and the value is the rest of the line.

A line may start with one or more platform words: `DOS`, `OS2`, or `NT`. A line for another platform is skipped. A line for the selected platform has its prefix removed. Imperator applies the `NT` rules by default (`V3Platform`). With these rules, the shipped `PAK` and `ZOO` blocks disappear, and `ARC`, `LH113`, `LHarc`, and `ARJ` have no commands. Add unprefixed or `NT` lines to give them commands.

| Keyword | Meaning |
|---|---|
| `Archiver <name>` | Starts a definition |
| `Extension` | Default extension, such as `ZIP` |
| `Ident offset,hex` | Signature: hex bytes at `offset`. A negative offset counts from the end of the file; `-1` means the last bytes |
| `Add`, `Extract`, `View` | Command templates: `%a` is the archive, `%f` the file list, `%%` a literal `%` |
| `End` | Ends the definition |

Signature detection tries archivers from the last defined to the first, because Maximus kept them in a prepend-built list. The shipped `LH113` and `LHarc` share a signature, so `LHarc` wins.

Maximus stored a signature as a C string, so a `00` byte in `Ident` cut it short. Imperator keeps every byte. Maximus ignored unknown keywords silently; Imperator warns.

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
| `Packet Name` | QWK packet base name; Maximus truncates it to 8 characters (Imperator warns) |
| `Work Directory` | Parent for external archiver scratch space and source of `HELLO`, `NEWS`, `GOODBYE`, `DOOR.ID`, and `BLT-n`. Built-in ZIP and REP import use memory. |
| `Phone Number` | Written to the QWK `CONTROL.DAT`; the rest of the line |
| `Max Messages` | Most messages in one packet; zero or omitted means no count limit, subject to the packet byte limit |
| `App`, `Application` | Ignored (third-party extensions) |

See [QWK and REP](qwk.md#using-offline-mail-in-imperator) for terminal and SFTP usage.
