# Message reading

References: v3 `max/m_read.c`, `max/m_header.c`, `max/m_misc.c`,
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
- The last-read cursor can move backward. A separate per-user high-read
  pointer is monotonic and used to distinguish previously seen messages.
  The area export high-water mark is independent of what callers read.

## Browsing and tags

The v3 browse dialog chooses the area scope, the matching rule, and the
output independently. **From** is a starting message **number**, not a
sender search. **New** starts after the area's last-read pointer; **Your**
also requires an unreceived message addressed to the caller. `Msg_List`
is a brief, current-area listing from a number; `Msg_Inquire` searches
the current area; `Msg_Scan` lists new personal mail and `Msg_Checkmail`
reads it. Areas with `Style NoMailCheck` are excluded from cross-area
personal-mail checks. Browse does not permanently change the caller's area.

v4 supports current, tagged, and all accessible listed areas and the
all/new/your/from/search criteria. Search matches a case-insensitive
substring in the selected fields (from, to, subject, body, or all four),
excluding control lines. All outputs use the same area access and private
message rules. A password-barricaded area must already have been admitted
in this session to be included. v3's wildcard/group/local-net scopes and
compound search expressions are not part of the v4 browse dialog.

`Msg_Tag` toggles the named area, `?` (or `/`) lists available areas and
their tag status, and `-` clears the caller's tags. The QWK selection
uses the same browse criteria but does not create or send a packet until
the packet builder in M6-E03-S01 is available. Choosing this output
does not mark messages received or advance pointers.
