# ADR-0006: One imp-tools binary for Maximus-format utilities

- Status: Accepted
- Date: 2026-12-11

## Context

v3 shipped separate utilities: MECCA, MEX, FB, and Squish.

## Decision

Provide one `imp-tools` binary with the subcommands `mecca`, `mex`, `impfb`, and `imptoss`.

## Consequences

One binary to ship and version; shared config loading.
