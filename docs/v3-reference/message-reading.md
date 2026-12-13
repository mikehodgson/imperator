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
