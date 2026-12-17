//! Local admin endpoint integration tests.
#![allow(clippy::unwrap_used)]

use std::time::Duration;

use imp_admin::{AdminListener, Endpoint};
use imp_admin::{
    Command, Event, Message, PROTOCOL_VERSION, Reply, Request, Response, read_frame, write_frame,
};
use impd::Daemon;

#[tokio::test]
async fn admin_protocol_serves_status_subscription_and_shutdown() {
    let system = tempfile::tempdir().unwrap();
    std::fs::write(
        system.path().join("max.ctl"),
        "System Section\n    Listen Telnet 127.0.0.1:0\nEnd System Section\n",
    )
    .unwrap();
    let mut daemon = Daemon::start(system.path()).await.unwrap();

    let endpoint = Endpoint::for_system(system.path(), None).unwrap();
    let mut client = imp_admin::connect(&endpoint).await.unwrap();
    write_request(&mut client, 1, Command::Status).await;
    let Message::Response(response) = read_frame(&mut client).await.unwrap().unwrap() else {
        panic!("expected status response");
    };
    assert_eq!(response.id, 1);
    let Reply::Status(status) = response.result.unwrap() else {
        panic!("expected status result");
    };
    assert_eq!(status.node_capacity, 32);
    assert_eq!(status.listeners.len(), 1);
    assert_eq!(
        status.listeners[0].split_whitespace().next(),
        Some("Telnet")
    );

    write_request(&mut client, 2, Command::Subscribe).await;
    assert!(matches!(
        read_frame(&mut client).await.unwrap(),
        Some(Message::Response(Response {
            id: 2,
            result: Ok(Reply::Subscribed),
            ..
        }))
    ));

    write_request(&mut client, 3, Command::Reload).await;
    let Some(Message::Response(reload)) = read_frame(&mut client).await.unwrap() else {
        panic!("expected reload response");
    };
    let Reply::Accepted { message } = reload.result.unwrap() else {
        panic!("expected accepted reload result");
    };
    assert!(message.contains("restart impd"));
    let Some(Message::Event(event)) = read_frame(&mut client).await.unwrap() else {
        panic!("expected reload event");
    };
    assert_eq!(event.subscription_id, 2);
    assert_eq!(event.event, Event::ReloadRequested);

    write_request(
        &mut client,
        4,
        Command::Shutdown {
            message: "Shutting down".to_owned(),
            grace_seconds: 3,
        },
    )
    .await;
    assert!(matches!(
        read_frame(&mut client).await.unwrap(),
        Some(Message::Response(Response {
            id: 4,
            result: Ok(Reply::Accepted { .. }),
            ..
        }))
    ));
    let request = daemon.wait_for_admin_shutdown().await.unwrap();
    assert_eq!(request.message, "Shutting down");
    assert_eq!(request.grace, Duration::from_secs(3));
    daemon.shutdown(&request.message, request.grace).await;
}

async fn write_request<W: tokio::io::AsyncWrite + Unpin>(
    stream: &mut W,
    id: u64,
    command: Command,
) {
    write_frame(
        stream,
        &Message::Request(Request {
            version: PROTOCOL_VERSION,
            id,
            command,
        }),
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn administrative_broadcast_reaches_a_live_session() {
    use imp_net::{Server, ServerSettings, Session, SessionEvent, Transport};
    use impd::admin::{AdminService, AdminState};
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};
    use tokio::sync::watch;

    let server = Server::new(
        ServerSettings::default(),
        Arc::new(|mut session: Session| async move {
            let _ = session.connection.stream.write_all(b"session-ready").await;
            while let Some(event) = session.events.recv().await {
                match event {
                    SessionEvent::Broadcast(message) => {
                        let _ = session
                            .connection
                            .stream
                            .write_all(message.as_bytes())
                            .await;
                    }
                    SessionEvent::Kick => break,
                }
            }
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    server.serve(Transport::Telnet, listener).unwrap();
    let directory = tempfile::tempdir().unwrap();
    let endpoint = Endpoint::for_system(directory.path(), None).unwrap();
    let admin_listener = AdminListener::bind(&endpoint).unwrap();
    let (shutdown, _) = watch::channel(None);
    let state = Arc::new(AdminState::new(
        server.clone(),
        vec![(Transport::Telnet, address)],
        shutdown,
    ));
    let admin_service = AdminService::start(admin_listener, &endpoint, state);
    let mut admin = imp_admin::connect(&endpoint).await.unwrap();
    let mut caller = TcpStream::connect(address).await.unwrap();
    let mut text = Vec::new();
    let mut buffer = [0; 128];
    tokio::time::timeout(Duration::from_secs(10), async {
        while !String::from_utf8_lossy(&text).contains("session-ready") {
            let n = caller.read(&mut buffer).await.unwrap();
            assert_ne!(n, 0);
            text.extend_from_slice(&buffer[..n]);
        }
    })
    .await
    .unwrap();
    write_request(
        &mut admin,
        1,
        Command::Broadcast {
            message: "Test message".to_owned(),
        },
    )
    .await;
    let Some(Message::Response(response)) = read_frame(&mut admin).await.unwrap() else {
        panic!("expected broadcast response");
    };
    assert!(matches!(
        response.result,
        Ok(Reply::Accepted { ref message }) if message.contains("1 session")
    ));
    tokio::time::timeout(Duration::from_secs(5), async {
        while !String::from_utf8_lossy(&text).contains("Test message") {
            let n = caller.read(&mut buffer).await.unwrap();
            assert_ne!(n, 0);
            text.extend_from_slice(&buffer[..n]);
        }
    })
    .await
    .unwrap();

    write_request(&mut admin, 2, Command::Kick { node: 1 }).await;
    let Some(Message::Response(response)) = read_frame(&mut admin).await.unwrap() else {
        panic!("expected kick response");
    };
    assert!(matches!(response.result, Ok(Reply::Accepted { .. })));
    let mut eof = [0; 1];
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), caller.read(&mut eof))
            .await
            .unwrap()
            .unwrap(),
        0
    );
    let freed = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if server.nodes().in_use() == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    assert!(freed.is_ok());
    admin_service.stop().await;
    server.shutdown("done", Duration::from_secs(1)).await;
}
