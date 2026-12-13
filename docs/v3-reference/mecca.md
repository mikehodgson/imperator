# Compiled display files (MECCA output)

See the [compiled token reference](mecca-tokens.md) for wire encodings
and [AVATAR](avatar.md) for the terminal operations embedded in display files.
See [MECCA sources](mecca-source.md) for compiler usage and parity.

## Display lookup

v3 looks for `.rbs` in RIP mode, `.gbs` in ANSI mode, then `.bbs` and
the literal filename. v4 keeps that relative order and checks `.rip`
after `.rbs` for RIP callers, and `.ans` (ANSI) or `.avt` (AVATAR)
after `.bbs`, followed by `.txt` and an extensionless file. For each
candidate it tries `base.<language>.<ext>` before `base.<ext>`. An
explicit extension selects just that format; `.rbs` and `.rip` still
require RIP. A leading `:` selects the MEX hook, not a local program.
Names and case-insensitive matches go through `SysPath`, including remaps
and root checks. Loaded displays are limited to 2 MiB.
