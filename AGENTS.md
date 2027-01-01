# AGENTS.md — working agreement for Imperator

This file is for AI coding agents and human contributors. Read it before you start a task.

## What this project is

Imperator is a **from-scratch Rust re-implementation** of the Maximus BBS 3.02. It targets 64-bit Windows and Linux, and callers connect over **Telnet, RLogin, and SSH** rather than modems or FOSSIL. A Maximus sysop must be able to switch to Imperator **without losing data**: it reads Maximus `.CTL` configuration directly, and imports Maximus binary data (users, Squish/`*.MSG` message bases, file areas, callers) into SQLite with `imp-import`. A **fresh installation** (`impctl init`) is the default and upgrading is optional (ADR-0010). Default content shipped with Imperator must be original and MIT licensed, never copied from Maximus. Terminals get RIPscrip plus 256-colour and 24-bit ANSI (ADR-0011).

## Terminology (REQ-PROD-02)

Do **not** write "v3" or "v4". Write **Maximus** (or "Maximus 3.02" where the release matters) instead of "v3", and **Imperator** instead of "v4". This applies to documentation, user-facing text, help and diagnostics, comments, new identifiers, roadmap stories, issues, and pull requests. Replace old uses when you touch them. The exceptions are literal paths such as `../v3`, `docs/v3-reference/`, and `tests/fixtures/v3/`, documented compatibility identifiers in [docs/compatibility.md](docs/compatibility.md), and version numbers belonging to unrelated software or protocols.

Read these first:

| Doc | What it tells you |
|---|---|
| [docs/requirements.md](docs/requirements.md) | `REQ-*` IDs. Every story cites them. |
| [docs/architecture.md](docs/architecture.md) | Crates, runtime model, storage, and config. |
| [docs/compatibility.md](docs/compatibility.md) | The Maximus artifact and menu-command matrix you must keep current. |
| [docs/decisions/](docs/decisions/) | ADRs. Don't contradict one without writing a new ADR. |
| [docs/v3-reference/](docs/v3-reference/) | Clean-room descriptions of Maximus file formats and behaviour. |
| [roadmap/](roadmap/) | Milestones, epics, and stories (the source of the GitHub issues). |

## ⚠️ Clean-room rule (licensing)

Maximus is **GPL**; Imperator is **MIT**. You may **read** `../v3` to learn file formats, constants, and observable behaviour. You must **not**:

- copy Maximus source code, comments, or tables into Imperator;
- translate Maximus functions line by line, or keep their structure and naming;
- vendor any Maximus file into the Imperator tree, except the sample config fixtures in `tests/fixtures/v3/`, which keep their original notices.

The approach is: **document first, then implement from the document.** When you learn a format detail from Maximus, write it in your own words in `docs/v3-reference/<topic>.md` (field offsets, sizes, meaning, and the cited Maximus file as a pointer). Then implement against that page. Struct layouts, magic numbers, and file formats are facts needed for interoperability and may be recorded. Algorithms such as hashes should be described in prose or pseudo-code and then implemented independently.

## Workflow for a story

1. **Pick work.** Take the lowest-numbered open `type:story` issue in the earliest open milestone whose dependencies (listed in the issue body) are all closed. Comment on the issue that you're taking it.
2. **Branch.** Use `story/<ID>-<short-slug>`, for example `story/M0-E03-S01-stamp-combo`.
3. **Understand.** Read the cited `REQ-*`, the Maximus references listed in the issue, and the existing `docs/v3-reference` page. If a format page is missing or marked `UNVERIFIED`, update it as part of the story.
4. **Implement with tests.** Every acceptance criterion in the issue needs a test, or a written manual check in the PR when automation is impossible (for example the Windows Service).
5. **Validate locally:**
   ```sh
   cargo fmt --all
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   ```
6. **Update docs:** the compatibility matrix rows you touched, the `v3-reference` pages (set `Status: VERIFIED` once a fixture test proves the layout), the config reference for new `max.ctl` keywords, and a new ADR for any design decision.
7. **Commit and open a PR.** Write commit messages in the imperative mood, prefixed with the story ID (`M0-E03-S01: add stamp_combo codec`), and include the trailer `Co-authored-by: Copilot <223556219+Copilot@users.noreply.github.com>`. Open the PR with `gh pr create`, using a body that contains `Closes #<issue>`, and fill in the PR template.
8. **Keep it small.** If a story grows beyond about 1,500 changed lines, or needs a design decision not covered by an ADR, stop and split it, or open a discussion issue.

### Changing the roadmap

`roadmap/*.toml` is the source of truth. To add or split stories, edit the TOML, run `python scripts/sync_issues.py --check`, then `python scripts/sync_issues.py` (which creates the new issues and is idempotent), and commit the TOML, `roadmap/issues.json`, and the regenerated `docs/roadmap.md` together. Never renumber existing IDs; append new ones.

## Engineering conventions

- **Rust:** stable toolchain, edition 2024, and the workspace lints in the root `Cargo.toml`. MSRV is the version pinned in `rust-toolchain.toml`.
- **Errors:** library crates use `thiserror` enums; binaries use `anyhow`. Never `unwrap()` or `expect()` on data from disk, the network, or the user.
- **Logging:** use `tracing` spans per session (`node`, `user`, `transport`). The Maximus-format system log is a separate sink (`imp-core::syslog`).
- **unsafe:** forbidden by default (`#![forbid(unsafe_code)]`). Only platform crates (ConPTY, socket handoff) may use it, in a small module with a `// SAFETY:` comment per block.
- **Binary formats:** explicit little-endian encode and decode with byte offsets (for example the `binrw` or `zerocopy` crates, or hand-written readers). No `transmute`, no `#[repr(C)]` casting of file bytes, and no dependence on host struct layout. Every codec has golden-fixture and fuzz tests.
- **Paths:** every file reference from config or data goes through `imp_paths::SysPath`. It handles backslashes, drive letters, `Path Remap`, case-insensitive lookup on Linux, and confinement to the system tree. Never call `std::fs` on a raw config string.
- **Text:** use UTF-8 internally. Convert CP437 only at the edges (`imp-legacy` decode and `imp-term` encode). User-visible strings come from the language file. If a new prompt is needed, add an Imperator language entry; never hard-code English in session code.
- **Async:** tokio. Session code is `async`; blocking SQLite work goes through `imp_store::Database::read_async`/`write_async`, which use `spawn_blocking` (see ADR-0009). No blocking calls on the runtime threads.
- **Config:** Maximus keywords keep their Maximus meaning. New Imperator settings are new keywords in `max.ctl` (ADR-0004). Unknown or unsupported keywords produce a warning, never a hard failure, unless the setting is essential.
- **Tests:** session behaviour is tested with the scripted virtual-terminal harness: `imp_term::harness` (enable the `imp-term/test-harness` feature in dev-dependencies) for in-memory sessions with insta screen snapshots, and over real Telnet and SSH sockets on loopback once the transports exist.
- **Dependencies:** must pass `cargo deny` (permissive licences only, so no GPL/LGPL/AGPL crates). Justify each new dependency in the PR.

## Definition of done

- [ ] Every acceptance criterion in the story is met and tested.
- [ ] fmt, clippy (`-D warnings`), and tests pass on Windows and Linux CI.
- [ ] The compatibility matrix, the `v3-reference` pages, and the config docs are updated where relevant.
- [ ] No GPL-derived code (clean-room rule).
- [ ] The PR links the issue (`Closes #n`) and its description lists anything deferred, with follow-up issues created.
