# ADR-0009: Database access strategy (placeholder)

- Status: Proposed
- Date: 2026-12-11

## Context

Sessions are async, but rusqlite is synchronous.

## Decision

PROPOSED: the store owns a small pool of connections (one writer plus N readers) behind an async API that uses spawn_blocking. Finalise this in M2-E01-S01.

## Consequences

To be completed by M2-E01-S01.
