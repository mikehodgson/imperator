//! Drivers for Zmodem over a binary-clean session stream.

use std::{
    io,
    path::Path,
    time::{Duration, UNIX_EPOCH},
};

use tokio::{
    fs::File,
    io::{
        AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncSeekExt, AsyncWrite, AsyncWriteExt,
        BufReader,
    },
    time,
};
use zmodem2::{Action, Event, FileInfo, Sender};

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
    /// The remote peer cancelled the transfer.
    #[error("Zmodem transfer cancelled")]
    Cancelled,
    /// The transfer exceeded the caller's deadline.
    #[error("Zmodem transfer timed out")]
    Timeout,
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

struct OpenFile {
    reader: BufReader<File>,
    position: u64,
}

async fn offer(sender: &mut Sender, entry: &SendFile<'_>) -> Result<OpenFile, Error> {
    if !safe_name(entry.name) {
        return Err(Error::Metadata);
    }
    let file = File::open(entry.path).await?;
    let meta = file.metadata().await?;
    if !meta.is_file() {
        return Err(Error::Metadata);
    }
    let size = u32::try_from(meta.len()).map_err(|_| Error::Metadata)?;
    let mut info = FileInfo::new(entry.name.as_bytes(), Some(size.into())).with_mode(0o100_644);
    if let Some(seconds) = meta
        .modified()
        .ok()
        .and_then(|value| value.duration_since(UNIX_EPOCH).ok())
        .and_then(|value| u32::try_from(value.as_secs()).ok())
    {
        info = info.with_modified(seconds);
    }
    sender.start_file(info)?;
    Ok(OpenFile {
        reader: BufReader::new(file),
        position: 0,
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
    let mut sender = Sender::new()?;
    sender.set_streaming_window(64);
    let result = time::timeout(limit, send_session(&mut sender, input, output, files))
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

async fn send_session<R, W>(
    sender: &mut Sender,
    input: &mut R,
    output: &mut W,
    files: &[SendFile<'_>],
) -> Result<(), Error>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut files = files.iter();
    let mut file = offer(sender, files.next().ok_or(Error::Metadata)?).await?;
    let mut complete = false;
    let mut block = Vec::new();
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
                sender.submit_file(&block)?;
            }
            Action::Event(Event::FileCompleted) => {
                if let Some(next) = files.next() {
                    file = offer(sender, next).await?;
                } else {
                    sender.finish()?;
                }
            }
            Action::Event(Event::SessionCompleted) => complete = true,
            Action::Event(Event::Aborted) => return Err(Error::Cancelled),
            Action::Idle if complete => return Ok(()),
            Action::Idle => {
                if let Some(bytes) = fill(input).await? {
                    let consumed = sender.submit_wire(bytes)?;
                    if consumed == 0 {
                        return Err(zmodem2::Error::InvalidState.into());
                    }
                    input.consume(consumed);
                } else {
                    sender.timeout()?;
                }
            }
            _ => return Err(zmodem2::Error::InvalidState.into()),
        }
    }
}
