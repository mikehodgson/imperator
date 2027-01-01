# ADR-0013: Make SQLite authoritative for file catalogues

- Status: Accepted

## Context

The Maximus FB utility compiled editable FILES.BBS listings into indexes. Imperator
stores catalogue order, access rules, and download history in SQLite.
Automatically importing or rewriting a text listing would make it unclear
which copy wins and could erase metadata the legacy format cannot represent.

## Decision

`imp-tools impfb` reconciles regular files in each configured download
directory against the SQLite catalogue. It appends newly discovered files,
refreshes size and file date, and marks missing files offline without
removing their records or counters. It does not scan upload directories
or follow directory entries that are symlinks. Explicit file locations
are resolved inside the configured system roots.

An explicit FILES.BBS import merges comments, descriptions, switches, and
counters into the catalogue. It does not delete absent entries or discard
protected metadata. An explicit export writes an ordered legacy interchange
listing; it does not produce Maximus binary indexes. Rescanning alone never reads
or rewrites FILES.BBS.

## Consequences

Operators back up SQLite alongside the payload directories. Maximus-format exports
are not full backups: access, passwords, uploader, and dates stay in SQLite.
Names and descriptions that cannot be represented in FILES.BBS are rejected
on export rather than silently changed.
