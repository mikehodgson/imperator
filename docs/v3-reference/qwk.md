# QWK and REP packets

References: v3 `max/qwk.h`, `max/mb_qwk.c`, `max/mb_novl.c`,
`max/mb_qwkup.c`, and `ctl/reader.ctl`.

QWK output status: VERIFIED. The golden packet was opened in
MultiMail/Linux 0.52 (Ubuntu package 0.52-3), which displayed its BBS,
conference, message subject, and both body lines from the ZIP packet.

QWK is an archive of upper-case DOS filenames. `CONTROL.DAT` contains
CRLF-terminated CP437 lines: BBS name, city, phone, sysop, `0 ,BBSID`,
packet date and time (`MM-DD-YYYY,HH:MM:SS`), caller name, optional menu,
two reserved counters, conference count minus one, then two lines per
conference (decimal number and name). The final three lines name the
welcome, news, and goodbye files when included. `DOOR.ID` and bulletins
may also be part of the archive.

`MESSAGES.DAT` opens with one 128-byte identification record. Each
message then starts with a 128-byte header followed by its text in
128-byte, space-padded blocks. `0xE3` denotes a line break. Numeric
ASCII fields are left-aligned and space-padded. Offsets are zero-based:

| Offset | Width | Value |
|---:|---:|---|
| 0 | 1 | Space/public, `-`/read public, `*`/private, `+`/read private |
| 1 | 7 | Immutable area-local message UID (not the displayed number) |
| 8 | 8 | `MM-DD-YY` |
| 16 | 5 | `HH:MM` |
| 21 | 25 | Recipient |
| 46 | 25 | Sender |
| 71 | 25 | Subject |
| 96 | 12 | Password, normally spaces |
| 108 | 8 | Parent message UID, or zero |
| 116 | 6 | Number of 128-byte records including this header |
| 122 | 1 | `0xE1` active, `0xE2` deleted |
| 123 | 2 | Conference number, little-endian |
| 125 | 3 | Reserved |

Each `<conference>.NDX` uses a three-digit decimal filename and records
the one-based offset of each message header in 128-byte units. A record
is four Microsoft Binary Format floating point bytes (low mantissa
first, exponent last, exponent bias 129) and one low conference byte.
`PERSONAL.NDX` uses the same layout for messages addressed to the caller.

`Reader` `Max Messages 0` disables the message-count cap. `Work Directory`
is the parent of per-node scratch space in v3 and the source of optional
packet displays, such as `HELLO`, `NEWS`, `GOODBYE`, and `BLT-n`.

A REP archive contains `<BBSID>.MSG`. Its identification record starts
with the BBS ID. A reply uses the same header structure; the number
field carries the destination conference in readers that do not populate
the binary conference field. The parent reference is the original UID.
The uploader's authenticated name and access are authoritative, not
the sender field or message date in the reply file.

Maximus v4 accepts ZIP REP files with the configured ID in both the member
name and the first record. It does not unpack caller files to disk or run
external extractors against them. Netmail replies supply a first body line
of `To: <FTN address>`; the address and credit are checked as in online
posting. Other body lines remain message text, not FTN control records.
Posts with a parent UID require a visible original in the mapped area.
