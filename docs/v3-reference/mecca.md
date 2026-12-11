# Compiled display files (MECCA output)

> **Status: UNVERIFIED** — seeded from a source survey. Confirm every offset against fixtures (M0-E02) and set the status to VERIFIED in the PR that proves it.
>
> This page is a clean-room description of the format, written in our own words. Do not paste v3 source here.

v3 pointers: `util/mecca.c`, `util/mecca.h`, `max/display.c`, `max/disp_*.c`.

Compiled `.BBS` files are byte streams: printable bytes are output as-is (CP437), and control bytes introduce tokens.

- `0x10` (DLE) begins an extended token; the next byte(s) select the operation (colour, cursor, conditional on priv/key/video, user field substitution, menu/file links, more prompt, pause, and so on).
- `0x19` is run-length repeat: the character, then a count.
- AVATAR/0+ (`0x16 …`) sequences are embedded for colour and cursor control.
- `:` at the start of a display-file reference runs a MEX script instead.

Enumerate every token code, its arguments, and its semantics here during M4-E01-S01.
