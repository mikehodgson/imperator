# Echomail scan and forwarding

**Status: VERIFIED.** Derived from the Squish sources shipped with Maximus and checked by [`scan.rs`](../../crates/imp-ftn/tests/scan.rs); not compared with a running Squish.

Squish scans local echo posts and forwards accepted uplink messages. Recipient
selection precedes updating `SEEN-BY`: never return a message to the sending
link or to a node already in the original list. The transmitted list contains
the participating nodes and the local AKA. Append that AKA to `PATH` unless
it is a point or is already the last hop. Both lists use 2D addresses;
`SEEN-BY` is sorted and deduplicated, while `PATH` preserves traversal order.
A continuation line starts with a full `net/node`. `AREA:` is the first
line; Ctrl-A kludges, body, tearline/origin, `SEEN-BY`, and `PATH` follow.
Existing `MSGID`, `REPLY`, and origin information travel with forwarded mail.

References: Maximus `squish/s_scan.c` (recipient selection, routing lists and
tearline), `squish/s_config.c` (area AKA, `Pack` and `Password`) and
`squish/s_squash.c` (archive and flow queue).

Maximus uses the area's AKA as packet sender, resolves the BSO base for the
link's zone, and selects the last matching `Pack` rule, then `DefaultPacker`,
then built-in ZIP. Packet credentials are selected by transport destination.
Only same-zone node addresses go in a link's `SEEN-BY`; do not interpret a
different zone's 2D history as addresses in the receiving zone. Points are
selected using their full link address, never by treating the boss node's
`SEEN-BY` as a point's. Packet text prefers its stored encoding and can fall
back to UTF-8 with a matching `CHRS` when a character is not representable.

Each successful BSO delivery is recorded by message and link. A busy spool
or failed archive/queue operation leaves the affected work pending. Native
scanning does not consume `echotoss.log`; that file remains a notification for
external tools. Do not have a second scanner export the same message areas.
