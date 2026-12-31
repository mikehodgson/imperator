# FTN Type-2 packets

**Status: VERIFIED.** Derived from the published FTSC specifications and checked against independently built packets by [`packet.rs`](../../crates/imp-ftn/tests/packet.rs).

The wire layout comes from FTS-0001, FSC-0039, FSC-0048 and FSC-0045;
see the [consolidated wire tables](https://bbsdev.net/fsp/FSP-1040.txt)
and [interoperability notes](https://wiki.synchro.net/ref:fidonet_packets).

All three variants use a 58-byte header. Words are unsigned little-endian.
Node numbers are at 0/2, version `2` at 18, net numbers at 20/22,
an eight-byte zero-padded password at 26 and zones at 34/36.

- Type-2 has six timestamp words at 4–15 (month is zero-based).
  The encoder leaves the obsolete baud field and reserved bytes zero.
- Type-2+ advertises bit 0 of the capability word at 44 with a
  byte-swapped validation word at 40. Accept the older FSC-0039
  validation that masks the most significant capability bit before
  swapping. If validated, prefer nonzero zone copies at 46/48, read
  points at 50/52, and use the net at 38 when the origin net is `FFFF`.
- Type-2.2 is recognized first by subtype `2` at 16 and uses points at
  4/6 and zero-padded eight-byte
  ASCII domains at 38 and 46. It has no packet timestamp.

A packed message starts with word `2`, then six words: origin node,
destination node, origin net, destination net, attributes and cost.
Exactly 20 bytes (including a NUL) hold the original textual date.
NUL-terminated recipient, sender, subject and body follow, with up to
35, 35, and 71 data bytes in the three header strings respectively.
A zero word marks the end of the packet. An incomplete message or
missing terminator is an error. Accept zero padding after the terminator
but not another message or nonzero data.

The codec preserves message text bytes for charset selection by the
tosser. It recognizes an opening `AREA:` line, Ctrl-A control lines,
and compressed `SEEN-BY:` and Ctrl-A `PATH:` lists. A bare node in a
list inherits the preceding net on that line; separate lines start
with a full `net/node`. Packet endpoints describe the transport and
must not replace the message's own net/node fields.

The [packet tests](../../crates/imp-ftn/tests/packet.rs) include independent
[golded-ftn-packet 1.0.0](https://pypi.org/project/golded-ftn-packet/1.0.0/)
output: netmail from `2:999/1.23` to `1:222/3.4`, timestamp
2026-03-15 12:00:00, product 254, no password, subject `Interop fixture`,
and the original text `An original test message.`. The test verifies
both reading that sample and emitting the same bytes.
