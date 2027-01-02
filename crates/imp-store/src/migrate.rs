//! Embedded, versioned schema migrations.
//!
//! Each migration is a SQL script compiled into the binary. The schema version lives in SQLite's
//! `PRAGMA user_version`: version *n* means the first *n* scripts have been applied. Migrations
//! only move forward. A file whose version is newer than this build knows is refused with
//! [`Error::SchemaTooNew`], so an older binary never writes to a newer schema.

use rusqlite::{Connection, TransactionBehavior};

use crate::error::{Error, Result};

/// The migration scripts, in order. Script *i* (0-based) upgrades version *i* to *i + 1*.
const MIGRATIONS: &[(&str, &str)] = &[
    ("0001_base", include_str!("../migrations/0001_base.sql")),
    ("0002_users", include_str!("../migrations/0002_users.sql")),
    (
        "0003_messages",
        include_str!("../migrations/0003_messages.sql"),
    ),
    ("0004_files", include_str!("../migrations/0004_files.sql")),
    (
        "0005_callers",
        include_str!("../migrations/0005_callers.sql"),
    ),
    (
        "0006_terminal_preferences",
        include_str!("../migrations/0006_terminal_preferences.sql"),
    ),
    (
        "0007_ssh_keys",
        include_str!("../migrations/0007_ssh_keys.sql"),
    ),
    (
        "0008_message_authors",
        include_str!("../migrations/0008_message_authors.sql"),
    ),
    (
        "0009_message_attachments",
        include_str!("../migrations/0009_message_attachments.sql"),
    ),
    (
        "0010_qwk_conferences",
        include_str!("../migrations/0010_qwk_conferences.sql"),
    ),
    (
        "0011_upload_descriptions",
        include_str!("../migrations/0011_upload_descriptions.sql"),
    ),
    (
        "0012_event_runs",
        include_str!("../migrations/0012_event_runs.sql"),
    ),
    (
        "0013_user_door_keys",
        include_str!("../migrations/0013_user_door_keys.sql"),
    ),
    (
        "0014_ftn_inbound",
        include_str!("../migrations/0014_ftn_inbound.sql"),
    ),
    (
        "0015_ftn_netmail",
        include_str!("../migrations/0015_ftn_netmail.sql"),
    ),
    (
        "0016_ftn_local_export",
        include_str!("../migrations/0016_ftn_local_export.sql"),
    ),
    (
        "0017_ftn_scanning",
        include_str!("../migrations/0017_ftn_scanning.sql"),
    ),
    (
        "0018_ftn_routed",
        include_str!("../migrations/0018_ftn_routed.sql"),
    ),
    (
        "0019_ftn_links",
        include_str!("../migrations/0019_ftn_links.sql"),
    ),
    (
        "0020_ftn_managed_echoes",
        include_str!("../migrations/0020_ftn_managed_echoes.sql"),
    ),
    (
        "0021_ftn_areafix_discovery",
        include_str!("../migrations/0021_ftn_areafix_discovery.sql"),
    ),
    (
        "0022_user_archiver_preference",
        include_str!("../migrations/0022_user_archiver_preference.sql"),
    ),
];

/// The schema version produced by this build.
pub const SCHEMA_VERSION: u32 = 22;

const _: () = assert!(MIGRATIONS.len() == SCHEMA_VERSION as usize);

/// Reads `PRAGMA user_version`.
///
/// # Errors
///
/// Returns [`Error::Sqlite`] if the pragma cannot be read.
pub fn schema_version(conn: &Connection) -> Result<u32> {
    Ok(conn.query_row("PRAGMA user_version", [], |row| row.get(0))?)
}

/// Brings the schema up to [`SCHEMA_VERSION`].
///
/// Pending scripts run in one `BEGIN IMMEDIATE` transaction, so a failure leaves the file at
/// its old version and two processes opening a new file at once cannot both apply them.
pub(crate) fn run(conn: &mut Connection) -> Result<()> {
    if check(schema_version(conn)?)? {
        return Ok(());
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // Re-read under the write lock: another process may have migrated meanwhile.
    let current = schema_version(&tx)?;
    if !check(current)? {
        for (name, sql) in MIGRATIONS.iter().skip(current as usize) {
            tracing::debug!(migration = name, "applying schema migration");
            tx.execute_batch(sql)?;
        }
        tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    }
    tx.commit()?;
    Ok(())
}

/// Returns `true` when `version` is current, `false` when migrations are pending.
fn check(version: u32) -> Result<bool> {
    if version > SCHEMA_VERSION {
        return Err(Error::SchemaTooNew {
            found: version,
            supported: SCHEMA_VERSION,
        });
    }
    Ok(version == SCHEMA_VERSION)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archiver_migration_preserves_existing_zero_based_selections() {
        let mut conn = Connection::open_in_memory().unwrap();
        for (_, sql) in MIGRATIONS.iter().take(SCHEMA_VERSION as usize - 1) {
            conn.execute_batch(sql).unwrap();
        }
        conn.execute(
            "INSERT INTO users (name, password, created_at, archiver) VALUES
                ('First', 'hash', '2026-01-01T00:00:00', 0),
                ('Later', 'hash', '2026-01-01T00:00:00', 1)",
            [],
        )
        .unwrap();
        conn.pragma_update(None, "user_version", SCHEMA_VERSION - 1)
            .unwrap();

        run(&mut conn).unwrap();

        let selections = conn
            .prepare("SELECT archiver, archiver_set FROM users ORDER BY id")
            .unwrap()
            .query_map([], |row| Ok((row.get::<_, u8>(0)?, row.get::<_, bool>(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(selections, [(0, true), (1, true)]);
    }
}
