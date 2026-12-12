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

**v4 behaviour:** protocols are parsed and reported, but never run. Each one produces a warning that v4 uses its built-in protocols instead.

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
| `Work Directory` | Scratch directory for building and unpacking packets |
| `Phone Number` | Written to the QWK `CONTROL.DAT`; the rest of the line |
| `Max Messages` | Most messages in one packet |
| `App`, `Application` | Ignored (third-party extensions) |
