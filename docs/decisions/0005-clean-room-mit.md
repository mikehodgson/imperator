# ADR-0005: Clean-room implementation under the MIT licence

- Status: Accepted
- Date: 2026-12-11

## Context

Maximus is GPL. The owner wants Imperator under MIT.

## Decision

No Maximus code is copied or translated. Formats and behaviour are documented in docs/v3-reference in our own words, then implemented from those docs. The Maximus sample configuration used as test fixtures lives in tests/fixtures/v3 with its original notices and is not part of the shipped binaries.

## Consequences

Slower than porting, but licence-clean. Reviewers check PRs for GPL-derived code (AGENTS.md).
