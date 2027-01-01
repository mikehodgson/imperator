# ADR-0008: UTF-8 internally, CP437 at the edges

- Status: Accepted
- Date: 2026-12-11

## Context

Maximus data and display files are CP437. Modern terminals (SSH clients) expect UTF-8, while classic BBS clients (SyncTERM, NetRunner) expect CP437.

## Decision

Text is decoded to UTF-8 when read from legacy files or legacy-encoded clients. Output is encoded per session (CP437 or UTF-8, chosen by user setting, terminal detection, or `Charset Default`). Display files stay byte-oriented and are translated on output.

FTN message `CHRS` kludges can additionally identify CP850, Latin-1, and UTF-8. The importer and FTN reader decode using the announced charset while retaining that source charset for any later export.

## Consequences

Correct rendering for both client kinds. Characters outside CP437 are replaced on CP437 sessions.
