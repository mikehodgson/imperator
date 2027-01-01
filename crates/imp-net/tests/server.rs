//! The server loop: node limits, admission, and shutdown.
#![allow(clippy::unwrap_used, clippy::unused_async_trait_impl)]

use std::sync::Arc;
use std::time::Duration;

use imp_net::{GateSettings, NetEvent, Observer, Server, ServerSettings, Session, Transport};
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
    let events = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = Arc::clone(&events);
    let (server, address) = start(ServerSettings {
        nodes: 1,
        observer: Observer::new(move |event| seen.lock().unwrap().push(event)),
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

    assert!(matches!(
        events.lock().unwrap()[..],
        [
            NetEvent::SessionStarted { node: 1, .. },
            NetEvent::Busy { .. },
            NetEvent::SessionEnded { node: 1, .. },
            NetEvent::SessionStarted { node: 1, .. },
        ]
    ));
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
async fn connection_rate_is_shared_across_listeners() {
    let (server, telnet) = start(ServerSettings {
        gate: GateSettings {
            rate_limit: 1,
            rate_window: Duration::from_secs(60),
            ..GateSettings::default()
        },
        ..ServerSettings::default()
    })
    .await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let rlogin = listener.local_addr().unwrap();
    server.serve(Transport::RLogin, listener).unwrap();

    let mut first = TcpStream::connect(telnet).await.unwrap();
    assert!(read_until(&mut first, "node 1").await.contains("node 1"));
    let mut second = TcpStream::connect(rlogin).await.unwrap();
    let mut buf = [0; 1];
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), second.read(&mut buf))
            .await
            .unwrap()
            .unwrap_or(0),
        0
    );
}

#[tokio::test]
async fn banning_an_address_disconnects_its_active_session() {
    let (server, address) = start(ServerSettings {
        gate: GateSettings {
            ban_attempts: 1,
            ..GateSettings::default()
        },
        ..ServerSettings::default()
    })
    .await;
    let mut client = TcpStream::connect(address).await.unwrap();
    assert!(read_until(&mut client, "node 1").await.contains("node 1"));

    server
        .gate()
        .record_failure(address.ip(), tokio::time::Instant::now());

    let mut buf = [0; 1];
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), client.read(&mut buf))
            .await
            .unwrap()
            .unwrap_or(0),
        0
    );
}

#[tokio::test]
async fn proxy_address_drives_admission_and_reaches_the_session() {
    let settings = ServerSettings {
        proxy_allow: vec!["127.0.0.1".parse().unwrap()],
        gate: GateSettings {
            deny: vec!["192.0.2.9".parse().unwrap()],
            ..GateSettings::default()
        },
        ..ServerSettings::default()
    };
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let server = Server::new(
        settings,
        Arc::new(move |session: Session| {
            let tx = tx.clone();
            async move {
                tx.send(session.connection.info).unwrap();
            }
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    server.serve(Transport::Telnet, listener).unwrap();
    let mut denied = TcpStream::connect(address).await.unwrap();
    denied.write_all(&proxy_header(9)).await.unwrap();
    let mut buf = [0; 1];
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(3), denied.read(&mut buf))
            .await
            .unwrap()
            .unwrap_or(0),
        0
    );
    assert!(rx.try_recv().is_err());

    let mut accepted = TcpStream::connect(address).await.unwrap();
    accepted.write_all(&proxy_header(10)).await.unwrap();
    let info = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(info.peer, "192.0.2.10:1234".parse().unwrap());
    assert_eq!(
        info.proxy.unwrap().destination.unwrap(),
        "198.51.100.1:23".parse().unwrap()
    );
    server.shutdown("bye", Duration::from_secs(1)).await;
}

#[tokio::test]
async fn untrusted_proxy_header_cannot_bypass_admission() {
    let (_server, address) = start(ServerSettings {
        proxy_allow: vec!["192.0.2.0/24".parse().unwrap()],
        gate: GateSettings {
            deny: vec!["127.0.0.1".parse().unwrap()],
            ..GateSettings::default()
        },
        ..ServerSettings::default()
    })
    .await;
    let mut client = TcpStream::connect(address).await.unwrap();
    let _ = client.write_all(&proxy_header(10)).await;
    let mut buf = [0; 1];
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(3), client.read(&mut buf))
            .await
            .unwrap()
            .unwrap_or(0),
        0
    );
}

fn proxy_header(last: u8) -> Vec<u8> {
    let mut bytes = b"\r\n\r\n\0\r\nQUIT\n\x21\x11\0\x0c".to_vec();
    bytes.extend_from_slice(&[192, 0, 2, last, 198, 51, 100, 1, 0x04, 0xd2, 0, 23]);
    bytes
}

#[tokio::test]
async fn proxy_header_precedes_rlogin_handshake() {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let server = Server::new(
        ServerSettings {
            proxy_allow: vec!["127.0.0.1".parse().unwrap()],
            ..ServerSettings::default()
        },
        Arc::new(move |session: Session| {
            let tx = tx.clone();
            async move {
                tx.send(session.connection.info).unwrap();
            }
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    server.serve(Transport::RLogin, listener).unwrap();
    let mut client = TcpStream::connect(address).await.unwrap();
    client.write_all(&proxy_header(7)).await.unwrap();
    client
        .write_all(b"\0user\0user\0xterm/38400\0")
        .await
        .unwrap();
    let info = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(info.peer, "192.0.2.7:1234".parse().unwrap());
    assert_eq!(info.term_type.as_deref(), Some("xterm"));
    assert!(info.proxy.is_some());
    server.shutdown("bye", Duration::from_secs(1)).await;
}

struct SshClient;

impl russh::client::Handler for SshClient {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        _: &russh::keys::PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        Ok(true)
    }
}

struct RecordGuest(tokio::sync::mpsc::UnboundedSender<std::net::SocketAddr>);

impl imp_net::Authenticator for RecordGuest {
    fn guest<'a>(
        &'a self,
        peer: std::net::SocketAddr,
        _: &'a str,
    ) -> imp_net::ssh::AuthFuture<'a, bool> {
        self.0.send(peer).unwrap();
        Box::pin(async { true })
    }
}

#[tokio::test]
async fn proxy_address_reaches_ssh_authentication_and_session() {
    let (auth_tx, mut auth_rx) = tokio::sync::mpsc::unbounded_channel();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let key =
        russh::keys::PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519).unwrap();
    let ssh = imp_net::SshServer::new(key, Arc::new(RecordGuest(auth_tx)));
    let server = Server::new(
        ServerSettings {
            proxy_allow: vec!["127.0.0.1".parse().unwrap()],
            ssh: Some(ssh),
            ..ServerSettings::default()
        },
        Arc::new(move |session: Session| {
            let tx = tx.clone();
            async move {
                tx.send(session.connection.info).unwrap();
            }
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    server.serve(Transport::Ssh, listener).unwrap();
    let mut socket = TcpStream::connect(address).await.unwrap();
    socket.write_all(&proxy_header(8)).await.unwrap();
    let mut client = russh::client::connect_stream(
        Arc::new(russh::client::Config::default()),
        socket,
        SshClient,
    )
    .await
    .unwrap();
    assert!(client.authenticate_none("guest").await.unwrap().success());
    let channel = client.channel_open_session().await.unwrap();
    channel.request_shell(true).await.unwrap();
    let expected = "192.0.2.8:1234".parse().unwrap();
    assert_eq!(auth_rx.recv().await.unwrap(), expected);
    let info = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(info.peer, expected);
    assert!(info.proxy.is_some());
    server.shutdown("bye", Duration::from_secs(1)).await;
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
