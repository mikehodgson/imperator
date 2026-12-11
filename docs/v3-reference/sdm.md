# *.MSG (SDM / Opus) message base

> **Status: UNVERIFIED** — seeded from a source survey. Confirm every offset against fixtures (M0-E02) and set the status to VERIFIED in the PR that proves it.
>
> This page is a clean-room description of the format, written in our own words. Do not paste v3 source here.

v3 pointers: `max/old_msg.h`, `msgapi/api_sdm.c`.

Each message is a separate `N.MSG` file in the area directory. Each file has a 190-byte FTS-0001-style header (from 36, to 36, subject 72, date 20, times read, dest/orig node, cost, orig/dest net, written and arrived stamps, reply, attr, next reply), followed by NUL-terminated body text with embedded SOH kludges.

Maximus stores the high-water mark in `1.MSG`. List the field offsets here.
