# Authentic v3 data files

This directory is **reserved** for binary data files written by a running Maximus v3 system: USER.BBS, Squish bases, FILES.DAT, CALLERS.BBS and the like.

None are committed yet. The local DOSBox lab (`scripts/v3-lab/`) produces them from the Maximus 3.01 DOS release and `crates/max-v3-lab` cross-checks them, but its output stays local until it is anonymised. See [fixture-generation.md](../../../../docs/v3-reference/fixture-generation.md) for the lab findings and the procedure for adding files.

## Manifest

| Path | Size | SHA-256 | Written by | Notes |
|---|---|---|---|---|
| *(none)* | | | | |

The only authentic v3 binary in this repository is the compiled language file `../system/Lang/english.ltf`, which MAID built from `english.mad` and which ships with the v3 sources. It and every other sample file are listed in `../system.MANIFEST.txt`.

Until authentic files arrive, binary-format tests use the generated files in `../synthetic/`.
