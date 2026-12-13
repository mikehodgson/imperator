# Caller and sysop commands

References: v3 `max/max_chng.c`, `max/max_main.c`, and `max/uedit.c`.

- Caller preferences belong to the current account. Help levels use legacy
  values 6 (novice), 4 (regular), and 2 (expert). Width is 20–132 columns and
  length 8–200 rows. NUL padding is retained as a preference but not emitted
  on network transports.
- RIP requires a capable client. While enabled, hotkeys, screen clearing,
  and the full-screen reader remain enabled. The full-screen reader requires
  graphics and More prompting.
- Account lookup accepts the real name or alias. The user list suppresses
  accounts with the hide flag. Sysop edits must not disclose password hashes.
- `Session` → `Comment Area` names a configured local message area where
  `Leave_Comment` posts privately to the sysop. `Yell` logs the request;
  delivery to the sysop console is scheduled for M8.
