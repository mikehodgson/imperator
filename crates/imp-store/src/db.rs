//! The database handle: connection setup, the writer lock, the reader pool, and async bridges.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};

use crate::error::{Error, Result};
use crate::migrate;

/// How long a connection waits for another connection's lock before failing with
/// `SQLITE_BUSY`.
pub const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// The largest number of idle reader connections kept for reuse.
const MAX_IDLE_READERS: usize = 64;

/// A handle to one Imperator SQLite database.
///
/// The handle is cheap to clone; clones share connections. It is the only way the rest of Imperator
/// touches the database (ADR-0009):
///
/// - [`Database::write`] runs a closure in a `BEGIN IMMEDIATE` transaction on the single writer
///   connection. Writers in this process queue on a mutex; writers in other processes wait on
///   SQLite's lock for up to [`BUSY_TIMEOUT`].
/// - [`Database::read`] runs a closure in a read transaction on a pooled reader connection.
///   WAL mode lets readers run alongside the writer and see a consistent snapshot.
/// - [`Database::read_async`] and [`Database::write_async`] run the same closures on Tokio's
///   blocking pool, so async session code never blocks a runtime worker on disk I/O.
///
/// Repository functions (in [`crate::users`], [`crate::messages`], and so on) take a
/// `&Connection`. A [`Transaction`] dereferences to a `Connection`, so the same functions work
/// inside `read` and `write` closures, and several calls can share one transaction.
#[derive(Clone, Debug)]
pub struct Database {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    path: PathBuf,
    writer: Mutex<Connection>,
    readers: Mutex<Vec<Connection>>,
}

impl Database {
    /// Opens (creating if needed) the database at `path` and migrates it to the current schema.
    ///
    /// Every connection runs in WAL mode with foreign keys enforced, `synchronous=FULL`, and a
    /// [`BUSY_TIMEOUT`] busy handler.
    ///
    /// # Errors
    ///
    /// Returns [`Error::SchemaTooNew`] when the file was written by a newer build, or
    /// [`Error::Sqlite`] when it cannot be opened or migrated.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        let mut writer = Connection::open(&path)?;
        configure(&writer)?;
        let mode: String = writer.query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))?;
        if !mode.eq_ignore_ascii_case("wal") {
            tracing::warn!(%mode, path = %path.display(), "SQLite refused WAL journal mode");
        }
        migrate::run(&mut writer)?;
        Self::write_transaction(&mut writer, |tx| crate::users::harden_legacy_passwords(tx))?;
        Ok(Self {
            inner: Arc::new(Inner {
                path,
                writer: Mutex::new(writer),
                readers: Mutex::new(Vec::new()),
            }),
        })
    }

    /// The path the database was opened from.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.inner.path
    }

    /// Inspects a quiescent SQLite database without creating or migrating it or writing
    /// WAL/SHM sidecars. Do not use this on a database with active writers.
    ///
    /// # Errors
    /// Returns a store error if the database cannot be read, has journal sidecars,
    /// changes during inspection, or is not at the current schema.
    pub fn inspect_existing<T>(path: &Path, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let before = offline_state(path)?;
        // SQLite's ordinary read-only mode can create WAL/SHM files on first read.
        let uri = offline_uri(path);
        let conn = Connection::open_with_flags(
            uri,
            OpenFlags::SQLITE_OPEN_READ_ONLY
                | OpenFlags::SQLITE_OPEN_NOFOLLOW
                | OpenFlags::SQLITE_OPEN_URI,
        )?;
        Self::require_current_schema(&conn)?;
        let result = f(&conn)?;
        if offline_state(path)? != before {
            return Err(offline_error("the database changed during inspection"));
        }
        Ok(result)
    }

    /// Reads a consistent snapshot of an existing, current-schema database, including its WAL.
    ///
    /// SQLite may create or update journal sidecars while opening and closing the connection.
    /// The database itself is never created or migrated by this method.
    ///
    /// # Errors
    /// Returns a store error if the database cannot be read or is not at the current schema.
    pub fn read_existing<T>(path: &Path, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let mut conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        conn.busy_timeout(BUSY_TIMEOUT)?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Deferred)?;
        Self::require_current_schema(&tx)?;
        let result = f(&tx)?;
        tx.commit()?;
        Ok(result)
    }

    /// Edits an existing database under the SQLite writer lock without creating or migrating it.
    ///
    /// # Errors
    /// Returns a store error if the database cannot be updated or is not at the current schema.
    pub fn edit_existing<T>(
        path: &Path,
        f: impl FnOnce(&Transaction<'_>) -> Result<T>,
    ) -> Result<T> {
        let mut conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        configure(&conn)?;
        Self::write_transaction(&mut conn, |tx| {
            Self::require_current_schema(tx)?;
            f(tx)
        })
    }

    /// Runs `f` in a read transaction on a reader connection.
    ///
    /// Reader connections are `query_only`, so a write inside `f` fails.
    ///
    /// # Errors
    ///
    /// Returns any error from `f`, or [`Error::Sqlite`] when a connection cannot be opened.
    pub fn read<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let mut conn = self.take_reader()?;
        let result = (|| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Deferred)?;
            let value = f(&tx)?;
            tx.finish()?;
            Ok(value)
        })();
        self.return_reader(conn);
        result
    }

    /// Runs `f` in a `BEGIN IMMEDIATE` transaction on the writer connection.
    ///
    /// The transaction commits when `f` returns `Ok` and rolls back when it returns `Err` or
    /// panics.
    ///
    /// # Errors
    ///
    /// Returns any error from `f`, or [`Error::Sqlite`] when the write lock cannot be taken
    /// within [`BUSY_TIMEOUT`] or the commit fails.
    pub fn write<T>(&self, f: impl FnOnce(&Transaction<'_>) -> Result<T>) -> Result<T> {
        Self::write_transaction(&mut lock(&self.inner.writer), f)
    }

    fn write_transaction<T>(
        conn: &mut Connection,
        f: impl FnOnce(&Transaction<'_>) -> Result<T>,
    ) -> Result<T> {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let value = f(&tx)?;
        tx.commit()?;
        Ok(value)
    }

    fn require_current_schema(conn: &Connection) -> Result<()> {
        if migrate::schema_version(conn)? != migrate::SCHEMA_VERSION {
            return Err(Error::Invalid {
                field: "database schema",
                reason: "database is not at the current Imperator schema version".into(),
            });
        }
        Ok(())
    }

    /// [`Database::read`] on Tokio's blocking thread pool.
    ///
    /// Must be called from within a Tokio runtime.
    ///
    /// # Errors
    ///
    /// As [`Database::read`], plus [`Error::Task`] if the closure panics.
    pub async fn read_async<T, F>(&self, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> Result<T> + Send + 'static,
    {
        let db = self.clone();
        tokio::task::spawn_blocking(move || db.read(f))
            .await
            .map_err(|e| Error::Task(e.to_string()))?
    }

    /// [`Database::write`] on Tokio's blocking thread pool.
    ///
    /// Must be called from within a Tokio runtime.
    ///
    /// # Errors
    ///
    /// As [`Database::write`], plus [`Error::Task`] if the closure panics.
    pub async fn write_async<T, F>(&self, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&Transaction<'_>) -> Result<T> + Send + 'static,
    {
        let db = self.clone();
        tokio::task::spawn_blocking(move || db.write(f))
            .await
            .map_err(|e| Error::Task(e.to_string()))?
    }

    fn take_reader(&self) -> Result<Connection> {
        if let Some(conn) = lock(&self.inner.readers).pop() {
            return Ok(conn);
        }
        let conn = Connection::open_with_flags(
            &self.inner.path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        configure(&conn)?;
        conn.pragma_update(None, "query_only", true)?;
        Ok(conn)
    }

    fn return_reader(&self, conn: Connection) {
        let mut idle = lock(&self.inner.readers);
        if idle.len() < MAX_IDLE_READERS {
            idle.push(conn);
        }
    }
}

fn offline_error(reason: &str) -> Error {
    Error::OfflineSnapshot(reason.into())
}

fn offline_state(path: &Path) -> Result<(u64, std::time::SystemTime)> {
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut sidecar = path.as_os_str().to_os_string();
        sidecar.push(suffix);
        match Path::new(&sidecar).try_exists() {
            Ok(false) => {}
            Ok(true) => return Err(offline_error("the database has journal sidecars")),
            Err(error) => {
                return Err(offline_error(&format!(
                    "cannot check database sidecars: {error}"
                )));
            }
        }
    }
    let metadata = path
        .metadata()
        .map_err(|error| offline_error(&error.to_string()))?;
    let modified = metadata
        .modified()
        .map_err(|error| offline_error(&error.to_string()))?;
    Ok((metadata.len(), modified))
}

fn offline_uri(path: &Path) -> String {
    let mut uri = String::from("file:");
    for &byte in path.as_os_str().as_encoded_bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            uri.push(char::from(byte));
        } else {
            let _ = write!(uri, "%{byte:02X}");
        }
    }
    uri.push_str("?immutable=1");
    uri
}

/// Applies the per-connection settings shared by the writer and readers.
fn configure(conn: &Connection) -> Result<()> {
    conn.busy_timeout(BUSY_TIMEOUT)?;
    conn.pragma_update(None, "foreign_keys", true)?;
    conn.pragma_update(None, "synchronous", "FULL")?;
    Ok(())
}

/// Locks a mutex, ignoring poisoning. A panic inside a closure drops (and so rolls back) the
/// open transaction before the guard is released, so the connection is still usable.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
