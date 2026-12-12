//! Access control and accountability: address bans, failed-login tracking for rate limits
//! and automatic bans, and the sysop audit log.

use std::net::IpAddr;

use jiff::civil::DateTime;
use rusqlite::types::Type;
use rusqlite::{Connection, Row, params};

use crate::error::{Error, Result};
use crate::sql;

/// A banned address or network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BanData {
    /// The network address; host bits are cleared when stored.
    pub network: IpAddr,
    /// Prefix length: 32 (IPv4) or 128 (IPv6) for a single address.
    pub prefix_len: u8,
    /// Why.
    pub reason: String,
    /// When the ban was made.
    pub created_at: DateTime,
    /// When it lapses; `None` is permanent.
    pub expires_at: Option<DateTime>,
    /// Who made it, e.g. a sysop name or `auto`.
    pub created_by: String,
}

impl BanData {
    /// A permanent ban of a single address.
    #[must_use]
    pub fn address(address: IpAddr, created_at: DateTime) -> Self {
        let address = address.to_canonical();
        Self {
            network: address,
            prefix_len: max_prefix(address),
            reason: String::new(),
            created_at,
            expires_at: None,
            created_by: String::new(),
        }
    }

    /// Whether the ban covers `address`.
    #[must_use]
    pub fn matches(&self, address: IpAddr) -> bool {
        let address = address.to_canonical();
        match (self.network, address) {
            (IpAddr::V4(net), IpAddr::V4(addr)) => {
                mask(u128::from(u32::from(net)), self.prefix_len, 32)
                    == mask(u128::from(u32::from(addr)), self.prefix_len, 32)
            }
            (IpAddr::V6(net), IpAddr::V6(addr)) => {
                mask(u128::from(net), self.prefix_len, 128)
                    == mask(u128::from(addr), self.prefix_len, 128)
            }
            _ => false,
        }
    }

    /// Whether the ban is in force at `now`.
    #[must_use]
    pub fn is_active(&self, now: DateTime) -> bool {
        self.expires_at.is_none_or(|expires| expires > now)
    }
}

/// A stored ban.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ban {
    /// Row id.
    pub id: i64,
    /// The ban.
    pub data: BanData,
}

/// An audit-log entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditEntry {
    /// When it happened.
    pub at: DateTime,
    /// Who did it.
    pub actor: String,
    /// What they did, e.g. `user.delete`.
    pub action: String,
    /// What they did it to.
    pub target: String,
    /// Free-form detail.
    pub detail: String,
}

// ---------------------------------------------------------------------------------------
// Bans

/// Adds a ban, or replaces the existing ban on the same network.
///
/// # Errors
///
/// Returns [`Error::Invalid`] if the prefix is too long for the address family, or
/// [`Error::Sqlite`].
pub fn add_ban(conn: &Connection, ban: &BanData) -> Result<i64> {
    let network = ban.network.to_canonical();
    if ban.prefix_len > max_prefix(network) {
        return Err(Error::Invalid {
            field: "prefix_len",
            reason: format!("/{} is too long for {network}", ban.prefix_len),
        });
    }
    let network = network_of(network, ban.prefix_len);
    Ok(conn
        .prepare_cached(
            "INSERT INTO bans (network, prefix_len, reason, created_at, expires_at, created_by)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (network, prefix_len) DO UPDATE SET
                 reason = excluded.reason, created_at = excluded.created_at,
                 expires_at = excluded.expires_at, created_by = excluded.created_by
             RETURNING id",
        )?
        .query_row(
            params![
                network.to_string(),
                ban.prefix_len,
                ban.reason,
                sql::dt(Some(ban.created_at)),
                sql::dt(ban.expires_at),
                ban.created_by,
            ],
            |row| row.get(0),
        )?)
}

/// Removes a ban. Returns whether it existed.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn remove_ban(conn: &Connection, id: i64) -> Result<bool> {
    Ok(conn.execute("DELETE FROM bans WHERE id = ?1", [id])? > 0)
}

/// Bans in force at `now`.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn active_bans(conn: &Connection, now: DateTime) -> Result<Vec<Ban>> {
    let mut stmt = conn.prepare_cached(
        "SELECT * FROM bans WHERE expires_at IS NULL OR expires_at > ?1
         ORDER BY network, prefix_len",
    )?;
    let rows = stmt.query_map([sql::dt(Some(now))], ban_from_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The most specific ban in force at `now` that covers `address`.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn ban_for(conn: &Connection, address: IpAddr, now: DateTime) -> Result<Option<Ban>> {
    Ok(active_bans(conn, now)?
        .into_iter()
        .filter(|ban| ban.data.matches(address))
        .max_by_key(|ban| ban.data.prefix_len))
}

/// Deletes bans that lapsed at or before `now`. Returns how many were deleted.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn prune_expired_bans(conn: &Connection, now: DateTime) -> Result<usize> {
    Ok(conn.execute(
        "DELETE FROM bans WHERE expires_at <= ?1",
        [sql::dt(Some(now))],
    )?)
}

// ---------------------------------------------------------------------------------------
// Failed logins

/// Records a failed login from `address`.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn record_login_failure(
    conn: &Connection,
    address: IpAddr,
    at: DateTime,
    login: Option<&str>,
) -> Result<()> {
    conn.prepare_cached("INSERT INTO login_failures (address, at, login) VALUES (?1, ?2, ?3)")?
        .execute(params![
            address.to_canonical().to_string(),
            sql::dt(Some(at)),
            login
        ])?;
    Ok(())
}

/// Failed logins from `address` at or after `since`, for rate limiting and automatic bans.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn login_failures_since(conn: &Connection, address: IpAddr, since: DateTime) -> Result<u32> {
    Ok(conn
        .prepare_cached("SELECT count(*) FROM login_failures WHERE address = ?1 AND at >= ?2")?
        .query_row(
            params![address.to_canonical().to_string(), sql::dt(Some(since))],
            |row| row.get(0),
        )?)
}

/// Forgets failed logins from `address`, e.g. after a successful login.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn clear_login_failures(conn: &Connection, address: IpAddr) -> Result<()> {
    conn.execute(
        "DELETE FROM login_failures WHERE address = ?1",
        [address.to_canonical().to_string()],
    )?;
    Ok(())
}

/// Deletes failed-login records older than `before`. Returns how many were deleted.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn prune_login_failures(conn: &Connection, before: DateTime) -> Result<usize> {
    Ok(conn.execute(
        "DELETE FROM login_failures WHERE at < ?1",
        [sql::dt(Some(before))],
    )?)
}

// ---------------------------------------------------------------------------------------
// Audit log

/// Appends to the audit log.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn audit(conn: &Connection, entry: &AuditEntry) -> Result<i64> {
    conn.prepare_cached(
        "INSERT INTO audit_log (at, actor, action, target, detail) VALUES (?1, ?2, ?3, ?4, ?5)",
    )?
    .execute(params![
        sql::dt(Some(entry.at)),
        entry.actor,
        entry.action,
        entry.target,
        entry.detail,
    ])?;
    Ok(conn.last_insert_rowid())
}

/// Audit entries at or after `since` (all when `None`), newest first.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn audit_entries(
    conn: &Connection,
    since: Option<DateTime>,
    limit: u32,
) -> Result<Vec<(i64, AuditEntry)>> {
    let mut stmt = conn.prepare_cached(
        "SELECT * FROM audit_log WHERE ?1 IS NULL OR at >= ?1
         ORDER BY at DESC, id DESC LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![sql::dt(since), limit], |row| {
        Ok((
            row.get("id")?,
            AuditEntry {
                at: sql::get_dt_req(row, "at")?,
                actor: row.get("actor")?,
                action: row.get("action")?,
                target: row.get("target")?,
                detail: row.get("detail")?,
            },
        ))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

// ---------------------------------------------------------------------------------------
// Helpers

const fn max_prefix(address: IpAddr) -> u8 {
    match address {
        IpAddr::V4(_) => 32,
        IpAddr::V6(_) => 128,
    }
}

/// Keeps the top `prefix_len` of `width` bits.
fn mask(bits: u128, prefix_len: u8, width: u32) -> u128 {
    let host_bits = width.saturating_sub(u32::from(prefix_len));
    if host_bits >= 128 {
        0
    } else {
        bits >> host_bits << host_bits
    }
}

fn network_of(address: IpAddr, prefix_len: u8) -> IpAddr {
    match address {
        IpAddr::V4(addr) => {
            let masked = mask(u128::from(u32::from(addr)), prefix_len, 32);
            IpAddr::from(u32::try_from(masked).unwrap_or_default().to_be_bytes())
        }
        IpAddr::V6(addr) => IpAddr::from(mask(u128::from(addr), prefix_len, 128).to_be_bytes()),
    }
}

fn ban_from_row(row: &Row<'_>) -> rusqlite::Result<Ban> {
    let idx = row.as_ref().column_index("network")?;
    let network = row
        .get::<_, String>(idx)?
        .parse::<IpAddr>()
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(idx, Type::Text, Box::new(e)))?;
    Ok(Ban {
        id: row.get("id")?,
        data: BanData {
            network,
            prefix_len: row.get("prefix_len")?,
            reason: row.get("reason")?,
            created_at: sql::get_dt_req(row, "created_at")?,
            expires_at: sql::get_dt(row, "expires_at")?,
            created_by: row.get("created_by")?,
        },
    })
}
