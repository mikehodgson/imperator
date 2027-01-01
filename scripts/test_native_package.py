#!/usr/bin/env python3
"""Install and exercise one Imperator package on a disposable runner or container."""

import argparse
from contextlib import closing, contextmanager
import os
from pathlib import Path
import secrets
import shutil
import socket
import sqlite3
import subprocess
from tempfile import TemporaryDirectory
import time

from package_release import ROOT, SUFFIX, verify_board


WINDOWS = os.name == "nt"
BIN = Path(os.environ["ProgramFiles"]) / "Imperator" if WINDOWS else Path("/usr/bin")
BOARD = BIN / "Board" if WINDOWS else Path("/var/lib/imperator")
TELNET_PORT = 2323
SSH_PORT = 2222
CALLER = "PackageSmoke"
SUBJECT = "Installed package smoke test"
MESSAGE = "Written through the installed BBS."
PAYLOAD = b"Downloaded from the installed Imperator BBS.\r\n"
MENU = b"Select an option: "


def run(*args, **kwargs):
    return subprocess.run(args, check=True, timeout=90, **kwargs)


def tools(program, *args, **kwargs):
    return run(BIN / f"{program}{SUFFIX}", *args, **kwargs)


def board_command(program, *args, **kwargs):
    prefix = () if WINDOWS else ("runuser", "-u", "imperator", "--")
    return run(*prefix, BIN / f"{program}{SUFFIX}", *args, **kwargs)


class Caller:
    def __init__(self):
        self.socket = socket.create_connection(("127.0.0.1", TELNET_PORT), timeout=15)
        self.pending = b""

    def close(self):
        self.socket.close()

    def wait(self, prompt):
        while prompt not in self.pending:
            try:
                data = self.socket.recv(4096)
            except TimeoutError as error:
                raise RuntimeError(f"caller did not receive {prompt!r}: {self.pending!r}") from error
            if not data:
                raise RuntimeError(f"caller disconnected before {prompt!r}: {self.pending!r}")
            self.pending += data
        screen, self.pending = self.pending.split(prompt, 1)
        return screen

    def send(self, value):
        self.socket.sendall(value.encode("ascii") + b"\r")

    def answer(self, prompt, value):
        screen = self.wait(prompt)
        self.send(value)
        return screen


def login(name, password, caller):
    caller.answer(b"Name: ", name)
    caller.answer(b"Password: ", password)
    assert b"Imperator lobby:" in caller.wait(MENU)


def check_failed_login():
    with closing(Caller()) as caller:
        caller.answer(b"Name: ", "Sysop")
        for _ in range(5):
            caller.answer(b"Password: ", "incorrect-smoke-password")
        caller.wait(b"Sign-in attempts exhausted.")
        caller.wait(b"Never include your current or proposed password")


def check_callers(sysop_password):
    with closing(Caller()) as caller:
        login("Sysop", sysop_password, caller)

    password = secrets.token_urlsafe(24)
    with closing(Caller()) as caller:
        caller.answer(b"Name: ", CALLER)
        caller.answer(b"Last name: ", "")
        assert b"Account not found" in caller.answer(b"? [y/N] ", "y")
        assert b"Create your Imperator account" in caller.answer(b"City or location: ", "Seattle")
        assert b"A little about you" in caller.answer(b"Choose a password: ", password)
        caller.answer(b"Repeat the password: ", password)
        for prompt, choice in [(b"Video [", "TTY"), (b"Charset [", "UTF-8")]:
            caller.wait(prompt)
            caller.answer(b"]: ", choice)
        assert b"Welcome to " in caller.wait(MENU)

    with closing(Caller()) as caller:
        login(CALLER, password, caller)
        caller.send("h")
        assert b"Access classes" in caller.answer(MENU, "l")
        assert b"Normal: 45 minutes per call" in caller.answer(MENU, "b")
        caller.answer(MENU, "m")
        assert b"Message desk" in caller.answer(MENU, "c")
        caller.answer(b"Comment subject", SUBJECT)
        caller.wait(b"Enter your private comment.")
        caller.send(MESSAGE)
        caller.send(".")
        assert b"Saved." in caller.wait(MENU)


def check_download(work):
    key = work / "smoke_key"
    run("ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", key)
    public = BOARD / "smoke_key.pub"
    shutil.copyfile(key.with_suffix(".pub"), public)
    try:
        board_command("impctl", "--system", BOARD, "user-keys", "add", CALLER, public)
    finally:
        public.unlink()
    result = run("ssh-keyscan", "-T", "10", "-t", "ed25519", "-p", str(SSH_PORT), "127.0.0.1",
                 capture_output=True)
    (work / "known_hosts").write_bytes(result.stdout)
    config = work / "ssh_config"
    config.write_text(
        f"Host package-smoke\n  HostName 127.0.0.1\n  User {CALLER}\n  Port {SSH_PORT}\n"
        "  UserKnownHostsFile known_hosts\n  StrictHostKeyChecking yes\n"
        "  IdentityFile smoke_key\n  IdentitiesOnly yes\n",
        encoding="ascii",
    )
    run("sftp", "-F", "ssh_config", "-b", "-", "package-smoke", cwd=work,
        input="get /UPLOADS/package.txt downloaded.txt\n", text=True)
    assert (work / "downloaded.txt").read_bytes() == PAYLOAD


@contextmanager
def daemon():
    if WINDOWS:
        run("powershell.exe", "-NoProfile", "-NonInteractive", "-Command",
            "$ErrorActionPreference='Stop'; Start-Service Imperator; "
            "(Get-Service Imperator).WaitForStatus('Running', [TimeSpan]::FromSeconds(45))")
    elif Path("/run/systemd/system").is_dir():
        run("systemctl", "start", "imperator.service")
    else:
        # RPM tests run in a Fedora container without a systemd PID 1.
        with subprocess.Popen(["runuser", "-u", "imperator", "--", BIN / "impd", "--system", BOARD]) as process:
            try:
                deadline = time.monotonic() + 30
                while True:
                    status = subprocess.run(
                        ["runuser", "-u", "imperator", "--", BIN / "impctl", "--system", BOARD, "status"],
                        capture_output=True, timeout=5,
                    )
                    if status.returncode == 0:
                        break
                    if process.poll() is not None or time.monotonic() >= deadline:
                        raise RuntimeError(f"installed daemon not ready: {status.stderr!r}")
                    time.sleep(0.25)
                yield
                board_command("impctl", "--system", BOARD, "shutdown", "--grace", "0")
                if process.wait(timeout=15):
                    raise RuntimeError(f"installed daemon exited with status {process.returncode}")
            finally:
                if process.poll() is None:
                    process.terminate()
                    process.wait(timeout=15)
        return
    try:
        yield
    finally:
        if WINDOWS:
            run("powershell.exe", "-NoProfile", "-NonInteractive", "-Command",
                "$ErrorActionPreference='Stop'; Stop-Service Imperator; "
                "(Get-Service Imperator).WaitForStatus('Stopped', [TimeSpan]::FromSeconds(45))")
        else:
            run("systemctl", "stop", "imperator.service")


def verify_preserved():
    assert (BOARD / "max.ctl").is_file()
    assert (BOARD / "File" / "Uploads" / "package.txt").read_bytes() == PAYLOAD
    with closing(sqlite3.connect(f"{(BOARD / 'Imperator.db').as_uri()}?mode=ro", uri=True)) as db:
        row = db.execute("SELECT from_name, body FROM messages WHERE subject = ?", (SUBJECT,)).fetchone()
        assert row and row[0] == CALLER and MESSAGE in row[1], row


def configure_login_smoke_test(board):
    config = board / "max.ctl"
    lines = config.read_bytes().splitlines(keepends=True)
    matches = [i for i, line in enumerate(lines) if line.rstrip(b"\r\n") == b"System Section"]
    if len(matches) != 1 or not lines[matches[0]].endswith(b"\n"):
        raise RuntimeError("expected one System Section in the installed max.ctl")
    line = lines[matches[0]]
    ending = b"\r\n" if line.endswith(b"\r\n") else b"\n"
    lines.insert(matches[0] + 1, b"    Ban Attempts 10" + ending)
    config.write_bytes(b"".join(lines))


def test_install(package, work):
    kind = package.suffix
    if WINDOWS:
        log = work / "msi.log"
        install = ["msiexec.exe", "/i", package, "/quiet", "/norestart", "/l*v", log]
        uninstall = ["msiexec.exe", "/x", package, "/quiet", "/norestart"]
    elif kind == ".deb":
        install = ["dpkg", "--install", package]
        uninstall = ["dpkg", "--purge", "imperator"]
    else:
        # This is the locally built RPM, not a package from a distributor's signed repository.
        install = ["rpm", "--install", "--nosignature", package]
        uninstall = ["rpm", "--erase", "imperator"]

    if BOARD.exists():
        raise RuntimeError("refusing to test native installation over an existing board")
    def installer_log():
        raw = log.read_bytes()
        encoding = "utf-16" if raw.startswith((b"\xff\xfe", b"\xfe\xff")) else "utf-8"
        return raw.decode(encoding, errors="replace")

    result = subprocess.run(install, timeout=120)
    if result.returncode:
        if WINDOWS and log.is_file():
            print(installer_log())
        result.check_returncode()
    assert "--system" in tools("impcfg", "--help", capture_output=True, text=True).stdout
    verify_board(tools, BOARD, work)
    configure_login_smoke_test(BOARD)
    if not WINDOWS:
        run("systemd-analyze", "verify", "/usr/lib/systemd/system/imperator.service")
    sysop_password = secrets.token_urlsafe(24)
    board_command("impctl", "--system", BOARD, "set-password", "Sysop", "--password-stdin",
                  input=f"{sysop_password}\n", text=True)
    (BOARD / "File" / "Uploads" / "package.txt").write_bytes(PAYLOAD)
    board_command("imp-tools", "impfb", "--system", BOARD, "--area", "UPLOADS")
    with daemon():
        check_callers(sysop_password)
        check_download(work)
        check_failed_login()

    run(*uninstall)
    assert not (BIN / f"impd{SUFFIX}").exists()
    assert not (BIN / f"impcfg{SUFFIX}").exists()
    if WINDOWS:
        run("powershell.exe", "-NoProfile", "-NonInteractive", "-Command",
            "if (Get-Service Imperator -ErrorAction SilentlyContinue) { exit 1 }")
    else:
        assert not Path("/usr/lib/systemd/system/imperator.service").exists()
    verify_preserved()

    shutil.rmtree(BOARD)
    BOARD.mkdir(parents=True)
    legacy = BOARD / "max.ctl"
    shutil.copyfile(ROOT / "tests" / "fixtures" / "v3" / "system" / "max.ctl", legacy)
    original = legacy.read_bytes()
    result = subprocess.run(install, capture_output=True, text=True, timeout=120)
    diagnostic = installer_log() if WINDOWS else result.stderr
    assert result.returncode != 0 and "init --upgrade" in diagnostic and "--dry-run" in diagnostic, diagnostic
    assert legacy.read_bytes() == original and not (BOARD / "Imperator.db").exists()
    shutil.rmtree(BOARD)
    print(f"Verified fresh install, calling sessions, uninstall and v3 detection: {package.name}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("package", type=Path)
    args = parser.parse_args()
    if not args.package.is_file() or args.package.suffix not in (".msi", ".deb", ".rpm"):
        parser.error("provide a built MSI, DEB or RPM package")
    with TemporaryDirectory(prefix="imperator-installed-") as directory:
        test_install(args.package.resolve(), Path(directory))
