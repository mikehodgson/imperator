# Obtaining Maximus fixtures

> **Status: VERIFIED** for the facts about what is available. This page describes a procedure; it is not a format.

Stories: M0-E02-S02, M0-E02-S04. The fixtures live in `tests/fixtures/v3/`, which is described in its own `README.md`.

## Summary

Imperator has three fixture sources, in order of authority:

| Source | Location | Status |
|---|---|---|
| Authentic data files written by a running Maximus | `tests/fixtures/v3/data/` | `data/dosbox-lab/`: anonymised output of the local [DOSBox lab](#dosbox-lab) (users, callers, statistics, Squish areas, one FB file area) |
| Authentic files shipped with the Maximus sources | `tests/fixtures/v3/system/` | sample `.ctl`/`.mec`/`.mad`/`.mex` sources, plus one compiled binary, `Lang/english.ltf` |
| Synthetic files generated from our reference pages | `tests/fixtures/v3/synthetic/` | primary source for binary formats today |

## Building or running the authentic tools

The original plan for this story was to run the Maximus tools (SILT, MAID, MECCA, MEX, FB, Max and Squish utilities) and capture the files they write. The Maximus 3.02 sources in `v3/` can't be built:

- **No binaries in the source tree.** The Maximus 3.02 archive contains only sources.
- **No toolchain.** The sources build with Watcom C 10.x/11 driven by `dmake` (see `v3/bin/setwc*.bat`, `v3/binnt/setwc11.bat`, `v3/cc/dmake40.zip`). That commercial compiler is no longer available. The code also relies on 16-bit DOS and OS/2 APIs and on compiler-specific extensions.

The project owner later supplied the **Maximus 3.01 release archives**: `max301c.zip` (DOS core), `max301r.zip` (runtime, including `sysr.fiz`), `max301p.zip` and `max301n.zip` (Win32). The DOS executables run under DOSBox. This is the **DOSBox lab** (M0-E02-S04), described below. The archives are not redistributed; get them from the owner or the original release.

### Options considered

| Option | Decision |
|---|---|
| Port the Maximus build to OpenWatcom v2 (the community successor) | Rejected for now. It would be a substantial porting project of its own, and the project owner has ruled it out. |
| Run the 3.01 DOS release under DOSBox | **Adopted** (M0-E02-S04). It is local-only; see below. |
| Download third-party Maximus binaries | Rejected. Their provenance and licence are unclear. |
| Ask a sysop for a real Maximus system | Still useful: it would give long-lived data (tossed echomail, many users) that a lab can't. |

## DOSBox lab

`scripts/v3-lab/` stages the release and writes the DOSBox configurations; see its `README.md` for the procedure. `crates/imp-v3-lab` is a dev-only binary that reads the lab's `C:\MAX` and checks the authentic files against Imperator's parsers and these reference pages:

```text
cargo run -p imp-v3-lab -- <lab>/dos/MAX
```

A lab run with two local users, a private message, a public message, a reply and a read was checked as follows:

| Original output | Result |
|---|---|
| Installed `.CTL` files | Imperator loads all 9 control files after remapping `C:\MAX`, and parses 12 access classes, 4 message areas and 4 file areas with no access, area or settings diagnostics. |
| SILT `ACCESS.DAT` | Every field of all 12 compiled classes agrees with Imperator's `access.ctl` parser: limits, ratios, flag masks, heap strings and old-privilege mappings. |
| Squish `.SQD`/`.SQI` | Base headers, frame chains, `prev`/`last_frame` links, index offsets/UIDs/To-hashes, the UID-valid attribute, SOH-led control information and XMSG stamps match [squish.md](squish.md). `max_msg` equals the area's `Renum Max`. A reply sets the child's `replyto` and the parent's `replies[]`. |
| Squish `.SQL` | One `u32` UMSGID per `lastread_ptr` slot. Maximus zero-fills lower slots, and areas nobody has read keep 0-byte files. |
| `USER.BBS`/`USER.IDX` | 460-byte records with matching name and alias hashes. Every privilege maps to a class, and Imperator's access evaluator accepts it. |
| `CALLERS.BBS` | 128-byte records as in [callers-stats.md](callers-stats.md). Stamps round-trip through `DosStamp`, login ≤ logoff, the reserved bytes are zero, and callers are in `USER.BBS`. |
| `BBSTAT01.BBS` | 67 bytes. `msgs_written` equals the sum of `CALLERS.BBS` posted counts, and `lastuser` is the final caller. |
| `LASTUS01.BBS` | A copy of the caller's `USER.BBS` record taken at logon. It differs only at `timeremaining` (offset 110) and today's `call` count (232), which are updated at logoff. |
| FB `FILES.DAT`/`.IDX`/`.DMP` | The sample record, area and global indexes, description, access string, size and stamps match the input. |
| MAID `ENGLISH.LTF` | DOS MAID 3.01 compiles `system/Lang/english.mad` to **52,256 bytes**, while the checked-in `english.ltf` is 52,281 bytes. The shipped file came from a different MAID build; byte parity is not established. |

Other findings:

- Without `-c`, `MAX` gives a new local user `Logon Level` (Limited) rather than SysOp. The lab always runs `max -k -c`.
- The 3.01 install has `m\headmsg.mex` but not the compiled `HEADMSG.VM`, so every session logs `MEX: can't read file 'm\headmsg'`. This is a Maximus packaging issue.

The verifier is a cross-check, not a test suite: CI builds it and runs its unit tests over the synthetic fixtures. The lab output itself was anonymised by `scripts/fixtures/anonymise_lab.py` and committed as `tests/fixtures/v3/data/dosbox-lab/` (M2-E02), where the `imp-legacy` codec tests read it in CI.

## Consequences

- **A page is VERIFIED only when a committed test reads an authentic file.** [user-file.md](user-file.md), [squish.md](squish.md), [sdm.md](sdm.md), [file-areas.md](file-areas.md) and [callers-stats.md](callers-stats.md) are VERIFIED by the `imp-legacy` tests over `data/dosbox-lab/`. Formats the lab has not produced, such as LZSS Squish frames or the *.MSG high-water marker, stay **SURVEYED**: a complete offset table derived from the headers and exercised by synthetic fixtures.
- **Edge cases still come from synthetic fixtures.** The lab data is small: two users, three messages and one file. Corruption, free frames, large messages and CP437 names are tested with `synthetic/`, which proves only that Imperator matches *our reading* of the Maximus headers.
- **The compiled language file is the other authentic binary.** `system/Lang/english.ltf` is the compiled English language file shipped with the sources, together with the generated headers `english.lth` and `english.mh`. It will be the reference fixture for the language-file reader in M1-E04-S04. That reader should also be tested against a lab-built `.LTF`, given the size difference above.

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
- **Is checked in CI.** The Rust integration test `crates/imp-legacy/tests/synthetic_fixtures.rs` checks the manifest against the files.

Each fixture includes edge cases that real systems produce:

- deleted users;
- free Squish frames, with a free chain;
- CP437 bytes ≥ 0x80 in names;
- a message larger than 64 KiB;
- a truncated trailing record;
- a bad frame ID.

## Adding authentic files

To commit lab output or files from a donated Maximus system (`scripts/fixtures/anonymise_lab.py` implements steps 2-4 for lab output):

1. **Get consent** in writing from the system owner (for lab output, use only invented details) to publish the data under GPL-2.0-or-later, alongside the rest of `tests/fixtures/v3/`.
2. **Anonymise** before committing:
   - replace real names, aliases, cities and phone numbers with invented ones of the same length;
   - reset passwords (clear `pwd` and the MD5 bit, or set a known MD5);
   - and rewrite message bodies that contain personal data.

   Do this with a reviewed script, not by hand, and preserve every byte you are not deliberately changing.
3. **Place the files** under `tests/fixtures/v3/data/<source-name>/`, keeping Maximus's relative paths and file-name case.
4. **Record provenance.** Add an entry to `tests/fixtures/v3/data/MANIFEST.md` with the Maximus version and platform that wrote the files, the tool that produced each one, and the SHA-256 of each file.
5. **Promote the format pages.** Add tests that read the authentic files and compare them with the synthetic equivalents. Fix any reference page that disagrees, then promote the confirmed pages to **VERIFIED**, linking the tests.
