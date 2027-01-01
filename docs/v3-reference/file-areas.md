# File areas: FILES.BBS and the FB index files

> **Status: VERIFIED** by `crates/imp-legacy/tests/files.rs`. It reads the authentic FB output in `tests/fixtures/v3/data/dosbox-lab/FILE/UTIL/` and `MAXFILES.IDX`, and the synthetic area (switches, counters, continuation lines, explicit paths, CP437). It checks that the FILES.BBS rules below reproduce what FB stored in FILES.DAT.
>
> This page is a clean-room description of the format, written in our own words. Do not paste Maximus source here.

Maximus pointers: `max/fb.h`, `util/fb.c`, `max/max_fbbs.c`.

## FILES.BBS

FILES.BBS is a CP437 text file. FB reads it one line at a time, using these rules:

- **Comments and headers.** A line is a comment when its first byte is a space or a control character, `-`, or a byte of 127 or above. Comment lines are kept in order but produce no record.
- **Entries.** Any other line is an entry. The first word (up to a space or tab) is the filename. The description starts at the next non-blank character.
- **Explicit paths.** If the filename contains `/` or `\`, everything up to and including the last separator is the file's directory, stored in the DMP `path` string. The rest is the name.
- **Name length.** FB keeps at most 12 characters of the name and upper-cases them.
- **Continuation lines.** A line continues the previous entry when both of these hold:
  - It starts with whitespace or `+`.
  - Its first non-blank character is `|` or `+`.

  FB drops that marker and appends the rest of the line to the description. If the marker is followed by a non-blank character, FB inserts a single space first. Indented lines without a marker are ordinary comments. A `|` line with no leading blank starts a new entry named after its first word.
- **Switches.** A description starting with `/` may carry `t` (sets `FF_NOTIME`) and `b` (sets `FF_NOBYTES`), in either case and in any order. FB removes the switches and the blanks after them. The area-wide "free time" and "free size" settings set the same flags.
- **Download counters.** After any switches, a counter is a `(`, `[` or `<`, then blanks and digits, then the matching `)`, `]` or `>`. FB reads the first run of digits as `times_dl` (0 if there are none) and removes the counter and the blanks after it. It sets `FF_DLCTR` so the counter can be written back. Anything else in the brackets means the text is not a counter and stays in the description.
- **Fields FB does not take from FILES.BBS.** The uploader is never read from FILES.BBS; it comes from upload records. `FF_OFFLINE` is set when the file is missing from disk, and size and dates also come from the disk.
- **Import limitation.** Imperator does not strip list-date columns from
  FILES.BBS descriptions during import. Its SQLite catalogue can hold size
  and date separately, and the caller-facing `DateList` layout uses those
  fields when available.

In Maximus, FILES.BBS is the editable source of truth; the FB utility generates the
binary files below from it. In Imperator, [SQLite is authoritative](../decisions/0013-file-catalog-authority.md).
See [catalogue maintenance](../configuration.md#maintain-file-catalogues) for explicit import and export.

## Caller file desk

References: Maximus `max/f_area.c`, `max/f_titles.c`, `max/f_raw.c`,
`max/f_locate.c`, `max/f_misc.c`, `max/max_fbbs.c`, and `max/f_con.c`.

The `Format FileFormat` setting describes an area-selector row, not a file
title. In `max/max_cust.c`, `#` denotes the qualified area name, `a` the
name within the current division, `d` its parent division, `n` its
description, and `p` or `l` its download path. A decimal width pads a
field, a leading minus aligns it left, and a precision limits its length.
`%x` followed by two hexadecimal digits emits a byte. `%Nc` counts rows
modulo N and suppresses the next substitution until the Nth row; the
sample's `%2c%x0a` therefore places two entries on each line. These
format strings are separate from `Uses Filename_Format` help.
Imperator supports these row fields, widths, precisions, row counting, and
AVATAR attribute changes. Other embedded display commands and `%f` display
file inclusions are not interpreted in selector rows.

- The area list follows the configured divisions and applies area access
  before presenting their entries. Hidden areas do not appear in ordinary
  lists. A direct selection can still name a hidden area if access permits.
- Titles follow catalogue order. Names occupy a 12-column field; the dated
  layout adds a seven-column size, the file date, and a new-file marker.
  An unavailable file shows `offline` instead of its size and date. A
  stored counter (including an explicitly stored zero) precedes the
  description in brackets. Descriptions wrap at screen width and continue
  under the description column.
- Raw mode lists the download directory rather than the catalogue and accepts
  a filename mask (blank means `*.*`). It shows directories, sizes, and
  modification dates separately from titles and retains the area boundary.
- A new-file scan uses the upload date and skips areas marked `NoNew` or
  excluded from global indexing. The account remembers the last scan time.
  Imperator updates it after a completed scan so cancelling does not lose results,
  and uses the file date if no upload date is known.
- `File_Contents` lists members without extracting the archive. In Maximus
  `Uses Filename_Format` names the help display for the filename prompt
  in the upload flow, not the format for catalogue rows. Imperator also makes
  this display available with `?` at file-desk filename and mask prompts.
- Maximus locate checks the filename and description across accessible indexed
  areas. Imperator accepts a case-insensitive substring or a DOS `*`/`?` mask
  and suppresses hidden, non-indexed, or ACS-restricted results.
- The Maximus sample in `tests/fixtures/v3/system/max.ctl` specifies
  `Uses LocateHelp` for help in the locate command. Imperator displays it
  for a standalone `?` at the locate prompt, then returns to the prompt.
- Maximus type limits callers to the current area and refuses binary data.
  Imperator requires an available catalogue entry the caller can access; files
  with a download password are not previewed. `File_Type` is accepted as
  an alias for `File_View`. Text is paged as UTF-8 or CP437 with terminal
  commands disabled. Archive listings use built-in ZIP or a configured
  `View` command with a private staged copy and bounded output.
- Maximus `File_Tag` keeps a queue across area changes during the call. See
  `max/f_tag.c`, `max/f_queue.c`, and `max/f_intrin.c`. Callers can add,
  list, delete by number or range, and clear the queue. Maximus estimates
  transfer time using the connection baud rate and selected protocol.
  Imperator keeps up to 100 entries per session, checks availability again when
  listing, and estimates time at an illustrative 3,840 bytes/s (Maximus's
  local-mode baseline), not the current network speed. Missing or newly
  restricted entries remain removable but do not contribute to the total.
  `File_Download` prompts for one or more names, accepts names in its menu
  argument, or accepts `queue` to send the available tagged files across
  accessible areas. The caller's selected Xmodem, Ymodem, or Zmodem protocol
  is used (when no preference is set, the caller is prompted). The daily
  `FileLimit` (KB), optional Imperator `FileCountLimit`, and download ratio are checked
  before transfer. As in Maximus, `RatioFree` is a floor for the allowed lifetime
  downloads, not an amount added on top of the uploaded KB times `FileRatio`.
  `FreeSize` areas and `FF_NOBYTES` files bypass the byte limits, but still
  count as files. Successful transfers update per-file download counts
  and the caller's lifetime and daily KB/file counters.

- `File_Upload` receives one Xmodem file, a Ymodem batch, or one Zmodem file
  into a private staging directory under the active area's configured upload
  path. A catalogue duplicate in any area is rejected before publication.
  ZIP uploads use a bounded in-memory `FILE_ID.DIZ` description; other archive
  formats may use the configured `Extract` command, and files without a usable
  description prompt the caller. `Upload Check Virus <command>` runs against
  the staged payload before it is published. A missing, timed-out, or
  unsuccessful hook preserves the hidden staging directory for manual review.
  Successful uploads update the catalogue, caller upload counters, and the
  configured upload time reward.

- `File_Kill`, `File_Hurl`, and `File_Override` are sysop-only. Each operation
  rechecks the active account's sysop privilege before changing data. `File_Kill`
  removes the catalogue entry and its on-disk file; `File_Hurl` moves a catalogue
  entry and, when present, its file to another accessible area's download
  directory without overwriting an existing file; `File_Override` changes the
  catalogue entry's explicit directory after verifying that the named file
  exists there. All paths are resolved through `SysPath`. Each successful
  operation records an audit entry in the same transaction as its catalogue
  change.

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
| 0x08 | FF_COMMENT | comment line (unused by Maximus) |
| 0x10 | FF_NOTIME | download does not count against time |
| 0x20 | FF_NOBYTES | download does not count against the byte limit |
| 0x40 | FF_DLCTR | the FILES.BBS line had a download counter |

## Imperator storage mapping

Imperator keeps file listings in SQLite (`crates/imp-store/migrations/0004_files.sql`, repository `imp_store::files`). FILES.DAT, FILES.IDX, FILES.DMP, and MAXFILES.IDX have no Imperator equivalent; the `files_name` index replaces them.

| Maximus data | Imperator column(s) | Notes |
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
| (none) | `file_queue` | Storage API for per-account queues; `File_Tag` keeps its queue in memory for the current call |
