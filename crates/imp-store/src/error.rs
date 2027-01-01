//! The storage error type.

/// Errors returned by the store.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// SQLite reported an error. This includes `SQLITE_BUSY` when the busy timeout expires.
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    /// An offline inspection could not establish a stable snapshot without writes.
    #[error("cannot inspect offline database: {0}")]
    OfflineSnapshot(String),

    /// The database was written by a newer Imperator build. Imperator refuses to downgrade a schema.
    #[error(
        "database schema version {found} is newer than this build supports ({supported}); \
         refusing to downgrade"
    )]
    SchemaTooNew {
        /// `PRAGMA user_version` found in the file.
        found: u32,
        /// The latest schema version this build knows.
        supported: u32,
    },

    /// A unique value, such as a user name or alias, is already taken.
    #[error("{what} is already in use: {value}")]
    Conflict {
        /// What kind of value collided, e.g. `"user name"`.
        what: &'static str,
        /// The value that collided.
        value: String,
    },

    /// The requested row does not exist.
    #[error("{0} not found")]
    NotFound(&'static str),

    /// A value failed validation before reaching the database.
    #[error("invalid {field}: {reason}")]
    Invalid {
        /// The field that was rejected.
        field: &'static str,
        /// Why it was rejected.
        reason: String,
    },

    /// Password hashing or hash parsing failed.
    #[error("password hashing failed: {0}")]
    Password(String),

    /// A background task running a database closure panicked or was cancelled.
    #[error("background database task failed: {0}")]
    Task(String),
}

/// A `Result` whose error defaults to [`Error`].
pub type Result<T, E = Error> = std::result::Result<T, E>;
