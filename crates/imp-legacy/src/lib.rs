//! Read-only codecs for Maximus binary formats (`USER.BBS`, Squish, `*.MSG`, file indexes, callers,
//! statistics, `.LTF`, compiled `.BBS`, `.VM`), decoded with explicit little-endian parsing.
//!
//! Every reader works on bytes and never panics on bad input. Problems that stop a whole file
//! from being read are returned as [`LegacyError`]. Problems that affect a single record are
//! reported as [`Diagnostic`]s next to the records that could be read, so an importer can carry
//! on and list what it skipped.
//!
//! The layouts are described in `docs/v3-reference/`. Strings are decoded from CP437, and
//! date fields are returned as raw [`DosStamp`](imp_core::timestamp::DosStamp)s so that callers
//! decide how to treat unset or invalid values.

pub mod attachments;
pub mod callers;
pub mod files;
mod hash;
pub mod lastread;
pub mod mecca;
mod read;
pub mod sdm;
pub mod squish;
pub mod text;
pub mod users;

use std::fmt;
use std::path::PathBuf;

pub use hash::{max_hash, max_hash_str};

/// A failure that stops a whole file from being read.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum LegacyError {
    /// A read ran past the end of the data.
    #[error("{len}-byte read at offset {offset} is past the end of {available} bytes")]
    Truncated {
        /// Offset of the read.
        offset: usize,
        /// Bytes requested.
        len: usize,
        /// Bytes available.
        available: usize,
    },
    /// The data does not have the expected structure.
    #[error("{0}")]
    Format(String),
    /// A file or directory could not be read.
    #[error("cannot read {path}: {source}")]
    Io {
        /// The path being read.
        path: PathBuf,
        /// The underlying error.
        #[source]
        source: std::io::Error,
    },
}

/// A problem with one record that the reader skipped or worked around.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    /// Byte offset of the problem in the file, when it has one.
    pub offset: Option<usize>,
    /// What was wrong and what the reader did about it.
    pub message: String,
}

impl Diagnostic {
    pub(crate) fn at(offset: usize, message: impl Into<String>) -> Self {
        Self {
            offset: Some(offset),
            message: message.into(),
        }
    }

    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self {
            offset: None,
            message: message.into(),
        }
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.offset {
            Some(offset) => write!(f, "offset {offset}: {}", self.message),
            None => f.write_str(&self.message),
        }
    }
}
