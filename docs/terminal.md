# The terminal layer

The `imp-term` crate turns everything a session shows into bytes for the
caller's terminal, and turns the caller's keystrokes back into keys and
lines. Commands never write escape codes themselves: they describe what to
show, and the session's settings decide how it is encoded.

## Session settings

| Setting | Values | Set by |
|---|---|---|
| Video mode | TTY, ANSI, AVATAR, RIP | The user's `video` setting, offered from capability detection |
| Output charset | CP437, UTF-8 | The user's setting, offered from capability detection |
| Colour depth | 16, 256, 24-bit | Capability detection; the user can change it |
| iCE colour | on or off | Capability detection or SAUCE hints |
| Screen length and width | rows and columns | The user's settings, NAWS, or the cursor-position probe |
| More prompt, tabs, clear screen, hotkeys | on or off | The user's settings |

RIP sessions use ANSI encoding for text, plus the RIP output rules below.

## Text and charsets

All text inside Imperator is Unicode. Display files and Maximus data are CP437 and
are decoded as CP437. Output in CP437 mode is the original bytes;
output in UTF-8 mode is the matching Unicode characters, so box-drawing
characters and block art look the same in a modern terminal. Text that
cannot be shown in CP437 is an error rather than silently replaced.

## Colour model

A colour is one of:

- a **classic** colour, 0–15 in DOS attribute order (0 black, 1 blue,
  2 green, 3 cyan, 4 red, 5 magenta, 6 brown, 7 light grey, then the
  bright versions);
- an **indexed** colour, 0–255 in the xterm palette (16 ANSI colours, a
  6×6×6 colour cube, and a 24-step grey ramp);
- an **RGB** colour, 24 bits.

A style is a foreground, a background, and a blink flag. The classic DOS
attribute byte (used by `colors.ctl`, AVATAR, and Maximus data) converts to a
style without loss.

### Downsampling

The encoder maps every colour to the nearest colour the session can show:

| Session depth | Classic | Indexed | RGB |
|---|---|---|---|
| 24-bit | SGR 30–37, 90–97 / 40–47, 100–107 | `38;5;n` / `48;5;n` | `38;2;r;g;b` / `48;2;r;g;b` |
| 256 | as above | as above | nearest index 16–255 |
| 16 | the DOS attribute | nearest classic colour | nearest classic colour |

AVATAR and TTY always use the 16-colour attribute (TTY sends no colour
at all).

"Nearest" means the smallest squared distance in RGB, with ties going to
the lowest index, so the mapping is the same on every platform. Classic
colours use the standard VGA palette for this. RGB colours are matched
against indexes 16–255 only, because users can redefine 0–15 in their
terminals. Indexed colours 0–15 map straight to the matching classic
colour.

### Backgrounds and iCE colour

A 16-colour session has only eight background colours. A bright
background is reduced to its dim version, as on DOS. In **iCE colour**
mode the terminal shows the blink attribute as a bright background
instead, so Imperator sends bright backgrounds that way and drops real
blinking. 256-colour and 24-bit sessions send bright backgrounds directly
(SGR 100–107).

### Compatibility

At 16 colours, output is byte-for-byte what earlier Imperator builds sent for
the same DOS attribute, and only the SGR parameters that changed are
sent. A classic attribute produces the same bytes at every depth.

## Capability detection

When a caller connects, Imperator sends a short burst of probes and waits for
the replies, for one second at most by default. It uses what the
transport already knows as well: the Telnet terminal type or SSH `TERM`,
the SSH `COLORTERM`, and the window size from Telnet NAWS or the SSH pty
request.

| Probe | What it tells Imperator |
|---|---|
| Cursor position after moving to the far corner (`CSI 6 n`) | The terminal speaks ANSI, and the screen size |
| Cursor position after printing one UTF-8 character | Whether the terminal decodes UTF-8 |
| RIPscrip query (`ESC [ !`, with `Check RIP` enabled) | RIP support and version (`RIPSCRIP015400` is 1.54) |
| CTerm attributes (`CSI < c`) | SyncTERM features: iCE colour, font selection, extended palette |
| Secondary attributes (`CSI > c`) | An xterm-compatible terminal: 256 colours, window title, bracketed paste |
| XTVERSION (`CSI > 0 q`) | The terminal's name; known modern terminals get 24-bit colour, and some get hyperlinks |
| Primary attributes (`CSI c`) | ANSI support; SyncTERM answers with its CTerm version |

Terminals answer in order, so the primary-attributes probe goes last
and its reply ends the wait. A terminal that answers nothing costs
exactly the timeout. Replies are removed from the input, so a caller who
types during detection loses no keys. When `Check RIP` is enabled, the
probe line is cleared before login so ANSI clients such as SyncTERM do not
keep any literal RIP query characters on screen.

The results are defaults: the user can still choose the video mode,
charset, colour depth, and extensions. Detection is conservative, and an
extension is enabled only when the terminal reports it.

## Extensions

`Extensions` holds the optional features a session may use, taken from
detection or the user's settings. Each one sends nothing (or plain text)
unless it is enabled:

| Extension | Sent when enabled | Otherwise |
|---|---|---|
| Font selection | `CSI page ; font SP D` (CTerm) | nothing |
| Window title | `OSC 2 ; title BEL`, control characters removed | nothing |
| Hyperlinks | `OSC 8 ;; url ST text OSC 8 ;; ST` | the text only |
| Bracketed paste | `CSI ? 2004 h` / `l`; the key decoder reports paste start and end | nothing |
| ANSI music | music in display files passes through | removed |

ANSI music is `ESC[M`, `ESC[N`, or `ESC[|` followed by the tune and
ending with 0x0E. Only a sequence that ends with 0x0E on the same line
is treated as music, so the ordinary `ESC[M` (delete line) is kept.

## Paging

The More prompt (`More [Y,n,=]?`) follows the Maximus rules:

- the line counter starts at 1, and the prompt appears when it reaches
  the screen length;
- **Y** or Enter shows the next page, **N** stops the listing, and **=**
  switches to non-stop output for the rest of it;
- long lines count as several screen lines at the user's width, and tabs
  are expanded to 8-column stops when the user's terminal does not
  handle them;
- the prompt is erased after the answer. TTY callers get a carriage
  return and spaces instead of an escape code;
- with hotkeys on, one key answers the prompt; otherwise the user types
  an answer and presses Enter.

## RIPscrip

For a caller using RIP, output passes through a RIP filter before the
pager (see [v3-reference/rip.md](v3-reference/rip.md) for the details):

- a line that starts with `!|`, or contains `^A|` or `^B|`, is a RIP
  line. It is sent unchanged (no wrapping, paging, or charset
  translation) and does not count towards the screen. A backslash at the
  end of a line continues the RIP line on the next one;
- a text window command (`|w`) sets the usable width and length, and the
  More prompt follows it. With window wrap off, long lines are clipped
  rather than counted as several lines;
- a reset (`|*`) restores the full screen. `|e` (erase window) and `|H`
  (home) restart the line count;
- leaving RIP mode or logging off sends a RIP reset;
- buttons and mouse fields send their host commands as ordinary
  keystrokes, so no special input handling is needed;
- commands from RIPscrip 2.x and 3.0 pass through unchanged.

Callers that are not using RIP see no change: RIP-looking text is
treated as ordinary text.

## Input

The key decoder understands the arrow, navigation, and function-key
sequences sent by xterm-style terminals, PuTTY, and ANSI-BBS terminals,
plus Backspace and Delete in both conventions. A lone Escape is reported
after a short timeout (300 ms). The line editor supports insert,
Backspace, Delete, cursor movement, line kill (Ctrl-U, Ctrl-X, Ctrl-Y),
masked input for passwords, and word wrap for the message editors.

## Testing

`imp_term::harness` (enabled in tests, or with the `test-harness`
feature) provides a virtual screen and a scripted session, so any
command can be tested through what the caller would actually see.
## Authoring extended colours

Use the Imperator-only `v4color` keyword with two colour values (foreground
then background). `idx:NN` is an xterm palette index from 0 to 255;
`rgb:RRGGBB` is a six-digit RGB value.

```text
MECCA:      [v4color rgb:028cff idx:236]Welcome
MAID:       greeting= V4COLOR(rgb:028cff,idx:236) "Welcome";
colors.ctl: Status Bar v4color rgb:028cff idx:236
```

In compiled displays and language tables the reserved AVATAR selector
`16 7e` introduces an Imperator style. Its two seven-byte operands are ASCII:
`rRRGGBB` for RGB, `i0000HH` for an indexed colour, or `c00000H` for
a classic DOS colour. This selector has no named Maximus encoding. The
style is converted to the session's colour depth, never forwarded raw.
Legacy colour names and attribute bytes retain their original meaning.

`.ans` files can also use standard SGR indexed and RGB colours. A
trailing SAUCE record and its `COMNT` block are metadata, not content.
For character ANSI art, a SAUCE column count narrower than the terminal
is used for artwork wrapping; iCE and known CTerm font hints are sent
only when the corresponding capability is present.
