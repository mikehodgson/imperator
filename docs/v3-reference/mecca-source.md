# MECCA source compilation

**Status: VERIFIED.** Checked against byte output of the original Win32 MECCA 3.01 by [`compiler.rs`](../../crates/imp-display/tests/compiler.rs) and [`mecca.rs`](../../crates/imp-tools/tests/mecca.rs).

The Win32 lab MECCA 3.01 tool provides byte vectors for original probes and
the checked-in Maximus sources. The Maximus 3.02 source reference is `util/mecca.c` and
`util/mecca.h`. See [the token reference](mecca-tokens.md) for wire operands.

- Input is DOS text (CP437). Ignore CR bytes, emit CR LF for physical LF,
  and finish at DOS EOF (`1a`). Outside brackets, preserve bytes and case.
- `[[` emits a literal `[`. Inside `[ ... ]`, command and label names
  are case-insensitive and separated by spaces, tabs, newlines, comma, or
  semicolon. `[comment ...]` discards the rest of the bracket. A decimal
  number emits one literal byte. Some verbs emit only a prefix, letting
  the rest of the physical line supply the argument: e.g. `[link]help`.
- `[goto label]` emits `0f 56` then the byte offset in five decimal
  digits. Define targets with `[/label]` or `[label name]`. Newlines and
  compressed runs contribute their encoded sizes. Include files share
  the label address space; `[include relative.inc]` reads relative to the
  source file.
- `.mec` compresses text runs of four or more bytes with `19 byte count`.
  For counts 10, 13 and 26, emit a literal first and compress the
  remaining count. The legacy byte counter wraps for longer runs.
  `.mer` does not use automatic compression. Bracket boundaries also
  break runs. Explicit `[repeat byte count]` is available in both.
- Colour names set a DOS attribute with bit 7 set. `fg` and `bg`
  modify the current attribute; `on` changes the background of the last
  emitted colour. Attributes below `a0` use `16 01 10 (attr | 80)`;
  other attributes use `16 01 (attr - 80)`. Initial colour is gray.
  The standalone `magenta` verb is an exception: its last byte is `05`
  rather than `85`, unlike `[fg magenta]`.
- `[acs expression]` and `[acsfile expression]` emit the corresponding
  access prefix, lowercase expression (commas preserved), and a blank.
  `[hline]` and similar class expressions put the first letter in
  uppercase after the comparator. `[msg_attr flag]` emits `17 0d 42`
  and the uppercase flag. `[menu_cmd command]` emits `17 72` and a
  big-endian operation number; `msg_browse` is `01 a5`.
- `[locate row column]`, `[textsize columns rows]`, and
  `[repeatseq length ... count]` put their numeric operands on the wire
  as bytes.

Run `imp-tools mecca path/to/file.mec` (or `.mer`) to rebuild the display
variants next to the source. It compiles `.bbs` and `.gbs` from `.mec`, and
`.rbs` from `.mer`. If the matching source is missing, its outputs are
left alone. Use `--output` to compile only the named source to one destination.
Includes must remain under the source directory. Unknown directives and
unresolved labels in either source fail before any outputs are written. Numeric
`menu_cmd` operands work even when a command name is not recognized.

The CI test `all_shipped_sources_match_lab_mecca` sorts the filenames
within each of `Hlp`, `Misc`, and `Rip`. Its SHA-256 reference digest
includes each filename, a NUL, and the SHA-256 bytes of the corresponding
Win32 MECCA 3.01 output. This detects a byte difference or missing source
without committing the legacy compilations. Coverage is the checked-in
source corpus, not every optional vendor verb or compiler switch.
