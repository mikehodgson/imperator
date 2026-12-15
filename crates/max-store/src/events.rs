//! Durable, at-most-once claims for scheduled actions.

use jiff::civil::Date;
use rusqlite::{Connection, params};

use crate::Result;

/// Records a claim before dispatch. Returns false if this occurrence was already claimed.
///
/// # Errors
///
/// Returns [`crate::Error::Sqlite`] when the claim cannot be written.
pub fn claim(conn: &Connection, task: u8, index: usize, day: Date) -> Result<bool> {
    let index = i64::try_from(index)
        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
    Ok(conn.execute(
        "INSERT INTO event_runs (task, event_index, local_day) VALUES (?1, ?2, ?3)
         ON CONFLICT (task, event_index, local_day) DO NOTHING",
        params![task, index, day.to_string()],
    )? == 1)
}
