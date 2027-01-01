//! The caller log, per-node statistics, and online sessions.
//!
//! [`CallerData`] carries every field of a Maximus `callinfo` record (CALLERS.BBS), widened where
//! Maximus used 16 bits, plus the remote address and transport. [`NodeStats`] is the Imperator form of
//! BBSTATnn.BBS. [`Session`] rows record who is online on each node.

use std::ops::{BitOr, BitOrAssign};

use jiff::civil::{Date, DateTime};
use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::error::{Error, Result};
use crate::sql;
use crate::users::UserId;

/// A node (task) number.
pub type Node = u16;

/// Caller-log flags (Maximus `CALL_*`). Bits without a constant are preserved as-is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct CallerFlags(pub u16);

impl CallerFlags {
    /// No flags.
    pub const NONE: Self = Self(0);
    /// The connection dropped.
    pub const LOST_CARRIER: Self = Self(0x0001);
    /// The caller was ejected.
    pub const EJECTED: Self = Self(0x0002);
    /// The caller paged the sysop outside paging hours.
    pub const PAGED_AFTER_HOURS: Self = Self(0x0004);
    /// The caller tried to exceed the download limit.
    pub const DL_LIMIT: Self = Self(0x0008);
    /// The caller's subscription expired.
    pub const EXPIRED: Self = Self(0x0010);
    /// The caller hit the time limit.
    pub const TIME_LIMIT: Self = Self(0x0020);
    /// The caller made a "nerd" (paged when the sysop was unavailable).
    pub const NERD: Self = Self(0x0040);
    /// The caller failed a barricade password.
    pub const BARRICADE_FAIL: Self = Self(0x0080);
    /// The caller completed logon.
    pub const LOGON: Self = Self(0x8000);

    /// The raw bits.
    #[must_use]
    pub const fn bits(self) -> u16 {
        self.0
    }

    /// Whether every bit of `other` is set.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

impl BitOr for CallerFlags {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

impl BitOrAssign for CallerFlags {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

/// One call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallerData {
    /// The caller's account, if it still exists.
    pub user_id: Option<UserId>,
    /// Name or alias as shown.
    pub name: String,
    /// City.
    pub city: String,
    /// When the call started.
    pub login_at: DateTime,
    /// When it ended.
    pub logoff_at: Option<DateTime>,
    /// The node.
    pub node: Node,
    /// `CALL_*` flags.
    pub flags: CallerFlags,
    /// Privilege level at logon.
    pub logon_priv: u16,
    /// Privilege level at logoff.
    pub logoff_priv: u16,
    /// Keys at logon.
    pub logon_xkeys: u32,
    /// Keys at logoff.
    pub logoff_xkeys: u32,
    /// Files uploaded.
    pub files_up: u32,
    /// Files downloaded.
    pub files_down: u32,
    /// Kilobytes uploaded.
    pub kb_up: u32,
    /// Kilobytes downloaded.
    pub kb_down: u32,
    /// The user's call count, including this call.
    pub calls: u32,
    /// Messages read.
    pub msgs_read: u32,
    /// Messages posted.
    pub msgs_posted: u32,
    /// Times the caller paged the sysop.
    pub paged: u32,
    /// Minutes added (negative: removed) during the call.
    pub minutes_added: i32,
    /// Remote address, e.g. `203.0.113.7:51234`.
    pub remote_addr: Option<String>,
    /// How the caller connected: `telnet`, `rlogin`, `ssh`, or `local`.
    pub transport: Option<String>,
}

impl CallerData {
    /// A call with zeroed counters.
    #[must_use]
    pub fn new(name: impl Into<String>, node: Node, login_at: DateTime) -> Self {
        Self {
            user_id: None,
            name: name.into(),
            city: String::new(),
            login_at,
            logoff_at: None,
            node,
            flags: CallerFlags::NONE,
            logon_priv: 0,
            logoff_priv: 0,
            logon_xkeys: 0,
            logoff_xkeys: 0,
            files_up: 0,
            files_down: 0,
            kb_up: 0,
            kb_down: 0,
            calls: 0,
            msgs_read: 0,
            msgs_posted: 0,
            paged: 0,
            minutes_added: 0,
            remote_addr: None,
            transport: None,
        }
    }
}

/// A stored call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Caller {
    /// Row id.
    pub id: i64,
    /// The call.
    pub data: CallerData,
}

/// Per-node statistics (BBSTAT).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NodeStats {
    /// Total callers.
    pub num_callers: u32,
    /// Position in the quotes file.
    pub quote_pos: u32,
    /// Messages written.
    pub msgs_written: u32,
    /// When statistics began.
    pub online_since: Option<DateTime>,
    /// Total downloads.
    pub total_dl: u32,
    /// Total uploads.
    pub total_ul: u32,
    /// Callers on [`NodeStats::today`].
    pub today_callers: u32,
    /// The date `today_callers` applies to.
    pub today: Option<Date>,
    /// Name of the last caller.
    pub last_user: String,
}

/// A user online on a node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    /// The node.
    pub node: Node,
    /// The account, once known.
    pub user_id: Option<UserId>,
    /// Name shown in who's-online lists; empty before login.
    pub name: String,
    /// When the connection arrived.
    pub started_at: DateTime,
    /// Remote address.
    pub remote_addr: Option<String>,
    /// Transport.
    pub transport: Option<String>,
    /// What the user is doing.
    pub activity: String,
}

// ---------------------------------------------------------------------------------------
// Caller log

/// Appends a call to the log.
///
/// # Errors
///
/// Returns [`Error::Sqlite`], including a foreign-key error for an unknown user.
pub fn record(conn: &Connection, data: &CallerData) -> Result<i64> {
    let params = bind(data);
    let (cols, placeholders) = sql::insert_lists(&params);
    sql::execute_named(
        conn,
        &format!("INSERT INTO callers ({cols}) VALUES ({placeholders})"),
        &params,
    )?;
    Ok(conn.last_insert_rowid())
}

/// The most recent calls, newest first; on `node` only if given.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn recent(conn: &Connection, node: Option<Node>, limit: u32) -> Result<Vec<Caller>> {
    let mut stmt = conn.prepare_cached(
        "SELECT * FROM callers WHERE ?1 IS NULL OR node = ?1
         ORDER BY login_at DESC, id DESC LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![node, limit], caller_from_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The last caller on `node`, or on any node when `node` is `None`.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn last_caller(conn: &Connection, node: Option<Node>) -> Result<Option<Caller>> {
    Ok(recent(conn, node, 1)?.into_iter().next())
}

/// A user's calls, newest first.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn for_user(conn: &Connection, user_id: UserId, limit: u32) -> Result<Vec<Caller>> {
    let mut stmt = conn.prepare_cached(
        "SELECT * FROM callers WHERE user_id = ?1 ORDER BY login_at DESC, id DESC LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![user_id, limit], caller_from_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Deletes calls that started before `before`. Returns how many were deleted.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn prune(conn: &Connection, before: DateTime) -> Result<usize> {
    Ok(conn.execute(
        "DELETE FROM callers WHERE login_at < ?1",
        [sql::dt(Some(before))],
    )?)
}

// ---------------------------------------------------------------------------------------
// Statistics

/// A node's statistics; zeros if none have been stored.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn node_stats(conn: &Connection, node: Node) -> Result<NodeStats> {
    Ok(conn
        .prepare_cached("SELECT * FROM node_stats WHERE node = ?1")?
        .query_row([node], stats_from_row)
        .optional()?
        .unwrap_or_default())
}

/// Stores a node's statistics, e.g. when importing BBSTAT.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn set_node_stats(conn: &Connection, node: Node, stats: &NodeStats) -> Result<()> {
    conn.prepare_cached(
        "INSERT OR REPLACE INTO node_stats (node, num_callers, quote_pos, msgs_written,
             online_since, total_dl, total_ul, today_callers, today, last_user)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
    )?
    .execute(params![
        node,
        stats.num_callers,
        stats.quote_pos,
        stats.msgs_written,
        sql::dt(stats.online_since),
        stats.total_dl,
        stats.total_ul,
        stats.today_callers,
        stats.today.map(|d| d.to_string()),
        stats.last_user,
    ])?;
    Ok(())
}

/// Counts a logon on `node`: bumps the caller totals, restarts the daily count when `now`
/// is a new day, and records `name` as the last user. Statistics start at `now` if unset.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn count_call(conn: &Connection, node: Node, name: &str, now: DateTime) -> Result<NodeStats> {
    let mut stats = node_stats(conn, node)?;
    let today = now.date();
    stats.num_callers = stats.num_callers.saturating_add(1);
    stats.today_callers = if stats.today == Some(today) {
        stats.today_callers.saturating_add(1)
    } else {
        1
    };
    stats.today = Some(today);
    stats.online_since.get_or_insert(now);
    name.clone_into(&mut stats.last_user);
    set_node_stats(conn, node, &stats)?;
    Ok(stats)
}

/// Adds to a node's message and transfer counters.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn add_activity(
    conn: &Connection,
    node: Node,
    msgs_written: u32,
    downloads: u32,
    uploads: u32,
) -> Result<()> {
    let mut stats = node_stats(conn, node)?;
    stats.msgs_written = stats.msgs_written.saturating_add(msgs_written);
    stats.total_dl = stats.total_dl.saturating_add(downloads);
    stats.total_ul = stats.total_ul.saturating_add(uploads);
    set_node_stats(conn, node, &stats)
}

/// System-wide statistics: counters summed over nodes (saturating), the earliest start,
/// today's callers counted on nodes whose day is `today`, and the last user from the caller
/// log (or, with an empty log, from the most recently active node).
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn system_stats(conn: &Connection, today: Date) -> Result<NodeStats> {
    let mut stats = conn
        .prepare_cached(
            "SELECT min(coalesce(sum(num_callers), 0), 4294967295) AS num_callers,
                    coalesce(max(quote_pos), 0) AS quote_pos,
                    min(coalesce(sum(msgs_written), 0), 4294967295) AS msgs_written,
                    min(online_since) AS online_since,
                    min(coalesce(sum(total_dl), 0), 4294967295) AS total_dl,
                    min(coalesce(sum(total_ul), 0), 4294967295) AS total_ul,
                    min(coalesce(sum(today_callers) FILTER (WHERE today = ?1), 0), 4294967295)
                        AS today_callers,
                    ?1 AS today,
                    '' AS last_user
             FROM node_stats",
        )?
        .query_row([today.to_string()], stats_from_row)?;
    if let Some(last) = last_caller(conn, None)? {
        stats.last_user = last.data.name;
    } else if let Some(name) = conn
        .query_row(
            "SELECT last_user FROM node_stats WHERE last_user <> ''
             ORDER BY today DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()?
    {
        stats.last_user = name;
    }
    Ok(stats)
}

// ---------------------------------------------------------------------------------------
// Sessions

/// Records a connection on a node, replacing any stale row left by a crash.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn begin_session(conn: &Connection, session: &Session) -> Result<()> {
    conn.prepare_cached(
        "INSERT OR REPLACE INTO sessions
             (node, user_id, name, started_at, remote_addr, transport, activity)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?
    .execute(params![
        session.node,
        session.user_id,
        session.name,
        sql::dt(Some(session.started_at)),
        session.remote_addr,
        session.transport,
        session.activity,
    ])?;
    Ok(())
}

/// Sets who is on a node after login.
///
/// # Errors
///
/// Returns [`Error::NotFound`] if the node has no session.
pub fn set_session_user(
    conn: &Connection,
    node: Node,
    user_id: Option<UserId>,
    name: &str,
) -> Result<()> {
    let changed = conn.execute(
        "UPDATE sessions SET user_id = ?2, name = ?3 WHERE node = ?1",
        params![node, user_id, name],
    )?;
    if changed == 0 {
        return Err(Error::NotFound("session"));
    }
    Ok(())
}

/// Sets what the user on a node is doing.
///
/// # Errors
///
/// Returns [`Error::NotFound`] if the node has no session.
pub fn set_activity(conn: &Connection, node: Node, activity: &str) -> Result<()> {
    let changed = conn.execute(
        "UPDATE sessions SET activity = ?2 WHERE node = ?1",
        params![node, activity],
    )?;
    if changed == 0 {
        return Err(Error::NotFound("session"));
    }
    Ok(())
}

/// Ends the session on a node. Returns whether there was one.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn end_session(conn: &Connection, node: Node) -> Result<bool> {
    Ok(conn.execute("DELETE FROM sessions WHERE node = ?1", [node])? > 0)
}

/// Removes stale presence records when the daemon owns the system but has no live nodes.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn clear_sessions(conn: &Connection) -> Result<usize> {
    Ok(conn.execute("DELETE FROM sessions", [])?)
}

/// Everyone online, by node.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn online(conn: &Connection) -> Result<Vec<Session>> {
    let mut stmt = conn.prepare_cached("SELECT * FROM sessions ORDER BY node")?;
    let rows = stmt.query_map([], |row| {
        Ok(Session {
            node: row.get("node")?,
            user_id: row.get("user_id")?,
            name: row.get("name")?,
            started_at: sql::get_dt_req(row, "started_at")?,
            remote_addr: row.get("remote_addr")?,
            transport: row.get("transport")?,
            activity: row.get("activity")?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

// ---------------------------------------------------------------------------------------
// Row mapping

fn bind(data: &CallerData) -> Vec<(&'static str, Value)> {
    vec![
        (":user_id", data.user_id.into()),
        (":name", data.name.clone().into()),
        (":city", data.city.clone().into()),
        (":login_at", sql::dt(Some(data.login_at))),
        (":logoff_at", sql::dt(data.logoff_at)),
        (":node", data.node.into()),
        (":flags", data.flags.bits().into()),
        (":logon_priv", data.logon_priv.into()),
        (":logoff_priv", data.logoff_priv.into()),
        (":logon_xkeys", data.logon_xkeys.into()),
        (":logoff_xkeys", data.logoff_xkeys.into()),
        (":files_up", data.files_up.into()),
        (":files_down", data.files_down.into()),
        (":kb_up", data.kb_up.into()),
        (":kb_down", data.kb_down.into()),
        (":calls", data.calls.into()),
        (":msgs_read", data.msgs_read.into()),
        (":msgs_posted", data.msgs_posted.into()),
        (":paged", data.paged.into()),
        (":minutes_added", data.minutes_added.into()),
        (":remote_addr", data.remote_addr.clone().into()),
        (":transport", data.transport.clone().into()),
    ]
}

fn caller_from_row(row: &Row<'_>) -> rusqlite::Result<Caller> {
    Ok(Caller {
        id: row.get("id")?,
        data: CallerData {
            user_id: row.get("user_id")?,
            name: row.get("name")?,
            city: row.get("city")?,
            login_at: sql::get_dt_req(row, "login_at")?,
            logoff_at: sql::get_dt(row, "logoff_at")?,
            node: row.get("node")?,
            flags: CallerFlags(row.get("flags")?),
            logon_priv: row.get("logon_priv")?,
            logoff_priv: row.get("logoff_priv")?,
            logon_xkeys: row.get("logon_xkeys")?,
            logoff_xkeys: row.get("logoff_xkeys")?,
            files_up: row.get("files_up")?,
            files_down: row.get("files_down")?,
            kb_up: row.get("kb_up")?,
            kb_down: row.get("kb_down")?,
            calls: row.get("calls")?,
            msgs_read: row.get("msgs_read")?,
            msgs_posted: row.get("msgs_posted")?,
            paged: row.get("paged")?,
            minutes_added: row.get("minutes_added")?,
            remote_addr: row.get("remote_addr")?,
            transport: row.get("transport")?,
        },
    })
}

fn stats_from_row(row: &Row<'_>) -> rusqlite::Result<NodeStats> {
    let idx = row.as_ref().column_index("today")?;
    let today = row
        .get::<_, Option<String>>(idx)?
        .map(|text| {
            text.parse::<Date>().map_err(|e| {
                rusqlite::Error::FromSqlConversionFailure(
                    idx,
                    rusqlite::types::Type::Text,
                    Box::new(e),
                )
            })
        })
        .transpose()?;
    Ok(NodeStats {
        num_callers: row.get("num_callers")?,
        quote_pos: row.get("quote_pos")?,
        msgs_written: row.get("msgs_written")?,
        online_since: sql::get_dt(row, "online_since")?,
        total_dl: row.get("total_dl")?,
        total_ul: row.get("total_ul")?,
        today_callers: row.get("today_callers")?,
        today,
        last_user: row.get("last_user")?,
    })
}
