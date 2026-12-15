# ADR-0015: Run DOS doors through DOSBox-X client-mode serial

**Status:** Accepted

## Context

REQ-DOOR-08 and REQ-DOOR-09 require DOS doors to keep their legacy drop files
and serial interfaces while Maximus terminates the caller's network protocol
on 64-bit hosts. The [serial probes](../v3-reference/dosbox-serial.md) showed
that DOSBox-X's inherited-socket mode crashes on disconnect before the guest
observes carrier loss.

## Decision

Launch one external DOSBox-X process per invocation. Give it a dedicated
loopback TCP listener to connect to in transparent serial client mode; close
the listener after the connection is accepted. A native UART door can use
the emulated COM port directly. A FOSSIL door can use the separately
installed WWIVFOSS driver in the guest with in-band signaling disabled.
Preserve game data on `C:` and put the legacy drop file and temporary files
on a private `D:` mount.

## Consequences

Maximus does not implement a host modem driver, vendor an emulator, or add
a public serial listener. The guest observes DCD drop when the caller
disconnects and may finish saving before the process is forcibly reaped.
The emulator and game are trusted sysop software. A loopback listener
isolates invocations from remote callers, but does not authenticate
other local processes on the host.
