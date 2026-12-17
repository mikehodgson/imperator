CREATE TABLE ftn_local_exports (
    message_id INTEGER PRIMARY KEY REFERENCES messages (id) ON DELETE CASCADE,
    tag TEXT NOT NULL COLLATE NOCASE CHECK (tag <> ''),
    netmail INTEGER NOT NULL CHECK (netmail IN (0, 1)),
    logged INTEGER NOT NULL DEFAULT 0 CHECK (logged IN (0, 1))
) STRICT;

CREATE INDEX ftn_local_unlogged ON ftn_local_exports (tag) WHERE logged = 0;
