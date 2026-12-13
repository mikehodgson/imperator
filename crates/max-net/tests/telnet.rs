//! Telnet over real loopback sockets.
#![allow(clippy::unwrap_used)]

use std::time::Duration;

use max_net::telnet::{self, IAC, TelnetOptions};
use max_net::{Connection, Transport};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const WILL: u8 = 251;
const DO: u8 = 253;
const SB: u8 = 250;
const SE: u8 = 240;

async fn pair(options: TelnetOptions) -> (TcpStream, tokio::task::JoinHandle<Connection>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (stream, peer) = listener.accept().await.unwrap();
        telnet::accept(stream, peer, &options).await.unwrap()
    });
    let client = TcpStream::connect(address).await.unwrap();
    (client, server)
}

async fn read_exactly(client: &mut TcpStream, count: usize) -> Vec<u8> {
    let mut buffer = vec![0; count];
    tokio::time::timeout(Duration::from_secs(5), client.read_exact(&mut buffer))
        .await
        .unwrap()
        .unwrap();
    buffer
}

#[tokio::test]
async fn negotiating_client() {
    let (mut client, server) = pair(TelnetOptions::default()).await;
    let offers = read_exactly(&mut client, 21).await;
    assert_eq!(&offers[..3], [IAC, WILL, 1]);

    client
        .write_all(&[
            IAC, DO, 1, IAC, DO, 3, IAC, DO, 0, IAC, WILL, 3, IAC, WILL, 0, IAC, WILL, 31, IAC,
            WILL, 24,
        ])
        .await
        .unwrap();
    assert_eq!(
        read_exactly(&mut client, 6).await,
        [IAC, SB, 24, 1, IAC, SE]
    );
    let mut answer = vec![IAC, SB, 31, 0, 132, 0, 50, IAC, SE, IAC, SB, 24, 0];
    answer.extend_from_slice(b"xterm-256color");
    answer.extend_from_slice(&[IAC, SE]);
    answer.extend_from_slice(b"hi\xff\xff");
    client.write_all(&answer).await.unwrap();

    let mut connection = server.await.unwrap();
    assert_eq!(connection.info.transport, Transport::Telnet);
    assert_eq!(connection.info.term_type.as_deref(), Some("xterm-256color"));
    assert_eq!(connection.control.window_size(), Some((50, 132)));
    assert_eq!(connection.connect_info().window_size, Some((50, 132)));

    let mut buffer = [0; 3];
    connection.stream.read_exact(&mut buffer).await.unwrap();
    assert_eq!(&buffer, b"hi\xff");

    // Output is IAC-escaped; window changes arrive after the handshake.
    connection.stream.write_all(b"a\xffb").await.unwrap();
    assert_eq!(read_exactly(&mut client, 4).await, b"a\xff\xffb");
    let mut changes = connection.control.window_changes();
    client
        .write_all(&[IAC, SB, 31, 0, 100, 0, 30, IAC, SE])
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), changes.changed())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(connection.control.window_size(), Some((30, 100)));

    // Binary mode passes CR NUL through untouched.
    client.write_all(b"\r\0").await.unwrap();
    let mut buffer = [0; 1];
    connection.stream.read_exact(&mut buffer).await.unwrap();
    assert_eq!(&buffer, b"\r");
    connection.control.set_binary(true);
    client.write_all(b"\r\0").await.unwrap();
    let mut buffer = [0; 2];
    connection.stream.read_exact(&mut buffer).await.unwrap();
    assert_eq!(&buffer, b"\r\0");

    // Closing the session closes the socket.
    drop(connection);
    let mut rest = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), client.read_to_end(&mut rest))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(rest, Vec::new());
}

#[tokio::test]
async fn raw_client_falls_back() {
    let options = TelnetOptions {
        negotiation_timeout: Duration::from_millis(200),
    };
    let (mut client, server) = pair(options).await;
    read_exactly(&mut client, 21).await;
    client.write_all(b"hello\r\n").await.unwrap();

    let mut connection = server.await.unwrap();
    assert_eq!(connection.info.term_type, None);
    assert_eq!(connection.control.window_size(), None);
    let mut buffer = [0; 6];
    connection.stream.read_exact(&mut buffer).await.unwrap();
    assert_eq!(&buffer, b"hello\r");

    // The caller hanging up ends the session's input.
    drop(client);
    let mut rest = Vec::new();
    connection.stream.read_to_end(&mut rest).await.unwrap();
    assert_eq!(rest, Vec::new());
}
