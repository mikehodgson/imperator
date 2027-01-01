# `maxtoss` verbs

**Status: VERIFIED.** Derived from the Squish sources shipped with Maximus and checked by [`maxtoss.rs`](../../crates/imp-tools/tests/maxtoss.rs); not compared with a running Squish.

The legacy Squish command can toss (`IN`), scan (`OUT`), pack netmail
(`SQUASH`), and relink reply chains (`LINK`). `LINK` can use `MSGID`/`REPLY`
or a legacy subject heuristic. References: Maximus `squish/squish.c`,
`squish/s_squash.c`, and `squish/s_link.c`.

In Imperator, invoke one verb per `imp-tools maxtoss` run. All verbs use the
same SQLite database as `impd`. `in` reads but does not rename or remove
inbox files; coordinate their removal with the mailer after processing.
`out` scans and forwards echoes and routes queued netmail. `squash` only
routes queued netmail; it does not reorganize an external mailer's spool
or implement Maximus file-command switches. `link` fills in missing area-local
reply links from unambiguous `MSGID`/`REPLY` matches, preserving existing
links and rejecting cycles. It does not infer a reply from its subject.

Exit codes: 0 for a completed pass, 1 for an operational error or a pass
with input/spool failures, and 2 for invalid command usage. Successful
independent deliveries remain committed when another file or link fails.
Bad-message and duplicate classifications are logged as toss results.

See [tossing](ftn-toss.md), [echo export](ftn-scan.md), and
[netmail routing](ftn-routing.md) for wire and spool behavior.

Verification: `cargo test -p imp-tools --test maxtoss` runs the real
CLI and an event-driven daemon. A two-site harness transfers flow-file
bundles and flavoured loose packets between BSO and inbound directories
without a mailer, checking `SEEN-BY`/`PATH`, reply IDs, delivery to a
secondary AKA, and no bounce or duplicate after a replay.
