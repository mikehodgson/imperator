# QWK and REP packets

References: Maximus `max/qwk.h`, `max/mb_qwk.c`, `max/mb_novl.c`,
`max/mb_qwkup.c`, and `ctl/reader.ctl`.

**Status: VERIFIED.** For QWK output, the golden packet was opened in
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
is the parent of per-node scratch space in Maximus and the source of optional
packet displays, such as `HELLO`, `NEWS`, `GOODBYE`, and `BLT-n`.

A REP archive contains `<BBSID>.MSG`. Its identification record starts
with the BBS ID. A reply uses the same header structure; the number
field carries the destination conference in readers that do not populate
the binary conference field. The parent reference is the original UID.
The uploader's authenticated name and access are authoritative, not
the sender field or message date in the reply file.

Imperator accepts ZIP REP files with the configured ID in both the member
name and the first record. It does not unpack caller files to disk or run
external extractors against them. Netmail replies supply a first body line
of `To: <FTN address>`; the address and credit are checked as in online
posting. Other body lines remain message text, not FTN control records.
Posts with a parent UID require a visible original in the mapped area.

## Using offline mail in Imperator

- **Terminal:** use `Msg_Tag` to tag the areas you want, then choose
  `Tagged`, `New`, and `QWK` in `Msg_Browse`. Start a Zmodem receive in
  your terminal. Send a ZIP `<BBSID>.REP` with `Msg_Upload_QWK`.
- **SFTP:** connect to the SSH listener with your BBS password or
  registered public key, not the guest account. Use a separate
  connection after signing out of the terminal session. Download
  `/qwk/<BBSID>.QWK` for new messages in your tagged areas. Upload a
  ZIP `<BBSID>.REP` to `/qwk/<BBSID>.REP`. The upload is processed
  on close; a failed close may include a count of replies already
  posted, so check that count before retrying. This virtual directory
  does not expose general file areas or host files.

Existing Maximus boards without a `Packet Name` keep the `MAXIMUS` fallback.
Fresh Imperator installations set `Packet Name IMPERATR`, giving callers
`IMPERATR.QWK` / `IMPERATR.REP`. `Packet Name` changes it; use up to eight
ASCII letters, digits, or underscores in a portable filename. ZIP is
built in. If the selected entry from `compress.cfg` is available, its
`Add` command runs from a private per-packet scratch directory under
`Work Directory` (or the system root if unset). Configure your offline
reader to create ZIP replies even if you download a different archive
format. Packets and replies have an 8 MiB byte limit.

Imported `USER.BBS` archiver preferences are converted from Maximus's one-based
index to Imperator's zero-based index; zero remains unset. Existing Imperator
selections, including index zero, remain selected when the database is upgraded.

Download a new Imperator packet before composing replies. The standard imported
Maximus files do not contain a per-caller conference map: `USER.BBS` has no such
field, and `CONTROL.DAT` describes the conferences in an individual packet rather
than a durable caller setting. Imperator cannot safely infer old reply destinations
from area names or ordering. REP records are posted only when their conference
number resolves through that caller's Imperator packet map; otherwise they are
rejected.

Conference numbers persist per caller and are not reassigned when an
area is untagged or removed. Last-read pointers advance only for complete
downloads of contiguous new or all-message selections. Date, search,
personal, and starting-number filters do not advance pointers. A
skipped or incomplete transfer leaves the pointers unchanged.
