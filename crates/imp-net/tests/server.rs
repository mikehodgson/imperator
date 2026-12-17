//! The server loop: node limits, admission, and shutdown.
#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::time::Duration;

use imp_net::{GateSettings, Server, ServerSettings, Session, Transport};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

async fn hold(mut session: Session) {
    let node = session.node.node();
    let message = format!("node {node}\r\n");
    session
        .connection
        .stream
        .write_all(message.as_bytes())
        .await
        .unwrap();
    let mut shutdown = session.shutdown.clone();
    let mut byte = [0u8; 1];
    tokio::select! {
        _ = session.connection.stream.read(&mut byte) => {}
        warning = shutdown.wait() => {
            let _ = session.connection.stream.write_all(warning.as_bytes()).await;
        }
    }
}

async fn start(settings: ServerSettings) -> (Server, std::net::SocketAddr) {
    let server = Server::new(settings, Arc::new(hold));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    server.serve(Transport::Telnet, listener).unwrap();
    (server, address)
}

async fn read_until(stream: &mut TcpStream, needle: &str) -> String {
    let mut text = Vec::new();
    let mut buf = [0u8; 512];
    let read = async {
        loop {
            let n = stream.read(&mut buf).await.unwrap();
            if n == 0 {
                break;
            }
            text.extend_from_slice(&buf[..n]);
            if String::from_utf8_lossy(&text).contains(needle) {
                break;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(10), read)
        .await
        .unwrap();
    String::from_utf8_lossy(&text).into_owned()
}

#[tokio::test]
async fn busy_when_all_nodes_are_in_use() {
    let (server, address) = start(ServerSettings {
        nodes: 1,
        ..ServerSettings::default()
    })
    .await;
    let mut first = TcpStream::connect(address).await.unwrap();
    assert!(read_until(&mut first, "node 1").await.contains("node 1"));
    assert_eq!(server.nodes().in_use(), 1);

    let mut second = TcpStream::connect(address).await.unwrap();
    assert!(
        read_until(&mut second, "busy")
            .await
            .contains("All lines are busy")
    );

    first.write_all(b"x").await.unwrap();
    drop(first);
    for _ in 0..100 {
        if server.nodes().in_use() == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(server.nodes().in_use(), 0);
    let mut third = TcpStream::connect(address).await.unwrap();
    assert!(read_until(&mut third, "node 1").await.contains("node 1"));
}

#[tokio::test]
async fn denied_addresses_are_dropped() {
    let (_server, address) = start(ServerSettings {
        gate: GateSettings {
            deny: vec!["127.0.0.0/8".parse().unwrap()],
            ..GateSettings::default()
        },
        ..ServerSettings::default()
    })
    .await;
    let mut stream = TcpStream::connect(address).await.unwrap();
    let mut buf = [0u8; 64];
    let n = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buf))
        .await
        .unwrap()
        .unwrap_or(0);
    assert_eq!(n, 0);
}

#[tokio::test]
async fn shutdown_warns_sessions_and_stops_listening() {
    let (server, address) = start(ServerSettings::default()).await;
    let mut stream = TcpStream::connect(address).await.unwrap();
    read_until(&mut stream, "node 1").await;
    assert_eq!(server.active(), 1);

    let closed = server
        .shutdown("Going down now", Duration::from_secs(5))
        .await;
    assert_eq!(closed, 0);
    assert!(
        read_until(&mut stream, "Going down")
            .await
            .contains("Going down now")
    );
    assert_eq!(server.active(), 0);
}

#[tokio::test]
async fn shutdown_closes_sessions_after_the_grace_period() {
    let server = Server::new(
        ServerSettings::default(),
        Arc::new(|session: Session| async move {
            let _session = session;
            std::future::pending::<()>().await;
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    server.serve(Transport::Telnet, listener).unwrap();
    let mut stream = TcpStream::connect(address).await.unwrap();
    for _ in 0..200 {
        if server.nodes().in_use() == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(server.nodes().in_use(), 1);

    let closed = server.shutdown("bye", Duration::from_millis(100)).await;
    assert_eq!(closed, 1);
    assert_eq!(server.active(), 0);
    assert_eq!(server.nodes().in_use(), 0);
    read_until(&mut stream, "\u{0}never").await;
}
