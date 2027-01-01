# Xmodem and Ymodem wire compatibility

**Status: VERIFIED.** Derived from the Maximus sources and the public protocol reference, and checked by [`block_modems.rs`](../../crates/imp-xfer/tests/block_modems.rs). The interoperability tests against the independent lrzsz programs are opt-in.

References: Maximus `prot/xmodem.h`, `max/max_prot.c`, and the independent
[XMODEM/YMODEM Protocol Reference](https://techheap.packetizer.com/communications/modems/xmodem-ymodem_reference.html).

## Xmodem

- The receiver starts with `NAK` (`15` hex) for a one-byte checksum, or
  ASCII `C` for CRC-16/XMODEM. The checksum is the low eight bits of the
  sum of the payload bytes. The CRC uses polynomial `1021` hex, initial
  value zero, no reflection or final XOR, and is sent high byte first.
- A packet begins with `SOH` (`01`) for 128 bytes or `STX` (`02`) for
  1,024 bytes. It carries a one-byte block number, its complement, the
  padded payload, then the checksum or CRC. Numbering starts at 1 and
  wraps through 0. `ACK` (`06`) advances to the next packet; `NAK` or a
  timeout requests an identical retry. An already accepted block can be
  acknowledged again without writing it twice.
- `EOT` (`04`) ends the file and is acknowledged. Two consecutive `CAN`
  bytes (`18`) at a packet or response boundary abort in Imperator. CRC receivers
  fall back to requesting checksum if no packet starts after three probes.
  The 1K sender uses 128-byte blocks when the peer requests checksum or
  when the last part fits in a short packet.
- Xmodem does not carry a filename or exact byte length. Receivers keep the
  transmitted padding (senders pad with `1a` hex); stripping it could
  corrupt a valid binary file. Packet retries and the whole transfer both
  have deadlines. EOF on the underlying stream is a failure, not `EOT`.

## Ymodem

- Each file starts with CRC packet 0: a NUL-terminated filename, then an
  optional decimal length and octal Unix modification time separated by a
  space. Zero time means unknown. Additional fields such as Unix mode
  are not applied by Imperator. Metadata is zero-padded, using a long block when
  it does not fit in 128 bytes. An empty name ends the batch.
- Standard batch mode starts each header with a receiver `C`; a valid
  header gets `ACK` followed by another `C` to start the contents. Data
  packets start at 1 for each file. Receivers answer the first `EOT` with
  `NAK` and the second with `ACK`, then request the next header. Senders
  also accept a peer that acknowledges the first `EOT`.
- Ymodem-G replaces the receiver's `C` with `G`. It does not acknowledge
  metadata or data packets, but sends `G` after parsing a file header to
  request data. It acknowledges the first `EOT` and aborts rather than
  retrying on a corrupt or out-of-sequence packet.
- Receivers keep exactly the declared length, or retain padding if no
  length is on the wire. Imperator bounds both total received bytes and file
  count. Only portable basenames are accepted and the driver never
  writes to a path derived from the wire name.

The Linux CI runs both directions with `sx`/`rx` and `sb`/`rb`, including
streaming from `sb`. Run `cargo test -p imp-xfer --test block_modems --
--ignored` with these tools on `PATH` or set `IMP_LRZSZ_DIR`.
