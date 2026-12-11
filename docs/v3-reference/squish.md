# Squish message base

> **Status: UNVERIFIED** — seeded from a source survey. Confirm every offset against fixtures (M0-E02) and set the status to VERIFIED in the PR that proves it.
>
> This page is a clean-room description of the format, written in our own words. Do not paste v3 source here.

v3 pointers: `msgapi/api_sq.h`, `msgapi/sq_*.c`, `msgapi/msgapi.h` (XMSG).

An area consists of `<base>.SQD` (data), `<base>.SQI` (index), and `<base>.SQL` (last-read).

## .SQD

- The header (SQBASE) is 256 bytes: the base length, message counts, high-water mark, uid counter, first/last frame offsets, the free chain, the max-messages/keep-days settings, and the base name. List each field here.
- Frames: each message is a frame with an SQHDR (id `0xAFAE4453`; next/prev frame, frame length, message length, control-info length, frame type). The survey reports a 28-byte field sum against a claimed 32 bytes; resolve this with a fixture.
- After the frame header come the XMSG header (see below), the control info (kludges, with SOH (`0x01`)-delimited lines and no CRs), then the body text.

## .SQI

This is an array of 12-byte entries: frame offset (4), umsgid (4), hash (4). The hash is a case-insensitive hash of the To name with the top bit masked off; the top bit flags "received". Describe the algorithm in prose before implementing it.

## .SQL

An array of 32-bit UMSGIDs indexed by the user's lastread_ptr.

## Locking

v3 locks byte 0 of the .SQD. Because the importer is read-only and runs with v3 stopped, it needs no locking; it refuses to run if a lock appears to be held.

## XMSG (message header)

This holds the attributes (32-bit, see [msg-attributes.md](msg-attributes.md)), from/to (36 bytes each), subject (72), origin and destination 4D addresses, written and arrived dates as stamps, the UTC offset, the reply-to and replies[] chains, and the FTS-0001 date string (20). Fill in the offsets from `msgapi/msgapi.h`.
