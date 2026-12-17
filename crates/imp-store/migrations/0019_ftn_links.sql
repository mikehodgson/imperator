CREATE TABLE ftn_links (
    address TEXT PRIMARY KEY COLLATE NOCASE,
    robot_password TEXT,
    packet_password TEXT,
    groups TEXT NOT NULL DEFAULT '',
    flavour INTEGER NOT NULL DEFAULT 0 CHECK (flavour BETWEEN 0 AND 4),
    auto_create INTEGER NOT NULL DEFAULT 0 CHECK (auto_create IN (0, 1))
);

CREATE TABLE ftn_subscriptions (
    tag TEXT NOT NULL COLLATE NOCASE,
    address TEXT NOT NULL COLLATE NOCASE REFERENCES ftn_links(address) ON DELETE CASCADE,
    PRIMARY KEY (tag, address)
) WITHOUT ROWID;
