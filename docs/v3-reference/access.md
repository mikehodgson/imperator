# Privilege levels, classes, and keys

> **Status: UNVERIFIED** — seeded from a source survey. Confirm every offset against fixtures (M0-E02) and set the status to VERIFIED in the PR that proves it.
>
> This page is a clean-room description of the format, written in our own words. Do not paste v3 source here.

v3 pointers: `max/uclass.h`, `ctl/access.ctl`, `max/max_accs.c`.

- Users have a numeric privilege level (`priv`) and keys (bitmask: 1–8, A–X).
- Classes come from `access.ctl`: name, level, per-call and per-day time, download limits, ratio, login file, flags, and so on.
- ACS expressions in the area and menu definitions combine a privilege name or level with `/` key requirements. Document the exact grammar here (M0-E03-S04).
- The compiled ACCESS.DAT (header signature `0x8F7C9321`) is ignored by v4.
