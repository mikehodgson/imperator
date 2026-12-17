-- Display names may be aliases or pseudonyms and are not account identifiers.
ALTER TABLE messages ADD COLUMN author_id INTEGER REFERENCES users (id);

-- FTS-0009 serials must not be reused between areas or after a restart.
CREATE TABLE msgid_serial (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    serial INTEGER NOT NULL CHECK (serial BETWEEN 0 AND 4294967295)
) STRICT;
INSERT INTO msgid_serial VALUES (1, 0);
