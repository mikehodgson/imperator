//! Key/value facts the store keeps about itself (`store_meta`).

use rusqlite::{Connection, OptionalExtension, params};

use crate::error::Result;

/// Reads a value, or `None` when the key is unset.
///
/// # Errors
///
/// Returns [`crate::Error::Sqlite`] on a database error.
pub fn get(conn: &Connection, key: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT value FROM store_meta WHERE key = ?1",
            [key],
            |row| row.get(0),
        )
        .optional()?)
}

/// Sets a value, replacing any previous one.
///
/// # Errors
///
/// Returns [`crate::Error::Sqlite`] on a database error.
pub fn set(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO store_meta (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}
