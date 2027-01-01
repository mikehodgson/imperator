# Copilot instructions

Follow [AGENTS.md](../AGENTS.md); it is the authoritative working agreement. In short:

- Imperator is a clean-room Rust rewrite of the GPL Maximus 3.02 (`../v3`). Read the Maximus source to learn formats; never copy or translate its code.
- Say "Maximus", not "v3", and "Imperator", not "v4" (REQ-PROD-02). Literal paths and documented compatibility identifiers may remain; unrelated software and protocol versions are unaffected.
- Every change implements a roadmap story (an issue titled `[Mx-Ey-Sz] ...`). Meet its acceptance criteria with tests.
- Before committing, run `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace`.
- Every file path goes through `imp_paths::SysPath`; codecs are explicit little-endian; there are no hard-coded user-facing English strings.
- Update `docs/compatibility.md` and `docs/v3-reference/` in the same PR.
