# ADR-0004: Parse .CTL files directly; Imperator settings are new max.ctl keywords

- Status: Accepted
- Date: 2026-12-11

## Context

Maximus compiles .ctl files to .prm/.dat with SILT. Sysops edit the .ctl text files.

## Decision

Imperator parses the Maximus .ctl files directly at startup and on reload; the SILT outputs are ignored. Settings new in Imperator (listeners, SSH keys, path remapping, database path, charset, bans, admin socket) are new keywords in max.ctl. Unknown keywords warn but do not fail.

## Consequences

A sysop keeps one familiar configuration. Maximus SILT would reject the Imperator keywords, which is acceptable because there is no rollback path (ADR-0003).
