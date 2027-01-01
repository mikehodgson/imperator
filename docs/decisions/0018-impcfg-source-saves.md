# ADR-0018: Save each impcfg configuration source independently

Status: Accepted (the per-source confirmation is amended by [ADR-0020](0020-impcfg-scfg-menus.md), and database inspection by [ADR-0021](0021-impcfg-live-database.md))

## Context

`impcfg` must edit Imperator's existing configuration without normalizing
legacy text or putting a second format in front of it. File replacement
cannot participate in a SQLite transaction. Attempting to roll a file back
after a database failure could overwrite intervening edits.

## Decision

Keep the original control bytes in memory. Preview an in-memory patch to
the selected value through the normal include loader and configuration
checker. Compare the loaded control tree to disk before publication. Use a
per-system lock between editor instances, and publish one file at a time
with same-volume replacement after retaining a private original.
Task event files and the reader's archiver definitions use the same lock
and snapshot comparison. Validate edited entries from staged bytes.
Publish a missing source without replacing an existing file; a new file
has no original to back up.

Stage SQLite changes independently. Do not create or migrate a database
from the editor. Inspect only a quiescent database with no sidecars, using
SQLite's immutable read mode so inspection does not create WAL/SHM files.
Compare and update the selected credential under SQLite's
writer lock; do not rewrite the link's other data. Require a separate
confirmation for each source and tell the operator which one was saved and
whether it needs a restart.

Display only source locations and severity from general-purpose parsers.
Those messages can include arbitrary control-file values. Field diagnostics
within the editor are written without those values.

## Consequences

There is no cross-source rollback: a committed source remains committed
and an unsuccessful edit remains staged. The retained control file is the
recovery copy. External file tools do not honor the editor's lock; reading
the files again detects existing conflicts but does not synchronize with an
external editor during the final replacement.

The editor does not export database credentials or add database backups.
Sites must secure their existing database directory and sidecars. On Unix
CTL replacements are owner-only and may require running the editor as the
BBS account. Windows replacements retain the destination DACL.
