# ADR-0017: Make SQLite authoritative for AreaFix state

Status: Accepted

## Context

AreaFix requests can update several subscriptions while tossing a packet.
Some requests relay to an uplink and only resolve when it sends echomail.
The BBS still reads message-area definitions through the Maximus control-file
parser. Writing to a control file during the SQLite transaction would
allow a rollback or crash to leave the mail jobs and BBS out of sync.

## Decision

Import Squish links, packet passwords and subscriptions once. Thereafter
use SQLite for those records and for pending uplink requests and discovered
echoes. Commit robot effects, message storage, and the packet replay
receipt together. Keep the static echo definitions, routing and spool
configuration in Squish, and do not write to legacy network files.

Generate a `MsgArea` include from committed records under the SQLite
writer lock and publish it by atomic replacement. Replace only a file
with the generator's marker. The database, not the include, supplies
dynamic areas to scan and toss.

## Consequences

An include write failure is reported and the next inbound pass retries
from durable state. The daemon needs a restart to display
the new areas, but mail can already flow. Sites must protect their link
database, inbound files and outbound spool because FTN credentials can
appear in them.
