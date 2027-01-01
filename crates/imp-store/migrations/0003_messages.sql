-- 0003: message areas, messages, last-read pointers, and tagged areas.
--
-- Messages have two identities, as in Squish:
--   number  the 1-based position shown to users. Killing leaves a gap until the area is
--           renumbered (packed).
--   uid     an immutable per-area id (Squish UMSGID) that is never reused. Reply links,
--           last-read pointers, and the high-water mark refer to uids, so they survive
--           renumbering.
CREATE TABLE msg_areas (
    id              INTEGER PRIMARY KEY,
    tag             TEXT NOT NULL COLLATE NOCASE UNIQUE CHECK (tag <> ''),
    -- The uid the next appended message receives.
    next_uid        INTEGER NOT NULL DEFAULT 1 CHECK (next_uid >= 1),
    -- Highest uid already exported to the network (Squish high-water mark).
    high_water_uid  INTEGER NOT NULL DEFAULT 0
) STRICT;

CREATE TABLE messages (
    id              INTEGER PRIMARY KEY,
    area_id         INTEGER NOT NULL REFERENCES msg_areas (id) ON DELETE CASCADE,
    number          INTEGER NOT NULL CHECK (number >= 1),
    uid             INTEGER NOT NULL CHECK (uid >= 1),
    from_name       TEXT NOT NULL COLLATE NOCASE,
    to_name         TEXT NOT NULL COLLATE NOCASE,
    subject         TEXT NOT NULL,
    -- FTN addresses as text, e.g. '1:234/56.7'; NULL for local messages.
    orig_addr       TEXT,
    dest_addr       TEXT,
    written_at      TEXT,
    arrived_at      TEXT,
    -- Writer's offset from UTC in minutes (TZUTC kludge), when known.
    utc_offset      INTEGER,
    -- MsgAPI attribute bits (MSGPRIVATE = 0x1 ... 0x20000); unknown bits preserved.
    attributes      INTEGER NOT NULL DEFAULT 0 CHECK (attributes BETWEEN 0 AND 4294967295),
    reply_to_uid    INTEGER,
    body            TEXT NOT NULL,
    -- Newline-separated control lines, without the leading ^A.
    kludges         TEXT NOT NULL DEFAULT '',
    -- Newline-separated SEEN-BY and ^APATH line contents.
    seen_by         TEXT NOT NULL DEFAULT '',
    path            TEXT NOT NULL DEFAULT '',
    -- Charset the message arrived in (CHRS), when known; body is always UTF-8.
    charset         TEXT,
    -- The raw 20-byte FTS-0001 date string, kept for faithful re-export.
    fts_date        TEXT,
    UNIQUE (area_id, number),
    UNIQUE (area_id, uid)
) STRICT;

CREATE INDEX messages_to_name ON messages (to_name, area_id);

-- Squish allows nine replies per message; Imperator allows any number, kept in order.
CREATE TABLE message_replies (
    message_id      INTEGER NOT NULL REFERENCES messages (id) ON DELETE CASCADE,
    position        INTEGER NOT NULL,
    reply_uid       INTEGER NOT NULL,
    PRIMARY KEY (message_id, position)
) STRICT, WITHOUT ROWID;

CREATE TABLE last_read (
    user_id         INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    area_id         INTEGER NOT NULL REFERENCES msg_areas (id) ON DELETE CASCADE,
    -- uid of the last message read (0 = none); the "lastread" pointer.
    last_read_uid   INTEGER NOT NULL DEFAULT 0,
    -- Highest uid ever read in the area; never moves backwards.
    high_read_uid   INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (user_id, area_id)
) STRICT, WITHOUT ROWID;

CREATE TABLE tagged_areas (
    user_id         INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    area_id         INTEGER NOT NULL REFERENCES msg_areas (id) ON DELETE CASCADE,
    PRIMARY KEY (user_id, area_id)
) STRICT, WITHOUT ROWID;
