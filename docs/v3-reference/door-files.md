# External program drop files

**Status: VERIFIED.** Derived from the Maximus sources and shipped sample scripts, and checked by [`dropfiles.rs`](../../crates/imp-door/tests/dropfiles.rs). The output has not been compared with files written by a running Maximus.

The Maximus `Xtern_*` dispatcher starts external programs and can independently
generate an Opus control file. The distributed sample scripts generate several
other formats. References: `max/max_xtrn.c` (`Exec_Xtern`, `Write_External_Ctlfile`),
`mec/misc/{doorsys,dorinfo,wwiv}.mec`, and `m/dorinfo.mex` in Maximus.

The original positional formats contain one field per DOS text line:

- **DOOR.SYS (31-line variant):** COM name, speed, data bits, node, locked
  speed, four operator options, user name, location, two phone fields,
  password, access, total calls, last call date, seconds left, minutes left,
  graphics (`GR`/`NG`), rows, expert mode, conferences, current conference,
  expiry date, user number, default protocol, and four historical counters.
- **DORINFOx.DEF (13 lines):** board name, sysop first and last names, COM
  name, speed with data/parity/stop bits, network flag, caller first and last
  names, location, graphics flag, access, minutes left, and FOSSIL flag.
  The MECCA sample uses node 1; the MEX sample uses the current node. `COM0`
  denotes local mode; FOSSIL uses `-1`.
- **CHAIN.TXT (31 lines):** user number, alias, real name, callsign, age,
  gender, credit, last call, columns, rows, access, two operator flags,
  graphics, remote flag, seconds left, two data paths, log path, rate, COM
  number, software, operator name, six historical numeric fields, framing,
  and DTE rate. A WWIV-style stdio chain may use standard streams instead of
  a COM port.

Imperator never exports a password, even into the historical password slot. Optional
identifying fields are off by default; where a positional name is expected,
the alias is used unless sharing the real name is enabled. Unknown legacy
values use blank or neutral fields without shifting later lines. Legacy
drop files use CP437 and CRLF. COM-based formats cannot describe a native
remote stdio or socket session, so Imperator rejects those combinations rather than
advertising fictitious serial hardware. CHAIN.TXT supports native stdio.

## Modern formats (Imperator)

- [DOOR32 Revision 1](https://raw.githubusercontent.com/NuSkooler/ansi-bbs/master/docs/dropfile_formats/door32_sys.txt):
  11 lines, in order: I/O type, inherited handle, baud, software, user record
  number, name, alias, access, minutes, emulation, node. Socket type 2 always
  represents Telnet framing, even when the caller uses another protocol.
  Keep the filename lowercase on case-sensitive systems.
- [BBSDEV.DRP 1.0](https://github.com/RealDeuce/bbsdev.drp): 19 lines in
  UTF-8. Its socket carries terminal bytes, not Telnet framing. The encoding
  of the terminal stream is separate from the encoding of the file itself.
  `BBSDEV_DRP` contains the absolute path.
- [DOORDROP.INI 1.0](https://raw.githubusercontent.com/SynchronetBBS/sbbs/master/docs/doordrop_ini.md):
  CRLF-terminated sections and keys, with `[file]` first. Use CP437 unless
  the program explicitly supports UTF-8. A text value can be shortened at a
  character boundary but a handle, identifier, or other non-text value cannot.
  An inherited socket can carry terminal bytes or Telnet framing; the latter
  is only advertised in this format for a caller who connected via Telnet.
  `DOORDROP_INI` contains the absolute path; a program can also take that path
  as one argument.

Both modern user keys identify the stored account independently of its alias
and numeric record ID. The database allocates the key once, never assigning an
old value after purge. Restoring a database backup must restore its sequence
alongside the users. File times and durations are sampled together; the runner
enforces the actual call deadline separately, without granting rounded-up time.

## Menu launch and command templates

`max/max_xtrn.c` and `util/s_sessio.c` show that the outside-program path
applies `Uses Leaving` before starting and `Uses Returning` after returning.
`Xtern_Run` runs a program, `Xtern_Dos` delegates to the DOS command interpreter,
`Xtern_Chain` replaces the BBS process, and the DOS `Xtern_Erlvl` exits with
the number read by the supervising batch file. Imperator never replaces or exits the
multi-node daemon: it supervises a child, ends only the current call for a
successful chain, and looks up a configured action for an errorlevel. There
is no implicit command interpreter.

The scanner in `max/max_ocmd.c` substitutes case-sensitive `%` codes. `%K`
and `%k` print the node in hex or decimal, `%t` and `%T` are minutes and
seconds left, `%n` is the display name and `%r` the real name. `%N`, `%S`
and `%s` supply board and sysop names; `%o` and `%u` give access and user
number. `%F`/`%Q`, `%v`/`%V`, and `%M`/`%q` are download, upload and message
paths with and without trailing separators. `%m` and `%z` are the first
queued file, `%P`/`%p` the communication endpoint, and `%%` a literal percent.
Imperator expands values after separating arguments, so text such as a username
cannot manufacture more arguments. There is deliberately no `%e` password
substitution, and no fabricated drive or modem parameters. Imperator adds
`%{dropfile}` (an absolute, native path in one argument).
