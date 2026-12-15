# Sysop console

## v3 behaviour

The waiting-for-call screen reports connection state and system activity
(`v3/max/max_wfc.c`). The local operator can see the caller's session and a
status display with identity, privilege, location and remaining time
(`v3/max/max_locl.c`).
The operator can toggle snoop to mirror the caller's subsequent terminal
output; the operator display can be shown or hidden independently of
the caller.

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
