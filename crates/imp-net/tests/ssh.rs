//! SSH over real loopback sockets with the `russh` client.
#![allow(clippy::unwrap_used, clippy::unused_async_trait_impl)]

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use imp_net::ssh::{self, AllowGuests, AuthFuture, Authenticator, SshServer};
use imp_net::{Connection, RemoteUser, Server, ServerSettings, Session, SshMethod, Transport};
use russh::keys::{Algorithm, HashAlg, PrivateKey, PrivateKeyWithHashAlg};
use russh::{ChannelMsg, client};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

struct Client;

impl client::Handler for Client {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        _key: &russh::keys::PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        Ok(true)
    }
}

struct Accounts {
    fingerprint: String,
}

impl Authenticator for Accounts {
    fn password<'a>(
        &'a self,
        _peer: SocketAddr,
        user: &'a str,
        password: &'a str,
    ) -> AuthFuture<'a, Option<i64>> {
        Box::pin(async move { (user == "sysop" && password == "secret").then_some(42) })
    }

    fn public_key<'a>(
        &'a self,
        _peer: SocketAddr,
        user: &'a str,
        fingerprint: &'a str,
    ) -> AuthFuture<'a, Option<i64>> {
        Box::pin(async move { (user == "sysop" && fingerprint == self.fingerprint).then_some(42) })
    }
}

fn host_key() -> PrivateKey {
    PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap()
}

async fn serve(
    server: SshServer,
) -> (
    SocketAddr,
    tokio::task::JoinHandle<std::io::Result<Connection>>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        let (stream, peer) = listener.accept().await.unwrap();
        server.accept(stream, peer).await
    });
    (address, task)
}

async fn read_some(channel: &mut russh::Channel<client::Msg>) -> Vec<u8> {
    loop {
        match tokio::time::timeout(Duration::from_secs(5), channel.wait())
            .await
            .unwrap()
        {
            Some(ChannelMsg::Data { data }) => return data.to_vec(),
            Some(_) => {}
            None => return Vec::new(),
        }
    }
}

#[tokio::test]
async fn setup_reports_host_key_negotiation_failure() {
    let (address, server) = serve(SshServer::new(host_key(), Arc::new(AllowGuests))).await;
    let config = client::Config {
        preferred: russh::Preferred {
            key: vec![Algorithm::Ecdsa {
                curve: russh::keys::ssh_key::EcdsaCurve::NistP256,
            }]
            .into(),
            ..russh::Preferred::DEFAULT
        },
        ..client::Config::default()
    };
    assert!(
        client::connect(Arc::new(config), address, Client)
            .await
            .is_err()
    );
    let error = server.await.unwrap().err().unwrap();
    assert!(
        matches!(
            error
                .get_ref()
                .and_then(|source| source.downcast_ref::<russh::Error>()),
            Some(russh::Error::NoCommonAlgo { .. })
        ),
        "{error}"
    );
}

#[tokio::test]
async fn guest_shell_with_pty() {
    let (address, server) = serve(SshServer::new(host_key(), Arc::new(AllowGuests))).await;
    let mut client = client::connect(Arc::new(client::Config::default()), address, Client)
        .await
        .unwrap();
    assert!(client.authenticate_none("guest").await.unwrap().success());
    let mut channel = client.channel_open_session().await.unwrap();
    channel
        .set_env(true, "COLORTERM", "truecolor")
        .await
        .unwrap();
    channel
        .request_pty(true, "xterm-256color", 132, 43, 0, 0, &[])
        .await
        .unwrap();
    channel.request_shell(true).await.unwrap();

    let mut connection = server.await.unwrap().unwrap();
    assert_eq!(connection.info.transport, Transport::Ssh);
    assert_eq!(connection.info.term_type.as_deref(), Some("xterm-256color"));
    assert_eq!(connection.info.colorterm.as_deref(), Some("truecolor"));
    assert_eq!(
        connection.info.remote_user,
        Some(RemoteUser::Ssh {
            user: "guest".to_owned(),
            method: SshMethod::Guest,
        })
    );
    assert_eq!(connection.control.window_size(), Some((43, 132)));

    connection.stream.write_all(b"Welcome\xff").await.unwrap();
    assert_eq!(read_some(&mut channel).await, b"Welcome\xff");
    channel.data(&b"hi"[..]).await.unwrap();
    let mut buffer = [0; 2];
    connection.stream.read_exact(&mut buffer).await.unwrap();
    assert_eq!(&buffer, b"hi");

    let mut changes = connection.control.window_changes();
    channel.window_change(100, 30, 0, 0).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), changes.changed())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(connection.control.window_size(), Some((30, 100)));

    // Ending the session closes the channel.
    drop(connection);
    loop {
        match tokio::time::timeout(Duration::from_secs(5), channel.wait())
            .await
            .unwrap()
        {
            Some(ChannelMsg::Close) | None => break,
            Some(_) => {}
        }
    }
}

#[tokio::test]
async fn address_banned_after_connect_cannot_authenticate_as_ssh_guest() {
    let server = Server::new(
        ServerSettings {
            ssh: Some(SshServer::new(host_key(), Arc::new(AllowGuests))),
            ..ServerSettings::default()
        },
        Arc::new(|_session: Session| async {}),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    server.serve(Transport::Ssh, listener).unwrap();

    let mut client = client::connect(Arc::new(client::Config::default()), address, Client)
        .await
        .unwrap();
    server.gate().ban(
        address.ip(),
        Duration::from_secs(60),
        tokio::time::Instant::now(),
    );
    assert!(
        !client
            .authenticate_none("guest")
            .await
            .unwrap()
            .success()
    );
}

#[tokio::test]
async fn password_and_public_key_authentication() {
    let user_key = host_key();
    let fingerprint = user_key
        .public_key()
        .fingerprint(HashAlg::Sha256)
        .to_string();
    let accounts = Arc::new(Accounts { fingerprint });

    let (address, server) = serve(SshServer::new(host_key(), accounts.clone())).await;
    let mut client = client::connect(Arc::new(client::Config::default()), address, Client)
        .await
        .unwrap();
    assert!(!client.authenticate_none("sysop").await.unwrap().success());
    assert!(
        !client
            .authenticate_password("sysop", "wrong")
            .await
            .unwrap()
            .success()
    );
    assert!(
        client
            .authenticate_password("sysop", "secret")
            .await
            .unwrap()
            .success()
    );
    let channel = client.channel_open_session().await.unwrap();
    channel.request_shell(true).await.unwrap();
    let connection = server.await.unwrap().unwrap();
    assert_eq!(
        connection.info.remote_user,
        Some(RemoteUser::Ssh {
            user: "sysop".to_owned(),
            method: SshMethod::Password { account: 42 },
        })
    );
    assert_eq!(connection.info.term_type, None);
    assert_eq!(connection.control.window_size(), None);

    let (address, server) = serve(SshServer::new(host_key(), accounts)).await;
    let mut client = client::connect(Arc::new(client::Config::default()), address, Client)
        .await
        .unwrap();
    let key = PrivateKeyWithHashAlg::new(Arc::new(user_key), None);
    assert!(
        client
            .authenticate_publickey("sysop", key)
            .await
            .unwrap()
            .success()
    );
    let channel = client.channel_open_session().await.unwrap();
    channel.request_shell(true).await.unwrap();
    let connection = server.await.unwrap().unwrap();
    assert!(matches!(
        connection.info.remote_user,
        Some(RemoteUser::Ssh {
            method: SshMethod::PublicKey { account: 42, .. },
            ..
        })
    ));
}

#[tokio::test]
async fn setup_times_out_without_a_shell() {
    let server = SshServer::new(host_key(), Arc::new(AllowGuests))
        .with_setup_timeout(Duration::from_millis(300));
    let (address, server) = serve(server).await;
    let mut client = client::connect(Arc::new(client::Config::default()), address, Client)
        .await
        .unwrap();
    assert!(client.authenticate_none("guest").await.unwrap().success());
    let error = server.await.unwrap().unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
}

#[test]
fn host_key_is_generated_once() {
    let directory = std::env::temp_dir().join(format!("imp-net-hostkey-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    let path = directory.join("keys").join("ssh_host_ed25519_key");

    let (key, generated) = ssh::load_or_generate_host_key(&path).unwrap();
    assert!(generated);
    assert_eq!(key.algorithm(), Algorithm::Ed25519);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    let (again, generated) = ssh::load_or_generate_host_key(&path).unwrap();
    assert!(!generated);
    assert_eq!(again.public_key(), key.public_key());

    std::fs::write(&path, "not a key").unwrap();
    assert!(ssh::load_or_generate_host_key(&path).is_err());
    std::fs::remove_dir_all(&directory).unwrap();
}
