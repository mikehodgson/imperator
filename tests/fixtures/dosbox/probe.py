"""Verify DOSBox-X's serial byte stream and guest-visible carrier loss."""

import argparse
import os
from pathlib import Path
import shutil
import socket
import subprocess
import tempfile


SOURCE = Path(__file__).with_name("serial.asm")
PAYLOAD = b"\x00\x80\xff\xff\r\n"


def read_exact(stream, expected):
    received = bytearray()
    while len(received) < len(expected):
        data = stream.recv(len(expected) - len(received))
        if not data:
            break
        received.extend(data)
    if received != expected:
        raise RuntimeError(f"expected {expected!r}, received {bytes(received)!r}")


def config(directory, serial, command):
    path = directory / "probe.conf"
    path.write_text(
        "[sdl]\noutput=surface\n"
        "[dosbox]\nquit warning=false\n"
        "[cpu]\ncycles=fixed 12000\n"
        "[mixer]\nnosound=true\n"
        "[midi]\nmpu401=none\nmididevice=none\n"
        f"[serial]\nserial1={serial}\n"
        "[autoexec]\n@echo off\n"
        f'mount c "{directory}"\nc:\n{command}\nexit\n',
        encoding="utf-8",
    )
    return path


def probe(args, fossil):
    with tempfile.TemporaryDirectory(prefix="max-dos-probe-") as tmp:
        directory = Path(tmp)
        program = directory / ("FOSSIL.COM" if fossil else "UART.COM")
        flags = ["-DFOSSIL=1"] if fossil else []
        subprocess.run(
            [args.nasm, "-f", "bin", *flags, "-o", program, SOURCE], check=True
        )
        command = program.name
        if fossil:
            shutil.copyfile(args.fossil, directory / "FOSSIL.EXE")
            command = f"FOSSIL.EXE -P1 -E- {command}"
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as listener:
            listener.bind(("127.0.0.1", 0))
            listener.listen(1)
            listener.settimeout(15)
            options = {}
            extra = []
            guest = None
            bridge = None
            if args.inherited:
                guest = socket.create_connection(listener.getsockname(), timeout=15)
                bridge, _ = listener.accept()
                guest.setblocking(True)
                handle = guest.fileno()
                extra = ["-socket", str(handle)]
                if os.name == "nt":
                    guest.set_inheritable(True)
                    startup = subprocess.STARTUPINFO()
                    startup.lpAttributeList = {"handle_list": [handle]}
                    options["startupinfo"] = startup
                else:
                    options["pass_fds"] = (handle,)
                serial = "nullmodem inhsocket:1"
            else:
                serial = f"nullmodem server:127.0.0.1 port:{listener.getsockname()[1]}"
            try:
                path = config(directory, f"{serial} transparent:1 telnet:0", command)
                with (directory / "emulator.log").open("w+b") as output:
                    process = subprocess.Popen(
                        [args.dosbox, "-conf", path, "-nogui", "-nomenu", "-fastlaunch", *extra],
                        cwd=directory,
                        env=dict(os.environ, SDL_VIDEODRIVER="dummy", SDL_AUDIODRIVER="dummy"),
                        stdin=subprocess.DEVNULL,
                        stdout=output,
                        stderr=subprocess.STDOUT,
                        **options,
                    )
                    try:
                        if guest is not None:
                            guest.close()
                        if bridge is None:
                            bridge, _ = listener.accept()
                        bridge.settimeout(10)
                        read_exact(bridge, b"SERIAL-READY")
                        for value in PAYLOAD:
                            bridge.sendall(bytes([value]))
                            read_exact(bridge, bytes([value]))
                        bridge.sendall(b"~")
                        read_exact(bridge, b"~")
                        bridge.shutdown(socket.SHUT_WR)
                        status = process.wait(timeout=10)
                        marker = (directory / "CARRIER.OK").is_file()
                        if status != 0 or not marker:
                            raise RuntimeError(f"carrier check: DOSBox exit={status}, marker={marker}")
                    except (OSError, RuntimeError, subprocess.TimeoutExpired) as error:
                        output.seek(0)
                        log = output.read().decode(errors="replace").strip()
                        raise RuntimeError(f"{program.name}: {error}\n{log}") from error
                    finally:
                        if process.poll() is None:
                            process.kill()
                            process.wait()
            finally:
                if guest is not None:
                    guest.close()
                if bridge is not None:
                    bridge.close()
    print(f"{program.name}: carrier, binary echo, and disconnect verified")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dosbox", type=Path, required=True)
    parser.add_argument("--nasm", type=Path, required=True)
    parser.add_argument("--fossil", type=Path)
    parser.add_argument("--inherited", action="store_true")
    args = parser.parse_args()
    args.dosbox = args.dosbox.resolve(strict=True)
    args.nasm = args.nasm.resolve(strict=True)
    probe(args, False)
    if args.fossil is not None:
        probe(args, True)


if __name__ == "__main__":
    main()
