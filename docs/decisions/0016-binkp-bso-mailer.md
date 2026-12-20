# ADR-0016: Exchange FidoNet mail through an optional BSO mailer

Status: Accepted; automatic processing amends the transport-only default in
[ADR-0019](0019-binkp-automatic-mail-jobs.md).

## Context

REQ-FTN-07 adds built-in binkp as an alternative to an external BSO mailer.
The BBS, tosser, and scanner already communicate through the BSO and inbound
directories. Interactive BBS logins and packet authentication are separate
from authorizing a mail exchange.

## Decision

Use an opt-in `impd` listener independent of caller nodes, and a one-shot
`imp-tools binkp` client for operator and scheduled polls. Read local FTN
addresses and spool locations from Squish configuration, but configure
peers and CRAM-MD5 session credentials separately in `max.ctl`. Neither
direction opens the message database. Exchange files under the peer's
existing BSO busy flag and leave tossing and scanning to `maxtoss`.

## Consequences

External mailers remain supported without reconfiguring `maxtoss`. The
default installation opens no binkp port. Outbound calls need explicit
scheduling, and unsolicited or plaintext-authenticated calls are not
accepted. Receiving and scanning remain independently retryable. An
exchange may resend a file after a lost acknowledgement; it never
acknowledges a partially staged inbound file.
