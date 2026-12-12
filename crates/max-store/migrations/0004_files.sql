-- 0004: file areas, file listings, and per-user download queues.
--
-- A listing is an area's FILES.BBS in order: file entries and comment/header lines share
-- one sequence of positions, so the listing can be shown, edited, and written back exactly.
CREATE TABLE file_areas (
    id              INTEGER PRIMARY KEY,
    tag             TEXT NOT NULL COLLATE NOCASE UNIQUE CHECK (tag <> '')
) STRICT;

CREATE TABLE files (
    id              INTEGER PRIMARY KEY,
    area_id         INTEGER NOT NULL REFERENCES file_areas (id) ON DELETE CASCADE,
    -- Order within the listing, starting at 1.
    position        INTEGER NOT NULL CHECK (position >= 1),
    -- The filename; NULL for a comment line, whose text is in description.
    name            TEXT COLLATE NOCASE CHECK (name IS NULL OR name <> ''),
    size            INTEGER CHECK (size IS NULL OR size >= 0),
    file_date       TEXT,
    upload_date     TEXT,
    uploader        TEXT,
    -- Newline-separated description lines (or the comment text).
    description     TEXT NOT NULL DEFAULT '',
    download_count  INTEGER NOT NULL DEFAULT 0 CHECK (download_count >= 0),
    -- FB FF_* bits (FF_FILE = 0x01 ... FF_DLCTR = 0x40); unknown bits preserved.
    flags           INTEGER NOT NULL DEFAULT 0 CHECK (flags BETWEEN 0 AND 65535),
    password        TEXT,
    -- Explicit directory when the file is not in the area's download path.
    path            TEXT,
    -- Access-control string (FDAT acs).
    access          TEXT,
    UNIQUE (area_id, position)
) STRICT;

-- Locate: NOCASE matches the column collation, so `name LIKE 'ABC%'` can use this index.
CREATE INDEX files_name ON files (name);

-- Files a user has queued for download, in the order they were tagged.
CREATE TABLE file_queue (
    user_id         INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    file_id         INTEGER NOT NULL REFERENCES files (id) ON DELETE CASCADE,
    queued_seq      INTEGER NOT NULL,
    PRIMARY KEY (user_id, file_id)
) STRICT, WITHOUT ROWID;

CREATE INDEX file_queue_file ON file_queue (file_id);
