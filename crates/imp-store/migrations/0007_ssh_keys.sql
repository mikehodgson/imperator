CREATE TABLE ssh_keys (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    fingerprint TEXT NOT NULL,
    PRIMARY KEY (user_id, fingerprint)
) WITHOUT ROWID;
