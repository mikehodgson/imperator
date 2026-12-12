# File areas: FILES.BBS and the FB index files

> **Status: SURVEYED.** Derived from the v3 headers and exercised by synthetic fixtures. It has not been checked against authentic v3 output.
>
> This page is a clean-room description of the format, written in our own words. Do not paste v3 source here.

v3 pointers: `max/fb.h`, `util/fb.c`, `max/max_fbbs.c`.

## FILES.BBS

FILES.BBS is a text file with one entry per line:

- **Entries.** A line holds the filename, whitespace, then the description.
- **Continuation lines** start with whitespace, or with the configured continuation character.
- **Comments and headers.** Lines starting with `-` or another character that cannot begin a filename are comments or headers.
- **Download counters.** A leading counter such as `[nn]` may prefix the description. FB strips the counter and sets the `FF_DLCTR` flag.

FILES.BBS remains the editable source of truth. The binary files below are generated from it by the FB utility.

## Generated files

The FB utility writes these into the area's file directory. The base name follows the FILES.BBS name (for example `FILES.DAT`, `FILES.IDX`, `FILES.DMP`).

### FILES.DAT: FDAT records, 64 bytes each, no header

| Offset | Size | Type | Field | Notes |
|---|---|---|---|---|
| 0 | 13 | str | name | 8.3 filename, upper case, NUL-terminated |
| 13 | 1 | u8 | struct_len | record size; 64 |
| 14 | 2 | u16 | flag | FF_* bits (below) |
| 16 | 4 | u32 | acs | `.DMP` offset of an access string, or 0 |
| 20 | 2 | u16 | reserved | 0 |
| 22 | 4 | u32 | times_dl | download count |
| 26 | 4 | stamp | fdate | file's own date |
| 30 | 4 | stamp | udate | upload date |
| 34 | 4 | u32 | fsize | bytes |
| 38 | 4 | u32 | uploader | `.DMP` offset of the uploader's name, or 0 |
| 42 | 4 | u32 | desc | `.DMP` offset of the description; always set |
| 46 | 4 | u32 | path | `.DMP` offset of an explicit path, or 0 (the file is in the area directory) |
| 50 | 4 | u32 | pwd | `.DMP` offset of a password, or 0 |
| 54 | 10 | bytes | reserved | 0 |

FDAT records appear in FILES.BBS order.

### FILES.IDX: FIDX records, 16 bytes each, no header

| Offset | Size | Type | Field | Notes |
|---|---|---|---|---|
| 0 | 12 | bytes | name | 8.3 filename, upper case, NUL-padded **without** a guaranteed terminator |
| 12 | 2 | u16 | anum | area record number in the compiled area file |
| 14 | 2 | u16 | fpos | record index of this file's FDAT |

FB sorts FILES.IDX by a byte-wise comparison of the 12-byte name. The system-wide `MAXFILES.IDX` uses the same record, merged from every area and sorted the same way.

### FILES.DMP: variable-length strings

1. The file starts with three NUL bytes, so that no string ever sits at offset 0 and offset 0 can mean "absent".
2. Each string is a u16 length followed by that many bytes. The length counts the terminating NUL.
3. FB writes each file's strings back to back: the description, then the uploader, path and access string as present.

### Flags (`FDAT.flag`)

| Bit | Name | Meaning |
|---|---|---|
| 0x01 | FF_FILE | entry is a file |
| 0x02 | FF_OFFLINE | listed but not present on disk |
| 0x04 | FF_DELETED | deleted |
| 0x08 | FF_COMMENT | comment line (unused by v3) |
| 0x10 | FF_NOTIME | download does not count against time |
| 0x20 | FF_NOBYTES | download does not count against the byte limit |
| 0x40 | FF_DLCTR | the FILES.BBS line had a download counter |

## v4 storage mapping

v4 keeps file listings in SQLite (`crates/max-store/migrations/0004_files.sql`, repository `max_store::files`). FILES.DAT, FILES.IDX, FILES.DMP, and MAXFILES.IDX have no v4 equivalent; the `files_name` index replaces them.

| v3 data | v4 column(s) | Notes |
|---|---|---|
| FILES.BBS line order | `files.position` | Files and comment lines share one ordered sequence, so a listing can be written back as FILES.BBS |
| Comment/header line | `files.name` NULL, text in `description` | |
| FDAT name | `name` | Case-insensitive. Long names are allowed |
| fsize | `size` | 64-bit |
| fdate, udate | `file_date`, `upload_date` | |
| uploader, desc, path, pwd, acs (FILES.DMP strings) | `uploader`, `description`, `path`, `password`, `access` | Description lines are newline-separated |
| times_dl | `download_count` | |
| flag | `flags` | `FileFlags` constants; unknown bits are preserved |
| MAXFILES.IDX (locate) | `files_name` index | DOS `*`/`?` patterns become `LIKE` patterns; a literal prefix uses the index |
| (none) | `file_queue` | v4 only: each user's queued downloads, in order |
