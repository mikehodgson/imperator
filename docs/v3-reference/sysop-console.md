# Sysop console

**Status: VERIFIED.** The Maximus behaviour is taken from its sources; the Imperator behaviour is checked by the daemon tests in [`e2e.rs`](../../crates/impd/tests/e2e.rs) and [`admin.rs`](../../crates/impd/tests/admin.rs).

## Maximus behaviour

The waiting-for-call screen reports connection state and system activity
(`v3/max/max_wfc.c`). The local operator can see the caller's session and a
status display with identity, privilege, location and remaining time
(`v3/max/max_locl.c`).
The operator can toggle snoop to mirror the caller's subsequent terminal
output; the operator display can be shown or hidden independently of
the caller.
`Alt-C` starts operator chat. The operator can disconnect the caller,
adjust their remaining call time, or change the privilege of the
running session without making an account edit (`v3/max/max_locl.c`).
The `-k` switch starts a local call instead of waiting for a remote
connection (`v3/max/max_args.c`).

`Yell` increments the caller's page count and looks up the first active
`bells=` event (`v3/max/max_main.c`). It limits successive pages using
`maxyell=` and marks an over-quota attempt in the caller log. Local
operator chat resets the quota (`v3/max/max_cmod.c`). `YELL` is the
miscellaneous display for unavailable hours or an exhausted quota;
`NOTIN` is shown if nobody answers an allowed page.

## Imperator mapping

`impcon --system <directory-or-max.ctl>` attaches to the same protected
local endpoint as `impctl`. The overview shows transport and peer address
for all allocated nodes, plus caller identity, city, activity and remaining
time once the caller signs in. It also shows system uptime, node occupancy,
and the latest lines of the configured `Log File`. Press `q` to exit.
The screen reports a lost connection and retries automatically.

Use the arrow keys to select a node and Enter to snoop. Escape returns
to the overview. The pane starts with new output, reconstructs the text
screen, and shows recent menu and chat keystrokes separately. Password
input, sign-in, and binary transfers are not snooped. The stream is
read-only and never blocks the caller: a lagging viewer loses old frames
and sees a warning. RIP graphics are not rendered by the snoop pane.

From snoop, use Alt-C to open line-mode operator chat, Up/Down to
add/remove a minute, `p` to set the temporary menu privilege (blank
restores the account level), `k` to kick, or `l` to lock out the account.
The latter two require confirmation. Closing the chat or console ends
the dialogue. Changes are applied at safe prompts and audited in SQLite.
Temporary privilege changes affect menu access; explicit account-level
checks and durable permissions still use the real account. Lockout
disables the account using the existing soft-delete mechanism and kicks
the caller; the user editor can restore a locked-out account.

Run `impd --local --system <directory-or-max.ctl>` in an interactive
ANSI/UTF-8 terminal to start one local node without any TCP listeners or
SSH host key. Stop any running daemon for that system first. The local
node uses the same account sign-in, menus, and caller accounting as a
remote node. `UsrLocal` and `UsrRemote` menu modifiers distinguish the
two. The protected admin endpoint remains available to `impcon`. The
process exits when the call ends; Ctrl-C disconnects the local terminal.
Use a remote connection for client-side binary file transfers.

To enable `Yell`, add a window to the [task's event file](events.md),
for example `Event All 13:00 23:00 bells=3 maxyell=3`. With no active
window, paging is off. Imperator records each attempt in the caller log and
sets the after-hours flag when the window is closed or the quota is
exhausted. With an active window, Imperator shows the pending page in the
`impcon` overview. Select its node and press `a` to answer with audited
operator chat. The caller can cancel with Escape. `bells=` gives five
seconds per ring for an answer (at least five, at most thirty seconds);
Imperator does not play the legacy tunes. An expired page is removed; it cannot
be accepted on a later call. Optional `YELL` and `NOTIN` displays are
loaded from `Path Misc` (default `Misc`); otherwise localized prompts
explain the outcome.
