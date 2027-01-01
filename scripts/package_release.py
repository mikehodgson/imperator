#!/usr/bin/env python3
"""Package native Imperator binaries and verify a stand-alone fresh install."""

import argparse
import os
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory
import time


ROOT = Path(__file__).resolve().parents[1]
PROGRAMS = ("impctl", "impd", "imp-import", "imp-tools", "impcon", "impcfg")
SUFFIX = ".exe" if os.name == "nt" else ""


def smoke_test(archive, work):
    extracted = work / "bin"
    shutil.unpack_archive(archive, extracted)
    system = work / "new board"

    def command(program, *args):
        return [extracted / f"{program}{SUFFIX}", *args]

    def run(program, *args, **kwargs):
        return subprocess.run(command(program, *args), cwd=work, check=True, timeout=30, **kwargs)

    run(
        "impctl", "init", system, "--non-interactive", "--password-stdin",
        "--telnet", "127.0.0.1:0", "--rlogin", "off", "--ssh", "off",
        input="temporary package smoke test\n", text=True,
    )
    assert "--system" in run("impcfg", "--help", capture_output=True, text=True).stdout
    verify_board(run, system, work)

    with subprocess.Popen(command("impd", "--system", system), cwd=work,
                          stdin=subprocess.DEVNULL) as daemon:
        try:
            deadline = time.monotonic() + 15
            while True:
                status = subprocess.run(
                    command("impctl", "--system", system, "status"), cwd=work,
                    capture_output=True, timeout=5,
                )
                if status.returncode == 0:
                    break
                if daemon.poll() is not None or time.monotonic() >= deadline:
                    detail = status.stderr.decode(errors="replace").strip()
                    raise RuntimeError(f"packaged impd did not start: {detail}")
                time.sleep(0.25)
            run("impctl", "--system", system, "shutdown", "--grace", "0")
            if daemon.wait(timeout=10) != 0:
                raise RuntimeError(f"packaged impd exited with status {daemon.returncode}")
        finally:
            if daemon.poll() is None:
                daemon.kill()
                daemon.wait(timeout=10)


def verify_board(run, system, work):
    run("impctl", "config", "check", system)
    for relative in (
        "menus.ctl", "access.ctl", "msgarea.ctl", "filearea.ctl", "language.ctl", "protocol.ctl",
        "Lang/english.mad", "Hlp/Contents.mec", "Hlp/Contents.bbs", "Rip/Lobby.rbs",
        "Misc/Bad_Pwd.mec", "Misc/Bad_Pwd.mer", "Misc/Bad_Pwd.bbs", "Misc/Bad_Pwd.gbs",
        "Misc/Bad_Pwd.rbs", "M/impv4.mh", "M/Class.mex", "M/Class.vm",
    ):
        asset = system / relative
        if not asset.is_file() or asset.stat().st_size == 0:
            raise RuntimeError(f"fresh install did not supply {relative}")

    for tool, relative_source, relative_compiled in (
        ("mecca", "Misc/Bad_Pwd.mec", "Misc/Bad_Pwd.bbs"),
        ("mex", "M/Class.mex", "M/Class.vm"),
    ):
        output = work / Path(relative_compiled).name
        run("imp-tools", tool, system / relative_source, "--output", output)
        if output.read_bytes() != (system / relative_compiled).read_bytes():
            raise RuntimeError(f"recompiled {relative_source} differs from installed {relative_compiled}")

def package(bin_dir, destination):
    for suffix, format_name in ((".zip", "zip"), (".tar.gz", "gztar")):
        if destination.name.endswith(suffix):
            break
    else:
        raise ValueError("archive must end in .zip or .tar.gz")

    destination.parent.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(prefix="imperator-stage-", dir=destination.parent) as stage_dir:
        stage = Path(stage_dir)
        payload = stage / "payload"
        payload.mkdir()
        for program in PROGRAMS:
            name = f"{program}{SUFFIX}"
            source = bin_dir / name
            if not source.is_file() or source.stat().st_size == 0:
                raise ValueError(f"missing or empty release executable: {source}")
            shutil.copy2(source, payload / name)
        for document in ("README.md", "LICENSE"):
            shutil.copy2(ROOT / document, payload / document)
        if os.name != "nt":
            shutil.copy2(ROOT / "packaging" / "systemd" / "imperator.service", payload)
        archive = Path(shutil.make_archive(stage / "imperator", format_name, root_dir=payload))
        with TemporaryDirectory(prefix="imperator-release-") as work_dir:
            smoke_test(archive, Path(work_dir))
        archive.replace(destination)
    print(f"Verified package: {destination}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bin_dir", type=Path, help="directory containing the native binaries")
    parser.add_argument("archive", type=Path, help="output .zip or .tar.gz file")
    args = parser.parse_args()
    package(args.bin_dir.resolve(), args.archive.resolve())
