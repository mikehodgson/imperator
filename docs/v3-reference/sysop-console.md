# Sysop console

## v3 behaviour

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

## v4 mapping

`maxcon --system <directory-or-max.ctl>` attaches to the same protected
local endpoint as `maxctl`. The overview shows transport and peer address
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

Run `maxd --local --system <directory-or-max.ctl>` in an interactive
ANSI/UTF-8 terminal to start one local node without any TCP listeners or
SSH host key. Stop any running daemon for that system first. The local
node uses the same account sign-in, menus, and caller accounting as a
remote node. `UsrLocal` and `UsrRemote` menu modifiers distinguish the
two. The protected admin endpoint remains available to `maxcon`. The
process exits when the call ends; Ctrl-C disconnects the local terminal.
Use a remote connection for client-side binary file transfers.
