# ADR-0012: Store bounded local message attachments in SQLite

- Status: Accepted

## Context

Maximus indexes local attachments separately and commonly archives the files on
disk. Imperator already stores messages in SQLite. Managing the message and payload
independently would allow an interrupted save or move to leave an orphaned
file or a message pointing at missing content.

## Decision

Store one native attachment per local message, with a 1 MiB payload limit,
original basename, and optional modification time. The attachment is written
with the message in the posting transaction, moves with it, and is removed
when it is deleted. Downloads require access to the message and are limited
to its authenticated author, recipient, or a sysop. Filenames are protocol
metadata, never host paths.

## Consequences

An SQLite backup includes native attachments. `AttachPath`, `Attach Base`,
`Attach Archiver`, and `Kill Attach` do not apply to native attachments.
The legacy index and files remain untouched; importing them and exchanging
FTN file attaches are separate compatibility tasks. General file areas
remain the place for larger files.
