# MEX string and clock intrinsics

Status: VERIFIED by independently assembled VM fixtures in
`crates/imp-session/tests/mex_scalars.rs`.

Scope: M9-E02-S02 / REQ-MEX-02. Observations were recorded before implementation
from `v3/max/mexstr.c`, `mextime.c`, `mexrtl.c`, and the declarations in
`v3/m/max.mh`. Registration spellings were checked in `v3/max/mex.c`.
The supporting DOS stamp conversion in `v3/slib/cvtdate.c`, the default
`Format Date` / `Format Time` settings in `v3/ctl/max.ctl`, and the formatter
in `v3/max/max_misc.c` clarify the time representation. No legacy source,
comments, or implementation algorithms are incorporated into Imperator.

## Calling conventions

`int` / `unsigned int` occupy two little-endian bytes; `long` / `unsigned long`
occupy four; `char` occupies one. Strings are VM byte strings, not Unicode
strings. Indices count bytes starting at **one**, and searches return zero
when no match exists. A `ref int` addresses two writable bytes. `_stamp`
addresses six writable/readable bytes; it is not the four-byte DOS disk stamp.
The host retains no tokenizer state between calls.

| Name | Parameters, in declaration order | Result |
|---|---|---|
| `strlen` | string | unsigned int byte count, including embedded NUL |
| `strtoi`, `strtol` | string | int / long decimal value |
| `itostr`, `ltostr` | int / long | signed decimal string |
| `uitostr`, `ultostr` | unsigned int / unsigned long | unsigned decimal string |
| `strfind` | string haystack, string needle | first substring position |
| `stridx`, `strridx` | string, int start, int character | forward / backward character position |
| `strpad`, `strpadleft` | string, int width, char fill | right / left padded string |
| `substr` | string, int start, int length | selected byte slice |
| `strtok` | string source, string separators, ref int position | next token; updated position |
| `strupper`, `strlower` | string | ASCII case-converted string |
| `strtrim` | string, string removable characters | string stripped at both ends |
| `time` | none | unsigned long Unix seconds |
| `timestamp` | ref `_stamp` | void; current local civil time |
| `stamp_string` | ref `_stamp` | string containing local date and time |
| `stamp_to_long` | ref `_stamp` | unsigned long Unix seconds |
| `long_to_stamp` | long epoch bits, ref `_stamp` | void; local civil time |

Unknown names return `false` without reading arguments. Recognized names return
`true` on success, or a VM error for wrong argument forms, bad references,
allocation failure, or explicitly rejected values. Matching is exact.
`timeon`, `timeleft`, `timeadjust`, and `timeadjustsoft` are session services
and are deliberately not handled here.

## String details and defined boundary behavior

Length, substring, search, and padding preserve embedded NUL and high bytes.
The legacy C-string-facing operations (`strtoi`, `strtol`, `strtok`,
`strupper`, `strlower`, `strtrim`) stop at the first NUL. Case conversion is
locale-independent ASCII; bytes 128–255 remain unchanged.

Decimal input skips ASCII whitespace, accepts one optional sign, and consumes
consecutive decimal digits. Trailing text is ignored; no digits means zero.
Arithmetic wraps to the return width, making overflow deterministic instead
of inheriting a platform C library's undefined overflow.

Substring start zero is an explicit host error. Negative starts clamp to one,
starts past the end produce empty strings, negative lengths produce empty
strings, and excessive lengths stop at the end. Character-search starts use
signed int values: forward search clamps starts below one to one; backward
search starts at the end for nonpositive or oversized starts. The character
is its low byte. Backward search never accesses before the source buffer.
Substring search finds overlapping matches. An empty needle has no position
and returns zero; this defines an otherwise unsafe legacy boundary.

Padding never truncates. Widths zero or above 32768 return the original
string; 32768 is accepted, matching the legacy explicit width ceiling.
Padding can contain NUL. Separators and trim characters are sets of bytes,
not substrings or default whitespace.

Tokenizer position zero starts at one; the stored cursor uses all 16 unsigned
bits, even though its declaration says `int`. Leading separators are
skipped; the token ends immediately before a separator or the end. On a
nonempty remaining suffix, position becomes the one-based index immediately
after the token (the separator is consumed by the next call's leading skip).
When already at or past the terminating position, the result is empty and the
stored position is unchanged. An empty separator set returns the entire
remaining suffix. Source strings are never modified.

## Six-byte local stamp and clock policy

| Offset | Meaning | Valid range |
|---|---|---|
| 0 | day | 1–31, valid for the month |
| 1 | month | 1–12 |
| 2 | year minus 1980 | 0–127 (1980–2107) |
| 3 | hour | 0–23 |
| 4 | minute | 0–59 |
| 5 | **two-second units** | 0–29 |

Despite the short field label in `max.mh`, the last byte contains DOS
two-second units. Encoding rounds odd seconds down. All six bytes are written;
neighboring fields are untouched. A completely zero stamp is unset, not a
calendar date. `stamp_string` returns one separating space for an unset stamp,
as the legacy concatenation of two empty formatted values does.

`time` measures seconds, not milliseconds. Epoch arguments/results preserve
all 32 unsigned bits, including dates after the signed-2038 boundary.
Conversions use the host's local time zone, as legacy local-time conversion
does; Jiff supplies date validation and transition rules. Ambiguous civil
times choose the earlier occurrence; a clock-gap civil time is shifted
forward by the gap. This removes dependence on the legacy process's cached
current daylight-saving flag. Tests derive local expectations without
changing the process time zone.

Malformed civil fields, dates outside the six-byte stamp's 1980–2107 range,
and epochs outside unsigned 32-bit seconds are explicit host errors rather
than unchecked normalization, truncation, or wrapped DOS bitfields. The unset
stamp is invalid for `stamp_to_long`. Pre-1980 epochs cannot produce a
representable stamp and are rejected.

`stamp_string` uses the shipped Maximus default formatting: `Mon-DD-YY HH:MM:SS`,
with English three-letter month names and zero-padded numeric components.
The standalone `invoke(name, call)` dispatch has no board-configuration
formatting hook; custom board `Format Date` / `Format Time` settings are not
applied by this adapter.
