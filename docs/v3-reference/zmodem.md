# Zmodem wire compatibility

**Status: VERIFIED.** Derived from the Maximus sources and checked by [`zmodem.rs`](../../crates/imp-xfer/tests/zmodem.rs). The interoperability tests against the independent lrzsz programs are opt-in.

References: Maximus `prot/zmodem.h`, `prot/zm.c`, `prot/sz.c`, and `prot/rz.c`.

A sender and receiver exchange capability headers before the sender offers
file metadata. The receiver selects the starting offset; the sender must
seek to that offset on a first request or a retry. The data stream uses
ZDLE escaping, negotiated CRC widths, and acknowledgments as required by
the receiver. A completed file is followed by the session finish handshake.
The sender can advertise more than one file in a session.

Imperator uses the MIT/Apache-2.0 `zmodem2` wire state machine rather than porting
Maximus code. Its driver supplies file bytes at requested offsets, retains
unconsumed input between protocol actions, and sets a bounded deadline.
Interop is verified with independent lrzsz tools, which are not shipped
or linked with Imperator. Run `cargo test -p imp-xfer --test zmodem -- --ignored`
with `rz` and `sz` on `PATH` (or set `IMP_LRZSZ_DIR` to their directory). The
loopback test resumes a 1 MiB file at 512 KiB, compares the final bytes,
and requires the remaining transfer to finish within four seconds.

The receive driver accepts a single bounded file and returns its wire
name, bytes, and timestamp. It never uses the name as a filesystem path.
The caller can supply a trusted prefix of that file to resume it. The `sz`
test exercises resume and rejection of a parent-directory name. The driver
consumes the final `OO` but leaves any following session input buffered.

For file-area uploads, `receive_to_area` resolves the sysop's configured
upload directory under `SysPath` and receives into bounded memory. After
the wire session completes, it writes the result and reported modification
time to a private, randomly named staging directory inside that upload
directory. The sender's basename is metadata only. An abort leaves no
staged file, and dropping the staged result removes it. Publishing and
accounting happen after the separate upload-flow checks, not in the protocol.
Xmodem and Ymodem uploads use the same staging helper after their bounded
receivers complete. A failed configured upload-check keeps the staging
directory, including its `payload`, for manual review; successful publication
copies the file under its validated basename and then drops the staging copy.

The session transfer boundary uses transparent Telnet data with IAC doubling,
or raw SSH channel data. It suspends the idle timer and restores text mode
after success, failure, or cancellation. The call deadline remains in force
and EOF while transferring is a carrier loss. Progress is reported to the
operator log, not injected into the protocol stream.
