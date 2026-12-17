#!/usr/bin/env python3
"""Build the native Imperator packages from an existing x86-64 binary directory."""

import argparse
from pathlib import Path
import re
import shutil
import subprocess
from tempfile import TemporaryDirectory

from package_release import PROGRAMS, ROOT


PACKAGING = ROOT / "packaging"
DESCRIPTION = "Imperator BBS server and offline administration tools"


def build_msi(binaries, dist, version):
    subprocess.run([
        "wix", "build", "-arch", "x64", "-d", f"BinDir={binaries}",
        "-d", f"RepoDir={ROOT}", "-d", f"Version={version}",
        PACKAGING / "windows" / "imperator.wxs",
        "-pdbtype", "none", "-o", dist / f"imperator-{version}-x64.msi",
    ], check=True)


def script(name):
    return (PACKAGING / "linux" / name).read_text(encoding="ascii")


def build_deb(payload, dist, version):
    control = payload / "DEBIAN"
    control.mkdir()
    (control / "control").write_text(
        f"Package: imperator\nVersion: {version}\nSection: net\nPriority: optional\n"
        "Architecture: amd64\nMaintainer: Imperator maintainers\n"
        "Depends: libc6 (>= 2.39), libgcc-s1, passwd, util-linux\n"
        f"Description: {DESCRIPTION}\n",
        encoding="ascii",
    )
    for name, body in (
        ("preinst", script("pre-install")),
        ("postinst", script("post-install")),
        ("prerm", f'if [ "$1" = remove ]; then\n{script("pre-remove")}fi\n'),
        ("postrm", f'if [ "$1" = remove ] || [ "$1" = purge ]; then\n{script("post-remove")}fi\n'),
    ):
        (control / name).write_text(f"#!/bin/sh\nset -eu\n{body}", encoding="ascii")
        (control / name).chmod(0o755)
    subprocess.run([
        "dpkg-deb", "--root-owner-group", "--build", payload, dist / f"imperator_{version}_amd64.deb",
    ], check=True)


def build_rpm(payload, temp, dist, version):
    shutil.make_archive(str(temp / "payload"), "tar", root_dir=payload)
    spec = temp / "imperator.spec"
    spec.write_text(f"""\
Name: imperator
Version: {version}
Release: 1
Summary: {DESCRIPTION}
License: MIT
BuildArch: x86_64
Source0: payload.tar
Requires(pre): findutils
Requires(post): shadow-utils, util-linux
%global debug_package %{{nil}}
%global __brp_strip %{{nil}}
%global __brp_strip_comment_note %{{nil}}

%description
{DESCRIPTION}.

%install
mkdir -p "%{{buildroot}}"
tar -xf "%{{SOURCE0}}" -C "%{{buildroot}}"

%pre
set -eu
{script("pre-install")}
%post
set -eu
{script("post-install")}
%preun
set -eu
if [ "$1" -eq 0 ]; then
{script("pre-remove")}fi

%postun
set -eu
{script("post-remove")}
%files
%defattr(-,root,root,-)
{chr(10).join(f"/usr/bin/{program}" for program in PROGRAMS)}
/usr/lib/systemd/system/imperator.service
%doc /usr/share/doc/imperator/README.md
%license /usr/share/doc/imperator/LICENSE
""", encoding="ascii")
    subprocess.run([
        "rpmbuild", "-bb", "--define", f"_topdir {temp}", "--define", f"_sourcedir {temp}",
        "--define", "_build_id_links none", spec,
    ], check=True)
    shutil.copy2(temp / "RPMS" / "x86_64" / f"imperator-{version}-1.x86_64.rpm", dist)


def build_linux(kind, binaries, dist, version):
    with TemporaryDirectory(prefix="imperator-native-") as directory:
        temp = Path(directory)
        payload = temp / "payload"
        for program in PROGRAMS:
            target = payload / "usr" / "bin" / program
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(binaries / program, target)
            target.chmod(0o755)
        for source, relative in (
            (ROOT / "README.md", "usr/share/doc/imperator/README.md"),
            (ROOT / "LICENSE", "usr/share/doc/imperator/LICENSE"),
            (PACKAGING / "systemd" / "imperator.service", "usr/lib/systemd/system/imperator.service"),
        ):
            target = payload / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source, target)
            target.chmod(0o644)
        if kind == "deb":
            build_deb(payload, dist, version)
        else:
            build_rpm(payload, temp, dist, version)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("kind", choices=("msi", "deb", "rpm"))
    parser.add_argument("bin_dir", type=Path)
    parser.add_argument("dist", type=Path)
    parser.add_argument("--version", required=True, help="numeric MAJOR.MINOR.PATCH package version")
    args = parser.parse_args()
    if not re.fullmatch(r"(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)", args.version):
        parser.error("--version must have three numeric components")
    if any(int(part) > limit for part, limit in zip(args.version.split("."), (255, 255, 65535))):
        parser.error("--version exceeds the MSI version component limits")
    args.dist.mkdir(parents=True, exist_ok=True)
    if args.kind == "msi":
        build_msi(args.bin_dir.resolve(), args.dist.resolve(), args.version)
    else:
        build_linux(args.kind, args.bin_dir.resolve(), args.dist.resolve(), args.version)
