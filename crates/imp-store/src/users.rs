//! The user repository (`users` table).
//!
//! Names and aliases share one case-insensitive namespace: no user's name or alias may equal
//! any other user's name or alias, which matches Maximus's login lookup (name *or* alias). Deleting
//! a user is a soft delete. The row stays, still owning its name, until
//! [`purge_deleted`] removes it, like Maximus's delete flag and purge.

use jiff::civil::DateTime;
use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::Database;
use crate::error::{Error, Result};
use crate::password::{PasswordHash, Verification};
use crate::sql;

/// A user's row id.
pub type UserId = i64;

/// One user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    /// Row id. Ignored by [`insert`], which assigns one.
    pub id: UserId,
    /// Real name, unique (case-insensitive) across names and aliases.
    pub name: String,
    /// Handle, unique like `name`. An empty alias is stored as `None`.
    pub alias: Option<String>,
    /// City or location.
    pub city: String,
    /// Voice phone number.
    pub voice_phone: String,
    /// Data or business phone number.
    pub data_phone: String,
    /// The password hash.
    pub password: PasswordHash,
    /// When the password was last changed.
    pub password_changed_at: Option<DateTime>,
    /// Privilege level, 0–65535.
    pub priv_level: u16,
    /// Keys: bit 0 = key 1 … bit 7 = key 8, bit 8 = A … bit 31 = X.
    pub keys: u32,
    /// The Maximus last-read slot (`lastread_ptr`), kept for imported users.
    pub lastread_slot: Option<u16>,
    /// Terminal and interface settings.
    pub settings: Settings,
    /// Behaviour flags from Maximus `bits` and `bits2`.
    pub flags: Flags,
    /// 0 unknown, 1 male, 2 female.
    pub sex: u8,
    /// Birth year, if known.
    pub dob_year: Option<u16>,
    /// Birth month (1–12), if known.
    pub dob_month: Option<u8>,
    /// Birth day (1–31), if known.
    pub dob_day: Option<u8>,
    /// Call and transfer counters.
    pub stats: Stats,
    /// Subscription expiry.
    pub expiry: Expiry,
    /// First call.
    pub first_call_at: Option<DateTime>,
    /// Most recent call.
    pub last_call_at: Option<DateTime>,
    /// Cut-off for the next new-files scan.
    pub new_files_since: Option<DateTime>,
    /// Current message area tag.
    pub msg_area: String,
    /// Current file area tag.
    pub file_area: String,
    /// Never purge this user for inactivity.
    pub permanent: bool,
    /// When the user was soft-deleted; `None` for active users.
    pub deleted_at: Option<DateTime>,
    /// When the row was created (the import time for Maximus users).
    pub created_at: DateTime,
}

/// Terminal and interface settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// Help level (Maximus `help`).
    pub help_level: u8,
    /// 0 TTY, 1 ANSI, 2 AVATAR, 3 RIP.
    pub video: u8,
    /// NULs sent after CR.
    pub nulls: u8,
    /// Screen columns.
    pub screen_width: u8,
    /// Screen rows.
    pub screen_height: u8,
    /// Language index.
    pub language: u8,
    /// Default protocol index; negative means none / built-in.
    pub default_protocol: i8,
    /// Default archiver index, or `None` when the caller has not selected one.
    pub archiver: Option<u8>,
    /// Explicit charset choice, or `None` to use the detected default.
    pub utf8: Option<bool>,
    /// Explicit ANSI depth (4, 8, or 24 bits), or `None` for detection.
    pub colour_bits: Option<u8>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            help_level: 0,
            video: 0,
            nulls: 0,
            screen_width: 80,
            screen_height: 24,
            language: 0,
            default_protocol: -1,
            archiver: Some(0),
            utf8: None,
            colour_bits: None,
        }
    }
}

/// Behaviour flags from Maximus `bits` and `bits2`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each field is one independent Maximus user flag bit"
)]
pub struct Flags {
    /// `bits` 0x01: hotkeys.
    pub hotkeys: bool,
    /// `bits` 0x02: not available for chat.
    pub chat_unavailable: bool,
    /// `bits` 0x04: full-screen reader.
    pub fs_reader: bool,
    /// `bits` 0x08: yells make no noise at the console.
    pub nerd: bool,
    /// `bits` 0x10: hidden from the user list.
    pub hidden: bool,
    /// `bits` 0x20: can receive raw tabs.
    pub raw_tabs: bool,
    /// `bits` 0x80: RIP graphics.
    pub rip: bool,
    /// `bits2` 0x0001: the last logon attempt failed.
    pub last_logon_failed: bool,
    /// `bits2` 0x0002: can receive high-bit (IBM) characters.
    pub ibm_chars: bool,
    /// `bits2` 0x0008: uses the line editor.
    pub line_editor: bool,
    /// `bits2` 0x0010: wants "More?" prompts.
    pub more_prompt: bool,
    /// `bits2` 0x0040: has configured their profile.
    pub configured: bool,
    /// `bits2` 0x0080: send form feed / clear screen.
    pub clear_screen: bool,
    /// Obsolete `bits2` values (0x0004, 0x0020, 0x0100–0x8000), preserved verbatim.
    pub legacy_bits2: u16,
}

/// Call and transfer counters.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stats {
    /// Total previous calls.
    pub times_called: u32,
    /// Calls today.
    pub calls_today: u32,
    /// Minutes online today.
    pub minutes_today: u32,
    /// Minutes credited today.
    pub minutes_added_today: u32,
    /// Messages posted.
    pub msgs_posted: u32,
    /// Messages read.
    pub msgs_read: u32,
    /// NetMail credit, cents.
    pub netmail_credit: u32,
    /// NetMail debit, cents.
    pub netmail_debit: u32,
    /// Point credit.
    pub point_credit: u32,
    /// Point debit.
    pub point_debit: u32,
    /// KB uploaded, all calls.
    pub kb_uploaded: u32,
    /// KB downloaded, all calls.
    pub kb_downloaded: u32,
    /// KB downloaded today.
    pub kb_downloaded_today: u32,
    /// Files uploaded.
    pub files_uploaded: u32,
    /// Files downloaded.
    pub files_downloaded: u32,
    /// Files downloaded today.
    pub files_downloaded_today: u32,
}

/// Subscription expiry (Maximus `xp_*`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Expiry {
    /// Privilege level to demote to on expiry.
    pub priv_level: Option<u16>,
    /// Expiry date.
    pub date: Option<DateTime>,
    /// Minutes until expiry.
    pub minutes: u32,
    /// 0x01 by date, 0x02 by minutes, 0x04 demote, 0x08 hang up.
    pub flags: u8,
}

impl User {
    /// A new user with default settings and empty counters.
    #[must_use]
    pub fn new(name: impl Into<String>, password: PasswordHash, created_at: DateTime) -> Self {
        Self {
            id: 0,
            name: name.into(),
            alias: None,
            city: String::new(),
            voice_phone: String::new(),
            data_phone: String::new(),
            password,
            password_changed_at: Some(created_at),
            priv_level: 0,
            keys: 0,
            lastread_slot: None,
            settings: Settings::default(),
            flags: Flags::default(),
            sex: 0,
            dob_year: None,
            dob_month: None,
            dob_day: None,
            stats: Stats::default(),
            expiry: Expiry::default(),
            first_call_at: None,
            last_call_at: None,
            new_files_since: None,
            msg_area: String::new(),
            file_area: String::new(),
            permanent: false,
            deleted_at: None,
            created_at,
        }
    }

    /// Whether the user is soft-deleted.
    #[must_use]
    pub fn is_deleted(&self) -> bool {
        self.deleted_at.is_some()
    }
}

/// Which users [`list`] returns.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ListOptions {
    /// Include soft-deleted users.
    pub include_deleted: bool,
    /// Rows to skip.
    pub offset: u32,
    /// Maximum rows to return; `None` for all.
    pub limit: Option<u32>,
}

/// Inserts a user and returns its id.
///
/// # Errors
///
/// Returns [`Error::Conflict`] if the name or alias is taken (as a name or an alias),
/// [`Error::Invalid`] for an empty name, or [`Error::Sqlite`].
pub fn insert(conn: &Connection, user: &User) -> Result<UserId> {
    let user = normalized(user)?;
    check_unique(conn, &user, None)?;
    let params = bind(&user);
    let (cols, placeholders) = sql::insert_lists(&params);
    sql::execute_named(
        conn,
        &format!("INSERT INTO users ({cols}) VALUES ({placeholders})"),
        &params,
    )?;
    Ok(conn.last_insert_rowid())
}

/// Rewrites every column of an existing user.
///
/// # Errors
///
/// Returns [`Error::NotFound`] if `user.id` does not exist, otherwise as [`insert`].
pub fn update(conn: &Connection, user: &User) -> Result<()> {
    let user = normalized(user)?;
    check_unique(conn, &user, Some(user.id))?;
    let mut params = bind(&user);
    let sets = sql::set_list(&params);
    params.push((":id", Value::Integer(user.id)));
    let changed = sql::execute_named(
        conn,
        &format!("UPDATE users SET {sets} WHERE id = :id"),
        &params,
    )?;
    if changed == 0 {
        return Err(Error::NotFound("user"));
    }
    Ok(())
}

/// Fetches a user by id.
///
/// # Errors
///
/// Returns [`Error::Sqlite`] on a database error or an unreadable row.
pub fn get(conn: &Connection, id: UserId) -> Result<Option<User>> {
    query_one(conn, "SELECT * FROM users WHERE id = ?1", &[&id])
}

/// Returns the account's stable door key, even if its display name changes.
///
/// # Errors
///
/// Returns [`Error::NotFound`] if the account no longer exists, or [`Error::Sqlite`].
pub fn door_key(conn: &Connection, id: UserId) -> Result<String> {
    let key: i64 = conn
        .query_row(
            "SELECT key FROM user_door_keys WHERE user_id = ?1",
            [id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(Error::NotFound("user door identity"))?;
    Ok(format!("u-{key}"))
}

/// Fetches an existing, non-deleted account by ID.
///
/// # Errors
///
/// Returns [`Error::NotFound`] for a missing or deleted account, otherwise as [`get`].
pub fn get_active(conn: &Connection, id: UserId) -> Result<User> {
    get(conn, id)?
        .filter(|user| !user.is_deleted())
        .ok_or(Error::NotFound("active BBS account"))
}

/// Finds a user by real name (case-insensitive), including soft-deleted users.
///
/// # Errors
///
/// As [`get`].
pub fn find_by_name(conn: &Connection, name: &str) -> Result<Option<User>> {
    query_one(conn, "SELECT * FROM users WHERE name = ?1", &[&name])
}

/// Finds a user by alias (case-insensitive), including soft-deleted users.
///
/// # Errors
///
/// As [`get`].
pub fn find_by_alias(conn: &Connection, alias: &str) -> Result<Option<User>> {
    query_one(conn, "SELECT * FROM users WHERE alias = ?1", &[&alias])
}

/// Finds a user whose name or alias matches `login` (case-insensitive), as Maximus's logon does.
/// Names and aliases share one namespace, so at most one user matches.
///
/// # Errors
///
/// As [`get`].
pub fn find_by_login(conn: &Connection, login: &str) -> Result<Option<User>> {
    query_one(
        conn,
        "SELECT * FROM users WHERE name = ?1 OR alias = ?1 LIMIT 1",
        &[&login],
    )
}

/// Finds the user that owned a Maximus last-read slot.
///
/// # Errors
///
/// As [`get`].
pub fn find_by_lastread_slot(conn: &Connection, slot: u16) -> Result<Option<User>> {
    query_one(
        conn,
        "SELECT * FROM users WHERE lastread_slot = ?1",
        &[&slot],
    )
}

/// Lists users in id (creation/import) order.
///
/// # Errors
///
/// As [`get`].
pub fn list(conn: &Connection, options: ListOptions) -> Result<Vec<User>> {
    let mut stmt = conn.prepare_cached(
        "SELECT * FROM users WHERE ?1 OR deleted_at IS NULL ORDER BY id LIMIT ?2 OFFSET ?3",
    )?;
    let limit = options.limit.map_or(-1, i64::from);
    let rows = stmt.query_map(
        params![options.include_deleted, limit, options.offset],
        from_row,
    )?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Counts users.
///
/// # Errors
///
/// Returns [`Error::Sqlite`] on a database error.
pub fn count(conn: &Connection, include_deleted: bool) -> Result<u32> {
    Ok(conn.query_row(
        "SELECT count(*) FROM users WHERE ?1 OR deleted_at IS NULL",
        [include_deleted],
        |row| row.get(0),
    )?)
}

/// Soft-deletes a user. Deleting an already-deleted user keeps the original time.
///
/// # Errors
///
/// Returns [`Error::NotFound`] if the user does not exist.
pub fn soft_delete(conn: &Connection, id: UserId, at: DateTime) -> Result<()> {
    let changed = conn.execute(
        "UPDATE users SET deleted_at = coalesce(deleted_at, ?2) WHERE id = ?1",
        params![id, sql::dt(Some(at))],
    )?;
    if changed == 0 {
        return Err(Error::NotFound("user"));
    }
    Ok(())
}

/// Reverses [`soft_delete`].
///
/// # Errors
///
/// Returns [`Error::NotFound`] if the user does not exist.
pub fn undelete(conn: &Connection, id: UserId) -> Result<()> {
    let changed = conn.execute("UPDATE users SET deleted_at = NULL WHERE id = ?1", [id])?;
    if changed == 0 {
        return Err(Error::NotFound("user"));
    }
    Ok(())
}

/// Permanently removes every soft-deleted user and returns how many were removed. Rows that
/// reference a user (last-read pointers, tags, queues) are removed with it.
///
/// # Errors
///
/// Returns [`Error::Sqlite`] on a database error.
pub fn purge_deleted(conn: &Connection) -> Result<usize> {
    Ok(conn.execute("DELETE FROM users WHERE deleted_at IS NOT NULL", [])?)
}

/// Replaces a user's password hash.
///
/// # Errors
///
/// Returns [`Error::NotFound`] if the user does not exist.
pub fn set_password(
    conn: &Connection,
    id: UserId,
    hash: &PasswordHash,
    at: DateTime,
) -> Result<()> {
    let changed = conn.execute(
        "UPDATE users SET password = ?2, password_changed_at = ?3 WHERE id = ?1",
        params![id, hash.harden_legacy()?.to_stored(), sql::dt(Some(at))],
    )?;
    if changed == 0 {
        return Err(Error::NotFound("user"));
    }
    Ok(())
}

pub(crate) fn harden_legacy_passwords(conn: &Connection) -> Result<()> {
    let credentials = {
        let mut statement =
            conn.prepare("SELECT id, password FROM users WHERE password LIKE 'md5:%'")?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, UserId>(0)?, row.get::<_, String>(1)?))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (id, stored) in credentials {
        let hash = PasswordHash::from_stored(&stored)?.harden_legacy()?;
        conn.execute(
            "UPDATE users SET password = ?2 WHERE id = ?1 AND password = ?3",
            params![id, hash.to_stored(), stored],
        )?;
    }
    Ok(())
}

/// Marks that a caller exhausted the password retries for this account.
///
/// # Errors
///
/// Returns [`Error::Sqlite`] when the update fails.
pub fn mark_failed_login(conn: &Connection, id: UserId) -> Result<()> {
    conn.execute(
        "UPDATE users SET last_logon_failed = 1 WHERE id = ?1 AND deleted_at IS NULL",
        [id],
    )?;
    Ok(())
}

fn finish_verification(
    conn: &Connection,
    login: &str,
    observed: &User,
    verification: &Verification,
) -> Result<Option<User>> {
    let Some(mut user) = find_by_login(conn, login)?.filter(|current| {
        !current.is_deleted()
            && current.id == observed.id
            && current.created_at == observed.created_at
            && current.password == observed.password
    }) else {
        return Ok(None);
    };
    if let Verification::Upgraded(hash) = verification {
        // An upgrade is not a user-initiated change, so keep password_changed_at.
        conn.execute(
            "UPDATE users SET password = ?2 WHERE id = ?1",
            params![user.id, hash.to_stored()],
        )?;
        user.password = hash.clone();
        tracing::info!(user = user.id, "upgraded legacy password hash to argon2id");
    }
    Ok(Some(user))
}

/// Looks up an active user by name or alias and checks the password, upgrading a legacy hash
/// on success. Returns the user when the login is valid. The returned user carries the
/// upgraded hash.
///
/// Argon2 runs outside database transactions. A successful verification is accepted only
/// if the account is still active and its credential still matches the checked snapshot.
///
/// # Errors
///
/// Returns [`Error::Sqlite`] or [`Error::Password`].
pub fn authenticate(db: &Database, login: &str, password: &str) -> Result<Option<User>> {
    let Some(user) = db.read(|conn| find_by_login(conn, login))? else {
        return Ok(None);
    };
    if user.is_deleted() {
        return Ok(None);
    }
    let verification = user.password.verify(password)?;
    match verification {
        Verification::Mismatch => Ok(None),
        Verification::Match => db.read(|tx| finish_verification(tx, login, &user, &verification)),
        Verification::Upgraded(_) => {
            db.write(|tx| finish_verification(tx, login, &user, &verification))
        }
    }
}

fn normalized(user: &User) -> Result<User> {
    let mut user = user.clone();
    user.name = user.name.trim().to_owned();
    if user.name.is_empty() {
        return Err(Error::Invalid {
            field: "user name",
            reason: "must not be empty".into(),
        });
    }
    user.alias = user
        .alias
        .map(|a| a.trim().to_owned())
        .filter(|a| !a.is_empty());
    user.password = user.password.harden_legacy()?;
    Ok(user)
}

/// Enforces the shared name/alias namespace.
fn check_unique(conn: &Connection, user: &User, exclude: Option<UserId>) -> Result<()> {
    let exclude = exclude.unwrap_or(-1);
    let mut taken = conn.prepare_cached(
        "SELECT 1 FROM users WHERE id <> ?2 AND (name = ?1 OR alias = ?1) LIMIT 1",
    )?;
    if taken.exists(params![user.name, exclude])? {
        return Err(Error::Conflict {
            what: "user name",
            value: user.name.clone(),
        });
    }
    if let Some(alias) = &user.alias
        && taken.exists(params![alias, exclude])?
    {
        return Err(Error::Conflict {
            what: "user alias",
            value: alias.clone(),
        });
    }
    Ok(())
}

fn query_one(
    conn: &Connection,
    query: &str,
    params: &[&dyn rusqlite::ToSql],
) -> Result<Option<User>> {
    Ok(conn
        .prepare_cached(query)?
        .query_row(params, from_row)
        .optional()?)
}

fn bind(user: &User) -> Vec<(&'static str, Value)> {
    let settings = &user.settings;
    let flags = &user.flags;
    let stats = &user.stats;
    let expiry = &user.expiry;
    vec![
        (":name", user.name.clone().into()),
        (":alias", user.alias.clone().into()),
        (":city", user.city.clone().into()),
        (":voice_phone", user.voice_phone.clone().into()),
        (":data_phone", user.data_phone.clone().into()),
        (":password", user.password.to_stored().into()),
        (":password_changed_at", sql::dt(user.password_changed_at)),
        (":priv", user.priv_level.into()),
        (":keys", user.keys.into()),
        (":lastread_slot", user.lastread_slot.into()),
        (":help_level", settings.help_level.into()),
        (":video", settings.video.into()),
        (":nulls", settings.nulls.into()),
        (":screen_width", settings.screen_width.into()),
        (":screen_height", settings.screen_height.into()),
        (":language", settings.language.into()),
        (":default_protocol", settings.default_protocol.into()),
        (":archiver", settings.archiver.unwrap_or_default().into()),
        (":archiver_set", settings.archiver.is_some().into()),
        (":utf8", settings.utf8.into()),
        (":colour_bits", settings.colour_bits.into()),
        (":hotkeys", flags.hotkeys.into()),
        (":chat_unavailable", flags.chat_unavailable.into()),
        (":fs_reader", flags.fs_reader.into()),
        (":nerd", flags.nerd.into()),
        (":hidden", flags.hidden.into()),
        (":raw_tabs", flags.raw_tabs.into()),
        (":rip", flags.rip.into()),
        (":last_logon_failed", flags.last_logon_failed.into()),
        (":ibm_chars", flags.ibm_chars.into()),
        (":line_editor", flags.line_editor.into()),
        (":more_prompt", flags.more_prompt.into()),
        (":configured", flags.configured.into()),
        (":clear_screen", flags.clear_screen.into()),
        (":legacy_bits2", flags.legacy_bits2.into()),
        (":sex", user.sex.into()),
        (":dob_year", user.dob_year.into()),
        (":dob_month", user.dob_month.into()),
        (":dob_day", user.dob_day.into()),
        (":times_called", stats.times_called.into()),
        (":calls_today", stats.calls_today.into()),
        (":minutes_today", stats.minutes_today.into()),
        (":minutes_added_today", stats.minutes_added_today.into()),
        (":msgs_posted", stats.msgs_posted.into()),
        (":msgs_read", stats.msgs_read.into()),
        (":netmail_credit", stats.netmail_credit.into()),
        (":netmail_debit", stats.netmail_debit.into()),
        (":point_credit", stats.point_credit.into()),
        (":point_debit", stats.point_debit.into()),
        (":kb_uploaded", stats.kb_uploaded.into()),
        (":kb_downloaded", stats.kb_downloaded.into()),
        (":kb_downloaded_today", stats.kb_downloaded_today.into()),
        (":files_uploaded", stats.files_uploaded.into()),
        (":files_downloaded", stats.files_downloaded.into()),
        (
            ":files_downloaded_today",
            stats.files_downloaded_today.into(),
        ),
        (":expiry_priv", expiry.priv_level.into()),
        (":expiry_date", sql::dt(expiry.date)),
        (":expiry_minutes", expiry.minutes.into()),
        (":expiry_flags", expiry.flags.into()),
        (":first_call_at", sql::dt(user.first_call_at)),
        (":last_call_at", sql::dt(user.last_call_at)),
        (":new_files_since", sql::dt(user.new_files_since)),
        (":msg_area", user.msg_area.clone().into()),
        (":file_area", user.file_area.clone().into()),
        (":permanent", user.permanent.into()),
        (":deleted_at", sql::dt(user.deleted_at)),
        (":created_at", sql::dt(Some(user.created_at))),
    ]
}

fn from_row(row: &Row<'_>) -> rusqlite::Result<User> {
    let stored: String = row.get("password")?;
    let password = PasswordHash::from_stored(&stored).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(
            row.as_ref().column_index("password").unwrap_or_default(),
            rusqlite::types::Type::Text,
            Box::new(e),
        )
    })?;
    let archiver_set: bool = row.get("archiver_set")?;
    let archiver: u8 = row.get("archiver")?;
    Ok(User {
        id: row.get("id")?,
        name: row.get("name")?,
        alias: row.get("alias")?,
        city: row.get("city")?,
        voice_phone: row.get("voice_phone")?,
        data_phone: row.get("data_phone")?,
        password,
        password_changed_at: sql::get_dt(row, "password_changed_at")?,
        priv_level: row.get("priv")?,
        keys: row.get("keys")?,
        lastread_slot: row.get("lastread_slot")?,
        settings: Settings {
            help_level: row.get("help_level")?,
            video: row.get("video")?,
            nulls: row.get("nulls")?,
            screen_width: row.get("screen_width")?,
            screen_height: row.get("screen_height")?,
            language: row.get("language")?,
            default_protocol: row.get("default_protocol")?,
            archiver: archiver_set.then_some(archiver),
            utf8: row.get("utf8")?,
            colour_bits: row.get("colour_bits")?,
        },
        flags: Flags {
            hotkeys: row.get("hotkeys")?,
            chat_unavailable: row.get("chat_unavailable")?,
            fs_reader: row.get("fs_reader")?,
            nerd: row.get("nerd")?,
            hidden: row.get("hidden")?,
            raw_tabs: row.get("raw_tabs")?,
            rip: row.get("rip")?,
            last_logon_failed: row.get("last_logon_failed")?,
            ibm_chars: row.get("ibm_chars")?,
            line_editor: row.get("line_editor")?,
            more_prompt: row.get("more_prompt")?,
            configured: row.get("configured")?,
            clear_screen: row.get("clear_screen")?,
            legacy_bits2: row.get("legacy_bits2")?,
        },
        sex: row.get("sex")?,
        dob_year: row.get("dob_year")?,
        dob_month: row.get("dob_month")?,
        dob_day: row.get("dob_day")?,
        stats: Stats {
            times_called: row.get("times_called")?,
            calls_today: row.get("calls_today")?,
            minutes_today: row.get("minutes_today")?,
            minutes_added_today: row.get("minutes_added_today")?,
            msgs_posted: row.get("msgs_posted")?,
            msgs_read: row.get("msgs_read")?,
            netmail_credit: row.get("netmail_credit")?,
            netmail_debit: row.get("netmail_debit")?,
            point_credit: row.get("point_credit")?,
            point_debit: row.get("point_debit")?,
            kb_uploaded: row.get("kb_uploaded")?,
            kb_downloaded: row.get("kb_downloaded")?,
            kb_downloaded_today: row.get("kb_downloaded_today")?,
            files_uploaded: row.get("files_uploaded")?,
            files_downloaded: row.get("files_downloaded")?,
            files_downloaded_today: row.get("files_downloaded_today")?,
        },
        expiry: Expiry {
            priv_level: row.get("expiry_priv")?,
            date: sql::get_dt(row, "expiry_date")?,
            minutes: row.get("expiry_minutes")?,
            flags: row.get("expiry_flags")?,
        },
        first_call_at: sql::get_dt(row, "first_call_at")?,
        last_call_at: sql::get_dt(row, "last_call_at")?,
        new_files_since: sql::get_dt(row, "new_files_since")?,
        msg_area: row.get("msg_area")?,
        file_area: row.get("file_area")?,
        permanent: row.get("permanent")?,
        deleted_at: sql::get_dt(row, "deleted_at")?,
        created_at: sql::get_dt_req(row, "created_at")?,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn stale_verification_cannot_restore_an_old_credential_or_log_in_a_deleted_user() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(dir.path().join("max.db")).unwrap();
        let now = "2026-01-02T00:00:00".parse().unwrap();
        let old = PasswordHash::legacy_md5([1; 16]);
        let new = PasswordHash::legacy_md5([2; 16]).harden_legacy().unwrap();
        let id = db
            .write(|tx| insert(tx, &User::new("Caller", old, now)))
            .unwrap();
        let observed = db.read(|tx| get(tx, id)).unwrap().unwrap();
        let upgrade = Verification::Upgraded(PasswordHash::hash("previous credential").unwrap());
        db.write(|tx| {
            set_password(tx, id, &new, now)?;
            assert!(finish_verification(tx, "Caller", &observed, &upgrade)?.is_none());
            let current = get(tx, id)?.unwrap();
            assert_eq!(current.password, new);

            soft_delete(tx, id, now)?;
            assert!(finish_verification(tx, "Caller", &current, &Verification::Match)?.is_none());
            Ok(())
        })
        .unwrap();
    }
}
