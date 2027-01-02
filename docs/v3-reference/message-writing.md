# Message entry and editing

**Status: VERIFIED.** Derived from the Maximus sources and checked by the daemon tests in [`e2e.rs`](../../crates/impd/tests/e2e.rs); not compared with a running Maximus.

References: Maximus `max/m_enter.c`, `max/m_header.c`, `max/mh_tty.c`,
`max/me_misc.c`, `max/m_save.c`, `max/max_bor.c`, and `max/med_read.c`.

- Entry announces the destination area, collects the recipient and subject,
  and edits a draft. Only Save posts it. An area may force the real name or
  alias, allow a pseudonym, or restrict entry to public or private mail.
  Posting to a read-only area requires the `WriteRdOnly` mail-class flag.
- BORED uses the configured `Edit Menu` (default: `EDIT`). Its commands
  edit the draft, not the stored message. Quoting copies text from an
  accessible original. Disk import inserts text, never display codes.
  Entry prompts are numbered and carry partial words to the next line.
  Enter on an empty line returns to EDIT. Imperator also accepts `.` as an exit
  shortcut and `. ` (dot followed by a space) for a blank line. List
  includes the draft header. Edit replaces the first case-insensitive match;
  leaving the search blank prepends the new text, as in `max/max_bor.c`.
  Insert adds a line before its target. Delete takes an inclusive range.
  The built-in menu's `?` shows `Uses BoredHelp` or built-in instructions.
- ImpEd (the Maximus MaxEd-compatible editor) is selected for ANSI or AVATAR callers who have not requested
  the line editor. `Chg_Editor` saves and confirms the preference; TTY
  sessions still use BORED. ImpEd wraps display rows at words and scrolls to keep
  the cursor visible; only explicit Enter inserts a stored line break.
  Arrow, Home, End, Page, Insert and Delete keys work alongside the
  WordStar-style commands in `max/maxed.c`. Ctrl-Q S/D moves to either
  end of a line and Ctrl-Q Y deletes to its end. Ctrl-K S/D (or Ctrl-Z)
  saves, Ctrl-K Q aborts, Ctrl-K H opens EDIT, and Ctrl-K ? (or F1)
  shows `Uses MaxedHelp`. Ctrl-K R toggles the original-message pane;
  Page Up/Down there scroll the quote and Ctrl-K C copies the selected
  page into the draft. Ctrl-W redraws. The DOS shell shortcut is not
  offered on a network session.
- Netmail accepts an explicit destination relative to the local FTN address.
  `Message Edit Ask` and `Message Edit Assume` set the privilege gates for
  optional and automatic FTN flags. A forced public/private area takes
  priority. Netmail debit and the message save succeed or fail together.
- The origin address comes from the area's `Origin` or the first concrete
  `Matrix Address`. A wildcard placeholder does not prevent startup, but
  network posting still requires a concrete origin. Echomail includes a
  tearline and origin; Imperator emits both for
  netmail too. `MSGID` has a local address and an eight-digit hexadecimal
  serial. Egress and nodelist lookup are separate from message entry.

In Imperator, direct destinations not known to the local BBS follow
`Message Send Unlisted <class> <cents>` when configured. Without that rule,
explicit destinations are accepted without a charge. `NetFree` waives the
charge. The post stores the caller's ID separately from its display name,
so pseudonyms and subsequent name changes do not grant another caller
access to a private message. A sysop can insert a `.txt` file from the
confined `MsgText` directory with `Read_DiskFile`.

## Replying and managing existing messages

References: Maximus `max/m_reply.c`, `max/med_quot.c`, `max/m_for.c`,
`max/m_change.c`, `max/m_kill.c`, `max/m_hurl.c`, and `max/m_misc.c`.

- Reply defaults to the original sender, subject, and (for netmail) the
  original's FTN address. Quote prefixes each text line with the sender's
  initials and `>`, excluding network routing metadata. Forward selects
  a recipient and includes the original headers and text in a new draft.
- A reply in the same area records both links atomically. Like Maximus,
  reply-area does not put a foreign area UID in the local reply chain.
  Network drafts use an FTN `REPLY` kludge when the source has a `MSGID`.
- Change requires the author or message-attribute override privilege.
  Received, sent, scanned, and exported messages also require
  confirmation by an operator. Imperator keeps the original UID, reply
  links, and export status; editing does not send the message again.
- Kill and hurl require sender, recipient, or moderation access. Hurl
  moves content into an accessible, writable area and removes the old
  area-local links. Imperator limits moves to areas with the same mail type so
  moving a stored message cannot silently reroute it. Unreceive clears
  the global received bit for the recipient or moderator; it does not
  reset anyone's last-read pointer.
- Imperator does not forward another caller's private mail unless the caller
  can moderate it. Replies and quotes from a private source cannot be
  published to a public-only area.

## Message files

References: Maximus `max/m_upload.c`, `max/m_xport.c`, `max/m_save.c`,
`max/m_attach.c`, and `max/l_attach.c`.

- Upload collects the header first, then receives a small text file instead
  of opening an editor. Imperator accepts a single Zmodem file, uses the configured
  BBS charset and `MaxMsgSize` (bounded by the draft limit), and rejects
  binary content. It uses the normal posting transaction, including netmail
  charges. Failed or incomplete transfers never create a message.
- Export selects a visible message and appends its area, number, date,
  sender, recipient, subject, and body, with a separator between messages.
  Netmail includes FTN addresses. Imperator restricts this to sysops and to a
  `.txt` basename in the operator's `MsgText` directory. Exports are UTF-8.
  Fresh installs create this directory; create it in an upgraded system
  before exporting.
- Maximus uses an LFA index for local attachments and a filename in the subject
  for FTN file attaches. Imperator stores a single bounded native attachment with
  the message in SQLite. This lets posting, moving, and deleting a message
  manage its attachment in the same transaction. Local `Style Attach` areas
  can receive one file (up to 1 MiB) on save; `Message Edit Ask LocalAttach`
  can restrict the privilege. Only the author, recipient, or sysop may
  download it, and only when they can see the message. Zmodem transfers
  preserve the file without unpacking or deleting it. Native attachments
  do not write to `AttachPath`; imported LFA records are matched by area, UID,
  and recipient and their files are copied into SQLite. FTN file-attach
  delivery remains separate. A legacy subject is never a local path.
