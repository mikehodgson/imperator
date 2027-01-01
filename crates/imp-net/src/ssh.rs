//! The SSH transport, built on `russh`.
//!
//! A caller authenticates with a password or public key (or as a guest when
//! the [`Authenticator`] allows it), opens a session channel, optionally
//! requests a PTY, and starts a shell. The shell channel becomes the
//! session's [`Connection`]. The PTY's terminal type, the `COLORTERM`
//! environment variable, and window changes are reported the same way as
//! for the other transports. When enabled, an authenticated SFTP channel can
//! be handed to the session layer instead of a shell. Exec remains disabled.

use std::future::Future;
use std::net::SocketAddr;
use std::path::Path;
use std::pin::Pin;
use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};
use std::time::Duration;

use russh::keys::{Algorithm, HashAlg, PrivateKey, ssh_key::EcdsaCurve};
use russh::server::{Auth, ChannelOpenHandle, Handle, Msg, Session, VerifiedPublicKey};
use russh::{Channel, ChannelId, ChannelMsg, Disconnect, MethodKind, MethodSet};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{oneshot, watch};
use tokio::time::Instant;

use crate::connection::{
    Connection, ConnectionInfo, Link, RemoteUser, SshFileRequest, SshMethod, Transport, control,
};
use crate::gate::Gate;
use crate::observe::NetEvent;

/// Longest terminal type kept.
const MAX_TERM_TYPE: usize = 40;

/// Largest window dimension accepted from a client.
const MAX_DIMENSION: u32 = 1000;

/// Size of one channel write.
const WRITE_BUFFER: usize = 16 * 1024;

/// Size of the in-memory buffer between the pump and the session.
const STREAM_BUFFER: usize = 16 * 1024;

/// A boxed authentication future.
pub type AuthFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The outcome of checking SSH credentials.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthOutcome {
    /// The credentials identify this BBS account.
    Accepted(i64),
    /// The credentials were rejected.
    Rejected,
    /// The credentials could not be checked because of an operational error.
    Unavailable,
}

/// Decides who may log in over SSH.
///
/// Every method defaults to refusing. The login policy (BBS passwords,
/// registered keys, the guest account) is supplied by the session layer.
pub trait Authenticator: Send + Sync + 'static {
    /// Checks the account that `user` proves with `password`.
    fn password<'a>(
        &'a self,
        peer: SocketAddr,
        user: &'a str,
        password: &'a str,
    ) -> AuthFuture<'a, AuthOutcome> {
        let _ = (peer, user, password);
        Box::pin(async { AuthOutcome::Rejected })
    }

    /// Checks the account `user` proves with the key whose SHA-256
    /// fingerprint is `fingerprint`. The client has proven it holds the key.
    fn public_key<'a>(
        &'a self,
        peer: SocketAddr,
        user: &'a str,
        fingerprint: &'a str,
    ) -> AuthFuture<'a, AuthOutcome> {
        let _ = (peer, user, fingerprint);
        Box::pin(async { AuthOutcome::Rejected })
    }

    /// Whether `user` may log in as a guest without credentials.
    fn guest<'a>(&'a self, peer: SocketAddr, user: &'a str) -> AuthFuture<'a, bool> {
        let _ = (peer, user);
        Box::pin(async { false })
    }
}

/// Lets everyone in as a guest. For transport tests only.
#[derive(Debug, Clone, Copy, Default)]
pub struct AllowGuests;

impl Authenticator for AllowGuests {
    fn guest<'a>(&'a self, _peer: SocketAddr, _user: &'a str) -> AuthFuture<'a, bool> {
        Box::pin(async { true })
    }
}

/// SSH settings shared by every connection.
#[derive(Clone)]
pub struct SshServer {
    config: Arc<russh::server::Config>,
    authenticator: Arc<dyn Authenticator>,
    gate: Option<Arc<Gate>>,
    setup_timeout: Duration,
    file_transfers: bool,
}

impl std::fmt::Debug for SshServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SshServer")
            .field("setup_timeout", &self.setup_timeout)
            .finish_non_exhaustive()
    }
}

impl SshServer {
    /// A server using `host_key` and `authenticator`.
    #[must_use]
    pub fn new(host_key: PrivateKey, authenticator: Arc<dyn Authenticator>) -> Self {
        Self::with_host_keys(vec![host_key], authenticator)
    }

    /// A server offering the configured host keys to SSH clients.
    #[must_use]
    pub fn with_host_keys(keys: Vec<PrivateKey>, authenticator: Arc<dyn Authenticator>) -> Self {
        let methods = MethodSet::from(
            &[
                MethodKind::PublicKey,
                MethodKind::Password,
                MethodKind::None,
            ][..],
        );
        let config = russh::server::Config {
            server_id: russh::SshId::Standard(
                concat!("SSH-2.0-Imperator_", env!("CARGO_PKG_VERSION")).into(),
            ),
            methods,
            keys,
            auth_rejection_time: Duration::from_secs(1),
            auth_rejection_time_initial: Some(Duration::ZERO),
            max_auth_attempts: 6,
            inactivity_timeout: None,
            keepalive_interval: Some(Duration::from_secs(60)),
            nodelay: true,
            ..russh::server::Config::default()
        };
        Self {
            config: Arc::new(config),
            authenticator,
            gate: None,
            setup_timeout: Duration::from_secs(60),
            file_transfers: false,
        }
    }

    /// Sets how long a caller has to authenticate and start a shell.
    #[must_use]
    pub const fn with_setup_timeout(mut self, timeout: Duration) -> Self {
        self.setup_timeout = timeout;
        self
    }

    /// Allows the session layer to handle SFTP and legacy SCP for authenticated BBS accounts.
    #[must_use]
    pub const fn with_file_transfers(mut self, enabled: bool) -> Self {
        self.file_transfers = enabled;
        self
    }

    pub(crate) fn with_gate(mut self, gate: Arc<Gate>) -> Self {
        self.gate = Some(gate);
        self
    }

    /// Runs the SSH protocol on an accepted socket until the caller starts
    /// a shell, and returns the shell as a connection.
    ///
    /// # Errors
    ///
    /// Returns an error if the protocol fails, the caller disconnects, or
    /// no shell is started within the setup timeout.
    pub async fn accept(&self, stream: TcpStream, peer: SocketAddr) -> std::io::Result<Connection> {
        let (ready_tx, ready_rx) = oneshot::channel();
        let (closed_tx, closed_rx) = oneshot::channel();
        let handler = SshHandler {
            peer,
            authenticator: Arc::clone(&self.authenticator),
            gate: self.gate.clone(),
            user: None,
            channel: None,
            term_type: None,
            colorterm: None,
            window: None,
            window_tx: None,
            ready: Some(ready_tx),
            file_transfers: self.file_transfers,
            _transport_closed: closed_tx,
            transport_closed: Some(closed_rx),
        };
        let setup = async {
            let session = russh::server::run_stream(Arc::clone(&self.config), stream, handler)
                .await
                .map_err(to_io)?;
            let handle = session.handle();
            if let Ok(connection) = ready_rx.await {
                Ok(connection)
            } else {
                // The handler was dropped. Preserve the protocol error, if any.
                session
                    .await
                    .map_err(to_io)
                    .and_then(|()| Err(std::io::ErrorKind::ConnectionAborted.into()))
            }
            .inspect_err(|_| {
                let handle = handle.clone();
                tokio::spawn(async move { disconnect(&handle).await });
            })
        };
        tokio::time::timeout(self.setup_timeout, setup)
            .await
            .map_err(|_| std::io::Error::from(std::io::ErrorKind::TimedOut))?
    }
}

fn to_io(error: russh::Error) -> std::io::Error {
    match error {
        russh::Error::IO(error) => error,
        other => std::io::Error::other(other),
    }
}

async fn disconnect(handle: &Handle) {
    let _ = handle
        .disconnect(Disconnect::ByApplication, String::new(), String::new())
        .await;
}

struct SshHandler {
    peer: SocketAddr,
    authenticator: Arc<dyn Authenticator>,
    gate: Option<Arc<Gate>>,
    user: Option<RemoteUser>,
    channel: Option<Channel<Msg>>,
    term_type: Option<String>,
    colorterm: Option<String>,
    window: Option<(u16, u16)>,
    window_tx: Option<watch::Sender<Option<(u16, u16)>>>,
    ready: Option<oneshot::Sender<Connection>>,
    file_transfers: bool,
    _transport_closed: oneshot::Sender<()>,
    transport_closed: Option<oneshot::Receiver<()>>,
}

impl SshHandler {
    fn peer_allowed(&self) -> bool {
        self.gate
            .as_ref()
            .is_none_or(|gate| !gate.is_blocked(self.peer.ip(), Instant::now()))
    }

    fn credential_result(&self, outcome: AuthOutcome) {
        if let Some(gate) = &self.gate {
            match outcome {
                AuthOutcome::Accepted(_) => gate.record_success(self.peer.ip()),
                AuthOutcome::Rejected => {
                    gate.record_failure(self.peer.ip(), Instant::now());
                }
                AuthOutcome::Unavailable => {}
            }
        }
    }

    fn report_auth(&self, user: &str, method: &'static str, accepted: bool) {
        if let Some(gate) = &self.gate {
            gate.notify(NetEvent::SshAuth {
                peer: self.peer,
                user: user.to_owned(),
                method,
                accepted,
            });
        }
    }

    fn file_access(&self) -> bool {
        self.file_transfers
            && matches!(
                self.user,
                Some(RemoteUser::Ssh {
                    method: SshMethod::PublicKey { .. } | SshMethod::Password { .. },
                    ..
                })
            )
    }

    fn accept(&mut self, user: &str, method: SshMethod) -> Auth {
        tracing::debug!(peer = %self.peer, transport = "SSH", user, ?method, "ssh authentication accepted");
        let kind = match &method {
            SshMethod::Password { .. } => "password",
            SshMethod::PublicKey { .. } => "public key",
            SshMethod::Guest => "guest",
        };
        self.report_auth(user, kind, true);
        self.user = Some(RemoteUser::Ssh {
            user: user.to_owned(),
            method,
        });
        Auth::Accept
    }

    fn start_channel(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
        file: Option<SshFileRequest>,
    ) -> Result<(), russh::Error> {
        if self
            .channel
            .as_ref()
            .is_none_or(|shell| shell.id() != channel)
        {
            return session.channel_failure(channel);
        }
        let (Some(ready), Some(shell)) = (self.ready.take(), self.channel.take()) else {
            return session.channel_failure(channel);
        };
        session.channel_success(channel)?;
        let mut info = ConnectionInfo::new(Transport::Ssh, self.peer);
        info.term_type.clone_from(&self.term_type);
        info.colorterm.clone_from(&self.colorterm);
        info.remote_user.clone_from(&self.user);
        info.ssh_file = file;
        let (control, link) = control(self.window);
        if matches!(
            info.ssh_file,
            Some(SshFileRequest::ScpDownload(_) | SshFileRequest::ScpUpload { .. })
        ) {
            control.set_exit_status(1);
        }
        let Link {
            window, activity, ..
        } = link;
        self.window_tx = Some(window);
        let transport_closed = info.ssh_file.as_ref().and(self.transport_closed.take());
        let stream = spawn_channel_pump(
            shell,
            session.handle(),
            activity,
            control.exit_status(),
            transport_closed,
        );
        let _ = ready.send(Connection {
            info,
            stream,
            control,
        });
        Ok(())
    }
}

fn window_size(columns: u32, rows: u32) -> Option<(u16, u16)> {
    let valid = |value: u32| (1..=MAX_DIMENSION).contains(&value);
    (valid(columns) && valid(rows)).then(|| {
        (
            u16::try_from(rows).unwrap_or(u16::MAX),
            u16::try_from(columns).unwrap_or(u16::MAX),
        )
    })
}

fn clean_term(term: &str) -> Option<String> {
    let term: String = term
        .chars()
        .filter(char::is_ascii_graphic)
        .take(MAX_TERM_TYPE)
        .collect();
    (!term.is_empty()).then_some(term)
}

// The trait's methods are async even where these handlers need not wait.
#[allow(clippy::unused_async_trait_impl)]
impl russh::server::Handler for SshHandler {
    type Error = russh::Error;

    async fn auth_none(&mut self, user: &str) -> Result<Auth, Self::Error> {
        if self.peer_allowed() && self.authenticator.guest(self.peer, user).await {
            return Ok(self.accept(user, SshMethod::Guest));
        }
        Ok(Auth::reject())
    }

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        if !self.peer_allowed() {
            return Ok(Auth::reject());
        }
        if self.authenticator.guest(self.peer, user).await {
            return Ok(self.accept(user, SshMethod::Guest));
        }
        let account = self.authenticator.password(self.peer, user, password).await;
        if !self.peer_allowed() {
            return Ok(Auth::reject());
        }
        if !matches!(account, AuthOutcome::Accepted(_)) {
            // Report before the failure is counted, so it precedes any ban.
            self.report_auth(user, "password", false);
        }
        self.credential_result(account);
        if let AuthOutcome::Accepted(account) = account {
            return Ok(self.accept(user, SshMethod::Password { account }));
        }
        tracing::info!(peer = %self.peer, transport = "SSH", user, "ssh password rejected");
        Ok(Auth::reject())
    }

    async fn auth_publickey(
        &mut self,
        user: &str,
        key: VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        if !self.peer_allowed() {
            return Ok(Auth::reject());
        }
        let fingerprint = key.public_key.fingerprint(HashAlg::Sha256).to_string();
        let account = self
            .authenticator
            .public_key(self.peer, user, &fingerprint)
            .await;
        if !self.peer_allowed() {
            return Ok(Auth::reject());
        }
        if !matches!(account, AuthOutcome::Accepted(_)) {
            self.report_auth(user, "public key", false);
        }
        self.credential_result(account);
        if let AuthOutcome::Accepted(account) = account {
            return Ok(self.accept(
                user,
                SshMethod::PublicKey {
                    account,
                    fingerprint,
                },
            ));
        }
        Ok(Auth::reject())
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        if self.channel.is_none() && self.ready.is_some() {
            self.channel = Some(channel);
            reply.accept().await;
        }
        Ok(())
    }

    async fn pty_request(
        &mut self,
        channel: ChannelId,
        term: &str,
        col_width: u32,
        row_height: u32,
        _pix_width: u32,
        _pix_height: u32,
        _modes: &[(russh::Pty, u32)],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.term_type = clean_term(term);
        self.window = window_size(col_width, row_height);
        session.channel_success(channel)
    }

    async fn env_request(
        &mut self,
        channel: ChannelId,
        variable_name: &str,
        variable_value: &str,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        match variable_name {
            "COLORTERM" => self.colorterm = clean_term(variable_value),
            "TERM" if self.term_type.is_none() => self.term_type = clean_term(variable_value),
            _ => return session.channel_failure(channel),
        }
        session.channel_success(channel)
    }

    async fn window_change_request(
        &mut self,
        _channel: ChannelId,
        col_width: u32,
        row_height: u32,
        _pix_width: u32,
        _pix_height: u32,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        if let Some(size) = window_size(col_width, row_height) {
            self.window = Some(size);
            if let Some(window_tx) = &self.window_tx {
                window_tx.send_replace(Some(size));
            }
        }
        Ok(())
    }

    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.start_channel(channel, session, None)
    }

    async fn exec_request(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if self.file_access()
            && let Some(request) = scp_request(data)
        {
            return self.start_channel(channel, session, Some(request));
        }
        session.channel_failure(channel)
    }

    async fn subsystem_request(
        &mut self,
        channel: ChannelId,
        name: &str,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if name == "sftp" && self.file_access() {
            self.start_channel(channel, session, Some(SshFileRequest::Sftp))
        } else {
            session.channel_failure(channel)
        }
    }
}

fn scp_request(data: &[u8]) -> Option<SshFileRequest> {
    if data.len() > 4096 {
        return None;
    }
    let mut arguments = std::str::from_utf8(data).ok()?.strip_prefix("scp ")?;
    if arguments.chars().any(char::is_control) {
        return None;
    }
    let mut direction = None;
    let mut directory = false;
    while let Some((flag, tail)) = arguments.split_once(' ') {
        match flag {
            "-d" => directory = true,
            "-f" | "-t" if direction.is_none() => direction = Some(flag),
            "-v" | "-q" => {}
            "--" => {
                arguments = tail.trim_start_matches(' ');
                break;
            }
            _ => break,
        }
        arguments = tail.trim_start_matches(' ');
    }
    if !arguments.starts_with('/') {
        return None;
    }
    match direction {
        Some("-f") if !directory => Some(SshFileRequest::ScpDownload(arguments.into())),
        Some("-t") => Some(SshFileRequest::ScpUpload {
            path: arguments.into(),
            directory,
        }),
        _ => None,
    }
}

/// Joins a shell channel to a new session stream.
fn spawn_channel_pump(
    channel: Channel<Msg>,
    handle: Handle,
    activity: watch::Sender<Instant>,
    exit_status: Arc<AtomicU32>,
    transport_closed: Option<oneshot::Receiver<()>>,
) -> tokio::io::DuplexStream {
    let (session, pump) = tokio::io::duplex(STREAM_BUFFER);
    let (mut pump_read, mut pump_write) = tokio::io::split(pump);
    let (mut read_half, write_half) = channel.split();

    let inbound = tokio::spawn(async move {
        while let Some(message) = read_half.wait().await {
            match message {
                ChannelMsg::Data { data } => {
                    activity.send_replace(Instant::now());
                    if pump_write.write_all(&data).await.is_err() {
                        break;
                    }
                }
                ChannelMsg::Eof | ChannelMsg::Close => break,
                _ => {}
            }
        }
        let _ = pump_write.shutdown().await;
    });

    tokio::spawn(async move {
        let mut buffer = vec![0; WRITE_BUFFER];
        loop {
            match pump_read.read(&mut buffer).await {
                Ok(0) | Err(_) => break,
                Ok(count) => {
                    if write_half.data(&buffer[..count]).await.is_err() {
                        break;
                    }
                }
            }
        }
        let _ = write_half.eof().await;
        let _ = write_half
            .exit_status(exit_status.load(Ordering::Relaxed))
            .await;
        let _ = write_half.close().await;
        inbound.abort();
        // Let file clients observe channel exit before forcing the transport closed.
        if let Some(closed) = transport_closed
            && tokio::time::timeout(Duration::from_secs(5), closed)
                .await
                .is_ok()
        {
            return;
        }
        disconnect(&handle).await;
    });

    session
}

/// Loads the host key at `path`, or generates an Ed25519 key there if the
/// file does not exist. A new key file is readable only by its owner on
/// Unix. Returns the key and whether it was generated.
///
/// # Errors
///
/// Returns an error if the key cannot be read, parsed, generated, or
/// written.
pub fn load_or_generate_host_key(path: &Path) -> std::io::Result<(PrivateKey, bool)> {
    load_or_generate_key(path, Algorithm::Ed25519)
}

/// Loads or generates an ECDSA P-256 host key, without accepting a different
/// key type at the configured path.
///
/// # Errors
///
/// Returns an error if the key cannot be read, generated, or written, or is
/// not an ECDSA P-256 key.
pub fn load_or_generate_ecdsa_host_key(path: &Path) -> std::io::Result<(PrivateKey, bool)> {
    let algorithm = Algorithm::Ecdsa {
        curve: EcdsaCurve::NistP256,
    };
    let (key, generated) = load_or_generate_key(path, algorithm.clone())?;
    if key.algorithm() != algorithm {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "expected an ECDSA P-256 host key",
        ));
    }
    Ok((key, generated))
}

fn load_or_generate_key(path: &Path, algorithm: Algorithm) -> std::io::Result<(PrivateKey, bool)> {
    match std::fs::metadata(path) {
        Ok(metadata) => {
            warn_if_exposed(path, &metadata);
            let key = russh::keys::load_secret_key(path, None)
                .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
            Ok((key, false))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let key =
                PrivateKey::random(&mut rand::rng(), algorithm).map_err(std::io::Error::other)?;
            let text = key
                .to_openssh(russh::keys::ssh_key::LineEnding::LF)
                .map_err(std::io::Error::other)?;
            if let Some(parent) = path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
            {
                std::fs::create_dir_all(parent)?;
            }
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            let mut file = options.open(path)?;
            std::io::Write::write_all(&mut file, text.as_bytes())?;
            file.sync_all()?;
            tracing::info!(path = %path.display(), "generated ssh host key");
            Ok((key, true))
        }
        Err(error) => Err(error),
    }
}

#[cfg(unix)]
fn warn_if_exposed(path: &Path, metadata: &std::fs::Metadata) {
    use std::os::unix::fs::PermissionsExt;
    if metadata.permissions().mode() & 0o077 != 0 {
        tracing::warn!(path = %path.display(), "ssh host key is readable by other users; chmod 600 it");
    }
}

#[cfg(not(unix))]
const fn warn_if_exposed(_path: &Path, _metadata: &std::fs::Metadata) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_and_term_cleaning() {
        assert_eq!(window_size(80, 25), Some((25, 80)));
        assert_eq!(window_size(0, 25), None);
        assert_eq!(window_size(80, 100_000), None);
        assert_eq!(
            clean_term("xterm-256color"),
            Some("xterm-256color".to_owned())
        );
        assert_eq!(clean_term("\u{1b}[x"), Some("[x".to_owned()));
        assert_eq!(clean_term(""), None);
    }
}
