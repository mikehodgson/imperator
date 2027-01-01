//! SQLite storage: schema, migrations, and repositories for users, areas, messages, last-read
//! pointers, files, callers, statistics, sessions, and bans.
//!
//! [`Database`] owns the connections and is the entry point; see its documentation and
//! ADR-0009 for the concurrency model. Repository modules expose plain functions that take a
//! `&Connection`, so they compose inside one [`Database::read`] or [`Database::write`]
//! transaction:
//!
//! ```no_run
//! # fn main() -> imp_store::Result<()> {
//! let db = imp_store::Database::open("Imperator.db")?;
//! db.write(|tx| imp_store::meta::set(tx, "imported_from", "v3.02"))?;
//! let source = db.read(|conn| imp_store::meta::get(conn, "imported_from"))?;
//! # Ok(())
//! # }
//! ```

pub mod callers;
mod db;
mod error;
pub mod events;
pub mod files;
pub mod ftn;
pub mod ftn_areafix;
pub mod ftn_echoes;
pub mod ftn_links;
pub mod messages;
pub mod meta;
mod migrate;
pub mod password;
pub mod qwk;
pub mod security;
mod sql;
pub mod ssh_keys;
pub mod users;

pub use db::{BUSY_TIMEOUT, Database};
pub use error::{Error, Result};
pub use migrate::{SCHEMA_VERSION, schema_version};
pub use rusqlite;
