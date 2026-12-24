//! Binds listening sockets, with `[::]` covering IPv4 as well.

use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};

use socket2::{Domain, Protocol, Socket, Type};
use tokio::net::TcpListener;

/// Binds `address`. The IPv6 wildcard `[::]` is bound dual-stack so IPv4
/// callers reach it too; when the host has no IPv6 support it falls back to
/// `0.0.0.0` on the same port.
///
/// # Errors
///
/// Returns the bind or listen error.
pub fn bind(address: SocketAddr) -> io::Result<TcpListener> {
    if address.ip() != Ipv6Addr::UNSPECIFIED {
        return listen(socket(address)?, address);
    }
    let dual = socket(address).and_then(|socket| {
        socket.set_only_v6(false)?;
        Ok(socket)
    });
    match dual {
        Ok(socket) => listen(socket, address),
        Err(error) => {
            tracing::debug!(%error, "IPv6 unavailable; listening on IPv4 only");
            let fallback = SocketAddr::new(Ipv4Addr::UNSPECIFIED.into(), address.port());
            listen(socket(fallback)?, fallback)
        }
    }
}

/// Unwraps an IPv4-mapped IPv6 peer (`::ffff:a.b.c.d`) seen on a dual-stack listener.
#[must_use]
pub fn canonical(peer: SocketAddr) -> SocketAddr {
    SocketAddr::new(peer.ip().to_canonical(), peer.port())
}

fn socket(address: SocketAddr) -> io::Result<Socket> {
    let socket = Socket::new(
        Domain::for_address(address),
        Type::STREAM,
        Some(Protocol::TCP),
    )?;
    #[cfg(not(windows))]
    socket.set_reuse_address(true)?;
    Ok(socket)
}

fn listen(socket: Socket, address: SocketAddr) -> io::Result<TcpListener> {
    socket.set_nonblocking(true)?;
    socket.bind(&address.into())?;
    socket.listen(1024)?;
    TcpListener::from_std(socket.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::TcpStream;

    #[tokio::test]
    async fn ipv6_wildcard_accepts_ipv4_callers() {
        let listener = bind("[::]:0".parse().unwrap()).unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut client = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
            .await
            .unwrap();
        let (mut server, peer) = listener.accept().await.unwrap();
        assert_eq!(canonical(peer).ip(), Ipv4Addr::LOCALHOST);
        server.write_all(b"ok").await.unwrap();
        let mut reply = [0; 2];
        client.read_exact(&mut reply).await.unwrap();
        assert_eq!(&reply, b"ok");
        if listener.local_addr().unwrap().is_ipv6() {
            TcpStream::connect((Ipv6Addr::LOCALHOST, port))
                .await
                .unwrap();
        }
    }
}
