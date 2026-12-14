CREATE TABLE message_attachments (
    message_id INTEGER PRIMARY KEY REFERENCES messages (id) ON DELETE CASCADE,
    filename TEXT NOT NULL CHECK (length(filename) BETWEEN 1 AND 240),
    content BLOB NOT NULL CHECK (length(content) <= 1048576),
    modified INTEGER CHECK (modified BETWEEN 0 AND 4294967295)
) STRICT;
