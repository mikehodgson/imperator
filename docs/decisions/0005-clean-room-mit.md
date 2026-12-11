# ADR-0005: Clean-room implementation under the MIT licence

- Status: Accepted
- Date: 2026-12-11

## Context

v3 is GPL. The owner wants v4 under MIT.

## Decision

No v3 code is copied or translated. Formats and behaviour are documented in docs/v3-reference in our own words, then implemented from those docs. The v3 sample configuration used as test fixtures lives in tests/fixtures/v3 with its original notices and is not part of the shipped binaries.

## Consequences

Slower than porting, but licence-clean. Reviewers check PRs for GPL-derived code (AGENTS.md).
