//! Trusted PROXY protocol v2 headers for TCP listeners.

use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use tokio::io::AsyncReadExt;
use tokio::net::TcpStream;
use tokio::time::{Instant, sleep, timeout};

use crate::IpNet;

const SIGNATURE: &[u8; 12] = b"\r\n\r\n\0\r\nQUIT\n";
const DETECT_TIMEOUT: Duration = Duration::from_secs(1);
const HEADER_TIMEOUT: Duration = Duration::from_secs(5);

/// A type-length-value entry supplied by the proxy. Its contents are untrusted
/// application data even when the proxy itself is trusted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyTlv {
    /// PROXY protocol TLV type.
    pub kind: u8,
    /// Raw TLV value.
    pub value: Vec<u8>,
}

/// Addresses and extensions supplied in a trusted PROXY v2 header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyInfo {
    /// Actual socket peer that supplied the header.
    pub proxy: SocketAddr,
    /// Original source, or `None` for an unspecified address family.
    pub source: Option<SocketAddr>,
    /// Original destination, or `None` for an unspecified address family.
    pub destination: Option<SocketAddr>,
    /// Raw extensions, in wire order.
    pub tlvs: Vec<ProxyTlv>,
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// Removes a PROXY v2 header only when the socket peer is in `allowed`.
/// Direct connections retain their bytes. A partial signature that does not
/// complete by the detection deadline is treated as application data.
///
/// # Errors
///
/// Returns an error for an incomplete, malformed, or unsupported v2 header.
pub async fn receive(
    stream: &mut TcpStream,
    peer: SocketAddr,
    allowed: &[IpNet],
) -> io::Result<Option<ProxyInfo>> {
    if !allowed.iter().any(|net| net.contains(peer.ip())) {
        return Ok(None);
    }

    let deadline = Instant::now() + DETECT_TIMEOUT;
    let mut signature = [0; 12];
    loop {
        let count = match timeout(
            deadline.saturating_duration_since(Instant::now()),
            stream.peek(&mut signature),
        )
        .await
        {
            Ok(result) => result?,
            Err(_) => return Ok(None),
        };
        if count == 0 || signature[..count] != SIGNATURE[..count] {
            return Ok(None);
        }
        if count == SIGNATURE.len() {
            break;
        }
        if Instant::now() >= deadline {
            return Ok(None);
        }
        sleep(Duration::from_millis(10)).await;
    }

    timeout(HEADER_TIMEOUT, read_header(stream, peer))
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "incomplete PROXY header"))?
}

async fn read_header(stream: &mut TcpStream, peer: SocketAddr) -> io::Result<Option<ProxyInfo>> {
    let mut header = [0; 16];
    stream.read_exact(&mut header).await?;
    if &header[..12] != SIGNATURE || header[12] >> 4 != 2 {
        return Err(invalid("invalid PROXY v2 header"));
    }
    let mut payload = vec![0; usize::from(u16::from_be_bytes([header[14], header[15]]))];
    stream.read_exact(&mut payload).await?;
    match header[12] & 0x0f {
        0 => return Ok(None),
        1 => {}
        _ => return Err(invalid("invalid PROXY v2 command")),
    }
    let (source, destination, address_len) = match header[13] {
        0x00 => (None, None, 0),
        0x11 if payload.len() >= 12 => {
            let source = Ipv4Addr::new(payload[0], payload[1], payload[2], payload[3]);
            let destination = Ipv4Addr::new(payload[4], payload[5], payload[6], payload[7]);
            let source_port = u16::from_be_bytes([payload[8], payload[9]]);
            let destination_port = u16::from_be_bytes([payload[10], payload[11]]);
            (
                Some(SocketAddr::new(source.into(), source_port)),
                Some(SocketAddr::new(destination.into(), destination_port)),
                12,
            )
        }
        0x21 if payload.len() >= 36 => {
            let source = Ipv6Addr::from(
                <[u8; 16]>::try_from(&payload[..16]).map_err(|_| invalid("invalid IPv6 source"))?,
            );
            let destination = Ipv6Addr::from(
                <[u8; 16]>::try_from(&payload[16..32])
                    .map_err(|_| invalid("invalid IPv6 destination"))?,
            );
            let source_port = u16::from_be_bytes([payload[32], payload[33]]);
            let destination_port = u16::from_be_bytes([payload[34], payload[35]]);
            (
                Some(crate::listen::canonical(SocketAddr::new(
                    source.into(),
                    source_port,
                ))),
                Some(crate::listen::canonical(SocketAddr::new(
                    destination.into(),
                    destination_port,
                ))),
                36,
            )
        }
        _ => return Err(invalid("unsupported or truncated PROXY v2 address")),
    };
    let mut tlvs = Vec::new();
    let mut remaining = &payload[address_len..];
    while !remaining.is_empty() {
        if remaining.len() < 3 {
            return Err(invalid("truncated PROXY v2 TLV"));
        }
        let length = usize::from(u16::from_be_bytes([remaining[1], remaining[2]]));
        if remaining.len() < 3 + length {
            return Err(invalid("truncated PROXY v2 TLV value"));
        }
        tlvs.push(ProxyTlv {
            kind: remaining[0],
            value: remaining[3..3 + length].to_vec(),
        });
        remaining = &remaining[3 + length..];
    }
    Ok(Some(ProxyInfo {
        proxy: peer,
        source,
        destination,
        tlvs,
    }))
}
