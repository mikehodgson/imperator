# DOSBox virtual serial interfaces

Status: VERIFIED for the probe matrix below.

The emulator provides the UART. In **TCP client mode**, DOSBox-X connects one
emulated COM port to a host loopback listener. `transparent:1 telnet:0`
preserves bytes including `FF` rather than treating them as Telnet or
null-modem control sequences. The guest sees DCD asserted on connection and
deasserted on TCP EOF. No physical modem, guest network stack, or DOSBox
server listener is needed.

For FOSSIL doors, **WWIVFOSS** supplies the guest `INT 14h` API over that
UART. Start it with `-P1 -E-` for COM1 and raw bytes; default in-band
signaling and forced carrier (`-C`) are not appropriate for this bridge.
It initializes the UART at 38400 baud, 8N1. A direct-COM program reads
the same UART through its I/O registers without a resident driver.

## Probe results

| Host | DOSBox-X SDL2, x86-64 | Direct UART | FOSSIL Revision 5 |
|---|---|---|---|
| Windows 11 | [2026.12.01 VS build](https://github.com/joncampbell123/dosbox-x/releases/tag/dosbox-x-v2026.12.01) | Binary echo and DCD loss passed | Detection, init, status, echo, and DCD loss passed |
| Ubuntu 26.04 under WSL | `dosbox-x` package `2026.01.02+dfsg-2` | Binary echo and DCD loss passed | Detection, init, status, echo, and DCD loss passed |

Both hosts also opened and exchanged bytes with the emulator's inherited
socket option (`inhsocket:1` and `-socket`), but DOSBox-X terminated
abnormally on disconnect before the UART probe could record carrier loss.
**Use outbound client mode**, not inherited sockets, for DOSBox doors.
The host must allocate a separate `127.0.0.1` listener per invocation,
close the listener after its emulator connects, and signal disconnect by
closing the stream and allowing a bounded guest exit before forcefully
reaping the emulator. Native socket door profiles are unaffected.

## Reproduce

Install the indicated DOSBox-X build (the `Release SDL2` executable in
the Windows win64 portable archive), Python 3, and NASM 3.01. For Linux,
install the distribution's `dosbox-x` package and its runtime dependencies.
Supply a copy of the `dos/wwivfoss.exe` artifact from the
[verified WWIVFOSS build](https://github.com/wwivbbs/wwivfoss/actions/runs/46093177448)
at commit [`0dda8857`](https://github.com/wwivbbs/wwivfoss/tree/0dda88576802d862553b3b3010bb07349f0d326f).
The tested executable's SHA-256 is
`b5fe30c4d79134ddb65d30e0db47aab9a33652cf3a604427fb53e07efd187c13`.
Alternatively, build that revision with Open Watcom using its upstream
build instructions.

Run the [probe](../../tests/fixtures/dosbox/probe.py) with
`--dosbox <executable> --nasm <assembler> --fossil <wwivfoss.exe>`.
It assembles the original [16-bit fixture](../../tests/fixtures/dosbox/serial.asm)
in UART and FOSSIL variants, launches each in a temporary directory, verifies
carrier before transfer, and exchanges NUL, high-bit CP437 bytes (including
two literal `FF` bytes), CR and LF. It half-closes TCP only after receiving
the guest's acknowledgement. The guest must observe carrier loss, write a
marker, and let the emulator exit successfully. Omit `--fossil` for just the
UART probe; add `--inherited` to test the unsupported inheritance path.

DOSBox-X is GPL-2.0-or-later; WWIVFOSS is Apache-2.0. Both are separate
sysop-installed programs, not Imperator build or release inputs. NASM is only
needed for tests. The test fixture uses DOSBox-X's internal DOS and does
not require a proprietary DOS image or game.
