# Message reading

**Status: VERIFIED.** Derived from the Maximus sources and checked by the daemon tests in [`e2e.rs`](../../crates/impd/tests/e2e.rs); not compared with a running Maximus.

References: Maximus `max/m_read.c`, `max/m_header.c`, `max/m_misc.c`,
`max/m_browse.c`, `max/m_scan.c`, `max/m_inq.c`, `max/m_tag.c`,
`max/m_lread.c`, and `max/m_restr.c`.

- Readers move through message numbers, while reply links identify messages
  by UID. A direct jump and a reply link must apply the same privacy checks
  as sequential reading. Sender and addressee may match either the real
  name or alias, without regard to case. Sysops can see private messages;
  only a read by the addressee marks a message received.
- Next/previous update the direction. Same-direction and nonstop reuse it.
  Current reopens the selected message; original and reply follow the
  parent and first reply respectively. The author editor uses this message
  when it has been selected.

## Browsing and tags

The Maximus browse dialog chooses the area scope, the matching rule, and the
output independently. **From** is a starting message **number**, not a
sender search. **New** starts after the area's last-read pointer; **Your**
also requires an unreceived message addressed to the caller. `Msg_List`
is a brief, current-area listing from a number; `Msg_Inquire` searches
the current area; `Msg_Scan` lists new personal mail and `Msg_Checkmail`
reads it. Areas with `Style NoMailCheck` are excluded from cross-area
personal-mail checks. Browse does not permanently change the caller's area.

Imperator supports current, tagged, and all accessible listed areas and the
all/new/your/from/search criteria. Search matches a case-insensitive
substring in the selected fields (from, to, subject, body, or all four),
excluding control lines. All outputs use the same area access and private
message rules. A password-barricaded area must already have been admitted
in this session to be included. Maximus's wildcard/group/local-net scopes and
compound search expressions are not part of the Imperator browse dialog.

`Msg_Tag` toggles the named area, `?` (or `/`) lists available areas and
their tag status, and `-` clears the caller's tags. The QWK selection
uses the same browse criteria but does not create or send a packet until
the packet builder in M6-E03-S01 is available. Choosing this output
does not mark messages received or advance pointers.

## Last-read and export pointers

Maximus saves the position when leaving an area and resolves a missing UID
to the closest surviving message at or before that UID on re-entry.
Imperator saves on each direct read, so the same position survives both an area
change and a dropped connection. A next/previous/jump that cannot display
a message does not move the saved position. Moving backward changes the
last-read UID, but never lowers the separate high-read UID.

Unrestricted All, New, or From browse reads advance only the areas whose
messages were actually displayed. The advances are committed together
when the browse ends (including a caller stop) and do not move an area
backward. Brief lists, searches, and personal-mail checks leave the
sequential position alone, though reading personal mail still sets its
received bit.

The area export high-water UID is separate from both caller pointers.
It is imported from Maximus where available and maintained through the
message store's export API; caller reads never change it.

## Date restriction and tracking

Maximus `Msg_Restrict` keeps a session date, defaulting to the previous call
when entered without another date. The legacy QWK exporter uses it as
an inclusive lower bound on the arrival timestamp. In Imperator the date
applies to every browse output, including list, search, and personal-mail
checks, but not direct reader commands. Use a `YYYY-MM-DD` date or `L`
for the last call; `-` clears the filter and Enter cancels the edit.
Arrival date takes precedence over the written date. Messages without
either timestamp are omitted while the filter is on. A date-filtered
browse does not advance sequential pointers past skipped messages.

Maximus's optional tracker (`max/t_menu.c`, `max/t_misc.c`) attaches ownership,
status and tracking history to messages and uses a separate database.
Imperator recognizes `Msg_Track` in existing menus but reports it as unsupported.
It does not create or import the tracker database or alter stored message
control lines.
