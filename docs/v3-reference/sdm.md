# *.MSG (SDM / Opus) message base

> **Status: VERIFIED** for message files by `crates/imp-legacy/tests/sdm.rs`. It reads an authentic local area in `tests/fixtures/v3/data/dosbox-lab/MSG/SDM/` (two messages written by Maximus 3.01) as well as the synthetic edge cases. In the authentic messages, the ASCII `date` and the binary `date_written` agree to the second. The high-water marker and non-empty last-read files are still checked only against synthetic fixtures: Maximus created the local area's `LASTREAD.BBS` empty and wrote no marker.
>
> This page is a clean-room description of the format, written in our own words. Do not paste Maximus source here.

Maximus pointers: `max/old_msg.h`, `msgapi/api_sdm.c`.

An SDM area is a directory. Each message is a separate file named `<n>.MSG`, where `<n>` is the message number in decimal with no leading zeros. Maximus is case-insensitive about the name, and Imperator is too.

The numbers can have gaps. Maximus renumbers a directory only when the sysop runs a renumber utility.

## Header, 190 bytes

| Offset | Size | Type | Field | Notes |
|---|---|---|---|---|
| 0 | 36 | str | from | |
| 36 | 36 | str | to | |
| 72 | 72 | str | subj | |
| 144 | 20 | str | date | FTS-0001 ASCII date, e.g. `05 Jan 01  14:03:22`; informational |
| 164 | 2 | u16 | times | times read; legacy |
| 166 | 2 | i16 | dest_node | |
| 168 | 2 | i16 | orig_node | |
| 170 | 2 | u16 | cost | |
| 172 | 2 | i16 | orig_net | |
| 174 | 2 | i16 | dest_net | |
| 176 | 4 | stamp | date_written | Opus binary date; see [stamp.md](stamp.md) |
| 180 | 4 | stamp | date_arrived | |
| 184 | 2 | u16 | reply | message number this replies to |
| 186 | 2 | u16 | attr | low 16 bits of the attribute set in [msg-attributes.md](msg-attributes.md) |
| 188 | 2 | u16 | up | message number of the next reply in the thread |

The body starts at offset 190 and continues to end of file:

- Text lines end with CR. A LF may follow and is ignored.
- Kludge lines begin with SOH (0x01) and can appear anywhere.
- The text ends at the first NUL, or at end of file if there is no NUL.

The header has no zone or point fields. Zones and points travel in the `INTL`, `FMPT` and `TOPT` kludges.

## High-water mark (`1.MSG`)

In an echo area, Maximus keeps a marker message in `1.MSG` to record the high-water mark. The marker is recognised by its `from` field, which equals the 18-byte string:

`2D 3D 7C FF 53 71 75 69 73 68 4D 61 69 6C FF 7C 3D 2D`

That is `-=|`, 0xFF, `SquishMail`, 0xFF, `|=-`. The 0xFF bytes stop any caller from logging on with that name.

| Field | Value |
|---|---|
| `to` | the same string as `from` |
| `subj` | the text "High wadda' mark" |
| `attr` | private, received, sent and local |
| `reply` | the high-water message number |

When `1.MSG` is not such a marker, the high-water mark is 0. This is the normal case in a local area: Maximus 3.01 stores the first message in `1.MSG`. Readers must hide the marker message from users and from the message count.

## Last-read

See [user-file.md](user-file.md#last-read-pointers). It holds one u16 message number per user slot, in `LASTREAD.BBS` in the area directory. The file names are matched case-insensitively. Imperator reads slot 0 from the legacy single-user `LASTREAD` file when the area has one, and otherwise from the first `LASTREAD.BBS` entry; slots past the end of the file read as 0.
