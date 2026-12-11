# File areas: FILES.BBS and the FB index

> **Status: UNVERIFIED** — seeded from a source survey. Confirm every offset against fixtures (M0-E02) and set the status to VERIFIED in the PR that proves it.
>
> This page is a clean-room description of the format, written in our own words. Do not paste v3 source here.

v3 pointers: `max/fb.h`, `util/fb.c`, `max/max_fbbs.c`.

## FILES.BBS

A text file, one entry per line: the filename, whitespace, then the description. Continuation lines start with whitespace (or a configured continuation character). Lines starting with `-` or other non-filename characters are comments or headers. Optional download counters such as `[nn]` and upload dates may appear; document which conventions v3 recognises.

## FILES.DAT / FILES.IDX / FILES.DMP

These are the indexes built by FB. FIDX is a fixed-size index entry (name and a pointer into FDAT). FDAT holds the per-file record: flags, size, date, times downloaded, uploader, and an offset into FILES.DMP for the description. Flag bits include FF_FILE 0x01 and FF_DLCTR 0x40; list them all here.
