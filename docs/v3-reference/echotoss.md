# `echotoss.log`

**Status: VERIFIED.** Derived from the Maximus sources and checked by the daemon tests in [`e2e.rs`](../../crates/impd/tests/e2e.rs); not compared with a log written by a running Maximus.

In Maximus, `Matrix` / `Log EchoMail <path>` names an optional append-only
list of area tags for external echo tools. The saved tag is uppercased,
one per line, and is not appended again if already present (case-insensitive).
The relevant Maximus behavior is in `util/s_matrix.c` and `max/me_misc.c`.

Imperator records each new local echo post and nonlocal netmail post in SQLite
in the same transaction as the message, including offline replies.
Local-only areas, inbound mail and netmail addressed to a local AKA do
not enter this export queue. The BBS area's FTN tag is used when present;
otherwise its configured name is used. The optional file is a legacy
notification, not the queue.

The daemon appends missing tags in CP437 with CRLF after commit, retries
unfinished notifications on startup and successful posts, and does not
recreate notifications already delivered to the file when another tool
consumes it. A log failure is reported in the daemon log and leaves the
message and its queue entry intact. Resolve the filename with `SysPath`;
configure a fixed path inside an allowed directory. DOS command macros
in the path are not expanded. An external consumer should coordinate
rotation with the daemon; the file and SQLite cannot commit atomically.
