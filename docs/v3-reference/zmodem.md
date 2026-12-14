# Zmodem wire compatibility

References: v3 `prot/zmodem.h`, `prot/zm.c`, `prot/sz.c`, and `prot/rz.c`.

A sender and receiver exchange capability headers before the sender offers
file metadata. The receiver selects the starting offset; the sender must
seek to that offset on a first request or a retry. The data stream uses
ZDLE escaping, negotiated CRC widths, and acknowledgments as required by
the receiver. A completed file is followed by the session finish handshake.
The sender can advertise more than one file in a session.

v4 uses the MIT/Apache-2.0 `zmodem2` wire state machine rather than porting
v3 code. Its driver supplies file bytes at requested offsets, retains
unconsumed input between protocol actions, and sets a bounded deadline.
Interop is verified with independent lrzsz tools, which are not shipped
or linked with v4. Run `cargo test -p max-xfer --test zmodem -- --ignored`
with `rz` on `PATH` (or set `MAXIMUS_LRZSZ_DIR` to its directory). The
loopback test resumes a 1 MiB file at 512 KiB, compares the final bytes,
and requires the remaining transfer to finish within four seconds.
