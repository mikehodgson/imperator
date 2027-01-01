# Message attribute bits

> **Status: VERIFIED.** Derived from the Maximus headers and exercised by the [Squish](../../crates/imp-legacy/tests/squish.rs) and [*.MSG](../../crates/imp-legacy/tests/sdm.rs) reader tests, which include authentic message files. Not every bit occurs in those files.
>
> This page is a clean-room description of the format, written in our own words. Do not paste Maximus source here.

Maximus pointer: `msgapi/msgapi.h`.

XMSG (Squish) stores the attributes as a u32. *.MSG stores only the low 16 bits.

| Bit | Name | Meaning |
|---|---|---|
| 0x0001 | Private | readable only by sender and addressee |
| 0x0002 | Crash | send directly, high priority |
| 0x0004 | Received | read by the addressee |
| 0x0008 | Sent | exported or sent by the mailer |
| 0x0010 | File attach | subject names files to send |
| 0x0020 | In transit | forwarded message |
| 0x0040 | Orphan | destination unknown |
| 0x0080 | Kill/sent | delete after sending |
| 0x0100 | Local | written on this system |
| 0x0200 | Hold | hold for pickup |
| 0x0400 | reserved | unused (XX2) |
| 0x0800 | File request | |
| 0x1000 | Return receipt request | |
| 0x2000 | Is return receipt | |
| 0x4000 | Audit request | |
| 0x8000 | File update request | |
| 0x0001_0000 | Scanned | Squish only: already exported to the network |
| 0x0002_0000 | UID valid | Squish only: XMSG `umsgid` holds this message's UMSGID |

Unknown high bits must be preserved on rewrite.
