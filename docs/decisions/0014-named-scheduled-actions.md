# ADR-0014: Map scheduled errorlevels to named actions

- Status: Accepted

## Context

Maximus's waiting-for-caller loop looked for the next uncompleted
`exit=N` event in the task's event file, limited remote callers to its
start, and exited with `N` for a batch file to act on. It kept the
completion marker for the local calendar day in the compiled event cache.
An exit would take every listener down in the Imperator server.

## Decision

Keep the configured task's `eventsNN.bbs` and use `Event Action` in
`max.ctl` to bind a nonzero errorlevel to a named, explicitly configured
action. Each mapping selects `shared` or `exclusive` mode. Commands use
literal argument vectors and run in the system directory under the
daemon's OS account; the scheduler does not build a shell command line
or perform caller-controlled substitutions. A mapping is trusted
operator configuration, not a feature available to BBS callers.

Both driver and call deadlines use the same local-calendar schedule.
Events start in chronological order, breaking ties in file order.
Time windows are start-inclusive and end-exclusive on the event's
local day. A missing end, or an end not after the start, is a point
event. A `24:00` end is treated as midnight ending that day.
For daylight-saving changes, the first occurrence of an ambiguous
wall time is used and a skipped time moves forward by the offset change.
An exclusive event caps authenticated calls at its start and closes
admission until its window ends and any running exclusive action finishes.

The daemon catches up on a window that is still active at startup.
Point events missed while the daemon was down are not replayed.
A SQLite claim keys each run by configured task, event line index and
local date. It is recorded before launching an action; restart does
not re-run a claimed action, even after a crash or failure. Operators
investigate the log and retry failed jobs manually if appropriate.

## Consequences

Unmapped errorlevels are logged but do not run a command or impose a
caller deadline. Operators migrating a Maximus batch file configure each
action expressly; `exit=0` remains inert. Paging events are unchanged.
The daemon and protected admin channel stay online; old `.dat` caches
and process exit-code chains are not used. Configure an explicit
end time to reserve a predictable maintenance window.
