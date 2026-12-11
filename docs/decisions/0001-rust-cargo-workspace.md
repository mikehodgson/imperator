# ADR-0001: Rust Cargo workspace with focused crates

- Status: Accepted
- Date: 2026-12-11

## Context

v4 is a rewrite targeting 64-bit Windows and Linux. A single crate would couple legacy codecs, networking, and UI, and would slow builds.

## Decision

Use one Cargo workspace with focused crates (see docs/architecture.md): max-core, max-paths, max-config, max-legacy, max-store, max-term, max-display, max-net, max-xfer, max-mex, max-ftn, max-session, max-import, plus the binaries maxd, maxcon, maxctl, and max-tools. Use the stable toolchain and edition 2024.

## Consequences

Clear dependency direction (legacy codecs never depend on the session); crates can be tested in isolation. Costs some boilerplate for shared types (kept in max-core).
