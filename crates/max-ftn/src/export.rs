//! Projection of local export notices into the optional legacy toss log.

use std::collections::BTreeSet;
use std::fs::OpenOptions;
use std::io::{self, Read, Seek, SeekFrom, Write};

use max_core::charset::{Charset, CharsetError, ControlMode};
use max_paths::{PathError, SysPath};
use max_store::{Database, ftn};

const MAX_LOG_BYTES: u64 = 1024 * 1024;

/// Failure to notify external mail tools.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The configured log path is invalid or not permitted.
    #[error(transparent)]
    Path(#[from] PathError),
    /// The configured log could not be read or written.
    #[error(transparent)]
    Io(#[from] io::Error),
    /// Existing entries and pending tags will not fit in the legacy log.
    #[error("echotoss log exceeds {MAX_LOG_BYTES} bytes; process or rotate it before retrying")]
    Limit,
    /// An area tag is not representable in the legacy encoding.
    #[error("cannot write area tag to the echotoss log: {0}")]
    Tag(#[from] CharsetError),
    /// The pending notifications could not be read or updated.
    #[error(transparent)]
    Store(#[from] max_store::Error),
}

/// Appends newly posted area tags to the configured file without duplicating
/// lines already present. The SQLite write lock serializes updates from
/// daemons sharing the database. The native export queue is not consumed.
///
/// # Errors
///
/// Returns an error if the path, file or notification state cannot be updated.
/// A failed notification can be retried without saving the message again.
pub async fn flush_legacy_log(db: &Database, paths: SysPath, path: String) -> Result<(), Error> {
    db.write_async(move |tx| {
        let tags = ftn::unlogged_tags(tx)?;
        if tags.is_empty() {
            return Ok(Ok(()));
        }
        if let Err(error) = append_missing(&paths, &path, &tags) {
            return Ok(Err(error));
        }
        ftn::mark_exports_logged(tx)?;
        Ok(Ok(()))
    })
    .await?
}

fn append_missing(paths: &SysPath, path: &str, tags: &[String]) -> Result<(), Error> {
    let path = paths.resolve(path)?;
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .read(true)
        .open(path)?;
    file.seek(SeekFrom::Start(0))?;
    let mut existing = Vec::new();
    (&mut file)
        .take(MAX_LOG_BYTES + 1)
        .read_to_end(&mut existing)?;
    let mut seen: BTreeSet<_> = existing
        .split(|&byte| byte == b'\n')
        .map(|line| line.trim_ascii().to_ascii_uppercase())
        .collect();
    let mut append = Vec::new();
    for tag in tags {
        let encoded = Charset::Cp437.encode(&tag.to_ascii_uppercase(), ControlMode::Text)?;
        if seen.insert(encoded.clone()) {
            if append.is_empty() && !existing.is_empty() && !existing.ends_with(b"\n") {
                append.extend_from_slice(b"\r\n");
            }
            append.extend_from_slice(&encoded);
            append.extend_from_slice(b"\r\n");
        }
    }
    if (existing.len() + append.len()) as u64 > MAX_LOG_BYTES {
        return Err(Error::Limit);
    }
    if !append.is_empty() {
        file.write_all(&append)?;
    }
    file.sync_data()?;
    Ok(())
}
