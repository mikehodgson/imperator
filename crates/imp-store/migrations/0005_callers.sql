-- 0005: the caller log, per-node statistics, online sessions, bans, login failures, and the
-- sysop audit log.

-- One row per call (Maximus CALLERS.BBS / callinfo), written at logoff.
CREATE TABLE callers (
    id              INTEGER PRIMARY KEY,
    user_id         INTEGER REFERENCES users (id) ON DELETE SET NULL,
    name            TEXT NOT NULL,
    city            TEXT NOT NULL DEFAULT '',
    login_at        TEXT NOT NULL,
    logoff_at       TEXT,
    node            INTEGER NOT NULL CHECK (node >= 0),
    -- callinfo CALL_* bits (0x0001 lost carrier ... 0x8000 completed logon).
    flags           INTEGER NOT NULL DEFAULT 0 CHECK (flags BETWEEN 0 AND 65535),
    logon_priv      INTEGER NOT NULL DEFAULT 0,
    logoff_priv     INTEGER NOT NULL DEFAULT 0,
    logon_xkeys     INTEGER NOT NULL DEFAULT 0,
    logoff_xkeys    INTEGER NOT NULL DEFAULT 0,
    files_up        INTEGER NOT NULL DEFAULT 0,
    files_down      INTEGER NOT NULL DEFAULT 0,
    kb_up           INTEGER NOT NULL DEFAULT 0,
    kb_down         INTEGER NOT NULL DEFAULT 0,
    -- The user's call count including this call.
    calls           INTEGER NOT NULL DEFAULT 0,
    msgs_read       INTEGER NOT NULL DEFAULT 0,
    msgs_posted     INTEGER NOT NULL DEFAULT 0,
    paged           INTEGER NOT NULL DEFAULT 0,
    -- Minutes added (or, if negative, removed) during the call.
    minutes_added   INTEGER NOT NULL DEFAULT 0,
    -- Imperator additions: where the caller connected from and how (telnet, rlogin, ssh, local).
    remote_addr     TEXT,
    transport       TEXT
) STRICT;

CREATE INDEX callers_login ON callers (login_at);
CREATE INDEX callers_node_login ON callers (node, login_at);
CREATE INDEX callers_user ON callers (user_id);

-- Per-node statistics (Maximus BBSTATnn.BBS).
CREATE TABLE node_stats (
    node            INTEGER PRIMARY KEY CHECK (node >= 0),
    num_callers     INTEGER NOT NULL DEFAULT 0,
    quote_pos       INTEGER NOT NULL DEFAULT 0,
    msgs_written    INTEGER NOT NULL DEFAULT 0,
    online_since    TEXT,
    total_dl        INTEGER NOT NULL DEFAULT 0,
    total_ul        INTEGER NOT NULL DEFAULT 0,
    today_callers   INTEGER NOT NULL DEFAULT 0,
    -- The date today_callers applies to.
    today           TEXT,
    last_user       TEXT NOT NULL DEFAULT ''
) STRICT;

-- Who is online now: one row per busy node.
CREATE TABLE sessions (
    node            INTEGER PRIMARY KEY CHECK (node >= 0),
    user_id         INTEGER REFERENCES users (id) ON DELETE SET NULL,
    name            TEXT NOT NULL DEFAULT '',
    started_at      TEXT NOT NULL,
    remote_addr     TEXT,
    transport       TEXT,
    activity        TEXT NOT NULL DEFAULT ''
) STRICT;

-- Denied addresses: a single IP or a CIDR network.
CREATE TABLE bans (
    id              INTEGER PRIMARY KEY,
    network         TEXT NOT NULL,
    prefix_len      INTEGER NOT NULL CHECK (prefix_len BETWEEN 0 AND 128),
    reason          TEXT NOT NULL DEFAULT '',
    created_at      TEXT NOT NULL,
    -- NULL for a permanent ban.
    expires_at      TEXT,
    created_by      TEXT NOT NULL DEFAULT '',
    UNIQUE (network, prefix_len)
) STRICT;

CREATE TABLE login_failures (
    id              INTEGER PRIMARY KEY,
    address         TEXT NOT NULL,
    at              TEXT NOT NULL,
    -- The name that was tried, if any.
    login           TEXT
) STRICT;

CREATE INDEX login_failures_address_at ON login_failures (address, at);

CREATE TABLE audit_log (
    id              INTEGER PRIMARY KEY,
    at              TEXT NOT NULL,
    actor           TEXT NOT NULL,
    action          TEXT NOT NULL,
    target          TEXT NOT NULL DEFAULT '',
    detail          TEXT NOT NULL DEFAULT ''
) STRICT;

CREATE INDEX audit_log_at ON audit_log (at);
