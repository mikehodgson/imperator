# DOS date/time stamp (`stamp_combo`)

> **Status: VERIFIED.** Derived from the Maximus headers and exercised by [synthetic fixtures](../../crates/imp-legacy/tests/synthetic_fixtures.rs) and by the [*.MSG reader test](../../crates/imp-legacy/tests/sdm.rs), where stamps in authentic messages agree with their ASCII dates.
>
> This page is a clean-room description of the format, written in our own words. Do not paste Maximus source here.

Maximus pointers: `slib/stamp.h`, `slib/cvtdate.c`.

A stamp is 4 bytes. In every Maximus structure it is stored as the **date** word at offset 0, followed by the **time** word at offset 2, both little-endian. Read as a single little-endian 32-bit value, the date is the low half and the time is the high half.

This is the reverse of the packed DOS `FILETIME` order that `findfirst` and FAT use, where time is low and date is high. Do not reuse a FAT helper without swapping the halves.

Maximus compilers allocate bitfields from the least significant bit, giving:

| Word | Bits | Meaning |
|---|---|---|
| date | 0–4 | day of month (1–31) |
| date | 5–8 | month (1–12) |
| date | 9–15 | year − 1980 (0–127, so 1980–2107) |
| time | 0–4 | seconds ÷ 2 (0–29) |
| time | 5–10 | minutes (0–59) |
| time | 11–15 | hours (0–23) |

## Semantics

- **Zero:** an all-zero stamp means "never" or "unset". Maximus also treats any stamp whose year field is 0 as empty when formatting.
- **Before 1980:** Maximus writes year 0 for any date before 1980, which makes it indistinguishable from "unset".
- **Seconds:** have 2-second resolution. Odd seconds round down.
- **Time zone:**
  - User, file and caller stamps are local time, with no zone stored.
  - Message headers (XMSG, *.MSG) are nominally local time as written by the originating system. XMSG has a separate `utc_ofs` field.
  - Imperator treats every stamp as being in the system's local zone on import.

## Worked example

14:03:22 on 5 January 2001:

- date = (2001 − 1980) << 9 | 1 << 5 | 5 = `0x2A25`
- time = 14 << 11 | 3 << 5 | 11 = `0x706B`
- bytes on disk: `25 2A 6B 70`
