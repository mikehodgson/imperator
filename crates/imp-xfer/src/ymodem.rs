//! Ymodem batch and Ymodem-G over binary-clean session streams.

use std::time::{Duration, UNIX_EPOCH};

use tokio::{fs::File, io::AsyncReadExt as _, time};

pub use crate::{block::Error, zmodem::SendFile};
use crate::{
    block::{ACK, CRC, Check, Delivery, EOT, Link, NAK, Packet, RETRIES, SOH, STX},
    zmodem::safe_name,
};
use tokio::io::{AsyncRead, AsyncWrite};

const G: u8 = b'G';

/// Receiver's requested Ymodem handshake.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Acknowledge and retry each packet.
    Batch,
    /// Stream data packets without acknowledgments; cancel on corruption.
    Streaming,
}

impl Mode {
    const fn trigger(self) -> u8 {
        match self {
            Self::Batch => CRC,
            Self::Streaming => G,
        }
    }

    const fn delivery(self, header: bool) -> Delivery {
        match (self, header) {
            (Self::Batch, _) => Delivery::Acknowledged,
            (Self::Streaming, true) => Delivery::StreamingHeader,
            (Self::Streaming, false) => Delivery::StreamingData,
        }
    }
}

/// A completed file with optional block-0 metadata.
#[derive(Debug)]
pub struct ReceivedFile {
    /// Validated portable basename.
    pub name: String,
    /// Declared length; unknown when omitted by the sender.
    pub size: Option<u64>,
    /// Unix timestamp in seconds, if supplied.
    pub modified: Option<u64>,
    /// File contents; includes padding only if the size was omitted.
    pub bytes: Vec<u8>,
}

/// Send a batch of local files. The peer selects normal or streaming Ymodem.
///
/// # Errors
///
/// Returns an error on I/O failure, invalid metadata, cancellation, timeout,
/// or retry exhaustion.
pub async fn send(
    input: &mut (impl AsyncRead + Unpin),
    output: &mut (impl AsyncWrite + Unpin),
    files: &[SendFile<'_>],
    deadline: Duration,
) -> Result<(), Error> {
    let mut link = Link::new(input, output);
    let result = time::timeout(deadline, send_inner(&mut link, files)).await;
    link.finish(result).await
}

async fn request<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    link: &mut Link<R, W>,
) -> Result<Mode, Error> {
    for _ in 0..RETRIES {
        match link.reply(&[CRC, G]).await? {
            Some(CRC) => return Ok(Mode::Batch),
            Some(G) => return Ok(Mode::Streaming),
            _ => {}
        }
    }
    Err(Error::Retries)
}

async fn send_inner<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    link: &mut Link<R, W>,
    files: &[SendFile<'_>],
) -> Result<(), Error> {
    for file in files {
        let mode = request(link).await?;
        if !safe_name(file.name) {
            return Err(Error::Metadata);
        }
        let mut source = File::open(file.path).await?;
        let metadata = source.metadata().await?;
        if !metadata.is_file() {
            return Err(Error::Metadata);
        }
        let modified = metadata
            .modified()?
            .duration_since(UNIX_EPOCH)
            .map_or(0, |time| time.as_secs());
        let fields = format!("{}\0{} {modified:o}\0", file.name, metadata.len());
        let mut header = vec![0; if fields.len() <= 128 { 128 } else { 1024 }];
        header[..fields.len()].copy_from_slice(fields.as_bytes());
        link.send_packet(0, &header, Check::Crc, mode.delivery(true))
            .await?;
        if request(link).await? != mode {
            return Err(Error::Metadata);
        }
        send_data(link, &mut source, metadata.len(), mode).await?;
        link.acknowledged(&[EOT]).await?;
    }
    let mode = request(link).await?;
    link.send_packet(0, &[0; 128], Check::Crc, mode.delivery(true))
        .await
}

async fn send_data<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    link: &mut Link<R, W>,
    source: &mut File,
    mut remaining: u64,
    mode: Mode,
) -> Result<(), Error> {
    let mut number = 1_u8;
    while remaining != 0 {
        let size = if remaining <= 128 { 128 } else { 1024 };
        let mut data = [0x1a; 1024];
        let used = remaining.min(size as u64);
        let used_len = usize::try_from(used).map_err(|_| Error::Metadata)?;
        source.read_exact(&mut data[..used_len]).await?;
        link.send_packet(number, &data[..size], Check::Crc, mode.delivery(false))
            .await?;
        remaining -= used;
        number = number.wrapping_add(1);
    }
    Ok(())
}

/// Receive a batch into bounded memory. The caller decides where to store it.
///
/// # Errors
///
/// Returns an error on I/O failure, invalid metadata, limits, cancellation,
/// timeout, failed retries, or corrupt streaming packets.
pub async fn receive(
    input: &mut (impl AsyncRead + Unpin),
    output: &mut (impl AsyncWrite + Unpin),
    mode: Mode,
    max_files: usize,
    max_bytes: u64,
    deadline: Duration,
) -> Result<Vec<ReceivedFile>, Error> {
    let mut link = Link::new(input, output);
    let result = time::timeout(
        deadline,
        receive_inner(&mut link, mode, max_files, max_bytes),
    )
    .await;
    link.finish(result).await
}

async fn receive_inner<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    link: &mut Link<R, W>,
    mode: Mode,
    max_files: usize,
    mut remaining: u64,
) -> Result<Vec<ReceivedFile>, Error> {
    let mut files = Vec::new();
    loop {
        let header = receive_header(link, mode, !files.is_empty()).await?;
        let Some(mut file) = parse_header(&header.data)? else {
            if mode == Mode::Batch {
                link.write(&[ACK]).await?;
            }
            return Ok(files);
        };
        if files.len() == max_files || file.size.is_some_and(|size| size > remaining) {
            return Err(Error::Limit);
        }
        if mode == Mode::Batch {
            link.write(&[ACK, CRC]).await?;
        } else {
            link.write(&[G]).await?;
        }
        let bytes = receive_data(link, &mut file, mode, remaining).await?;
        remaining -= bytes;
        files.push(file);
    }
}

async fn receive_header<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    link: &mut Link<R, W>,
    mode: Mode,
    previous: bool,
) -> Result<Packet, Error> {
    let mut response = mode.trigger();
    for _ in 0..RETRIES {
        link.write(&[response]).await?;
        match link.reply(&[SOH, STX, EOT]).await? {
            Some(EOT) if previous => link.write(&[ACK]).await?,
            Some(marker @ (SOH | STX)) => {
                if let Some(packet) = link.packet(marker, Check::Crc).await?
                    && packet.number == 0
                {
                    return Ok(packet);
                }
                if mode == Mode::Streaming {
                    return Err(Error::Streaming);
                }
                response = NAK;
                continue;
            }
            _ => {}
        }
        response = mode.trigger();
    }
    Err(Error::Retries)
}

fn parse_header(data: &[u8]) -> Result<Option<ReceivedFile>, Error> {
    let end = data
        .iter()
        .position(|&byte| byte == 0)
        .ok_or(Error::Metadata)?;
    if end == 0 {
        return Ok(None);
    }
    let name = std::str::from_utf8(&data[..end]).map_err(|_| Error::Metadata)?;
    if !safe_name(name) {
        return Err(Error::Metadata);
    }
    let rest = &data[end + 1..];
    let end = rest
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(rest.len());
    let mut fields = std::str::from_utf8(&rest[..end])
        .map_err(|_| Error::Metadata)?
        .split_ascii_whitespace();
    let size = fields
        .next()
        .map(str::parse::<u64>)
        .transpose()
        .map_err(|_| Error::Metadata)?;
    let modified = fields
        .next()
        .map(|field| u64::from_str_radix(field, 8))
        .transpose()
        .map_err(|_| Error::Metadata)?
        .filter(|&value| value != 0);
    Ok(Some(ReceivedFile {
        name: name.to_owned(),
        size,
        modified,
        bytes: Vec::new(),
    }))
}

async fn receive_data<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    link: &mut Link<R, W>,
    file: &mut ReceivedFile,
    mode: Mode,
    limit: u64,
) -> Result<u64, Error> {
    let mut number = 1_u8;
    let mut failures = 0;
    let mut count = 0;
    let mut eot = false;
    while failures < RETRIES {
        match link.reply(&[SOH, STX, EOT]).await? {
            Some(EOT) => {
                if file.size.is_some_and(|size| size != count) {
                    return Err(Error::Metadata);
                }
                if mode == Mode::Streaming || eot {
                    link.write(&[ACK]).await?;
                    return Ok(count);
                }
                eot = true;
            }
            Some(marker) => {
                if let Some(packet) = link.packet(marker, Check::Crc).await? {
                    if !eot && packet.number == number {
                        let used = file.size.map_or(packet.data.len() as u64, |size| {
                            (size - count).min(packet.data.len() as u64)
                        });
                        if used == 0 {
                            return Err(Error::Metadata);
                        }
                        if used > limit - count {
                            return Err(Error::Limit);
                        }
                        let used_len = usize::try_from(used).map_err(|_| Error::Metadata)?;
                        file.bytes.extend_from_slice(&packet.data[..used_len]);
                        count += used;
                        number = number.wrapping_add(1);
                        failures = 0;
                        if mode == Mode::Batch {
                            link.write(&[ACK]).await?;
                        }
                        continue;
                    }
                    if mode == Mode::Batch && packet.number == number.wrapping_sub(1) {
                        let response: &[u8] = if count == 0 { &[ACK, CRC] } else { &[ACK] };
                        link.write(response).await?;
                        failures += 1;
                        continue;
                    }
                }
            }
            None => {}
        }
        if mode == Mode::Streaming {
            return Err(Error::Streaming);
        }
        failures += 1;
        link.write(&[NAK]).await?;
    }
    Err(Error::Retries)
}

#[cfg(test)]
mod tests {
    use super::{Error, Mode, receive};
    use crate::block::{Check, Delivery, Link, SOH};
    use std::time::Duration;

    #[tokio::test]
    async fn streaming_receiver_cancels_without_retry_on_corrupt_data() {
        let (sender, receiver) = tokio::io::duplex(256);
        let (mut rx, mut tx) = tokio::io::split(receiver);
        let (input, output) = tokio::io::split(sender);
        let mut peer = Link::new(input, output);
        let exchange = async {
            assert_eq!(peer.reply(b"G").await.unwrap(), Some(b'G'));
            let mut header = [0; 128];
            header[..8].copy_from_slice(b"file\x0032\0");
            peer.send_packet(0, &header, Check::Crc, Delivery::StreamingHeader)
                .await
                .unwrap();
            assert_eq!(peer.reply(b"G").await.unwrap(), Some(b'G'));
            let mut corrupt = [0; 133];
            corrupt[..4].copy_from_slice(&[SOH, 1, 254, 1]);
            peer.write(&corrupt).await.unwrap();
            assert!(matches!(peer.reply(b"G").await, Err(Error::Cancelled)));
        };
        let (result, ()) = tokio::join!(
            receive(
                &mut rx,
                &mut tx,
                Mode::Streaming,
                1,
                32,
                Duration::from_secs(5)
            ),
            exchange
        );
        assert!(matches!(result, Err(Error::Streaming)));
    }
}
