//! RLogin over real loopback sockets with a scripted client.
#![allow(clippy::unwrap_used)]

use std::time::Duration;

use imp_net::rlogin::{self, RloginOptions};
use imp_net::{Connection, RemoteUser, Transport};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

async fn pair(
    options: RloginOptions,
) -> (
    TcpStream,
    tokio::task::JoinHandle<std::io::Result<Connection>>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (stream, peer) = listener.accept().await.unwrap();
        rlogin::accept(stream, peer, &options).await
    });
    let client = TcpStream::connect(address).await.unwrap();
    (client, server)
}

#[tokio::test]
async fn scripted_client() {
    let (mut client, server) = pair(RloginOptions::default()).await;
    client.write_all(b"\0bob\0Bob Smith\0").await.unwrap();
    client.write_all(b"xterm/38400\0").await.unwrap();
    let mut reply = [0xAA; 1];
    client.read_exact(&mut reply).await.unwrap();
    assert_eq!(reply, [0]);
    client
        .write_all(&[0xFF, 0xFF, b's', b's', 0, 40, 0, 120, 0, 0, 0, 0])
        .await
        .unwrap();
    client.write_all(b"hello").await.unwrap();

    let mut connection = server.await.unwrap().unwrap();
    assert_eq!(connection.info.transport, Transport::RLogin);
    assert_eq!(connection.info.term_type.as_deref(), Some("xterm"));
    assert_eq!(
        connection.info.remote_user,
        Some(RemoteUser::RLogin {
            client_user: "bob".to_owned(),
            server_user: "Bob Smith".to_owned(),
        })
    );
    assert_eq!(connection.control.window_size(), Some((40, 120)));

    let mut buffer = [0; 5];
    connection.stream.read_exact(&mut buffer).await.unwrap();
    assert_eq!(&buffer, b"hello");

    // Output is unframed; later window messages are tracked.
    connection.stream.write_all(b"\xFFok").await.unwrap();
    let mut buffer = [0; 3];
    client.read_exact(&mut buffer).await.unwrap();
    assert_eq!(&buffer, b"\xFFok");
    let mut changes = connection.control.window_changes();
    client
        .write_all(&[0xFF, 0xFF, b's', b's', 0, 24, 0, 80, 0, 0, 0, 0, b'!'])
        .await
        .unwrap();
    let mut buffer = [0; 1];
    connection.stream.read_exact(&mut buffer).await.unwrap();
    assert_eq!(&buffer, b"!");
    tokio::time::timeout(Duration::from_secs(5), changes.changed())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(connection.control.window_size(), Some((24, 80)));

    drop(connection);
    let mut rest = Vec::new();
    client.read_to_end(&mut rest).await.unwrap();
    assert_eq!(rest, Vec::<u8>::new());
}

#[tokio::test]
async fn bad_and_slow_handshakes_are_refused() {
    let (mut client, server) = pair(RloginOptions::default()).await;
    client.write_all(b"GET / HTTP/1.0\r\n").await.unwrap();
    let error = server.await.unwrap().unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);

    let options = RloginOptions {
        handshake_timeout: Duration::from_millis(100),
        ..RloginOptions::default()
    };
    let (mut client, server) = pair(options).await;
    client.write_all(b"\0bob\0").await.unwrap();
    let error = server.await.unwrap().unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
}
