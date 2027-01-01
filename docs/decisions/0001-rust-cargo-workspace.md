# ADR-0001: Rust Cargo workspace with focused crates

- Status: Accepted
- Date: 2026-12-11

## Context

Imperator is a rewrite targeting 64-bit Windows and Linux. A single crate would couple legacy codecs, networking, and UI, and would slow builds.

## Decision

Use one Cargo workspace with focused crates (see docs/architecture.md): imp-core, imp-paths, imp-config, imp-legacy, imp-store, imp-term, imp-display, imp-net, imp-xfer, imp-mex, imp-ftn, imp-session, imp-import, plus the binaries impd, impcon, impctl, and imp-tools. Use the stable toolchain and edition 2024.

## Consequences

Clear dependency direction (legacy codecs never depend on the session); crates can be tested in isolation. Costs some boilerplate for shared types (kept in imp-core).
