# ADR-0003: SQLite storage with a one-time Maximus importer

- Status: Accepted
- Date: 2026-12-11

## Context

Keeping Maximus binary formats (USER.BBS, Squish) as the live store would require Maximus locking semantics and limit features. The user prefers a modern store and accepts a one-way migration.

## Decision

All live data (users, messages, files, callers, stats) lives in SQLite (rusqlite, bundled, WAL mode). `imp-import` reads Maximus data read-only and converts it. There is no Imperator → Maximus exporter. FTN mail is tossed straight into SQLite.

## Consequences

Simple transactions and queries. External Maximus-era tools that read Squish bases directly will no longer see live data; this is documented in the migration guide. The importer must be thorough and well tested.
