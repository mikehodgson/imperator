# Compiled display files (MECCA output)

**Status: VERIFIED.** Derived from the Maximus sources and checked by [`mecca.rs`](../../crates/imp-legacy/tests/mecca.rs) against output of the original compiler and by [`interpreter.rs`](../../crates/imp-display/tests/interpreter.rs).

See the [compiled token reference](mecca-tokens.md) for wire encodings
and [AVATAR](avatar.md) for the terminal operations embedded in display files.
See [MECCA sources](mecca-source.md) for compiler usage and parity.

## Display lookup

Maximus looks for `.rbs` in RIP mode, `.gbs` in ANSI mode, then `.bbs` and
the literal filename. Imperator keeps that relative order and checks `.rip`
after `.rbs` for RIP callers, and `.ans` (ANSI) or `.avt` (AVATAR)
after `.bbs`, followed by `.txt` and an extensionless file. For each
candidate it tries `base.<language>.<ext>` before `base.<ext>`. An
explicit extension selects just that format; `.rbs` and `.rip` still
require RIP. A leading `:` selects the MEX hook, not a local program.
Names and case-insensitive matches go through `SysPath`, including remaps
and root checks. Loaded displays are limited to 2 MiB.

## Verification

The fixture suite checks compiler output against the original MECCA tool,
then renders the compiled corpus with scripted input under TTY and ANSI
profiles at different access levels. Screen fingerprints track the Imperator
terminal harness output, including colour attributes, without redistributing
the compiled artwork. They do not model RIP drawing or replace an end-to-end
comparison of Maximus application hooks.
