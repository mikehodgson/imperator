# Scheduled events and status colours

**Status: VERIFIED.** Both shipped event files and `colors.ctl` parse in [`schedule.rs`](../../crates/imp-config/tests/schedule.rs).

The parsers are [`events.rs`](../../crates/imp-config/src/events.rs) and [`colors.rs`](../../crates/imp-config/src/colors.rs).

## Event files

Each task (node) has its own plain-text event file, `events%02x.bbs`: the task number in two lowercase hex digits, so task 1 uses `events01.bbs` and task 10 uses `events0a.bbs`. It lives in the system directory. Maximus also kept a binary cache (`events%02x.dat`) that recorded which events had already run that day. Imperator does not read it.

### Line format

```text
; comment
Event <days> <start> [<end>] [flag ...]
Event All 13:00 23:00 bells=3 maxyell=3 tune=random
```

- A `;` starts a comment, wherever it appears. Blank lines are skipped. Words are separated by whitespace.
- The first word must be `Event` (any case). Any other first word is a syntax error, and that line is skipped.
- **Days**: one or more names joined with `|`, case-insensitive:

  | Name | Days |
  |---|---|
  | `All` | every day |
  | `WkDay` | Monday to Friday |
  | `WkEnd` | Saturday and Sunday |
  | `Sun` … `Sat` | one day |

  The names combine into a bitmask with Sunday in bit 0 and Saturday in bit 6. An unknown name is reported, and the other names still count.
- **Start time**: `HH:MM`. Each half is read like C `atoi`, so `9:5` means 09:05 and a missing half is 0. An hour above 23 or a minute above 59 is reported, but the value is kept.
- After the start time, any word that begins with a digit is the **end time** (the last one wins). If there is no end time, it is 00:00.
- Any other word is a `name=value` **flag**:

  | Flag | Case | Effect |
  |---|---|---|
  | `exit=N` | any | When the event starts, the waiting-for-caller loop exits with errorlevel `N`. Imperator replaces this with a named action (M8-E03-S01). |
  | `bells=N` | any | Makes it a *yell event*: a caller's yell rings `N` times. If `maxyell` is still 0, it becomes 3. If the tune is still empty, it becomes `Yell`. |
  | `maxyell=N` | lowercase only | How many times a caller may yell during the event. |
  | `tune=name` | lowercase only | The tune to play, truncated to 31 characters. |

  Any other flag (including `MaxYell` with different case) is a syntax error. Flags are applied left to right, so `maxyell=0 bells=2` ends with 3 yells, while `bells=2 maxyell=0` ends with 0.

Each `Event` line becomes one event, numbered by its position in the file, starting at 0. A line that holds only the word `Event` still counts, with no days.

### Matching

Times are compared in local time, to the minute:

- An event **covers a day** when today's bit is set in its day mask.
- An event **is active now** when it covers today and `start <= now < end`. The window never crosses midnight. If the end is not after the start, the event is never active; this includes an omitted end of 00:00.
- A lookup walks the events in file order and returns the first one that has the required flags and lacks the excluded ones:
  - The yell command asks for an active yell event, and uses its bells, maximum yells and tune.
  - The waiting-for-caller loop asks for errorlevel events that have not run today, and only checks the day. It uses them to work out when the next exit is due.

In Maximus the waiting-for-caller loop used time until the next event to cap
the current remote call, marked a triggered event done for the local
calendar day, and then exited to its batch file with the event's
nonzero errorlevel (`v3/max/max_wfc.c`, `v3/max/events.c`). Imperator maps those
errorlevels to named jobs without exiting; see
[ADR-0014](../decisions/0014-named-scheduled-actions.md).

## `colors.ctl`

`colors.ctl` holds a single `Colors Section` (also spelt `Colour`, `Colours` or `Color`). Each line names a slot in two words, then gives a colour phrase:

| Slot | Used for |
|---|---|
| `Status Bar`, `Status Chat`, `Status Key` | local status line |
| `Popup Text`, `Popup Border`, `Popup Highlight`, `Popup List`, `Popup LSelect` | sysop pop-up windows and pick lists |
| `WFC Status`, `WFC StatusBor`, `WFC Modem`, `WFC ModemBor`, `WFC Keys`, `WFC KeysBor`, `WFC Activity`, `WFC ActivityBor`, `WFC Name`, `WFC Line` | waiting-for-caller screen |

The phrase becomes a PC text attribute byte. Words are read left to right, ignoring case:

- A colour name sets the foreground (the low 4 bits).
- `on <colour>` sets the background: bits 4–6 take only the low 3 bits of the colour, so `on yellow` gives a brown background.
- `blink` or `blinking` sets bit 7.

| Value | Names |
|---|---|
| 0–7 | `black`, `blue`, `green`, `cyan`, `red`, `magenta`, `brown`, `grey`/`gray` |
| 8–15 | `darkgrey`/`darkgray`, `lightblue`, `lightgreen`, `lightcyan`, `lightred`, `lightmagenta`, `yellow`, `white` |

For example, `Blinking black on white` is `0xF0` and `Lightgreen on blue` is `0x1A`.

An unknown colour name is an error. Maximus 3.0 also had `Menu`, `Hotflash`, `File`, `Message` and `FSR` colour statements, which Maximus 3.02 ignores with a warning; Imperator does the same. In Maximus, display colours for menus and messages come from the language file and MECCA, not from this file.

## Message-base maintenance

The WFC errorlevel does not carry a built-in maintenance operation. A
batch file can invoke a separate utility. In the Squish packer, a zero
message or day limit disables that limit. The count limit identifies the
oldest excess entries by message number before age pruning. The age limit
prefers the arrival stamp, falls back to the written stamp, and compares
against the local time corresponding to the current time minus 24 hours
per configured day. An entry exactly on the cutoff is not expired. The
packer also has a Squish-specific protected prefix set separately from
Maximus's `Renum Max` and `Renum Days` controls. See `squish/sqpack.c` and
`squish/sqset.c`.
