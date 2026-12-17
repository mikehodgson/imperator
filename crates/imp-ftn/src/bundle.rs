//! `ARCmail` bundle naming, bounded ZIP support, and optional external compression.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Cursor, Read, Write};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use imp_config::{Archiver, ArchiverCommand, ArchiverDefinitions};
use imp_paths::{PathError, SysPath};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

const MAX_BYTES: usize = 64 * 1024 * 1024;
const MAX_PACKETS: usize = 1024;
const ARCHIVER_TIMEOUT: Duration = Duration::from_secs(60);

/// One named packet file. Bundle framing does not decode its payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    /// Flat DOS-compatible packet filename, including `.pkt`.
    pub name: String,
    /// Original packet bytes.
    pub bytes: Vec<u8>,
}

/// Failure to read, write, or process a bundle.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Unsupported input with no configured matching archive signature.
    #[error("unrecognized ARCmail compression; check compress.cfg Ident entries")]
    Format,
    /// The bundle contains no packet files.
    #[error("ARCmail bundle contains no packet files")]
    Empty,
    /// A member is unsafe or clashes with another member.
    #[error("invalid or duplicate ARCmail entry {0:?}")]
    Entry(String),
    /// A packet count or byte limit was exceeded.
    #[error("ARCmail bundle exceeds limits ({MAX_PACKETS} packets, {MAX_BYTES} bytes)")]
    Limit,
    /// Missing or invalid external command configuration.
    #[error("invalid {1:?} command or extension for archiver {0}")]
    Command(String, ArchiverCommand),
    /// External program did not exit successfully.
    #[error("archiver {0} exited with {1}")]
    Status(String, std::process::ExitStatus),
    /// The external archiver exceeded its time budget.
    #[error("archiver {0} timed out")]
    Timeout(String),
    /// External program could not be started, waited on, or terminated.
    #[error("cannot {operation} archiver {archiver} ({executable:?}): {source}")]
    Process {
        /// External archiver name from configuration.
        archiver: String,
        /// Resolved executable or command name.
        executable: std::path::PathBuf,
        /// Process operation that failed.
        operation: &'static str,
        /// OS error.
        source: io::Error,
    },
    /// Invalid byte encoding or syntax in an external command.
    #[error(transparent)]
    Config(#[from] imp_config::Diagnostic),
    /// External executable path resolution failed.
    #[error(transparent)]
    Path(#[from] PathError),
    /// An archive could not be decoded or written.
    #[error(transparent)]
    Zip(#[from] zip::result::ZipError),
    /// A filesystem, stream, or process operation failed.
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// Tests whether a filename has an `ARCmail` day/sequence suffix.
pub fn is_bundle_name(name: &str) -> bool {
    if !flat(name) {
        return false;
    }
    let Some((stem, ext)) = name.rsplit_once('.') else {
        return false;
    };
    let upper = ext.to_ascii_uppercase();
    let [a, b, sequence] = upper.as_bytes() else {
        return false;
    };
    !stem.is_empty()
        && sequence.is_ascii_alphanumeric()
        && [*b"MO", *b"TU", *b"WE", *b"TH", *b"FR", *b"SA", *b"SU"].contains(&[*a, *b])
}

fn is_zip(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06")
}

fn flat(name: &str) -> bool {
    !name.is_empty() && !matches!(name, "." | "..") && !name.contains(['/', '\\', ':', '\0'])
}

fn is_packet(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("pkt"))
}

fn packet_name(name: &str) -> bool {
    let Some((stem, _)) = name.rsplit_once('.') else {
        return false;
    };
    let upper = stem.to_ascii_uppercase();
    let device = matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || matches!(
            upper.as_bytes(),
            [b'C', b'O', b'M', b'1'..=b'9'] | [b'L', b'P', b'T', b'1'..=b'9']
        );
    is_packet(name)
        && !device
        && !stem.starts_with('-')
        && (1..=8).contains(&stem.len())
        && stem
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

#[derive(Default)]
struct Inventory {
    names: HashSet<String>,
    bytes: usize,
}

impl Inventory {
    fn add(&mut self, name: &str, bytes: usize) -> Result<(), Error> {
        if !packet_name(name) || !self.names.insert(name.to_ascii_lowercase()) {
            return Err(Error::Entry(name.to_owned()));
        }
        self.bytes = self.bytes.saturating_add(bytes);
        if self.names.len() > MAX_PACKETS || self.bytes > MAX_BYTES {
            return Err(Error::Limit);
        }
        Ok(())
    }
}

fn read_bounded(reader: impl Read, max: usize) -> Result<Vec<u8>, Error> {
    let mut bytes = Vec::new();
    reader.take(max as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > max {
        return Err(Error::Limit);
    }
    Ok(bytes)
}

fn finish(mut packets: Vec<Member>) -> Result<Vec<Member>, Error> {
    if packets.is_empty() {
        return Err(Error::Empty);
    }
    packets.sort_by_cached_key(|packet| packet.name.to_ascii_lowercase());
    Ok(packets)
}

/// Reads ZIP by signature, otherwise invokes a matching configured archiver.
/// Filesystem and ZIP work is synchronous; call from a mail-job worker.
///
/// # Errors
///
/// Returns an error for an invalid bundle or command, unsafe entries, or exceeded limits.
pub async fn unpack(
    bytes: &[u8],
    archivers: &ArchiverDefinitions,
    paths: &SysPath,
) -> Result<Vec<Member>, Error> {
    if bytes.len() > MAX_BYTES {
        return Err(Error::Limit);
    }
    if is_zip(bytes) {
        return unpack_zip(bytes);
    }
    let archiver = archivers.detect(bytes).ok_or(Error::Format)?;
    let dir = tempfile::tempdir()?;
    let archive = archive_name(archiver, ArchiverCommand::Extract)?;
    fs::write(dir.path().join(&archive), bytes)?;
    invoke(
        paths,
        dir.path(),
        archiver,
        ArchiverCommand::Extract,
        &archive,
        "*.pkt",
    )
    .await?;
    let mut packets = Vec::new();
    let mut inventory = Inventory::default();
    for entry in dir.path().read_dir()? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == archive {
            continue;
        }
        if !entry.file_type()?.is_file() {
            return Err(Error::Entry(name));
        }
        if is_packet(&name) {
            let bytes = read_bounded(File::open(entry.path())?, MAX_BYTES - inventory.bytes)?;
            inventory.add(&name, bytes.len())?;
            packets.push(Member { name, bytes });
        }
    }
    finish(packets)
}

fn unpack_zip(bytes: &[u8]) -> Result<Vec<Member>, Error> {
    let mut archive = ZipArchive::new(Cursor::new(bytes))?;
    let mut packets = Vec::new();
    let mut inventory = Inventory::default();
    for index in 0..archive.len() {
        let member = archive.by_index(index)?;
        let name = member.name()?.into_owned();
        if !flat(&name) || !member.is_file() || member.is_symlink() {
            return Err(Error::Entry(name));
        }
        if is_packet(&name) {
            if member.size() > (MAX_BYTES - inventory.bytes) as u64 {
                return Err(Error::Limit);
            }
            let bytes = read_bounded(member, MAX_BYTES - inventory.bytes)?;
            inventory.add(&name, bytes.len())?;
            packets.push(Member { name, bytes });
        }
    }
    finish(packets)
}

/// Packs outbound packets. `None` or an archiver named `ZIP` uses built-in ZIP.
///
/// # Errors
///
/// Returns an error for invalid member names, exceeded limits, or archiver failure.
pub async fn pack(
    packets: &[Member],
    archiver: Option<&Archiver>,
    paths: &SysPath,
) -> Result<Vec<u8>, Error> {
    if packets.is_empty() {
        return Err(Error::Empty);
    }
    let mut inventory = Inventory::default();
    for packet in packets {
        inventory.add(&packet.name, packet.bytes.len())?;
    }
    let data = if let Some(archiver) =
        archiver.filter(|entry| !entry.name.eq_ignore_ascii_case("ZIP"))
    {
        let dir = tempfile::tempdir()?;
        let archive = archive_name(archiver, ArchiverCommand::Add)?;
        for packet in packets {
            fs::write(dir.path().join(&packet.name), &packet.bytes)?;
        }
        let files = packets
            .iter()
            .map(|packet| packet.name.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        invoke(
            paths,
            dir.path(),
            archiver,
            ArchiverCommand::Add,
            &archive,
            &files,
        )
        .await?;
        let archive = dir.path().join(archive);
        if !archive.symlink_metadata()?.file_type().is_file() {
            return Err(Error::Entry(archive.display().to_string()));
        }
        read_bounded(File::open(archive)?, MAX_BYTES)?
    } else {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for packet in packets {
            writer.start_file(&packet.name, options)?;
            writer.write_all(&packet.bytes)?;
        }
        writer.finish()?.into_inner()
    };
    if data.len() > MAX_BYTES {
        return Err(Error::Limit);
    }
    Ok(data)
}

fn archive_name(archiver: &Archiver, op: ArchiverCommand) -> Result<String, Error> {
    let extension = archiver.extension.as_deref().filter(|extension| {
        (1..=8).contains(&extension.len())
            && extension.bytes().all(|b| b.is_ascii_alphanumeric())
            && !extension.eq_ignore_ascii_case("pkt")
    });
    extension
        .map(|ext| format!("bundle.{ext}"))
        .ok_or_else(|| Error::Command(archiver.name.clone(), op))
}

async fn invoke(
    paths: &SysPath,
    work: &Path,
    archiver: &Archiver,
    op: ArchiverCommand,
    archive: &str,
    files: &str,
) -> Result<(), Error> {
    let invalid = || Error::Command(archiver.name.clone(), op);
    let line = archiver
        .format_command(op, archive, files)
        .ok_or_else(invalid)?;
    let mut utf8 = b"\xef\xbb\xbf".to_vec();
    utf8.extend(line.as_bytes());
    let mut tokens = imp_config::lex(&archiver.location.file, &utf8)?
        .into_iter()
        .flatten();
    let program = tokens.next().ok_or_else(invalid)?.text;
    let exe = match paths.resolve_existing(&program) {
        Ok(location) => location,
        Err(PathError::NotFound(_)) if flat(&program) => {
            #[cfg(windows)]
            if !program.contains('.') {
                match paths.resolve_existing(&format!("{program}.exe")) {
                    Ok(location) => return run_archiver(archiver, work, location, tokens).await,
                    Err(PathError::NotFound(_)) => {}
                    Err(error) => return Err(error.into()),
                }
            }
            program.into()
        }
        Err(error) => return Err(error.into()),
    };
    run_archiver(archiver, work, exe, tokens).await
}

async fn run_archiver(
    archiver: &Archiver,
    work: &Path,
    exe: std::path::PathBuf,
    tokens: impl Iterator<Item = imp_config::Token>,
) -> Result<(), Error> {
    let process_error = |operation, source| Error::Process {
        archiver: archiver.name.clone(),
        executable: exe.clone(),
        operation,
        source,
    };
    let mut command = tokio::process::Command::new(&exe);
    command
        .args(tokens.map(|token| token.text))
        .current_dir(work)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = {
        let _launch = imp_core::process::spawn_guard()?;
        command
            .spawn()
            .map_err(|error| process_error("start", error))?
    };
    let status = if let Ok(status) = tokio::time::timeout(ARCHIVER_TIMEOUT, child.wait()).await {
        status.map_err(|error| process_error("wait for", error))?
    } else {
        child
            .kill()
            .await
            .map_err(|error| process_error("stop", error))?;
        return Err(Error::Timeout(archiver.name.clone()));
    };
    if !status.success() {
        return Err(Error::Status(archiver.name.clone(), status));
    }
    Ok(())
}
