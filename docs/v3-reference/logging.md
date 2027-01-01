# System log (MAX.LOG)

**Status: VERIFIED** for the line layout and mode filtering (unit tests in `crates/imp-core/src/syslog.rs`). The layout comes from the Maximus sources; it has not been compared with a log written by a running Maximus.

Maximus pointers: `max/max_v.h` (line format and program tag), `max/log.c` (priority filtering), `util/s_system.c` (`Log Mode` keyword), `max/prm.h` (mode constants).

## Line layout

Each line is: priority character, space, 2-digit day, space, English month abbreviation (`Jan`..`Dec`), space, `HH:MM:SS` (24-hour, zero-padded), space, the program tag, space, the message.

The default tag is `MAX ` **with a trailing space**, so real lines have two spaces before the message:

```text
+ 05 Jan 14:03:22 MAX  Mike Hodgson calling (1st call today)
```

Maximus wrote the file in text mode, so lines end in CR LF on DOS, OS/2, and Windows. Text was CP437.

## Priorities and `Log Mode`

`Log Mode` in `max.ctl` sets a number. `Terse` = 2, `Verbose` = 4, `Trace` = 6; a plain number is also accepted. Maximus treated an unknown word as Terse; Imperator reports it as a configuration error.

A line is written when the mode is at least the priority's threshold:

| Char | Imperator `Priority` | Written when | Imperator `tracing` level |
|---|---|---|---|
| `!` | Critical | always | ERROR |
| `+` | Important | mode ≥ 1 | INFO |
| `=` | Normal | mode ≥ 2 (Terse) | INFO |
| `:` | Verbose | mode ≥ 3 | DEBUG |
| `~` | Detail | mode ≥ 4 (Verbose) | DEBUG |
| `#` | Trace | mode ≥ 5 | TRACE |
| `$` | TraceDetail | mode ≥ 6 (Trace) | TRACE |
| space | Quiet | mode ≥ 7 | TRACE |
| `@` | Debug | only with debug logging on | TRACE |

Maximus always wrote lines whose first character was none of these. Maximus also flushed `!` lines at once, and a leading `>` on the message forced a copy to the local screen.

## Imperator differences

- Imperator writes UTF-8. Log analysers that expect CP437 only differ on non-ASCII user names and messages.
- Imperator flushes every line, not only `!` lines, so nothing is lost on a crash.
- Control characters in messages become spaces, so a message cannot forge extra lines.
- Maximus aborted on over-long lines; Imperator has no length limit.
- Every line is also sent to `tracing` (target `syslog`) at the level in the table above, so operators can view it in `impd` output by setting `MAX_LOG`.
- Line endings default to CR LF on Windows and LF on Linux.
