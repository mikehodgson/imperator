//! Durable state for FTN mail jobs.

use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::{Error, Result, messages::Attributes};

/// Checks whether this exact packet already committed.
///
/// # Errors
/// Returns a database error if the receipt cannot be read.
pub fn packet_committed(conn: &Connection, digest: &[u8; 32]) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM ftn_packet_receipts WHERE digest = ?1)",
        [digest.as_slice()],
        |row| row.get(0),
    )?)
}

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

/// Disposition of a received netmail message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetmailDelivery {
    /// Destined for a local AKA.
    Local,
    /// Waiting for an outbound routing decision.
    Transit,
}

/// Persists local delivery or queues a message for routing.
///
/// # Errors
///
/// Returns a database error if the disposition cannot be written.
pub fn record_netmail(tx: &Transaction<'_>, id: i64, delivery: NetmailDelivery) -> Result<()> {
    tx.execute(
        "INSERT INTO ftn_netmail_delivery (message_id, routing_pending) VALUES (?1, ?2)",
        params![id, delivery == NetmailDelivery::Transit],
    )?;
    Ok(())
}

/// Reads the delivery disposition for a received netmail message.
///
/// # Errors
///
/// Returns a database error if the disposition cannot be read.
pub fn netmail_delivery(conn: &Connection, id: i64) -> Result<Option<NetmailDelivery>> {
    Ok(conn
        .query_row(
            "SELECT routing_pending FROM ftn_netmail_delivery WHERE message_id = ?1",
            [id],
            |row| {
                row.get::<_, bool>(0).map(|pending| {
                    if pending {
                        NetmailDelivery::Transit
                    } else {
                        NetmailDelivery::Local
                    }
                })
            },
        )
        .optional()?)
}

/// Lists the message IDs waiting for outbound netmail routing in intake order.
///
/// # Errors
///
/// Returns a database error if the queue cannot be read.
pub fn pending_netmail(conn: &Connection) -> Result<Vec<i64>> {
    let mut statement = conn.prepare_cached(
        "SELECT message_id FROM ftn_netmail_delivery
         WHERE routing_pending = 1 AND routed = 0 ORDER BY message_id",
    )?;
    Ok(statement
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

/// Lists outbound and transit netmail, with the original transport sender for transit.
///
/// # Errors
///
/// Returns a database error if the queue cannot be read.
pub fn netmail_exports(conn: &Connection) -> Result<Vec<(i64, Option<String>)>> {
    let mut statement = conn.prepare_cached(
        "SELECT message_id, NULL FROM ftn_local_exports WHERE netmail = 1 AND exported = 0
         UNION ALL
         SELECT d.message_id, r.received_from FROM ftn_netmail_delivery d
           JOIN ftn_received_messages r USING (message_id)
           WHERE d.routing_pending = 1 AND d.routed = 0
         ORDER BY message_id",
    )?;
    Ok(statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?)
}

/// Records successful netmail publication without deleting the message or its disposition.
///
/// # Errors
///
/// Returns a database error if the export status cannot be written.
pub fn finish_netmail(tx: &Transaction<'_>, id: i64) -> Result<()> {
    tx.execute(
        "UPDATE messages SET attributes = attributes | ?2 WHERE id = ?1",
        params![id, Attributes::SENT.bits()],
    )?;
    tx.execute(
        "UPDATE ftn_local_exports SET exported = 1 WHERE message_id = ?1",
        [id],
    )?;
    tx.execute(
        "UPDATE ftn_netmail_delivery SET routed = 1 WHERE message_id = ?1",
        [id],
    )?;
    Ok(())
}

/// Kind of locally written mail queued for export.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportKind {
    /// Echomail.
    Echo,
    /// Outbound netmail.
    Netmail,
}

/// A pending local post, independent of legacy notification delivery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalExport {
    /// Row ID of the message.
    pub message_id: i64,
    /// FTN tag of the message's area.
    pub tag: String,
    /// Mail category.
    pub kind: ExportKind,
}

/// Marks a newly saved network post for export in the same transaction.
///
/// # Errors
///
/// Returns an error if the tag is invalid or the write fails.
pub fn queue_local_export(
    tx: &Transaction<'_>,
    id: i64,
    tag: &str,
    kind: ExportKind,
) -> Result<()> {
    if tag.is_empty() || tag != tag.trim() || tag.contains(['\r', '\n', '\0', '\x1a']) {
        return Err(Error::Invalid {
            field: "export area tag",
            reason: "expected a nonempty single-line tag".into(),
        });
    }
    tx.execute(
        "INSERT INTO ftn_local_exports (message_id, tag, netmail) VALUES (?1, ?2, ?3)",
        params![id, tag, kind == ExportKind::Netmail],
    )?;
    Ok(())
}

/// Lists local posts that are waiting for native export in posting order.
///
/// # Errors
///
/// Returns a database error if the queue cannot be read.
pub fn local_exports(conn: &Connection) -> Result<Vec<LocalExport>> {
    let mut statement = conn.prepare_cached(
        "SELECT message_id, tag, netmail FROM ftn_local_exports
         WHERE exported = 0 ORDER BY message_id",
    )?;
    Ok(statement
        .query_map([], |row| {
            Ok(LocalExport {
                message_id: row.get(0)?,
                tag: row.get(1)?,
                kind: if row.get::<_, bool>(2)? {
                    ExportKind::Netmail
                } else {
                    ExportKind::Echo
                },
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
}

/// An echo awaiting export, either locally written or received from an uplink.
#[derive(Debug)]
pub struct PendingEcho {
    /// Row ID of the message.
    pub id: i64,
    /// FTN tag.
    pub tag: String,
    /// Transport sender, if received over FTN.
    pub received_from: Option<String>,
}

/// Lists local echo exports and accepted inbound echoes not yet fully forwarded.
///
/// # Errors
///
/// Returns a database error if the queue cannot be read.
pub fn pending_echoes(conn: &Connection) -> Result<Vec<PendingEcho>> {
    let mut statement = conn.prepare_cached(
        "SELECT message_id, tag, NULL FROM ftn_local_exports WHERE netmail = 0 AND exported = 0
         UNION ALL
         SELECT r.message_id, r.echo_tag, r.received_from FROM ftn_received_messages r
            JOIN messages m ON m.id = r.message_id
            WHERE r.echo_tag IS NOT NULL AND r.rejection IS NULL AND (m.attributes & ?1) = 0
         ORDER BY message_id",
    )?;
    Ok(statement
        .query_map([Attributes::SCANNED.bits()], |row| {
            Ok(PendingEcho {
                id: row.get(0)?,
                tag: row.get(1)?,
                received_from: row.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
}

/// Returns the links for which an echo is already in the outbound spool.
///
/// # Errors
///
/// Returns a database error if the receipts cannot be read.
pub fn echo_links(conn: &Connection, id: i64) -> Result<Vec<String>> {
    let mut statement =
        conn.prepare_cached("SELECT link FROM ftn_echo_links WHERE message_id = ?1")?;
    Ok(statement
        .query_map([id], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

/// Records a successfully queued echo delivery.
///
/// # Errors
///
/// Returns a database error if the receipt cannot be written.
pub fn mark_echo_link(conn: &Connection, id: i64, link: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO ftn_echo_links (message_id, link) VALUES (?1, ?2)",
        params![id, link],
    )?;
    Ok(())
}

/// Marks an echo completely scanned without discarding its toss-log notification.
///
/// # Errors
///
/// Returns a database error if the status cannot be written.
pub fn finish_echo(tx: &Transaction<'_>, id: i64) -> Result<()> {
    tx.execute(
        "UPDATE messages SET attributes = attributes | ?2 WHERE id = ?1",
        params![id, Attributes::SCANNED.bits()],
    )?;
    tx.execute(
        "UPDATE ftn_local_exports SET exported = 1 WHERE message_id = ?1",
        [id],
    )?;
    tx.execute("DELETE FROM ftn_echo_links WHERE message_id = ?1", [id])?;
    Ok(())
}

/// Gets the distinct tags not yet delivered to the configured legacy notification file.
///
/// # Errors
///
/// Returns a database error if the pending tags cannot be read.
pub fn unlogged_tags(tx: &Transaction<'_>) -> Result<Vec<String>> {
    let mut statement = tx.prepare_cached(
        "SELECT DISTINCT tag FROM ftn_local_exports WHERE logged = 0 ORDER BY tag",
    )?;
    Ok(statement
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

/// Marks all notifications selected within this transaction as delivered.
///
/// # Errors
///
/// Returns a database error if the notification state cannot be written.
pub fn mark_exports_logged(tx: &Transaction<'_>) -> Result<()> {
    tx.execute(
        "UPDATE ftn_local_exports SET logged = 1 WHERE logged = 0",
        [],
    )?;
    Ok(())
}
