# ADR-0006: One imp-tools binary for v3-style utilities

- Status: Accepted
- Date: 2026-12-11

## Context

v3 shipped separate utilities: MECCA, MEX, FB, and Squish.

## Decision

Provide one `imp-tools` binary with the subcommands `mecca`, `mex`, `maxfb`, and `maxtoss`. Packaging may add thin aliases or symlinks.

## Consequences

One binary to ship and version; shared config loading.
