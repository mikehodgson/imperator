//! Durable state for FTN mail jobs.

use rusqlite::{Transaction, params};

use crate::Result;

/// Records a packet inside its write transaction. Returns false if already committed.
///
/// # Errors
///
/// Returns a database error if the receipt cannot be written.
pub fn record_packet(tx: &Transaction<'_>, digest: &[u8; 32]) -> Result<bool> {
    Ok(tx.execute(
        "INSERT INTO ftn_packet_receipts (digest) VALUES (?1) ON CONFLICT DO NOTHING",
        [digest.as_slice()],
    )? != 0)
}

/// Checks the active duplicate fingerprints for an echo.
///
/// # Errors
///
/// Returns a database error if the history cannot be queried.
pub fn is_duplicate(
    tx: &Transaction<'_>,
    tag: &str,
    msgid: Option<&str>,
    header: Option<&[u8; 32]>,
) -> Result<bool> {
    Ok(tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM ftn_echo_history WHERE tag = ?1 AND msgid = ?2)
             OR EXISTS (SELECT 1 FROM ftn_echo_history WHERE tag = ?1 AND header = ?3)",
        params![tag, msgid, header.map(<[u8; 32]>::as_slice)],
        |row| row.get(0),
    )?)
}

/// Appends a fingerprint and keeps only the configured number of latest entries.
///
/// # Errors
///
/// Returns a database error if the history cannot be changed.
pub fn remember_echo(
    tx: &Transaction<'_>,
    tag: &str,
    msgid: Option<&str>,
    header: &[u8; 32],
    capacity: u16,
) -> Result<()> {
    tx.execute(
        "INSERT INTO ftn_echo_history (tag, msgid, header) VALUES (?1, ?2, ?3)",
        params![tag, msgid, header.as_slice()],
    )?;
    tx.execute(
        "DELETE FROM ftn_echo_history WHERE tag = ?1 AND id <=
           (SELECT id FROM ftn_echo_history WHERE tag = ?1 ORDER BY id DESC LIMIT 1 OFFSET ?2)",
        params![tag, capacity],
    )?;
    Ok(())
}

/// Associates a stored FTN message with its sending link and original classification.
///
/// # Errors
///
/// Returns a database error if the metadata cannot be written.
pub fn record_received(
    tx: &Transaction<'_>,
    id: i64,
    link: &str,
    echo_tag: Option<&str>,
    rejection: Option<&str>,
) -> Result<()> {
    tx.execute(
        "INSERT INTO ftn_received_messages (message_id, received_from, echo_tag, rejection)
         VALUES (?1, ?2, ?3, ?4)",
        params![id, link, echo_tag, rejection],
    )?;
    Ok(())
}
