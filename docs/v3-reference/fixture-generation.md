# Obtaining v3 fixtures

> **Status: VERIFIED** for the facts about what is available. This page describes a procedure; it is not a format.

Story: M0-E02-S02. The fixtures live in `tests/fixtures/v3/`, which is described in its own `README.md`.

## Summary

v4 has three fixture sources, in order of authority:

| Source | Location | Status |
|---|---|---|
| Authentic data files written by a running v3 | `tests/fixtures/v3/data/` | **none available** (reserved) |
| Authentic files shipped with the v3 sources | `tests/fixtures/v3/system/` | sample `.ctl`/`.mec`/`.mad`/`.mex` sources, plus one compiled binary, `Lang/english.ltf` |
| Synthetic files generated from our reference pages | `tests/fixtures/v3/synthetic/` | primary source for binary formats today |

## Why we cannot run the authentic tools

The original plan for this story was to run the v3 tools (SILT, MAID, MECCA, MEX, FB, Max and Squish utilities) and capture the files they write. That plan is not possible:

- **No binaries.** The v3.02 release archive contains only sources. The installer expected prebuilt executables (`max.exe`, `maxp.exe`, `silt.exe`, `mecca.exe`, `maid.exe` and so on), and no copy of them is available to the project.
- **No toolchain.** The sources build with Watcom C 10.x/11 driven by `dmake` (see `v3/bin/setwc*.bat`, `v3/binnt/setwc11.bat`, `v3/cc/dmake40.zip`). That commercial compiler is no longer available. The code also relies on 16-bit DOS and OS/2 APIs and on compiler-specific extensions.
- **No emulator route.** DOSBox or a VM would still need DOS or OS/2 executables, which we do not have.

### Options considered

| Option | Decision |
|---|---|
| Port the v3 build to OpenWatcom v2 (the community successor) | Rejected for now. It would be a substantial porting project of its own, and the project owner has ruled it out. It remains a possible future route for producing authentic fixtures. |
| Download third-party v3 binaries | Rejected. Their provenance and licence are unclear. |
| Ask a sysop for a real v3 system | Preferred future route; see the procedure below. |

## Consequences

- **Format pages stay below VERIFIED.** The pages in this directory are at most **SURVEYED**: a complete offset table derived from the headers, exercised by synthetic fixtures. A page becomes **VERIFIED** only when a test reads an authentic file.
- **Round-trip tests use synthetic fixtures.** Import and round-trip tests use `synthetic/`. Those tests prove that v4 matches *our reading* of the v3 headers, not that our reading is right. Reviewers should keep that limit in mind.
- **The only authentic binary is the compiled language file.** `system/Lang/english.ltf` is the compiled English language file. MAID wrote it from `english.mad`, and it shipped with the sources together with the generated headers `english.lth` and `english.mh`. It is the one authentic v3 binary available. It will be the reference fixture for the language-file reader in M1-E04-S04, and that page can become VERIFIED.

## Synthetic fixtures

Synthetic fixtures are produced by `scripts/fixtures/gen_synthetic.py` (dev-only, Python 3.11+, standard library only):

```text
python scripts/fixtures/gen_synthetic.py          # (re)write tests/fixtures/v3/synthetic/
python scripts/fixtures/gen_synthetic.py --check  # verify the committed files match; exit 1 if not
```

The generator:

- **Is deterministic.** It uses fixed timestamps and a seeded PRNG, so rerunning it rewrites identical bytes.
- **Writes a manifest.** `synthetic/MANIFEST.md` lists every file with its size, SHA-256 and a description of its contents, including the deliberately broken records.
- **Follows the reference pages.** It encodes layouts exactly as written in the reference pages. When a page changes, update the generator, regenerate, and commit both together.
- **Is checked in CI.** The Rust integration test `crates/max-legacy/tests/synthetic_fixtures.rs` checks the manifest against the files.

Each fixture includes edge cases that real systems produce:

- deleted users;
- free Squish frames, with a free chain;
- CP437 bytes ≥ 0x80 in names;
- a message larger than 64 KiB;
- a truncated trailing record;
- a bad frame ID.

## Adding authentic files later

If a sysop donates a real v3 system, or OpenWatcom ever makes the tools runnable:

1. **Get consent** in writing from the system owner to publish the data under GPL-2.0-or-later, alongside the rest of `tests/fixtures/v3/`.
2. **Anonymise** before committing:
   - replace real names, aliases, cities and phone numbers with invented ones of the same length;
   - reset passwords (clear `pwd` and the MD5 bit, or set a known MD5);
   - and rewrite message bodies that contain personal data.

   Do this with a reviewed script, not by hand, and preserve every byte you are not deliberately changing.
3. **Place the files** under `tests/fixtures/v3/data/<source-name>/`, keeping v3's relative paths and file-name case.
4. **Record provenance.** Add an entry to `tests/fixtures/v3/data/MANIFEST.md` with the v3 version and platform that wrote the files, the tool that produced each one, and the SHA-256 of each file.
5. **Promote the format pages.** Add tests that read the authentic files and compare them with the synthetic equivalents. Fix any reference page that disagrees, then promote the confirmed pages to **VERIFIED**, linking the tests.
