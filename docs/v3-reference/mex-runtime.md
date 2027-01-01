# Live MEX session execution

Status: VERIFIED by independently encoded VM images over loopback Telnet.
Scope: M9-E02-S06; REQ-COMPAT-09, REQ-MEX-01..03.

The invocation is a confined program filename followed by the remaining text
as one CP437 argument string. An omitted extension selects `.vm`. Menu `Mex`,
display references beginning with `:`, and MECCA MEX actions use the same
runtime. See [mex-vm.md](mex-vm.md), [mex-terminal.md](mex-terminal.md),
[mex-services.md](mex-services.md), and [mex-misc.md](mex-misc.md) for the ABI.

The VM, filesystem intrinsics and synchronous database services execute on a
blocking worker. Terminal/service requests cross a bounded channel and carry
an absolute deadline and a one-shot reply. The worker's receive has a hard
timeout; the async endpoint independently bounds each operation. Nested scripts
share the earlier deadline and have a depth limit. Dropping the session closes
the endpoint, rather than leaving a worker waiting for terminal input.

Authenticated scripts receive only areas authorized by the normal session
checks, including parent divisions and barricades. Numeric `menu_cmd` requests
must match an accessible option in the current menu and use its ordinary
dispatcher; script arguments cannot grant access. Display-only invocations
start from the configured initial menu. Pre-authentication hooks can use
terminal I/O, scalar operations and confined files, but user/area/queue services
and menu commands fail closed, even when a failed-login display has a candidate
user record.

Read-only configuration/language queries are also available before authentication.
The `prm_string` ABI numbers come from Maximus `m/prm.mh`: indices 0/1 name
the sysop/system; 3/4/6/7 are system/misc/temp/IPC directories; 8/9
are the legacy user-file and log names. Display references retain their
individual legacy indices (for example 11/12 chat, 16 logo, 18 welcome,
24 goodbye). Directory strings include a separator for script concatenation.
Unset legacy configuration strings remain empty. Transfer estimates use Maximus's
deterministic 38,400-baud no-modem fallback and protocol overhead factors.
Authenticated time adjustments share the live call's seconds-based deadline:
hard adjustment returns its absolute Unix value, soft adjustment returns the
actual signed seconds applied and persists truncated minute credits. Existing
access-class/operator, event and subscription ceilings remain authoritative;
scripts cannot extend beyond them, disable limit checks, or extend an active
VM budget. Pre-authentication adjustments fail closed. See the miscellaneous
ABI reference for exact rounding and accounting.

Successful global profile edits are merged into the latest database row by
`SessionGlobals`, not a stale whole-user replacement. The live caller is
reloaded after scripts, so preferences and subsequent command authorization
observe the persisted profile. VM/import/deadline errors are explicit failures,
not successful empty intrinsic responses.

After an authorized area selection, message-position validation uses the final
host-selected area's bounds, not the initial area's high message number.
The VM's writable `msg.high` field is never an authority for accepting a
new message position.

Tests create original VM images directly from the documented packed format.
Genuine images compiled from shipped Maximus scripts belong in a local compatibility
lab only: neither those GPL images nor derived source is distributed here.
