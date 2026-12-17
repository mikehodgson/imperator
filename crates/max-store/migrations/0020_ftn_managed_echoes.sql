CREATE TABLE ftn_managed_echoes (
    tag TEXT PRIMARY KEY COLLATE NOCASE,
    area_id INTEGER NOT NULL UNIQUE REFERENCES msg_areas(id) ON DELETE CASCADE,
    primary_aka TEXT NOT NULL
) WITHOUT ROWID;

CREATE TABLE ftn_area_requests (
    tag TEXT NOT NULL COLLATE NOCASE,
    downlink TEXT NOT NULL COLLATE NOCASE REFERENCES ftn_links(address) ON DELETE CASCADE,
    uplink TEXT NOT NULL COLLATE NOCASE REFERENCES ftn_links(address) ON DELETE CASCADE,
    PRIMARY KEY (tag, downlink),
    CHECK (downlink <> uplink)
) WITHOUT ROWID;

CREATE TABLE ftn_uplink_exports (
    message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    uplink TEXT NOT NULL
);
