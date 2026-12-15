# Sysop console

## v3 behaviour

The waiting-for-call screen reports connection state and system activity
(`v3/max/max_wfc.c`). The local operator can see the caller's session and a
status display with identity, privilege, location and remaining time
(`v3/max/max_locl.c`).

## v4 mapping

`maxcon --system <directory-or-max.ctl>` attaches to the same protected
local endpoint as `maxctl`. The overview shows transport and peer address
for all allocated nodes, plus caller identity, city, activity and remaining
time once the caller signs in. It also shows system uptime, node occupancy,
and the latest lines of the configured `Log File`. Press `q` to exit.
The screen reports a lost connection and retries automatically.
