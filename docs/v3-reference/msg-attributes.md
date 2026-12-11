# Message attribute bits

> **Status: UNVERIFIED** — seeded from a source survey. Confirm every offset against fixtures (M0-E02) and set the status to VERIFIED in the PR that proves it.
>
> This page is a clean-room description of the format, written in our own words. Do not paste v3 source here.

v3 pointer: `msgapi/msgapi.h`.

| Bit | Name |
|---|---|
| 0x0001 | Private |
| 0x0002 | Crash |
| 0x0004 | Received |
| 0x0008 | Sent |
| 0x0010 | File attach |
| 0x0020 | In transit |
| 0x0040 | Orphan |
| 0x0080 | Kill/sent |
| 0x0100 | Local |
| 0x0200 | Hold |
| 0x0400 | (reserved / XX2) |
| 0x0800 | File request |
| 0x1000 | Return receipt request |
| 0x2000 | Is return receipt |
| 0x4000 | Audit request |
| 0x8000 | File update request |
| 0x10000 | Scanned (Squish) |
| 0x20000 | UID valid |

Verify every name and value against the header.
