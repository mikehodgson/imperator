# Caller and sysop commands

**Status: VERIFIED.** Derived from the Maximus sources and checked by the daemon tests in [`e2e.rs`](../../crates/impd/tests/e2e.rs); not compared with a running Maximus.

References: Maximus `max/max_chng.c`, `max/max_main.c`, `max/uedit.c`, and
`max/ued_cmds.c`, and `max/m_editu.c`.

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
  `Leave_Comment` posts privately to the sysop. `Yell` requests
  [operator chat](sysop-console.md#imperator-mapping) during configured paging windows.

## In-BBS user editor

`User_Editor` finds accounts by name, alias, or database ID (`#number`).
The Maximus message command targets the sender of the last message read.
`Msg_Edit_User` in Imperator uses the selected message in the accessible current
area. It finds an authenticated local author by account ID, or looks up
the recorded name or alias for an imported message. When no message
is selected, it prompts for a message number in that area.

Both commands require the configured `Sysop` access level, independently of
the menu ACS. The editor cannot modify an account with a higher privilege,
grant a higher privilege, or delete or change the privilege of the operator's
own account. Password resets use masked, confirmed entry. Every saved change
and its audit record commit together; the audit identifies the operator,
account ID, and operation or field but does not include the new value.
Row IDs and creation and password-change timestamps are storage metadata, not
editable fields. Changes to other callers are saved immediately; changes to
their in-memory terminal settings take effect on their next login.
