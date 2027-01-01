-- 0002: users.
--
-- One row per user, with a typed column for every Maximus _usr field that still means something
-- in Imperator. The _usr -> column mapping is in docs/v3-reference/user-file.md.
CREATE TABLE users (
    id                      INTEGER PRIMARY KEY,
    name                    TEXT NOT NULL COLLATE NOCASE UNIQUE CHECK (name <> ''),
    alias                   TEXT COLLATE NOCASE UNIQUE CHECK (alias <> ''),
    city                    TEXT NOT NULL DEFAULT '',
    voice_phone             TEXT NOT NULL DEFAULT '',
    data_phone              TEXT NOT NULL DEFAULT '',
    -- '$argon2id$...' PHC string, or 'md5-argon2id:$argon2id$...' for a protected Maximus digest.
    password                TEXT NOT NULL,
    password_changed_at     TEXT,
    priv                    INTEGER NOT NULL DEFAULT 0 CHECK (priv BETWEEN 0 AND 65535),
    keys                    INTEGER NOT NULL DEFAULT 0 CHECK (keys BETWEEN 0 AND 4294967295),
    -- Maximus lastread_ptr; NULL for users created by Imperator.
    lastread_slot           INTEGER UNIQUE,

    help_level              INTEGER NOT NULL DEFAULT 0,
    video                   INTEGER NOT NULL DEFAULT 0,
    nulls                   INTEGER NOT NULL DEFAULT 0,
    screen_width            INTEGER NOT NULL DEFAULT 80,
    screen_height           INTEGER NOT NULL DEFAULT 24,
    language                INTEGER NOT NULL DEFAULT 0,
    default_protocol        INTEGER NOT NULL DEFAULT -1,
    archiver                INTEGER NOT NULL DEFAULT 0,

    -- _usr.bits
    hotkeys                 INTEGER NOT NULL DEFAULT 0 CHECK (hotkeys IN (0, 1)),
    chat_unavailable        INTEGER NOT NULL DEFAULT 0 CHECK (chat_unavailable IN (0, 1)),
    fs_reader               INTEGER NOT NULL DEFAULT 0 CHECK (fs_reader IN (0, 1)),
    nerd                    INTEGER NOT NULL DEFAULT 0 CHECK (nerd IN (0, 1)),
    hidden                  INTEGER NOT NULL DEFAULT 0 CHECK (hidden IN (0, 1)),
    raw_tabs                INTEGER NOT NULL DEFAULT 0 CHECK (raw_tabs IN (0, 1)),
    rip                     INTEGER NOT NULL DEFAULT 0 CHECK (rip IN (0, 1)),
    -- _usr.bits2
    last_logon_failed       INTEGER NOT NULL DEFAULT 0 CHECK (last_logon_failed IN (0, 1)),
    ibm_chars               INTEGER NOT NULL DEFAULT 0 CHECK (ibm_chars IN (0, 1)),
    line_editor             INTEGER NOT NULL DEFAULT 0 CHECK (line_editor IN (0, 1)),
    more_prompt             INTEGER NOT NULL DEFAULT 0 CHECK (more_prompt IN (0, 1)),
    configured              INTEGER NOT NULL DEFAULT 0 CHECK (configured IN (0, 1)),
    clear_screen            INTEGER NOT NULL DEFAULT 0 CHECK (clear_screen IN (0, 1)),
    -- Obsolete bits2 values (0x0004, 0x0020, 0x0100-0x8000), preserved verbatim.
    legacy_bits2            INTEGER NOT NULL DEFAULT 0,

    sex                     INTEGER NOT NULL DEFAULT 0,
    dob_year                INTEGER,
    dob_month               INTEGER,
    dob_day                 INTEGER,

    times_called            INTEGER NOT NULL DEFAULT 0,
    calls_today             INTEGER NOT NULL DEFAULT 0,
    minutes_today           INTEGER NOT NULL DEFAULT 0,
    minutes_added_today     INTEGER NOT NULL DEFAULT 0,
    msgs_posted             INTEGER NOT NULL DEFAULT 0,
    msgs_read               INTEGER NOT NULL DEFAULT 0,
    netmail_credit          INTEGER NOT NULL DEFAULT 0,
    netmail_debit           INTEGER NOT NULL DEFAULT 0,
    point_credit            INTEGER NOT NULL DEFAULT 0,
    point_debit             INTEGER NOT NULL DEFAULT 0,
    kb_uploaded             INTEGER NOT NULL DEFAULT 0,
    kb_downloaded           INTEGER NOT NULL DEFAULT 0,
    kb_downloaded_today     INTEGER NOT NULL DEFAULT 0,
    files_uploaded          INTEGER NOT NULL DEFAULT 0,
    files_downloaded        INTEGER NOT NULL DEFAULT 0,
    files_downloaded_today  INTEGER NOT NULL DEFAULT 0,

    expiry_priv             INTEGER,
    expiry_date             TEXT,
    expiry_minutes          INTEGER NOT NULL DEFAULT 0,
    expiry_flags            INTEGER NOT NULL DEFAULT 0,

    first_call_at           TEXT,
    last_call_at            TEXT,
    new_files_since         TEXT,
    msg_area                TEXT NOT NULL DEFAULT '',
    file_area               TEXT NOT NULL DEFAULT '',

    permanent               INTEGER NOT NULL DEFAULT 0 CHECK (permanent IN (0, 1)),
    deleted_at              TEXT,
    created_at              TEXT NOT NULL
) STRICT;

CREATE INDEX users_deleted_at ON users (deleted_at);
CREATE INDEX users_last_call_at ON users (last_call_at);
