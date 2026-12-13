//! Registered SSH public-key fingerprints.

use rusqlite::{Connection, params};

use crate::{Result, users::UserId};

/// Finds out whether this account allows the verified fingerprint.
///
/// # Errors
///
/// Returns a database error if the lookup fails.
pub fn contains(conn: &Connection, user: UserId, fingerprint: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM ssh_keys WHERE user_id = ?1 AND fingerprint = ?2)",
        params![user, fingerprint],
        |row| row.get(0),
    )?)
}

/// Lists the fingerprints registered for an account.
///
/// # Errors
///
/// Returns a database error if the lookup fails.
pub fn list(conn: &Connection, user: UserId) -> Result<Vec<String>> {
    let mut statement = conn.prepare_cached(
        "SELECT fingerprint FROM ssh_keys WHERE user_id = ?1 ORDER BY fingerprint",
    )?;
    let rows = statement.query_map([user], |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Registers the SHA-256 fingerprint of a parsed public key. Returns whether it was new.
///
/// # Errors
///
/// Returns a database error if the account does not exist or the write fails.
pub fn add(conn: &Connection, user: UserId, fingerprint: &str) -> Result<bool> {
    Ok(conn.execute(
        "INSERT INTO ssh_keys (user_id, fingerprint) VALUES (?1, ?2) ON CONFLICT DO NOTHING",
        params![user, fingerprint],
    )? != 0)
}

/// Revokes a fingerprint for this account. Returns whether it was registered.
///
/// # Errors
///
/// Returns a database error if the write fails.
pub fn remove(conn: &Connection, user: UserId, fingerprint: &str) -> Result<bool> {
    Ok(conn.execute(
        "DELETE FROM ssh_keys WHERE user_id = ?1 AND fingerprint = ?2",
        params![user, fingerprint],
    )? != 0)
}
