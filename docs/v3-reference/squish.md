# Squish message base

> **Status: VERIFIED** by `crates/imp-legacy/tests/squish.rs`, which reads the authentic Squish areas in `tests/fixtures/v3/data/dosbox-lab/MSG/` (an echo area with a reply, a private message and two empty areas) as well as the synthetic edge cases. LZSS frames remain unverified: Maximus never wrote them.
>
> This page is a clean-room description of the format, written in our own words. Do not paste Maximus source here.

Maximus pointers: `msgapi/api_sq.h`, `msgapi/sq_*.c`, `msgapi/msgapi.h` (XMSG).

A Squish area is three files sharing a base path:

| File | Holds |
|---|---|
| `<base>.SQD` | the messages |
| `<base>.SQI` | the index |
| `<base>.SQL` | the last-read pointers (see [user-file.md](user-file.md#last-read-pointers)) |

All offsets in these files ("FOFS") are signed 32-bit byte offsets from the start of the `.SQD`. Offset 0 means "no frame".

## .SQD header (SQBASE), 256 bytes at offset 0

| Offset | Size | Type | Field | Notes |
|---|---|---|---|---|
| 0 | 2 | u16 | len | size of this header; 256. Readers must use it to find the first frame region and must not assume 256. |
| 2 | 2 | u16 | reserved | 0 |
| 4 | 4 | u32 | num_msg | number of live messages |
| 8 | 4 | u32 | high_msg | highest message number; equals num_msg |
| 12 | 4 | u32 | skip_msg | when packing by count, keep the first N messages |
| 16 | 4 | u32 | high_water | high-water mark, as a message *number* |
| 20 | 4 | u32 | uid | next UMSGID to assign; starts at 1 |
| 24 | 80 | str | base | base path the area was created with (informational) |
| 104 | 4 | FOFS | begin_frame | first message frame, or 0 |
| 108 | 4 | FOFS | last_frame | last message frame, or 0 |
| 112 | 4 | FOFS | free_frame | first free frame, or 0 |
| 116 | 4 | FOFS | last_free_frame | last free frame, or 0 |
| 120 | 4 | FOFS | end_frame | logical end of file; new frames are appended here |
| 124 | 4 | u32 | max_msg | keep at most this many messages; 0 = unlimited |
| 128 | 2 | u16 | keep_days | keep messages at most this many days; 0 = unlimited |
| 130 | 2 | u16 | sz_sqhdr | frame-header size; 28. Readers must honour it. |
| 132 | 124 | bytes | reserved | zero; preserve |

A freshly created area has every frame pointer 0, `uid = 1`, and `end_frame = 256`. Its `.SQD` file is 256 bytes long and its `.SQI` file is empty.

## Frames

Each message, live or free, occupies one frame. A frame is a frame header (SQHDR) followed by `frame_length` bytes of payload space.

### Frame header (SQHDR), 28 bytes

| Offset | Size | Type | Field | Notes |
|---|---|---|---|---|
| 0 | 4 | u32 | id | always `0xAFAE4453` (bytes `53 44 AE AF`) |
| 4 | 4 | FOFS | next_frame | next frame in this chain, or 0 |
| 8 | 4 | FOFS | prev_frame | previous frame in this chain, or 0 |
| 12 | 4 | u32 | frame_length | payload space reserved after this header |
| 16 | 4 | u32 | msg_length | payload bytes in use: XMSG + control + text |
| 20 | 4 | u32 | clen | control-information bytes |
| 24 | 2 | u16 | frame_type | 0 normal, 1 free, 2 LZSS (never implemented), 3 being updated |
| 26 | 2 | u16 | reserved | 0 |

The earlier survey's "28 vs 32 bytes" question is settled: the header is 28 bytes, and Maximus records that value in `sz_sqhdr`.

### Payload of a normal frame

| Payload offset | Length | Content |
|---|---|---|
| 0 | 238 | XMSG header (below) |
| 238 | `clen` | control information: kludge lines, each starting with SOH (0x01) and with no CR between them. Writers usually count a terminating NUL in `clen`; readers stop at the first NUL. |
| 238 + clen | `msg_length − 238 − clen` | message text. Lines end with CR; usually NUL-terminated. |
| … | `frame_length − msg_length` | slack; contents undefined |

Maximus reuses a free frame when it is large enough, so `frame_length` may exceed `msg_length`.

### Chains

- **Message chain.** Live frames form a doubly linked list from `begin_frame` to `last_frame`. List order is message order, the same as the `.SQI` order.
- **Free chain.** Free frames form a second doubly linked list from `free_frame` to `last_free_frame`.

When a message is deleted:

1. Its frame is unlinked from the message chain.
2. The frame is appended to the tail of the free chain, with `frame_type = 1` and `msg_length = clen = 0`.
3. Its `.SQI` entry is removed.

Free-frame payloads keep whatever bytes they held before.

`end_frame` is the offset just past the last frame. Maximus extends the file by writing one byte at `end_frame + 28 + length − 1`, so the physical file can never be shorter than `end_frame`. It can be longer after a crash.

## .SQI index

The index has no file header. It is an array of 12-byte entries, one per live message, in message order:

| Offset | Size | Type | Field |
|---|---|---|---|
| 0 | 4 | FOFS | frame offset in the `.SQD` |
| 4 | 4 | u32 | UMSGID |
| 8 | 4 | u32 | To-hash |

- **Message numbers** are positions in this array, counting from 1. **UMSGIDs** are stable and strictly increasing through the file.
- **To-hash.** The low 31 bits are the *Maximus hash* of the XMSG `to` field (algorithm in [user-file.md](user-file.md#hash-function)). Bit 31 (`0x80000000`) is set once the message has been received by its addressee.
- **Size.** The entry count should equal `num_msg`. Maximus can grow the file in blocks of 64 entries, so a file may end with unused space (the lab's 3.01 files were exactly `num_msg` entries long). Readers take `num_msg` entries and ignore anything beyond them. If the file holds fewer, Imperator reports it and reads the message chain instead.

## XMSG (message header), 238 bytes

This header is shared by Squish frames and the MsgAPI in-memory form.

| Offset | Size | Type | Field | Notes |
|---|---|---|---|---|
| 0 | 4 | u32 | attr | see [msg-attributes.md](msg-attributes.md) |
| 4 | 36 | str | from | |
| 40 | 36 | str | to | |
| 76 | 72 | str | subj | |
| 148 | 8 | addr | orig | zone, net, node, point as four u16 |
| 156 | 8 | addr | dest | same layout |
| 164 | 4 | stamp | date_written | see [stamp.md](stamp.md) |
| 168 | 4 | stamp | date_arrived | |
| 172 | 2 | i16 | utc_ofs | writer's offset from UTC, minutes |
| 174 | 4 | u32 | replyto | UMSGID of the parent, or 0 |
| 178 | 36 | u32×9 | replies | UMSGIDs of up to nine replies, 0 = empty |
| 214 | 4 | u32 | umsgid | this message's UMSGID; meaningful only if attr has 0x20000 |
| 218 | 20 | str | ftsc_date | FTS-0001 ASCII date, kept for gateways |

## Locking

Maximus locks byte 0 of the `.SQD` while it updates the header.

The importer only reads, and the [migration guide](../migration-guide.md) tells the sysop to stop Maximus first, so it takes no locks. If Maximus is still running and holds the lock, Windows refuses the read; the importer then skips that area and reports it.

## Corruption to tolerate

A reader should handle each of these with a diagnostic rather than a panic:

- a frame whose `id` is not `0xAFAE4453`;
- an offset outside the file;
- a chain with a cycle;
- an `.SQI` entry pointing at a free frame;
- `msg_length` greater than `frame_length`, or `clen` greater than `msg_length − 238`.

## Imperator storage mapping

Imperator keeps messages in SQLite (`crates/imp-store/migrations/0003_messages.sql`, repository `imp_store::messages`). Squish and *.MSG bases are imported (M2-E03); Imperator does not write them.

| Squish data | Imperator column(s) | Notes |
|---|---|---|
| Message number (position) | `messages.number` | Killing a message leaves a gap until the area is renumbered |
| UMSGID | `messages.uid` | Never reused. `msg_areas.next_uid` holds the next one |
| High-water mark | `msg_areas.high_water_uid` | |
| XMSG attr | `attributes` | `Attributes` constants match MsgAPI `MSG*`; unknown bits are preserved |
| from, to, subj, orig, dest | `from_name`, `to_name`, `subject`, `orig_addr`, `dest_addr` | Addresses are stored as text, e.g. `1:234/56.7` |
| date_written, date_arrived | `written_at`, `arrived_at` | |
| utc_ofs | `utc_offset` | Minutes |
| replyto, replies[9] | `reply_to_uid`, `message_replies` | Imperator allows any number of replies |
| ftsc_date | `fts_date` | Kept for faithful re-export |
| Control info | `kludges` | Newline-separated, without the leading `^A` |
| SEEN-BY, PATH | `seen_by`, `path` | Taken from the text and control info |
| Last-read files (SQL/LMR) | `last_read` | Per user and area, both as uids |
