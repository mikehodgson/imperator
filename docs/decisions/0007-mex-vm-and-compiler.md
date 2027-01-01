# ADR-0007: Run Maximus .VM files and provide a Rust MEX compiler

- Status: Accepted
- Date: 2026-12-11

## Context

Sysops have MEX scripts, sometimes only as compiled .VM files.

## Decision

imp-mex implements a VM that runs Maximus .VM images unchanged, and a compiler for .mex sources that targets the same format.

## Consequences

Full script compatibility. The .VM format becomes a long-term contract that must be documented precisely (docs/v3-reference/mex-vm.md).
