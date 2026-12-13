# Message entry and editing

References: v3 `max/m_enter.c`, `max/m_header.c`, `max/mh_tty.c`,
`max/me_misc.c`, `max/m_save.c`, `max/max_bor.c`, and `max/med_read.c`.

- Entry announces the destination area, collects the recipient and subject,
  and edits a draft. Only Save posts it. An area may force the real name or
  alias, allow a pseudonym, or restrict entry to public or private mail.
  Posting to a read-only area requires the `WriteRdOnly` mail-class flag.
- BORED uses the configured `Edit Menu` (default: `EDIT`). Its commands
  edit the draft, not the stored message. Quoting copies text from an
  accessible original. Disk import inserts text, never display codes.
- Netmail accepts an explicit destination relative to the local FTN address.
  `Message Edit Ask` and `Message Edit Assume` set the privilege gates for
  optional and automatic FTN flags. A forced public/private area takes
  priority. Netmail debit and the message save succeed or fail together.
- The origin address comes from the area's `Origin` or the first concrete
  `Matrix Address`. A wildcard placeholder does not prevent startup, but
  network posting still requires a concrete origin. Echomail includes a
  tearline and origin; v4 emits both for
  netmail too. `MSGID` has a local address and an eight-digit hexadecimal
  serial. Egress and nodelist lookup are separate from message entry.

In v4, direct destinations not known to the local BBS follow
`Message Send Unlisted <class> <cents>` when configured. Without that rule,
explicit destinations are accepted without a charge. `NetFree` waives the
charge. The post stores the caller's ID separately from its display name,
so pseudonyms and subsequent name changes do not grant another caller
access to a private message. A sysop can insert a `.txt` file from the
confined `MsgText` directory with `Read_DiskFile`.
