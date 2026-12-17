//! Durable AreaFix-generated echoes and outstanding uplink requests.

use max_core::ftn_address::FtnAddress;
use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::{Error, Result, messages};

/// Persistent linkage of an FTN echo to a BBS message area.
#[derive(Debug)]
pub struct Echo {
    /// Canonical echo tag.
    pub tag: String,
    /// BBS area name.
    pub area: String,
    /// Local AKA for outbound echomail.
    pub primary: FtnAddress,
}

/// Fetches generated echoes, optionally restricted to one tag.
///
/// # Errors
/// Returns a database error or rejects invalid stored AKAs.
pub fn list(conn: &Connection, tag: Option<&str>) -> Result<Vec<Echo>> {
    let mut statement = conn.prepare_cached(
        "SELECT e.tag, a.tag, e.primary_aka FROM ftn_managed_echoes e
           JOIN msg_areas a ON a.id = e.area_id
           WHERE ?1 IS NULL OR e.tag = ?1 ORDER BY e.tag",
    )?;
    let mut rows = statement.query([tag])?;
    let mut echoes = Vec::new();
    while let Some(row) = rows.next()? {
        let address: String = row.get(2)?;
        echoes.push(Echo {
            tag: row.get(0)?,
            area: row.get(1)?,
            primary: address.parse().map_err(|_| Error::Invalid {
                field: "primary AKA",
                reason: "invalid stored echo address".into(),
            })?,
        });
    }
    Ok(echoes)
}

/// Creates the BBS area and its FTN linkage in one transaction.
///
/// # Errors
/// Returns database or duplicate area errors.
pub fn create(tx: &Transaction<'_>, echo: &Echo) -> Result<()> {
    let area = messages::create_area(tx, &echo.area)?;
    tx.execute(
        "INSERT INTO ftn_managed_echoes (tag, area_id, primary_aka) VALUES (?1, ?2, ?3)",
        params![echo.tag, area, echo.primary.to_string()],
    )?;
    Ok(())
}

/// Returns the uplink already selected for an outstanding echo request.
///
/// # Errors
/// Returns database or invalid stored address errors.
pub fn requested_from(conn: &Connection, tag: &str) -> Result<Option<FtnAddress>> {
    let address: Option<String> = conn
        .query_row(
            "SELECT uplink FROM ftn_area_requests WHERE tag = ?1 ORDER BY downlink LIMIT 1",
            [tag],
            |row| row.get(0),
        )
        .optional()?;
    address
        .map(|address| {
            address.parse().map_err(|_| Error::Invalid {
                field: "uplink address",
                reason: "invalid stored uplink address".into(),
            })
        })
        .transpose()
}

/// Records a pending subscription after choosing the relay.
///
/// # Errors
/// Returns database errors.
pub fn request(
    tx: &Transaction<'_>,
    tag: &str,
    downlink: &FtnAddress,
    uplink: &FtnAddress,
) -> Result<()> {
    tx.execute(
        "INSERT INTO ftn_area_requests VALUES (?1, ?2, ?3) ON CONFLICT(tag, downlink) DO NOTHING",
        params![tag, downlink.to_string(), uplink.to_string()],
    )?;
    Ok(())
}

/// Cancels one downlink's pending subscription, returning whether it existed.
///
/// # Errors
/// Returns database errors.
pub fn cancel(tx: &Transaction<'_>, tag: &str, downlink: &FtnAddress) -> Result<bool> {
    Ok(tx.execute(
        "DELETE FROM ftn_area_requests WHERE tag = ?1 AND downlink = ?2",
        params![tag, downlink.to_string()],
    )? != 0)
}

/// Takes all pending subscriptions for a newly created echo.
///
/// # Errors
/// Returns database errors; the caller must commit when subscriptions have been saved.
pub fn take_requests(tx: &Transaction<'_>, tag: &str) -> Result<Vec<String>> {
    let mut stmt =
        tx.prepare_cached("DELETE FROM ftn_area_requests WHERE tag = ?1 RETURNING downlink")?;
    Ok(stmt
        .query_map([tag], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

/// Marks queued netmail that needs an AreaFix credential only when encoded for the wire.
///
/// # Errors
/// Returns database errors.
pub fn mark_uplink_export(conn: &Connection, message_id: i64, uplink: &FtnAddress) -> Result<()> {
    conn.execute(
        "INSERT INTO ftn_uplink_exports VALUES (?1, ?2)",
        params![message_id, uplink.to_string()],
    )?;
    Ok(())
}

/// Resolves the outbound robot credential without putting it in the stored message.
///
/// # Errors
/// Returns database errors or an error if a queued request no longer has a password.
pub fn uplink_subject(conn: &Connection, message_id: i64) -> Result<Option<String>> {
    let address: Option<String> = conn
        .query_row(
            "SELECT uplink FROM ftn_uplink_exports WHERE message_id = ?1",
            [message_id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(address) = address else {
        return Ok(None);
    };
    let subject = conn
        .query_row(
            "SELECT robot_password FROM ftn_links WHERE address = ?1",
            [&address],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten()
        .ok_or(Error::NotFound("AreaFix uplink password"))?;
    Ok(Some(subject))
}
