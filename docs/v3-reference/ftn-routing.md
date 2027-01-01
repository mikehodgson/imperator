# Netmail routing

**Status: VERIFIED.** Derived from the Squish sources shipped with Maximus and checked by [`route.rs`](../../crates/imp-ftn/tests/route.rs); not compared with a running Squish.

Squish selects BSO flavours separately from the end recipient. `Send` sends
directly, `Route` queues through a hub, and `HostRoute` uses node zero of
the recipient's network. Routing statements can exclude destinations with
`Except`, or leave packets unpacked with `NoArc`. `GateRoute` applies to
normal-priority mail and can send to a gateway while retaining the final
addresses in `INTL`. In legacy Squish, `ZoneGate` also affects echomail
routing. Relevant source: Maximus `squish/s_config.c`, `squish/s_pack.c`, and
`squish/s_squash.c`.

Maximus selects the first applicable rule for each queued netmail message
and does not recursively route the selected hop. `ZoneGate` selects the next
hop without changing flavour; `GateRoute` may change it. With no match,
the final recipient is the next hop and the message's crash/hold bits set
the default flavour (otherwise normal). A route applies to new local and
in-transit mail alike. A route to our own address or back to the sending
link is an error, not a successful export.

The transport header names the next hop. The logical origin and final
recipient go in `INTL` (points in `FMPT`/`TOPT`). Netmail stays as a loose
BSO packet unless an archiver is configured for the hop and `NoArc` is not
set. A compatible loose queue is extended while holding its `.bsy` flag;
an incompatible or damaged queue is reported instead of overwritten.
Native routing does not process legacy `File` attachments or file
requests; queued mail requiring those operations is reported and retained.
It does not rewrite files already queued by an external mailer.
