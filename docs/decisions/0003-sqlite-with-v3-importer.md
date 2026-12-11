# ADR-0003: SQLite storage with a one-time v3 importer

- Status: Accepted
- Date: 2026-12-11

## Context

Keeping v3 binary formats (USER.BBS, Squish) as the live store would require v3 locking semantics and limit features. The user prefers a modern store and accepts a one-way migration.

## Decision

All live data (users, messages, files, callers, stats) lives in SQLite (rusqlite, bundled, WAL mode). `max-import` reads v3 data read-only and converts it. There is no v4 → v3 exporter. FTN mail is tossed straight into SQLite.

## Consequences

Simple transactions and queries. External v3-era tools that read Squish bases directly will no longer see live data; this is documented in the migration guide. The importer must be thorough and well tested.
