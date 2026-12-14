# Xmodem and Ymodem wire compatibility

References: v3 `prot/xmodem.h`, `max/max_prot.c`, and the independent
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
  bytes (`18`) at a packet or response boundary abort in v4. CRC receivers
  fall back to requesting checksum if no packet starts after three probes.
  The 1K sender uses 128-byte blocks when the peer requests checksum or
  when the last part fits in a short packet.
- Xmodem does not carry a filename or exact byte length. Receivers keep the
  transmitted padding (senders pad with `1a` hex); stripping it could
  corrupt a valid binary file. Packet retries and the whole transfer both
  have deadlines. EOF on the underlying stream is a failure, not `EOT`.
