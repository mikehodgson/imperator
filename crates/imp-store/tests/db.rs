//! S01: connection setup, migrations, busy handling, and the async API.

use std::error::Error as StdError;
use std::process::Command;

use imp_store::rusqlite::Connection;
use imp_store::{Database, Error, SCHEMA_VERSION, meta, schema_version};

type TestResult = Result<(), Box<dyn StdError>>;

/// Environment variable that turns [`child_writer`] into a real worker.
const CHILD_ENV: &str = "MAX_STORE_TEST_CHILD_DB";
const CHILD_INCREMENTS: u32 = 40;

#[test]
fn new_database_is_migrated_and_configured() -> TestResult {
    let dir = tempfile::tempdir()?;
    let db = Database::open(dir.path().join("max.db"))?;
    let (version, mode, fks) = db.read(|conn| {
        let mode: String = conn.query_row("PRAGMA journal_mode", [], |r| r.get(0))?;
        let fks: bool = conn.query_row("PRAGMA foreign_keys", [], |r| r.get(0))?;
        Ok((schema_version(conn)?, mode, fks))
    })?;
    assert_eq!(version, SCHEMA_VERSION);
    assert_eq!(mode, "wal");
    assert!(fks);
    Ok(())
}

#[test]
fn reopening_is_a_no_op() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("max.db");
    Database::open(&path)?.write(|tx| meta::set(tx, "k", "v"))?;
    let db = Database::open(&path)?;
    assert_eq!(db.read(|c| meta::get(c, "k"))?.as_deref(), Some("v"));
    assert_eq!(db.read(schema_version)?, SCHEMA_VERSION);
    Ok(())
}

#[test]
fn offline_inspection_creates_no_sidecars_and_refuses_a_live_wal() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("max #%.db");
    let db = Database::open(&path)?;
    db.write(|tx| meta::set(tx, "k", "v"))?;
    let path = path.canonicalize()?;
    assert!(matches!(
        Database::inspect_existing(&path, |conn| meta::get(conn, "k")),
        Err(Error::OfflineSnapshot(_))
    ));
    drop(db);
    let before = std::fs::read(&path)?;
    assert_eq!(
        Database::inspect_existing(&path, |conn| meta::get(conn, "k"))?.as_deref(),
        Some("v")
    );
    assert_eq!(std::fs::read(&path)?, before);
    assert_eq!(std::fs::read_dir(dir.path())?.count(), 1);
    Ok(())
}

#[test]
fn existing_read_uses_a_consistent_read_only_snapshot_of_live_wal() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("max #%.db");
    let db = Database::open(&path)?;
    db.write(|tx| meta::set(tx, "k", "before"))?;

    Database::read_existing(&path, |conn| {
        assert_eq!(meta::get(conn, "k")?.as_deref(), Some("before"));
        assert!(meta::set(conn, "k", "not allowed").is_err());
        db.write(|tx| meta::set(tx, "k", "after"))?;
        assert_eq!(meta::get(conn, "k")?.as_deref(), Some("before"));
        Ok(())
    })?;
    assert_eq!(
        Database::read_existing(&path, |conn| meta::get(conn, "k"))?.as_deref(),
        Some("after")
    );
    Ok(())
}

#[test]
fn existing_read_neither_creates_nor_migrates_a_database() -> TestResult {
    let dir = tempfile::tempdir()?;
    let missing = dir.path().join("missing.db");
    assert!(Database::read_existing(&missing, |_| Ok(())).is_err());
    assert!(!missing.exists());

    let path = dir.path().join("old.db");
    let conn = Connection::open(&path)?;
    conn.pragma_update(None, "user_version", 1)?;
    drop(conn);
    assert!(Database::read_existing(&path, |_| Ok(())).is_err());
    assert_eq!(schema_version(&Connection::open(&path)?)?, 1);
    Ok(())
}

#[test]
fn newer_schema_is_refused() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("max.db");
    drop(Database::open(&path)?);
    Connection::open(&path)?.pragma_update(None, "user_version", SCHEMA_VERSION + 1)?;
    match Database::open(&path) {
        Err(Error::SchemaTooNew { found, supported }) => {
            assert_eq!((found, supported), (SCHEMA_VERSION + 1, SCHEMA_VERSION));
        }
        other => panic!("expected SchemaTooNew, got {other:?}"),
    }
    Ok(())
}

#[test]
fn readers_cannot_write() -> TestResult {
    let dir = tempfile::tempdir()?;
    let db = Database::open(dir.path().join("max.db"))?;
    assert!(db.read(|c| meta::set(c, "k", "v")).is_err());
    Ok(())
}

#[test]
fn failed_write_rolls_back() -> TestResult {
    let dir = tempfile::tempdir()?;
    let db = Database::open(dir.path().join("max.db"))?;
    let result: imp_store::Result<()> = db.write(|tx| {
        meta::set(tx, "k", "v")?;
        Err(Error::NotFound("anything"))
    });
    assert!(result.is_err());
    assert_eq!(db.read(|c| meta::get(c, "k"))?, None);
    Ok(())
}

/// Two child processes and this process increment one counter concurrently. Each increment is
/// a read-modify-write inside `BEGIN IMMEDIATE`, so lost updates or `SQLITE_BUSY` failures
/// would show up as a wrong total or a failed child.
#[test]
fn concurrent_writers_in_two_processes() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("max.db");
    let db = Database::open(&path)?;
    let exe = std::env::current_exe()?;
    let children = (0..2)
        .map(|_| {
            Command::new(&exe)
                .args(["--exact", "child_writer", "--nocapture", "--test-threads=1"])
                .env(CHILD_ENV, &path)
                .spawn()
        })
        .collect::<Result<Vec<_>, _>>()?;
    for _ in 0..CHILD_INCREMENTS {
        increment(&db)?;
    }
    for mut child in children {
        assert!(child.wait()?.success(), "child writer failed");
    }
    let total = db.read(|c| meta::get(c, "counter"))?;
    assert_eq!(total, Some((CHILD_INCREMENTS * 3).to_string()));
    Ok(())
}

/// Worker for [`concurrent_writers_in_two_processes`]; a no-op unless [`CHILD_ENV`] is set.
#[test]
fn child_writer() -> TestResult {
    let Some(path) = std::env::var_os(CHILD_ENV) else {
        return Ok(());
    };
    let db = Database::open(path)?;
    for _ in 0..CHILD_INCREMENTS {
        increment(&db)?;
    }
    Ok(())
}

fn increment(db: &Database) -> imp_store::Result<()> {
    db.write(|tx| {
        let n: u32 = meta::get(tx, "counter")?
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        // Hold the write lock briefly so the processes really contend.
        std::thread::sleep(std::time::Duration::from_millis(2));
        meta::set(tx, "counter", &(n + 1).to_string())
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn async_api_runs_off_the_runtime() -> TestResult {
    let dir = tempfile::tempdir()?;
    let db = Database::open(dir.path().join("max.db"))?;
    db.write_async(|tx| meta::set(tx, "k", "async")).await?;
    let value = db.read_async(|c| meta::get(c, "k")).await?;
    assert_eq!(value.as_deref(), Some("async"));

    let panicked: imp_store::Result<()> = db
        .write_async(|tx| {
            meta::set(tx, "k", "lost")?;
            panic!("closure panics mid-transaction");
        })
        .await;
    assert!(matches!(panicked, Err(Error::Task(_))));
    // The panicking transaction rolled back and the writer is still usable.
    assert_eq!(
        db.read_async(|c| meta::get(c, "k")).await?.as_deref(),
        Some("async")
    );
    db.write_async(|tx| meta::set(tx, "k", "after")).await?;
    Ok(())
}
