CREATE TABLE ftn_packet_receipts (
    digest BLOB PRIMARY KEY CHECK (length(digest) = 32)
) STRICT, WITHOUT ROWID;

CREATE TABLE ftn_echo_history (
    id INTEGER PRIMARY KEY,
    tag TEXT NOT NULL COLLATE NOCASE,
    msgid TEXT,
    header BLOB NOT NULL CHECK (length(header) = 32)
) STRICT;

CREATE INDEX ftn_echo_history_tag_id ON ftn_echo_history (tag, id);
CREATE INDEX ftn_echo_history_msgid ON ftn_echo_history (tag, msgid);
CREATE INDEX ftn_echo_history_header ON ftn_echo_history (tag, header);

CREATE TABLE ftn_received_messages (
    message_id INTEGER PRIMARY KEY REFERENCES messages (id) ON DELETE CASCADE,
    received_from TEXT NOT NULL,
    echo_tag TEXT,
    rejection TEXT
) STRICT;
