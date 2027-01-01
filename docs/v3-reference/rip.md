# RIPscrip

**Status: VERIFIED.** Derived from the Maximus sources and checked by the unit tests in [`rip.rs`](../../crates/imp-term/src/rip.rs); not checked with a RIP terminal program.

This page describes how Maximus handled RIPscrip 1.54 output, how Imperator behaves,
and where they differ. It is written from the Maximus behaviour, not copied
from its sources.

## Framing

RIP commands travel inside ordinary text. A RIP line starts with a
lead-in:

- `!` as the first character of a line, or
- `^A` (0x01) or `^B` (0x02) anywhere in a line,

followed immediately by `|`. The line holds one or more commands, each
starting with `|`, and ends at the next line end (LF, CR LF, or a lone
CR). A `!` or `^A` that is not followed by `|` is ordinary text.

In RIPscrip 1.54 a backslash escapes the next character. A backslash
just before the line end continues the command on the next line, and
`\|`, `\!`, and `\\` stand for the literal characters inside text
arguments. Maximus did not handle continuations; Imperator does.

Commands are a letter (level 0) or a digit and letter (level 1 and up,
for example `|1K`), followed by fixed-width arguments.

## MegaNums

Numeric arguments are *MegaNums*: base-36 digits using `0`–`9` then
`A`–`Z` (lower case is accepted too). A two-digit MegaNum is
`36 × first + second`, so `00` is 0, `0Z` is 35, `10` is 36, and `ZZ`
is 1295.

Maximus's helper for two-digit arguments multiplied the first digit by 37
instead of 36, so its idea of a window size was wrong whenever a
coordinate was 36 or more. Imperator uses the correct value.

## Commands that affect the BBS

Most RIP commands only draw. The BBS tracks a few because they change
what counts as the screen:

| Command | Arguments | Effect on the BBS |
|---|---|---|
| `\|w` text window | x0:2 y0:2 x1:2 y1:2 wrap:1 font:1 | The usable text area becomes columns x0–x1 and rows y0–y1 (inclusive). If the size changed, the line and column counts restart. `wrap` 0 means long lines are clipped at the right edge instead of wrapping. |
| `\|*` reset windows | none | Back to the full screen, wrap on, default font; counts restart and the current colour is forgotten. |
| `\|e` erase window | none | The window is cleared: counts restart and the current colour is forgotten. |
| `\|H` home | none | Cursor to the window's top left: counts restart. |

Example: `|w0000271710` is a window from (0,0) to (79,43) with wrap on
and font 0, which is 80 columns by 44 rows.

Maximus computed the window size as `x1 - x0` by `y1 - y0`, one less than the
inclusive size in each direction. Imperator uses the inclusive size.

## Line counting

Characters on a RIP line are never counted as columns, and the line end
that finishes a RIP line does not count as a screen line, so RIP output
never triggers a More prompt or a wrap. RIP lines are also never
charset-translated.

## Resets

Maximus sends a reset (`\r!|*` followed by a line end) when a caller turns
RIP off and when a menu option asks for a reset. Clearing the screen
for a RIP caller sends an extra carriage return first so that any RIP
line in progress is ended. Imperator also resets when a RIP caller logs off.

## Detection

Maximus detected RIP at login by sending a RIP level-1 *file query* for an
icon that does not exist, then waiting about two seconds for the
terminal to answer `0` or `1`; any other input was discarded.

Imperator instead sends the standard RIPscrip query `ESC[!`, which a RIP
terminal answers with `RIPSCRIP` and six digits (version and vendor).
It is sent as part of the general capability probe, so it costs no extra
time, and other input is kept. Callers can still choose RIP themselves.

## Input from RIP terminals

Buttons and mouse fields send their *host command* text when clicked.
This arrives as ordinary keystrokes, so menus and prompts handle it with
no special code.

## Later versions

RIPscrip 2.x and 3.0 add commands, but they use the same framing. The
BBS passes them through unchanged; only the four commands above change
its state.

## Icon and scene delivery

In Maximus, explicit MECCA commands queued icons or scenes from `RIP Path`
for the current RIP caller. The BBS sent the mode-02 file query
`!|1F020000<filename>`. The client replied `0` for a cache miss or
`1.<decimal byte count>` for a hit, terminated by CR (SyncTERM uses
CRLF). A different size counted as a miss. Maximus sent the missing files
in one Zmodem batch using RIP block mode; it did not charge the caller's
file download quota. See `v3/max/max_rip.c` and `v3/max/disp_max.c`.

Imperator automatically checks `|1I` (load icon) and `|1R` (play scene)
references in raw RIP artwork and in the displayed text of compiled
artwork. Configure `RIP Path <directory>` in the `Session` section.
The server looks for portable basenames directly in that directory.
It handles at most 32 assets per batch, up to 8 MiB per file and 32 MiB
total. It sends confirmed misses and stale files in a single Zmodem
batch before outputting the references. A verified hit or a completed
batch is remembered by filename for the rest of that connection.
If the terminal does not answer or sends an invalid reply, the server
logs the problem and continues with the artwork without starting a
transfer on an unconfirmed reply. This does not inspect the contents
of a cached scene recursively or execute Maximus's explicit MECCA
send, playback, or RIP-path override commands.

## Pre-login session

With `Check RIP` in the `Session` section, `impd` sends a bounded
`ESC [ !` probe. A validated version reply triggers the RIP offer;
Enter or `Y` enables it, while `N` or Esc leaves the session in text
mode. Silent or non-RIP terminals get no RIP artwork or reset. Without
`Check RIP`, the session sends no RIP probe either.

The configured `Uses Logo` reference uses ordinary display resolution,
including `.rbs`/`.rip` and the default language tag. The default
language can provide a RIP alternate for `press_enter_s`. The client
itself translates a mouse or button host string into input bytes; Maximus
feeds those bytes to its normal key decoder. Before a graceful logoff,
the session sends a RIP reset if RIP was active. Account-specific choices
and menus are handled in later login and menu work.
