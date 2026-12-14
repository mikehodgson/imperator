//! Drivers for Zmodem over a binary-clean session stream.

use std::{
    fs::{FileTimes, OpenOptions},
    io::{self, Write as _},
    path::{Path, PathBuf},
    time::{Duration, UNIX_EPOCH},
};

use max_paths::SysPath;
use tokio::{
    fs::File,
    io::{
        AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncSeekExt, AsyncWrite, AsyncWriteExt,
        BufReader,
    },
    time,
};
use zmodem2::{Action, Event, FileInfo, Receiver, Sender};

const RETRY: Duration = Duration::from_secs(3);

/// A checked local path and the name advertised to the remote peer.
pub struct SendFile<'a> {
    /// Trusted local path, not derived from the peer's protocol input.
    pub path: &'a Path,
    /// Portable basename to send on the wire.
    pub name: &'a str,
}

/// Reason a transfer did not complete.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The stream or local file failed.
    #[error("Zmodem I/O: {0}")]
    Io(#[from] io::Error),
    /// An invalid transfer state or wire packet.
    #[error("Zmodem protocol: {0}")]
    Protocol(#[from] zmodem2::Error),
    /// Invalid filename or size.
    #[error("invalid Zmodem file name or size")]
    Metadata,
    /// The sender offered more than one file to a single-file operation.
    #[error("expected exactly one Zmodem file")]
    FileCount,
    /// The remote peer cancelled the transfer.
    #[error("Zmodem transfer cancelled")]
    Cancelled,
    /// The transfer exceeded the caller's deadline.
    #[error("Zmodem transfer timed out")]
    Timeout,
    /// The configured upload area could not be resolved within the allowed roots.
    #[error("Zmodem upload area: {0}")]
    UploadArea(#[from] max_paths::PathError),
}

/// Checks a filename without normalizing it into a different name.
#[must_use]
pub fn safe_name(name: &str) -> bool {
    if name.is_empty()
        || name.len() > 240
        || name.starts_with('.')
        || name.ends_with(['.', ' '])
        || name
            .chars()
            .any(|ch| ch.is_control() || r#"\/:*?"<>|"#.contains(ch))
    {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    !matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) && !["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|suffix| {
            matches!(
                suffix,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    })
}

trait FileReader: tokio::io::AsyncRead + tokio::io::AsyncSeek {}
impl<T: tokio::io::AsyncRead + tokio::io::AsyncSeek> FileReader for T {}

enum Source<'a> {
    Disk(&'a SendFile<'a>),
    Memory(&'a str, &'a [u8], Option<u32>),
}

struct OpenSource<'a> {
    reader: Box<dyn FileReader + Send + Unpin + 'a>,
    position: u64,
    size: u32,
}

async fn offer<'a>(sender: &mut Sender, entry: Source<'a>) -> Result<OpenSource<'a>, Error> {
    let name = match entry {
        Source::Disk(file) => file.name,
        Source::Memory(name, ..) => name,
    };
    if !safe_name(name) {
        return Err(Error::Metadata);
    }
    let reader: Box<dyn FileReader + Send + Unpin>;
    let (size, modified) = match entry {
        Source::Disk(entry) => {
            let file = File::open(entry.path).await?;
            let meta = file.metadata().await?;
            if !meta.is_file() {
                return Err(Error::Metadata);
            }
            reader = Box::new(BufReader::new(file));
            let modified = meta
                .modified()
                .ok()
                .and_then(|value| value.duration_since(UNIX_EPOCH).ok())
                .and_then(|value| u32::try_from(value.as_secs()).ok());
            (meta.len(), modified)
        }
        Source::Memory(_, bytes, modified) => {
            reader = Box::new(io::Cursor::new(bytes));
            (bytes.len() as u64, modified)
        }
    };
    let size = u32::try_from(size).map_err(|_| Error::Metadata)?;
    let mut info = FileInfo::new(name.as_bytes(), Some(size.into())).with_mode(0o100_644);
    if let Some(seconds) = modified {
        info = info.with_modified(seconds);
    }
    sender.start_file(info)?;
    Ok(OpenSource {
        reader,
        position: 0,
        size,
    })
}

/// Sends one or more files in a single Zmodem session. The peer may skip an
/// offered file; completion is a protocol result, not a download receipt.
///
/// # Errors
///
/// The files and transport must be readable, the writer must remain connected,
/// and the peer must finish the session within `limit`.
pub async fn send<R, W>(
    input: &mut R,
    output: &mut W,
    files: &[SendFile<'_>],
    limit: Duration,
) -> Result<(), Error>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    send_sources(input, output, files.iter().map(Source::Disk), limit, false)
        .await
        .map(|_| ())
}

/// Sends a batch and reports whether the peer acknowledged each file.
///
/// An acknowledged resume counts as delivered; a peer skip does not.
/// Results follow the order of `files`.
///
/// # Errors
///
/// Returns metadata, transport, and protocol errors as in [`send`].
pub async fn send_with_receipts<R, W>(
    input: &mut R,
    output: &mut W,
    files: &[SendFile<'_>],
    limit: Duration,
) -> Result<Vec<bool>, Error>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    Ok(
        send_sources(input, output, files.iter().map(Source::Disk), limit, true)
            .await?
            .into_iter()
            .map(|(acknowledged, _)| acknowledged)
            .collect(),
    )
}

/// Sends an in-memory file without creating a local scratch file.
///
/// # Errors
///
/// Returns the same metadata, transport, and protocol errors as [`send`].
pub async fn send_bytes<R, W>(
    input: &mut R,
    output: &mut W,
    name: &str,
    bytes: &[u8],
    modified: Option<u32>,
    limit: Duration,
) -> Result<(), Error>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    send_sources(
        input,
        output,
        std::iter::once(Source::Memory(name, bytes, modified)),
        limit,
        false,
    )
    .await
    .map(|_| ())
}

/// Sends a new in-memory file and verifies that the receiver acknowledged the
/// entire file. A skip or a resume that doesn't receive every byte returns `false`.
///
/// # Errors
///
/// Returns metadata, transport, and protocol errors as in [`send`].
pub async fn send_bytes_with_receipt<R, W>(
    input: &mut R,
    output: &mut W,
    name: &str,
    bytes: &[u8],
    limit: Duration,
) -> Result<bool, Error>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    Ok(send_sources(
        input,
        output,
        std::iter::once(Source::Memory(name, bytes, None)),
        limit,
        true,
    )
    .await?
    .first()
    .is_some_and(|&(acknowledged, full)| acknowledged && full))
}

async fn send_sources<'a, R, W>(
    input: &mut R,
    output: &mut W,
    files: impl Iterator<Item = Source<'a>>,
    limit: Duration,
    receipt: bool,
) -> Result<Vec<(bool, bool)>, Error>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut sender = Sender::new()?;
    sender.set_streaming_window(64);
    let result = time::timeout(
        limit,
        send_session(&mut sender, input, output, files, receipt),
    )
    .await
    .unwrap_or(Err(Error::Timeout));
    if result.is_err() && !matches!(result, Err(Error::Cancelled)) {
        sender.abort();
        if let Action::WriteWire(bytes) = sender.poll() {
            best_effort_cancel(output, bytes).await;
        }
    }
    result
}

async fn best_effort_cancel<W: AsyncWrite + Unpin>(output: &mut W, bytes: &[u8]) {
    let _ = time::timeout(Duration::from_secs(1), write_wire(output, bytes)).await;
}

async fn write_wire<W: AsyncWrite + Unpin>(output: &mut W, bytes: &[u8]) -> io::Result<()> {
    output.write_all(bytes).await?;
    output.flush().await
}

async fn fill<R: AsyncBufRead + Unpin>(input: &mut R) -> Result<Option<&[u8]>, Error> {
    match time::timeout(RETRY, input.fill_buf()).await {
        Ok(Ok([])) => Err(io::Error::from(io::ErrorKind::UnexpectedEof).into()),
        Ok(result) => Ok(Some(result?)),
        Err(_) => Ok(None),
    }
}

async fn finish_header<R: AsyncBufRead + Unpin>(input: &mut R) -> Result<(), Error> {
    // The codec emits the ZFIN event after the CRC, before the ZHEX newline.
    if input.read_u8().await? != b'\r' || input.read_u8().await? & 0x7f != b'\n' {
        return Err(zmodem2::Error::MalformedHeader.into());
    }
    Ok(())
}

#[derive(Default)]
struct WireInput {
    cancels: usize,
}

impl WireInput {
    async fn read<R: AsyncBufRead + Unpin>(
        &mut self,
        input: &mut R,
        submit: impl FnOnce(&[u8]) -> Result<usize, zmodem2::Error>,
    ) -> Result<bool, Error> {
        const CAN: u8 = 0x18;
        let Some(bytes) = fill(input).await? else {
            return Ok(false);
        };
        // Five raw CAN bytes are a cancel, not escaped payload.
        let cancel = bytes
            .iter()
            .scan(self.cancels, |run, byte| {
                *run = if *byte == CAN { *run + 1 } else { 0 };
                Some(*run)
            })
            .position(|run| run == 5);
        let prefix = &bytes[..cancel.unwrap_or(bytes.len())];
        let result = if prefix.is_empty() {
            Ok(0)
        } else {
            submit(prefix)
        };
        if let Some(end) = cancel
            && (result.is_err() || result == Ok(prefix.len()))
        {
            input.consume(end + 1);
            let _ = time::timeout(Duration::from_millis(200), async {
                for (byte, limit) in [(CAN, 5), (0x08, 10)] {
                    for _ in 0..limit {
                        if input.fill_buf().await?.first() != Some(&byte) {
                            break;
                        }
                        input.consume(1);
                    }
                }
                Ok::<(), io::Error>(())
            })
            .await;
            return Err(Error::Cancelled);
        }
        let consumed = result?;
        if consumed == 0 {
            return Err(zmodem2::Error::InvalidState.into());
        }
        let tail = prefix[..consumed]
            .iter()
            .rev()
            .take_while(|&&byte| byte == CAN)
            .count();
        self.cancels = if tail == consumed {
            self.cancels + tail
        } else {
            tail
        };
        input.consume(consumed);
        Ok(true)
    }
}

async fn send_session<'a, R, W>(
    sender: &mut Sender,
    input: &mut R,
    output: &mut W,
    mut files: impl Iterator<Item = Source<'a>>,
    receipt: bool,
) -> Result<Vec<(bool, bool)>, Error>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut file = offer(sender, files.next().ok_or(Error::Metadata)?).await?;
    let mut complete = false;
    let mut block = Vec::new();
    let mut wire = WireInput::default();
    let mut response = ResponseHeader::default();
    let mut prefix = 0;
    let mut receipts = Vec::new();
    loop {
        match sender.poll() {
            Action::WriteWire(bytes) => {
                let len = bytes.len();
                write_wire(output, bytes).await?;
                sender.wire_written(len);
            }
            Action::ReadFile { offset, max_len } => {
                let offset = u64::from(offset.get());
                if offset != file.position {
                    file.reader.seek(io::SeekFrom::Start(offset)).await?;
                }
                block.resize(max_len, 0);
                file.reader.read_exact(&mut block).await?;
                file.position = offset + max_len as u64;
                if receipt && offset <= prefix {
                    prefix = prefix.max(file.position);
                }
                sender.submit_file(&block)?;
            }
            Action::Event(Event::FileCompleted) => {
                if receipt {
                    receipts.push((response.receiver_init, prefix == u64::from(file.size)));
                }
                if let Some(next) = files.next() {
                    file = offer(sender, next).await?;
                    prefix = 0;
                } else {
                    sender.finish()?;
                }
            }
            Action::Event(Event::SessionCompleted) => complete = true,
            Action::Event(Event::Aborted) => return Err(Error::Cancelled),
            Action::Idle if complete => {
                finish_header(input).await?;
                return Ok(receipts);
            }
            Action::Idle => {
                if !wire
                    .read(input, |bytes| {
                        if receipt {
                            // Poll between header bytes so FileCompleted is correlated with
                            // the exact CRC-validated response (ZRINIT versus ZSKIP).
                            let used = sender.submit_wire(&bytes[..1])?;
                            if used == 1 {
                                response.push(bytes[0]);
                            }
                            Ok(used)
                        } else {
                            sender.submit_wire(bytes)
                        }
                    })
                    .await?
                {
                    sender.timeout()?;
                }
            }
            _ => return Err(zmodem2::Error::InvalidState.into()),
        }
    }
}

#[derive(Default)]
enum HeaderStart {
    #[default]
    Idle,
    Pad,
    Escape,
    HexFirst,
    HexSecond(bool),
    Binary,
    BinaryEscaped,
}

#[derive(Default)]
struct ResponseHeader {
    start: HeaderStart,
    receiver_init: bool,
}

impl ResponseHeader {
    fn push(&mut self, byte: u8) {
        use HeaderStart as S;
        if matches!(byte, 0x11 | 0x13 | 0x91 | 0x93) {
            return;
        }
        self.start = match (&self.start, byte) {
            (S::Pad, 0x18) => S::Escape,
            (S::Escape, b'A' | b'C') => S::Binary,
            (S::Escape, b'B') => S::HexFirst,
            (S::HexFirst, b) => S::HexSecond(b == b'0'),
            (S::HexSecond(zero), b) => {
                self.receiver_init = *zero && b == b'1';
                S::Idle
            }
            (S::Binary, 0x18) => S::BinaryEscaped,
            (S::Binary, b) => {
                self.receiver_init = b == 1;
                S::Idle
            }
            (S::BinaryEscaped, b) => {
                self.receiver_init = b == 0x41;
                S::Idle
            }
            (_, b'*') => S::Pad,
            _ => S::Idle,
        };
    }
}

/// A completed file receive, never written to a peer-supplied path.
#[derive(Debug)]
pub struct ReceivedFile {
    /// Validated portable basename.
    pub name: String,
    /// Entire file, including any trusted prefix supplied by the caller.
    pub bytes: Vec<u8>,
    /// Reported modification time in seconds since the Unix epoch.
    pub modified: Option<u32>,
}

/// A completed upload staged for validation, not published under its wire name.
#[derive(Debug)]
pub struct StagedFile {
    /// Validated portable basename advertised by the sender.
    pub name: String,
    /// Actual, verified byte length.
    pub size: u64,
    /// Reported modification time in seconds since the Unix epoch, if present.
    pub modified: Option<u32>,
    path: PathBuf,
    directory: tempfile::TempDir,
}

impl StagedFile {
    /// Path to the payload, valid until the staged result is dropped.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Keeps the staged directory in place for manual inspection after validation fails.
    #[must_use]
    pub fn quarantine(self) -> PathBuf {
        self.directory.keep()
    }
}

/// Receive a single bounded file into staging inside a configured upload area.
///
/// The caller supplies the trusted area path, not a path from the wire. The
/// receiver never overwrites an existing file or publishes the uploaded name.
/// A previously verified prefix may be provided for resumption.
///
/// # Errors
///
/// Returns any [`receive`] error, an unsafe or missing area path, or a staging I/O error.
pub async fn receive_to_area<R, W>(
    input: &mut R,
    output: &mut W,
    paths: &SysPath,
    upload: &str,
    max_bytes: usize,
    limit: Duration,
    prefix: Option<(&str, &[u8])>,
) -> Result<StagedFile, Error>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let directory = staging_directory(paths, upload).await?;
    let file = receive(input, output, max_bytes, limit, prefix).await?;
    tokio::task::spawn_blocking(move || stage(file, directory))
        .await
        .map_err(io::Error::other)?
}

/// Stages a received file inside a configured upload area for validation.
///
/// # Errors
///
/// Returns an unsafe or missing area path, or a staging I/O error.
pub async fn stage_received_to_area(
    file: ReceivedFile,
    paths: &SysPath,
    upload: &str,
) -> Result<StagedFile, Error> {
    let directory = staging_directory(paths, upload).await?;
    tokio::task::spawn_blocking(move || stage(file, directory))
        .await
        .map_err(io::Error::other)?
}

async fn staging_directory(paths: &SysPath, upload: &str) -> Result<tempfile::TempDir, Error> {
    let paths = paths.clone();
    let upload = upload.to_owned();
    tokio::task::spawn_blocking(move || {
        let root = paths.resolve_existing(&upload)?;
        Ok::<_, Error>(
            tempfile::Builder::new()
                .prefix(".max-upload-")
                .tempdir_in(root)?,
        )
    })
    .await
    .map_err(io::Error::other)?
}

fn stage(file: ReceivedFile, directory: tempfile::TempDir) -> Result<StagedFile, Error> {
    let path = directory.path().join("payload");
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    output.write_all(&file.bytes)?;
    if let Some(seconds) = file.modified {
        output.set_times(
            FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(u64::from(seconds))),
        )?;
    }
    output.sync_all()?;
    Ok(StagedFile {
        name: file.name,
        size: file.bytes.len() as u64,
        modified: file.modified,
        path,
        directory,
    })
}

/// Receives exactly one file into memory, within `max_bytes` and `limit`.
///
/// The optional `(name, bytes)` prefix must already belong to the same file;
/// the driver only verifies that the name and advertised length agree.
///
/// # Errors
///
/// Returns an error on invalid metadata, excess bytes, protocol or stream
/// failure, cancellation, timeout, or an offer of more than one file.
pub async fn receive<R, W>(
    input: &mut R,
    output: &mut W,
    max_bytes: usize,
    limit: Duration,
    prefix: Option<(&str, &[u8])>,
) -> Result<ReceivedFile, Error>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    receive_files(input, output, 1, max_bytes, limit, prefix)
        .await?
        .pop()
        .ok_or(Error::FileCount)
}

/// Receives a nonempty Zmodem batch into memory without publishing files.
///
/// # Errors
///
/// Returns an error if a transfer fails or exceeds the file count or total
/// byte limit, or if any filename or declared size is invalid.
pub async fn receive_batch<R, W>(
    input: &mut R,
    output: &mut W,
    max_files: usize,
    max_bytes: usize,
    limit: Duration,
) -> Result<Vec<ReceivedFile>, Error>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    receive_files(input, output, max_files, max_bytes, limit, None).await
}

async fn receive_files<R, W>(
    input: &mut R,
    output: &mut W,
    max_files: usize,
    max_bytes: usize,
    limit: Duration,
    prefix: Option<(&str, &[u8])>,
) -> Result<Vec<ReceivedFile>, Error>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut receiver = Receiver::with_flow_control(0, true)?;
    receiver.set_manual_file_accept(true);
    let result = time::timeout(
        limit,
        receive_session(&mut receiver, input, output, max_files, max_bytes, prefix),
    )
    .await
    .unwrap_or(Err(Error::Timeout));
    if result.is_err() && !matches!(result, Err(Error::Cancelled)) {
        let _ = receiver.abort();
        if let Action::WriteWire(bytes) = receiver.poll() {
            best_effort_cancel(output, bytes).await;
        }
    }
    result
}

async fn receive_session<R, W>(
    receiver: &mut Receiver,
    input: &mut R,
    output: &mut W,
    max_files: usize,
    mut bytes_left: usize,
    prefix: Option<(&str, &[u8])>,
) -> Result<Vec<ReceivedFile>, Error>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut file = None;
    let mut completed = Vec::new();
    let mut size = 0;
    let mut pending = None;
    let mut session_complete = false;
    let mut wire = WireInput::default();
    loop {
        match receiver.poll() {
            Action::WriteWire(bytes) => {
                let len = bytes.len();
                write_wire(output, bytes).await?;
                receiver.wire_written(len);
            }
            Action::Event(Event::FileStarted(info)) => {
                if file.is_some() || completed.len() == max_files {
                    return Err(Error::FileCount);
                }
                let name = std::str::from_utf8(info.name)
                    .ok()
                    .filter(|name| safe_name(name))
                    .ok_or(Error::Metadata)?;
                size = info.size.ok_or(Error::Metadata)?.get() as usize;
                bytes_left = bytes_left.checked_sub(size).ok_or(Error::Metadata)?;
                let bytes = prefix
                    .filter(|(previous, bytes)| *previous == name && bytes.len() <= size)
                    .map_or_else(Vec::new, |(_, bytes)| bytes.to_vec());
                pending = Some(u32::try_from(bytes.len()).map_err(|_| Error::Metadata)?);
                file = Some(ReceivedFile {
                    name: name.to_owned(),
                    bytes,
                    modified: info.modified,
                });
            }
            Action::WriteFile(bytes) => {
                let file = file.as_mut().ok_or(zmodem2::Error::InvalidState)?;
                let len = bytes.len();
                if len > size.saturating_sub(file.bytes.len()) {
                    return Err(Error::Metadata);
                }
                file.bytes.extend_from_slice(bytes);
                receiver.file_written(len)?;
            }
            Action::Event(Event::FileCompleted) => {
                let finished = file
                    .take()
                    .filter(|file| file.bytes.len() == size)
                    .ok_or(Error::Metadata)?;
                completed.push(finished);
            }
            Action::Event(Event::SessionCompleted) => session_complete = true,
            Action::Event(Event::Aborted) => return Err(Error::Cancelled),
            Action::Idle if session_complete => {
                finish_header(input).await?;
                let mut finish = [0; 2];
                input.read_exact(&mut finish).await?;
                if &finish != b"OO" {
                    return Err(zmodem2::Error::MalformedHeader.into());
                }
                return if file.is_none() && !completed.is_empty() {
                    Ok(completed)
                } else {
                    Err(Error::FileCount)
                };
            }
            Action::Idle => {
                if let Some(offset) = pending.take() {
                    receiver.accept_file_at(offset)?;
                } else if !wire
                    .read(input, |bytes| receiver.submit_wire(bytes))
                    .await?
                {
                    receiver.timeout()?;
                }
            }
            _ => return Err(zmodem2::Error::InvalidState.into()),
        }
    }
}
