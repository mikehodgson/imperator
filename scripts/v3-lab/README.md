# Maximus 3.01 DOSBox lab

This lab runs the original Maximus 3.01 DOS release under DOSBox. The files it
writes (`.CTL`-compiled data, Squish bases, `USER.BBS`, `CALLERS.BBS` and the
rest) are then checked with `crates/imp-v3-lab` against the layouts in
[`docs/v3-reference/`](../../docs/v3-reference/). It is a development aid only.
Nothing here ships, and no Maximus binary or generated data is committed.

## Requirements

- DOSBox 0.74-3 (or a compatible build).
- The 3.01 release archives: `max301c.zip` (core DOS install) and
  `max301r.zip` (for `sysr.fiz`). The Win32 `max301n.zip` is not used.
- Python 3.11+, plus a Rust toolchain for the verifier.

## Procedure

1. Stage the installer and generate the DOSBox configurations, which mount
   `LAB/dos` as `C:`:

   ```sh
   python scripts/v3-lab/stage.py prepare --archives <dir with zips> --lab <lab>
   ```

2. Run `dosbox -conf <lab>/dosbox-install.conf`. In `INSTALL.EXE`, choose a new
   DOS installation at `C:\MAX`, decline FidoNet setup, and let it compile the
   shipped control files.
3. Add the sample inputs for FB and MAID:

   ```sh
   python scripts/v3-lab/stage.py samples --lab <lab>
   ```

4. Run `dosbox -conf <lab>/dosbox-run.conf` to start `max -k -c` locally.
   Without `-c`, the first user is given the `Logon Level` (Limited, 20)
   instead of SysOp. Log on with invented details, post a private and a public
   message, read a message so a `.SQL` last-read pointer is written, and log off.
5. Optionally run `dosbox-fb.conf` (FB `-a` over `FILE\UTIL\CHECK.TXT`),
   `dosbox-maid.conf` (MAID `-p` over the Imperator language fixture into
   `C:\MAIDTEST`) and `dosbox-silt.conf` (recompile the `.CTL` files). Each one
   leaves a `*-LAB.LOG` file behind.
6. Verify:

   ```sh
   cargo run -p imp-v3-lab -- <lab>/dos/MAX
   ```

   The verifier exits non-zero on the first disagreement. Files the lab has not
   produced yet (no callers, no FB run) are reported and skipped.

The findings and the remaining gaps are recorded in
[`docs/v3-reference/fixture-generation.md`](../../docs/v3-reference/fixture-generation.md).

## Data handling

Lab output contains whatever names and details were typed in at logon. Use
invented details. Do not commit lab files or attach them to issues: they go in
`tests/fixtures/v3/data/` only after anonymisation and a manifest entry.
