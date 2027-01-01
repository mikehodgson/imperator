# MEX terminal extensions

Include `impv4.mh` after your Maximus `max.mh`. The original Maximus ABI is unchanged;
using an extension on Maximus produces an unresolved intrinsic rather than changing
legacy function meanings. The header ships in the `imp-mex` package's `include`
directory and is available as `imp_mex::V4_HEADER` to installation/compiler tools.

| Intrinsic | Result / arguments |
|---|---|
| `v4_colour_depth()` | unsigned word: 0 for plain text, otherwise 4, 8 or 24 bits |
| `v4_term_capabilities()` | unsigned dword capability mask, below |
| `v4_colour_indexed(foreground, background)` | two unsigned words in 0..255 |
| `v4_colour_rgb(foreground, background)` | two unsigned dwords in 0x000000..0xFFFFFF |
| `v4_colour_reset()` | light-grey foreground on black |

Setters return zero after successful output; invalid components abort the script
with an explicit host error. Colours go through the ordinary AVATAR translator,
so 24-bit colours deterministically downsample to 256 or 16 colours, while plain
text terminals receive no colour escapes. They respect `set_output` like `print`.

Capability-mask bits:

0. ANSI-capable output (including AVATAR translation).
1. RIPscrip.
2. UTF-8.
3. Font selection.
4. Window title.
5. Hyperlinks.
6. Bracketed paste.
7. ANSI music.

These are the active caller's negotiated/user-selected capabilities, not the
capabilities of a sysop's console or assumptions based on the transport.

```c
#include "max.mh"
#include "impv4.mh"

int main()
{
  v4_colour_rgb(0xff0000L, 0x000000L);
  print("X");
  return v4_colour_depth();
}
```

The normal VM tests assert exact output at every depth, invalid components,
capability bits, and output suppression. To additionally check a real legacy
compiler, compile the example as `v4colour.vm`, set `IMP_MEX_COLOUR_VM` to
that local file, and run:

```text
cargo test -p imp-session --test mex_extensions -- --ignored
```

Compiler output is intentionally not committed; the test refuses to run without
the explicitly selected local image.
