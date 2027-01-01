# Terminal output operations

**Status: VERIFIED.** Derived from the Maximus output layer and checked by the unit tests in [`encoder.rs`](../../crates/imp-term/src/encoder.rs) and [`avatar.rs`](../../crates/imp-term/src/avatar.rs); not compared with a running Maximus.

The Maximus output layer consumes text interleaved with display-control bytes. The
user's video mode selects TTY, ANSI, or AVATAR output. Text is normally emitted
as CP437 bytes; the output path preserves the original byte values.

AVATAR/0 uses `0x16` as its introducer. The command byte selects the operation:

| Command | Parameters | Meaning |
|---|---|---|
| `0x01` | one attribute byte | Set foreground, background, and video attributes |
| `0x02` | none | Turn on blink |
| `0x03`–`0x06` | none | Move cursor up, down, left, or right |
| `0x07` | none | Clear from cursor to end of line |
| `0x08` | row, column | Move to a 1-based position |

The attribute byte uses the low nibble for the foreground, the next three bits
for the background, and the high bit for blink. `0x0c` (form feed) clears the
screen. Other AVATAR commands include rectangle operations and repeat encoding;
they are handled by the AVATAR translator rather than this basic output model.

ANSI output translates these operations into SGR, cursor, and clear-screen
sequences. TTY output suppresses video controls and retains printable text.
AVATAR commands in stored display content are interpreted rather than sent as
literal text.

Pointers to the Maximus implementation: `max/max_out.c`, `max/max_outl.c`, and
`max/max_outr.c`. This page describes observable operations; it does not
reproduce the Maximus implementation.
