# DOS stamps and FTS-0001 dates

> **Status: VERIFIED.** The binary layout is described by the Maximus stamp header and its conversion routines. The Imperator codec has [unit tests](../../crates/imp-core/src/timestamp.rs), including the synthetic USER.BBS record in `tests/fixtures/v3/synthetic/users/USER.BBS`; authentic stamps are exercised by the [*.MSG reader test](../../crates/imp-legacy/tests/sdm.rs).
>
> This page is a clean-room description of the format and behaviour. Do not paste Maximus source here.

Maximus pointers: `slib/stamp.h`, `slib/cvtdate.c`, `slib/date2bin.c`.

## Binary `stamp_combo`

The value is four bytes: the little-endian date word first, followed by the little-endian time word. It is not the common FAT order of time word followed by date word.

| Word | Bits | Meaning |
|---|---:|---|
| Date | 0–4 | Day of month, 1–31 |
| Date | 5–8 | Month, 1–12 |
| Date | 9–15 | Year minus 1980, 0–127 (1980–2107) |
| Time | 0–4 | Seconds divided by two, 0–29 |
| Time | 5–10 | Minutes, 0–59 |
| Time | 11–15 | Hours, 0–23 |

Zero and invalid field combinations have no usable date. Maximus treats a zero year field as unset, which makes the entire year 1980 (and earlier dates) unrepresentable as a usable timestamp. Encoding has two-second resolution and truncates odd seconds; this range and the all-zero representation are returned as unset instead of valid encodings. The timestamp contains no time-zone offset: Imperator treats decoded values as local civil time, and requires an explicit time-zone name when converting them to a jiff zoned date-time.

Example: 14:03:22 on 5 January 2001 is date word `0x2A25`, time word `0x706B`, bytes `25 2A 6B 70`.

## FTS-0001 ASCII date

The common form is `DD Mon YY  HH:MM:SS`, for example `01 Jan 99  12:34:56`. Month names are the English three-letter abbreviations. Maximus also accepts a weekday before the date, a clock without seconds (seconds become zero), and the numeric form `M/D/YYYY HH:MM:SS`. Whitespace between fields is not significant.

Two-digit years 80–99 mean 1980–1999; 00–79 mean 2000–2079. Four-digit years are used as written. Imperator validates the entire date and clock and returns a parse error for malformed values rather than silently substituting a default date.

## Implementation

`imp_core::timestamp::DosStamp` provides explicit word/byte conversion and jiff civil/zoned conversion. `FtsDate` parses and formats the FTS text form. Tests cover each DOS year, leap/calendar validation through jiff, zero and malformed stamps, odd-second truncation, FTS spacing/legacy variants, and the known timestamp in the synthetic user fixture.
