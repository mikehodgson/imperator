//! Single-file Xmodem over a binary-clean stream.

use std::time::Duration;

use tokio::{
    io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _},
    time,
};

pub use crate::block::Error;
use crate::block::{ACK, CRC, Check, Delivery, EOT, Link, NAK, RETRIES, SOH, STX};

/// Xmodem modes as exposed to the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Request the legacy checksum on receive. Send 128-byte packets.
    Checksum,
    /// Prefer CRC on receive. Send 128-byte packets.
    Crc,
    /// Prefer CRC on receive. Use 1K packets for larger chunks when the peer requests CRC.
    OneK,
}

/// Send bytes from `source`. The peer's initial request chooses the check mode.
/// Returns the number of source bytes, excluding padding.
///
/// # Errors
///
/// Returns an error on I/O failure, cancellation, timeout, or retry exhaustion.
pub async fn send(
    input: &mut (impl AsyncRead + Unpin),
    output: &mut (impl AsyncWrite + Unpin),
    source: &mut (impl AsyncRead + Unpin),
    mode: Mode,
    deadline: Duration,
) -> Result<u64, Error> {
    let mut link = Link::new(input, output);
    let result = time::timeout(deadline, send_inner(&mut link, source, mode)).await;
    link.finish(result).await
}

async fn send_inner<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    link: &mut Link<R, W>,
    source: &mut (impl AsyncRead + Unpin),
    mode: Mode,
) -> Result<u64, Error> {
    let mut check = None;
    for _ in 0..RETRIES {
        if let Some(reply) = link.reply(&[CRC, NAK]).await? {
            check = Some(if reply == CRC { Check::Crc } else { Check::Sum });
            break;
        }
    }
    let check = check.ok_or(Error::Retries)?;
    let capacity = if mode == Mode::OneK && check == Check::Crc {
        1024
    } else {
        128
    };
    let mut number = 1_u8;
    let mut count = 0;
    let mut data = vec![0x1a; capacity];
    loop {
        let mut used = 0;
        while used < capacity {
            let read = source.read(&mut data[used..]).await?;
            if read == 0 {
                break;
            }
            used += read;
        }
        if used == 0 {
            break;
        }
        let size = if used <= 128 { 128 } else { 1024 };
        data[used..size].fill(0x1a);
        link.send_packet(number, &data[..size], check, Delivery::Acknowledged)
            .await?;
        count += used as u64;
        number = number.wrapping_add(1);
    }
    link.acknowledged(&[EOT]).await?;
    Ok(count)
}

/// Receive padded Xmodem bytes into `sink`, returning the total bytes written.
/// This protocol has no way to distinguish padding from file contents.
///
/// # Errors
///
/// Returns an error on I/O failure, cancellation, timeout, retry exhaustion, or
/// if the total would exceed `max_bytes`. Discard a partial output on error.
pub async fn receive(
    input: &mut (impl AsyncRead + Unpin),
    output: &mut (impl AsyncWrite + Unpin),
    sink: &mut (impl AsyncWrite + Unpin),
    mode: Mode,
    max_bytes: u64,
    deadline: Duration,
) -> Result<u64, Error> {
    let mut link = Link::new(input, output);
    let result = time::timeout(deadline, receive_inner(&mut link, sink, mode, max_bytes)).await;
    link.finish(result).await
}

async fn receive_inner<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    link: &mut Link<R, W>,
    sink: &mut (impl AsyncWrite + Unpin),
    mode: Mode,
    max_bytes: u64,
) -> Result<u64, Error> {
    let mut check = if mode == Mode::Checksum {
        Check::Sum
    } else {
        Check::Crc
    };
    let mut started = false;
    let mut expected = 1_u8;
    let mut count = 0;
    let mut failures = 0;
    let mut reply = if check == Check::Crc { CRC } else { NAK };
    while failures < RETRIES {
        link.write(&[reply]).await?;
        let marker = link.reply(&[SOH, STX, EOT]).await?;
        if marker == Some(EOT) {
            sink.flush().await?;
            link.write(&[ACK]).await?;
            return Ok(count);
        }
        if let Some(marker) = marker {
            started = true;
            if let Some(packet) = link.packet(marker, check).await? {
                if packet.number == expected {
                    let size = packet.data.len() as u64;
                    if size > max_bytes - count {
                        return Err(Error::Limit);
                    }
                    sink.write_all(&packet.data).await?;
                    count += size;
                    expected = expected.wrapping_add(1);
                    failures = 0;
                    reply = ACK;
                    continue;
                }
                if count != 0 && packet.number == expected.wrapping_sub(1) {
                    // Bound repeated duplicates too, even if the peer never advances.
                    failures += 1;
                    reply = ACK;
                    continue;
                }
            }
        }
        failures += 1;
        if !started && failures >= 3 {
            check = Check::Sum;
        }
        reply = if !started && check == Check::Crc {
            CRC
        } else {
            NAK
        };
    }
    Err(Error::Retries)
}
