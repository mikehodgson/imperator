//! Configured offline-reader display files and archive programs.

use std::{
    fs::{self, File},
    io::{self, Read as _},
    path::Path,
    process::Stdio,
    time::Duration,
};

use imp_config::{Archiver, ArchiverCommand};
use imp_paths::{PathError, SysPath};

use super::{Error, Files, MAX_PACKET_BYTES, archive, valid_extra};

/// Packet packaging failed.
#[derive(Debug, thiserror::Error)]
pub enum PackError {
    /// A configured path could not be resolved.
    #[error(transparent)]
    Path(#[from] PathError),
    /// Packet size, archive, or I/O error.
    #[error(transparent)]
    Packet(#[from] Error),
    /// The configured archiver failed to start or did not create the expected archive.
    #[error("archive program: {0}")]
    Io(#[from] io::Error),
    /// Blocking worker failed.
    #[error("offline packet worker: {0}")]
    Worker(#[from] tokio::task::JoinError),
}

/// Reads only standard QWK display files from the configured work directory.
///
/// # Errors
///
/// Returns an error on invalid paths, duplicate names, I/O, or oversized files.
pub fn display_files(paths: &SysPath, work: &str) -> Result<Files, PackError> {
    let root = paths.resolve(work)?;
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Files::new()),
        Err(error) => return Err(error.into()),
    };
    let mut files = Files::new();
    let mut remaining = MAX_PACKET_BYTES;
    let work = work.trim_end_matches(['\\', '/']);
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_ascii_uppercase();
        if valid_extra(&name) {
            let path = paths.resolve_existing(&format!("{work}/{name}"))?;
            let bytes = read_limited(&path, remaining)?;
            remaining -= bytes.len();
            if files.insert(name, bytes).is_some() {
                return Err(Error::Field("duplicate display filename").into());
            }
        }
    }
    Ok(files)
}

fn read_limited(path: &Path, limit: usize) -> Result<Vec<u8>, PackError> {
    if !fs::metadata(path)?.is_file() {
        return Err(Error::Field("not a regular packet file").into());
    }
    let file = File::open(path)?;
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(Error::Size.into());
    }
    Ok(bytes)
}

/// Packages members with a configured `Add` command or built-in ZIP.
///
/// External programs receive only server-generated names in a private scratch directory.
///
/// # Errors
///
/// Returns an error for an unsuccessful archive program, invalid paths, or an invalid archive.
pub async fn pack(
    files: Files,
    archiver: Option<Archiver>,
    paths: SysPath,
    work: Option<String>,
) -> Result<Vec<u8>, PackError> {
    let Some(archiver) = archiver else {
        return Ok(tokio::task::spawn_blocking(move || archive(&files)).await??);
    };
    let system_root = paths.resolve_existing(".")?;
    let signature = archiver.signature.clone();
    let (scratch, command) =
        tokio::task::spawn_blocking(move || prepare(&files, &archiver, &paths, work.as_deref()))
            .await??;
    let command = imp_xfer::command_line(&command, &system_root)
        .ok_or(Error::Field("empty archiver Add command"))?;
    let mut child = {
        let _launch = imp_core::process::spawn_guard()?;
        tokio::process::Command::from(command)
            .current_dir(scratch.path())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?
    };
    let status = tokio::time::timeout(Duration::from_mins(2), child.wait())
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "archiver timed out"))??;
    if !status.success() {
        return Err(io::Error::other(format!("archiver exited with {status}")).into());
    }
    tokio::task::spawn_blocking(move || {
        let bytes = read_limited(&scratch.path().join("PACKET.QWK"), MAX_PACKET_BYTES)?;
        if bytes.is_empty() || signature.is_some_and(|signature| !signature.matches(&bytes)) {
            return Err(Error::Field("archiver output").into());
        }
        Ok(bytes)
    })
    .await?
}

fn prepare(
    files: &Files,
    archiver: &Archiver,
    paths: &SysPath,
    work: Option<&str>,
) -> Result<(tempfile::TempDir, String), PackError> {
    let root = paths.resolve(work.unwrap_or("."))?;
    fs::create_dir_all(&root)?;
    let mut builder = tempfile::Builder::new();
    builder.prefix("qwk-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    let scratch = builder.tempdir_in(root)?;
    for (name, bytes) in files {
        if !valid_extra(name)
            && !matches!(
                name.as_str(),
                "CONTROL.DAT" | "MESSAGES.DAT" | "PERSONAL.NDX"
            )
            && !name.strip_suffix(".NDX").is_some_and(|stem| {
                stem.len() == 3 && stem.bytes().all(|byte| byte.is_ascii_digit())
            })
        {
            return Err(Error::Field("archive member filename").into());
        }
        fs::write(scratch.path().join(name), bytes)?;
    }
    let command = archiver
        .format_command(
            ArchiverCommand::Add,
            "PACKET.QWK",
            &files.keys().cloned().collect::<Vec<_>>().join(" "),
        )
        .ok_or(Error::Field("missing archiver Add command"))?;
    Ok((scratch, command))
}
