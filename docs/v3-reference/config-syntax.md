# SILT control-file syntax

**Status: VERIFIED.** Tested against all shipped `.ctl` files in the
[fixture tree](../../tests/fixtures/v3/system), not against a running SILT.

The `maxctl` test target is named for the Maximus `max.ctl` control file it
exercises; Imperator's configuration library is `imp_config`.

References: Maximus `util/s_parse.c`, `util/s_misc.c`, `util/s_menu.c`, `util/silt.c`,
`max/prm.h`, and `ctl/max.ctl`.

- Control files are line-oriented. Spaces and tabs separate tokens. Directive
  and section names are ASCII case-insensitive; values retain their case and
  spelling. Double quotes group text (notably menu labels and paths with
  spaces). Backslashes are literal, not escape characters. Imperator reads
  unmarked files as CP437 and accepts UTF-8 with a BOM.
- `%` and `;` start full-line comments, and `*` banners are ignored. Inline
  `;` at a token boundary and a standalone `%` introduce comments outside
  quotes. Inline comment handling is not uniform across Maximus readers;
  Imperator uses these explicit boundaries so it keeps percent substitutions
  and format strings intact (`%P`, `%x16`, `%C-%D-%Y`).
- `System`, `Equipment`, `Matrix`, `Session`, `Reader`, `Language`, and
  `Color`/`Colour` (including plurals) open singleton-style blocks. `Access`,
  `Menu`, `MsgArea`, `FileArea`, and `Protocol` open named blocks. `End` or
  `End <kind>` closes a block; descriptions like `End Matrix and EchoMail
  Section` are accepted. `Section` is a generic extension block. Area
  division directives are retained for the area parser.
- Top-level `Include` takes one path and inserts its contents at that point.
  SILT recursively opens the indicated file; Imperator resolves bare includes
  against the host system root (by default the directory containing the
  entry control file), via `SysPath`. An explicit resolver can provide
  remaps and additional allowed roots. Includes are checked for cycles on
  the active chain, not globally deduplicated. Relative includes in nested
  files still refer to the system root. The loader does not yet interpret
  `Path System` itself or open runtime data/display references.
- Tokens and diagnostics carry the physical file, one-based line and column.
  Structural failures such as an unterminated quote/block or unreadable
  include are errors. Unknown directive names warn; registered obsolete
  directives report an informational note. Both are reported once per
  keyword (case-insensitive) per load. Recognized directives are retained
  without validating their setting values until the owning parser is added.
  `MaxCtlSettings` now validates System, Matrix, Session, and Imperator-specific
  `max.ctl` directives; other control-file kinds remain structural.
