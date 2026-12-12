#!/usr/bin/env python3
"""Stage a Maximus 3.01 DOSBox lab from the original release archives.

Usage:
    python scripts/v3-lab/stage.py prepare --archives DIR --lab DIR
    python scripts/v3-lab/stage.py samples --lab DIR

`prepare` unpacks max301c.zip and sysr.fiz (from max301r.zip) into
LAB/dos/SETUP and writes the DOSBox configurations into LAB. Run
`dosbox -conf LAB/dosbox-install.conf` next. `samples` runs after the install
and adds the inputs for the FB and MAID runs. Neither step touches an existing
USER.BBS or message base. See scripts/v3-lab/README.md.
"""
from __future__ import annotations

import argparse
import shutil
import sys
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
FIXTURES = HERE.parent.parent / "tests" / "fixtures" / "v3" / "system"
CONFIGS = ["install", "run", "fb", "maid", "silt"]
MAID_INPUTS = ["english.mad", "colors.lh", "rip.lh", "user.lh"]


def write_crlf(path: Path, text: str) -> None:
    path.write_bytes(text.replace("\r\n", "\n").replace("\n", "\r\n").encode("ascii"))


def prepare(archives: Path, lab: Path) -> None:
    setup = lab / "dos" / "SETUP"
    setup.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(archives / "max301c.zip") as core:
        core.extractall(setup)
    with zipfile.ZipFile(archives / "max301r.zip") as runtime:
        name = next(n for n in runtime.namelist() if n.lower() == "sysr.fiz")
        (setup / "sysr.fiz").write_bytes(runtime.read(name))
    dos = str((lab / "dos").resolve())
    for config in CONFIGS:
        template = (HERE / f"dosbox-{config}.conf").read_text(encoding="ascii")
        (lab / f"dosbox-{config}.conf").write_text(template.replace("@DOS@", dos), encoding="ascii")
    print(f"Staged {setup}; next run: dosbox -conf {lab / 'dosbox-install.conf'}")


def samples(lab: Path) -> None:
    dos = lab / "dos"
    max_dir = dos / "MAX"
    if not (max_dir / "MAX.PRM").exists():
        sys.exit(f"{max_dir} has no MAX.PRM; run the installer first")
    area = max_dir / "FILE" / "UTIL"
    area.mkdir(parents=True, exist_ok=True)
    write_crlf(area / "CHECK.TXT", "Maximus compatibility test payload.\n")
    write_crlf(area / "FILES.BBS", "CHECK.TXT Maximus compatibility test file\n")
    write_crlf(max_dir / "LABTOOLS.BAT", (HERE / "LABTOOLS.BAT").read_text(encoding="ascii"))

    maid = dos / "MAIDTEST"
    maid.mkdir(exist_ok=True)
    for name in MAID_INPUTS:
        shutil.copyfile(FIXTURES / "Lang" / name, maid / name)
    write_crlf(maid / "COMPILE.BAT", (HERE / "COMPILE.BAT").read_text(encoding="ascii"))
    # user.lh includes ../m/mexbank.lh and ../m/mexchat.lh, so they live in C:\M.
    (dos / "M").mkdir(exist_ok=True)
    for name in ["mexbank.lh", "mexchat.lh"]:
        shutil.copyfile(FIXTURES / "M" / name, dos / "M" / name)
    print(f"Samples staged under {dos}")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    prep = commands.add_parser("prepare", help="unpack the release and write DOSBox configurations")
    prep.add_argument("--archives", type=Path, required=True, help="directory holding max301c.zip and max301r.zip")
    prep.add_argument("--lab", type=Path, required=True, help="lab directory to create")
    sample = commands.add_parser("samples", help="add the FB and MAID inputs after installing")
    sample.add_argument("--lab", type=Path, required=True)
    args = parser.parse_args()
    if args.command == "prepare":
        prepare(args.archives, args.lab)
    else:
        samples(args.lab)


if __name__ == "__main__":
    main()
