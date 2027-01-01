CREATE TABLE ftn_areafix_lists (
    address TEXT PRIMARY KEY REFERENCES ftn_links(address) ON DELETE CASCADE,
    tags TEXT NOT NULL DEFAULT '',
    refreshed_at INTEGER,
    request_state TEXT NOT NULL DEFAULT 'unrequested'
        CHECK (request_state IN ('unrequested', 'pending', 'ready', 'failed')),
    request_started_at INTEGER,
    last_error TEXT
);

CREATE TABLE ftn_areafix_requests (
    id INTEGER PRIMARY KEY,
    address TEXT NOT NULL REFERENCES ftn_links(address) ON DELETE CASCADE,
    tag TEXT,
    action TEXT NOT NULL CHECK (action IN ('list', 'subscribe', 'unsubscribe')),
    message_id INTEGER NOT NULL,
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    state TEXT NOT NULL DEFAULT 'pending'
        CHECK (state IN ('pending', 'confirmed', 'rejected', 'failed', 'timeout')),
    outcome TEXT
);

CREATE INDEX ftn_areafix_requests_pending
    ON ftn_areafix_requests (address, action, state, id);
