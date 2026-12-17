# Copilot instructions

Follow [AGENTS.md](../AGENTS.md); it is the authoritative working agreement. In short:

- This is a clean-room Rust rewrite of the GPL Maximus v3 (`../v3`). Read v3 to learn formats; never copy or translate its code.
- Every change implements a roadmap story (an issue titled `[Mx-Ey-Sz] ...`). Meet its acceptance criteria with tests.
- Before committing, run `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace`.
- Every file path goes through `imp_paths::SysPath`; codecs are explicit little-endian; there are no hard-coded user-facing English strings.
- Update `docs/compatibility.md` and `docs/v3-reference/` in the same PR.
