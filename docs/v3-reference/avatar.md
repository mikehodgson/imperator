# AVATAR/0 and AVATAR/0+ commands

**Status: VERIFIED.** Derived from the Maximus output code and checked by the unit tests in [`avatar.rs`](../../crates/imp-term/src/avatar.rs); not compared with a running Maximus.

Maximus stores colour and cursor control inside language strings, compiled
display files (`*.bbs`), and `*.avt` files as AVATAR commands. The Maximus output
code interprets these bytes and either passes them to AVATAR callers or turns
them into ANSI (or plain text for TTY callers). Imperator does this in
`imp_term::avatar`.

## Introducers

| Byte | Name | Meaning |
|---|---|---|
| `0x0c` | `^L` | Clear the screen. Maximus resets the current attribute afterwards. If the user has turned screen clearing off, Maximus sends CR LF instead. |
| `0x16` | `^V` | Introduces a command; the next byte selects it (see below). |
| `0x19` | `^Y` | Repeat a character: `^Y ch count` sends `ch` `count` times. |

Every other byte is display text (CP437), including CR, LF, TAB, and BEL.

## `^V` command table

Counts given as "n+1" mean the byte on the wire is one less than the number
of rows or columns affected. That is how Maximus interprets them.

| Command | Parameters | Meaning in Maximus |
|---|---|---|
| `^V^A` (`01`) | attr | Set the attribute byte. If attr is `0x10` (DLE), the following byte is taken (with the high bit cleared) as the attribute instead, so that `0x10` itself can be sent. |
| `^V^B` (`02`) | none | Set the blink bit on the current attribute. |
| `^V^C` (`03`) | none | Cursor up one row. |
| `^V^D` (`04`) | none | Cursor down one row. |
| `^V^E` (`05`) | none | Cursor left one column. |
| `^V^F` (`06`) | none | Cursor right one column; TTY callers get a space. |
| `^V^G` (`07`) | none | Clear to end of line. |
| `^V^H` (`08`) | row, col | Move to a 1-based position. TTY callers get CR LF when col is 1, otherwise nothing. |
| `^V^I` (`09`) | none | Insert mode on (AVATAR/0+). Ignored by Maximus. |
| `^V^J` (`0a`) | count, top, left, bottom, right | Scroll an area up (AVATAR/0+). Ignored by Maximus. |
| `^V^K` (`0b`) | count, top, left, bottom, right | Scroll an area down (AVATAR/0+). Ignored by Maximus. |
| `^V^L` (`0c`) | attr, rows, cols | Clear a rectangle at the cursor using attr; rows and cols are n+1. The cursor returns to where it started. |
| `^V^M` (`0d`) | attr, ch, rows, cols | Fill a rectangle at the cursor with ch in attr; rows and cols are n+1. |
| `^V^N` (`0e`) | none | Delete character (AVATAR/0+). Ignored by Maximus. |
| `^V^O` (`0f`) | none | Clear to end of screen. A Maximus macro, not part of AVATAR; Maximus expands it to clear-line commands. |
| `^V^Y` (`19`) | len, bytes…, count | Repeat a pattern: the next `len` bytes (at most 24) are output `count` times. The pattern may itself contain commands. |

## Differences from Maximus in Imperator

- Maximus does not leave command state after `^V^I`, `^V^J`, `^V^K`, and `^V^N`,
  so the following byte is wrongly taken as a new command. Imperator treats `^V^I`
  and `^V^N` as complete with no parameters and skips the five parameter bytes
  of the scroll commands.
- A `^V^Y` pattern that contains another `^V^Y` is not expanded recursively;
  the inner command is dropped.
- `^V^O` sent to an AVATAR caller is passed through unchanged. ANSI callers
  get `ESC[J`.

## Translation in Imperator

| Operation | ANSI | TTY | AVATAR |
|---|---|---|---|
| Attribute | Minimal SGR diff (see [terminal-output.md](terminal-output.md)) | dropped | `^V^A` with DLE escape |
| Cursor moves | `ESC[A` / `B` / `C` / `D` | dropped (right → space) | unchanged |
| Goto | `ESC[r;cH` | CR LF if col is 1 | unchanged |
| Clear/fill area | save cursor, write each row, restore cursor | dropped | unchanged |
| `^L` | `ESC[2J ESC[H` | CR LF | `^L` |
| Bare LF | CR LF | CR LF | LF |

Text bytes are converted to UTF-8 for UTF-8 sessions.
