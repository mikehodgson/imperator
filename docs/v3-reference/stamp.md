# DOS date/time stamp (`stamp_combo`)

> **Status: UNVERIFIED** — seeded from a source survey. Confirm every offset against fixtures (M0-E02) and set the status to VERIFIED in the PR that proves it.
>
> This page is a clean-room description of the format, written in our own words. Do not paste v3 source here.

v3 pointer: `slib/stamp.h`.

A stamp is 4 bytes: a 16-bit **date** word followed by a 16-bit **time** word, both little-endian. (Check whether a given structure stores date-first or time-first; the FTN/MsgAPI usage may differ.)

| Word | Bits | Meaning |
|---|---|---|
| date | 0–4 | day (1–31) |
| date | 5–8 | month (1–12) |
| date | 9–15 | year − 1980 |
| time | 0–4 | seconds ÷ 2 |
| time | 5–10 | minutes |
| time | 11–15 | hours |

An all-zero stamp means "never/unset". Times are local time with no zone information; v4 treats them as the system's local zone on import.
