//! Persistent mapping of offline conference numbers to message areas.

use rusqlite::{Connection, OptionalExtension as _, params};

use crate::{Error, Result, messages::AreaId, users::UserId};

/// Largest classic Maximus conference number.
pub const MAX_CONFERENCES: u16 = 254;

/// Returns or allocates a permanent number for this caller and area.
///
/// # Errors
///
/// Use within a write transaction. Fails on database errors or when no numbers remain.
pub fn conference_for(db: &Connection, user: UserId, area: AreaId) -> Result<u16> {
    if let Some(number) = db
        .query_row(
            "SELECT number FROM qwk_conferences WHERE user_id = ?1 AND area_id = ?2",
            params![user, area],
            |row| row.get(0),
        )
        .optional()?
    {
        return Ok(number);
    }
    let number: u16 = db.query_row(
        "SELECT coalesce(max(number), 0) + 1 FROM qwk_conferences WHERE user_id = ?1",
        [user],
        |row| row.get(0),
    )?;
    if number > MAX_CONFERENCES {
        return Err(Error::Invalid {
            field: "QWK conference",
            reason: "no unused conference numbers remain".into(),
        });
    }
    db.execute(
        "INSERT INTO qwk_conferences (user_id, number, area_id) VALUES (?1, ?2, ?3)",
        params![user, number, area],
    )?;
    Ok(number)
}

/// Resolves a number assigned to this caller. Retired numbers don't resolve.
///
/// # Errors
///
/// Returns an error if the database query fails.
pub fn area_for(db: &Connection, user: UserId, number: u16) -> Result<Option<AreaId>> {
    Ok(db
        .query_row(
            "SELECT area_id FROM qwk_conferences WHERE user_id = ?1 AND number = ?2",
            params![user, number],
            |row| row.get::<_, Option<AreaId>>(0),
        )
        .optional()?
        .flatten())
}
