# User file: USER.BBS, USER.IDX, last-read

> **Status: UNVERIFIED** — seeded from a source survey. Confirm every offset against fixtures (M0-E02) and set the status to VERIFIED in the PR that proves it.
>
> This page is a clean-room description of the format, written in our own words. Do not paste v3 source here.

v3 pointers: `max/max_u.h` (the record), `slib/userapi.c` (the index and its hash).

## USER.BBS

This is an array of fixed-size records. The record holds a self-describing length field; always use it as the record stride when reading. The expected size is 460 bytes.

| Offset | Size | Field | Notes |
|---|---|---|---|
| 0 | 36 | name | |
| 36 | 36 | city | |
| 72 | 21 | alias | |
| 93 | 15 | phone | |
| 108 | 2 | lastread_ptr | index into the last-read files |
| 112 | 16 | pwd | plaintext, or a 16-byte MD5 digest if BITS_ENCRYPT is set |
| 135 | 1 | bits | 0x40 = password encrypted; 0x80 = RIP |
| 138 | 2 | bits2 | |
| 161 | 1 | struct_len | record length ÷ 20 |
| 196 | 4 | xkeys | key bitmask (keys 1–8, A–X) |
| 404 | 2 | priv | privilege level |

The remaining fields (dates, counters, video, help level, width/length, language, protocol, archiver, time and download counters, msg/file area names, and so on) are to be filled in from `max/max_u.h` during M2-E02-S01, recording each offset here.

Video modes: 0 TTY, 1 ANSI, 2 AVATAR, 3 RIP (verify).

Password hashing: when BITS_ENCRYPT is set, `pwd` holds an unsalted MD5 of the **lower-cased** password. v4 verifies this on first login and then rehashes with argon2id.

## USER.IDX

One 8-byte entry per USER.BBS record, in the same order: a 32-bit hash of the name and a 32-bit hash of the alias. Describe the hash function here in prose before implementing it.

## Last-read

To be documented: the per-area last-read storage for Squish (`.SQL`) and SDM (`LASTREAD.BBS` / `lastread`), indexed by `lastread_ptr`.
