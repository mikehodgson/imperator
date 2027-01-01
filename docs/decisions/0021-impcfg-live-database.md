# ADR-0021: Read live SQLite settings in impcfg

Status: Accepted

## Context

[ADR-0018](0018-impcfg-source-saves.md) requires immutable inspection of a
quiescent database without journal sidecars. That prevents the FTN settings
editor from opening while Imperator normally uses its WAL-mode database.

## Decision

Replace that inspection requirement with a normal SQLite read-only connection
and a read transaction against the existing database. Related settings are
loaded in one snapshot, including committed WAL data. Do not create or
migrate the database. Saves remain separate transactions that compare the
snapshot and acquire SQLite's writer lock before updating.

## Consequences

The daemon and other SQLite clients may run while settings are edited. SQLite
may create or update WAL and shared-memory sidecars during a preview, including
when edits are discarded. A hot rollback journal may require recovery by a
normal database user before the read-only editor can open it. Lock, schema and
permission errors remain visible; operators must not delete sidecars manually.
The database directory and sidecars must be protected like the database itself.
