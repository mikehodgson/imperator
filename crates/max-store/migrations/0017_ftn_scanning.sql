ALTER TABLE ftn_local_exports ADD COLUMN exported INTEGER NOT NULL DEFAULT 0
    CHECK (exported IN (0, 1));

CREATE TABLE ftn_echo_links (
    message_id INTEGER NOT NULL REFERENCES messages (id) ON DELETE CASCADE,
    link TEXT NOT NULL COLLATE NOCASE,
    PRIMARY KEY (message_id, link)
) STRICT, WITHOUT ROWID;

CREATE INDEX ftn_received_echo ON ftn_received_messages (echo_tag, message_id)
    WHERE echo_tag IS NOT NULL AND rejection IS NULL;
