# Inbound FTN mail

**Status: VERIFIED.** Derived from the Squish sources shipped with Maximus and checked by [`toss.rs`](../../crates/imp-ftn/tests/toss.rs); not compared with a running Squish.

The packet envelope identifies the two links; a packed message identifies
its own sender and recipient. A forwarded echo need not have originated at
the sending link. With `Secure`, the sending link must appear in that
echo's link list. Configured packet passwords are checked even without
`Secure`; a failed password or wrong packet recipient rejects the whole
packet. Password checks are ASCII case-insensitive, as in Squish, and do
not log either password. A missing legacy packet zone uses the primary
AKA's zone.

An opening `AREA:` line selects an echo by tag. Use its linked BBS area
name as the SQLite area key, or the Squish tag for an echo without a BBS
area. Unknown or unauthorized echoes and malformed message content go
to the configured `BadArea` (default `BAD_MSGS`). A rejected message's
original tag, sending link and rejection reason remain queryable. The
body is kept as UTF-8; keep the control lines and the `SEEN-BY` and `PATH`
lists separately. Honor supported `CHRS` values and default to CP437.

Duplicate detection is per echo. By default either a matching `MSGID`
or a matching normalized header and written date identifies a duplicate.
`DupeCheck`, `Duplicates`, `DupeLongHeader` and `KillDupes` control the
methods, retained history, header subject length, and whether to discard
duplicates or preserve them in `DupeArea` (default `DUPES`). Imperator's history
uses new fingerprints, not Maximus's binary dupe index.

The inbox reader recognizes loose packets and ARCmail names, applies
`NetFile` restrictions, and reports unreadable files and rejected packets.
Nothing in this library deletes or rewrites received files. A SHA-256
receipt, dedupe changes and all writes for one packet commit together.
An interrupted transaction can be retried, and re-reading a committed
packet is a no-op even if its echo fingerprints have aged out. Receipts
persist across process restarts. A bundle has one transaction per packet,
not one transaction for the whole archive.

Netmail has no `AREA:` marker. `INTL` supplies the logical destination and
origin, and `TOPT`/`FMPT` supply the points. When absent, use the packed
net/node, the corresponding envelope zone/domain, and point zero, not the
envelope's destination node or point. Invalid addressing kludges go to
the bad-message area rather than being routed under a guessed address.
Select the first `NetArea` with the sender's zone, otherwise the first
declared netmail area (or `NETMAIL` without a declaration).

Netmail addressed to a local AKA is marked for local delivery. Mail for
another address is tagged `IN_TRANSIT` and queued by message ID in the
same transaction. Incoming messages never claim the `LOCAL` attribute,
which means *written* here. The queue is durable; actual routing is a
later operation.

Observed legacy behavior: `squish/s_toss.c` and `squish/s_dupe.c`.
