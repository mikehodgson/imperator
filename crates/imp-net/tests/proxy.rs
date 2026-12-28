//! PROXY v2 parsing over TCP sockets.
#![allow(clippy::unwrap_used)]

use std::net::SocketAddr;
use std::time::Duration;

use imp_net::{IpNet, proxy};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const SIGNATURE: &[u8] = b"\r\n\r\n\0\r\nQUIT\n";

async fn pair() -> (TcpStream, TcpStream, SocketAddr) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let client = TcpStream::connect(listener.local_addr().unwrap())
        .await
        .unwrap();
    let (server, peer) = listener.accept().await.unwrap();
    (client, server, peer)
}

fn header(command: u8, family: u8, payload: &[u8]) -> Vec<u8> {
    let mut result = SIGNATURE.to_vec();
    result.extend_from_slice(&[command, family]);
    result.extend_from_slice(&u16::try_from(payload.len()).unwrap().to_be_bytes());
    result.extend_from_slice(payload);
    result
}

fn allowed() -> Vec<IpNet> {
    vec!["127.0.0.0/8".parse().unwrap()]
}

#[tokio::test]
async fn fragmented_ipv4_header_and_tlvs_preserve_payload() {
    let (mut client, mut server, peer) = pair().await;
    let mut payload = vec![192, 0, 2, 1, 198, 51, 100, 2, 0x30, 0x39, 0, 23];
    payload.extend_from_slice(&[0x01, 0, 2, b'h', b'2']);
    let bytes = header(0x21, 0x11, &payload);
    let sender = tokio::spawn(async move {
        client.write_all(&bytes[..5]).await.unwrap();
        tokio::time::sleep(Duration::from_millis(30)).await;
        client.write_all(&bytes[5..]).await.unwrap();
        client.write_all(b"hello").await.unwrap();
    });
    let info = proxy::receive(&mut server, peer, &allowed())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(info.proxy, peer);
    assert_eq!(info.source.unwrap(), "192.0.2.1:12345".parse().unwrap());
    assert_eq!(
        info.destination.unwrap(),
        "198.51.100.2:23".parse().unwrap()
    );
    assert_eq!(info.tlvs.len(), 1);
    assert_eq!(
        (info.tlvs[0].kind, info.tlvs[0].value.as_slice()),
        (1, b"h2".as_slice())
    );
    let mut body = [0; 5];
    server.read_exact(&mut body).await.unwrap();
    assert_eq!(&body, b"hello");
    sender.await.unwrap();
}

#[tokio::test]
async fn ipv6_and_unspecified_headers() {
    let (mut client, mut server, peer) = pair().await;
    let mut payload = "2001:db8::1"
        .parse::<std::net::Ipv6Addr>()
        .unwrap()
        .octets()
        .to_vec();
    payload.extend_from_slice(
        &"2001:db8::2"
            .parse::<std::net::Ipv6Addr>()
            .unwrap()
            .octets(),
    );
    payload.extend_from_slice(&[0x04, 0xd2, 0, 22]);
    client
        .write_all(&header(0x21, 0x21, &payload))
        .await
        .unwrap();
    let info = proxy::receive(&mut server, peer, &allowed())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(info.source.unwrap(), "[2001:db8::1]:1234".parse().unwrap());
    assert_eq!(
        info.destination.unwrap(),
        "[2001:db8::2]:22".parse().unwrap()
    );

    let (mut client, mut server, peer) = pair().await;
    client.write_all(&header(0x21, 0x00, &[])).await.unwrap();
    let info = proxy::receive(&mut server, peer, &allowed())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(info.source, None);
    assert_eq!(info.destination, None);
}

#[tokio::test]
async fn untrusted_header_and_direct_data_are_not_consumed() {
    for (allow, data) in [
        (Vec::new(), header(0x21, 0x00, &[])),
        (allowed(), b"SSH-2.0-test".to_vec()),
    ] {
        let (mut client, mut server, peer) = pair().await;
        client.write_all(&data).await.unwrap();
        assert!(
            proxy::receive(&mut server, peer, &allow)
                .await
                .unwrap()
                .is_none()
        );
        let mut received = vec![0; data.len()];
        server.read_exact(&mut received).await.unwrap();
        assert_eq!(received, data);
    }
}

#[tokio::test]
async fn local_header_is_ignored_and_malformed_headers_rejected() {
    let (mut client, mut server, peer) = pair().await;
    client
        .write_all(&header(0x20, 0xff, &[1, 2, 3]))
        .await
        .unwrap();
    assert!(
        proxy::receive(&mut server, peer, &allowed())
            .await
            .unwrap()
            .is_none()
    );
    for bytes in [
        header(0x31, 0, &[]),
        header(0x22, 0, &[]),
        header(0x21, 0x11, &[0; 11]),
        header(0x21, 0x12, &[0; 12]),
        header(0x21, 0, &[1, 0, 2, 42]),
    ] {
        let (mut client, mut server, peer) = pair().await;
        client.write_all(&bytes).await.unwrap();
        assert_eq!(
            proxy::receive(&mut server, peer, &allowed())
                .await
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::InvalidData
        );
    }
}

#[tokio::test]
async fn incomplete_signature_and_silent_direct_peer_are_allowed() {
    let (mut client, mut server, peer) = pair().await;
    client.write_all(&SIGNATURE[..5]).await.unwrap();
    assert!(
        proxy::receive(&mut server, peer, &allowed())
            .await
            .unwrap()
            .is_none()
    );
    let mut bytes = [0; 5];
    server.read_exact(&mut bytes).await.unwrap();
    assert_eq!(&bytes, &SIGNATURE[..5]);
    let (_client, mut server, peer) = pair().await;
    assert!(
        proxy::receive(&mut server, peer, &allowed())
            .await
            .unwrap()
            .is_none()
    );
}
