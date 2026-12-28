//! The transport-independent connection handed to a session, and the pump
//! that joins it to the network.
//!
//! Every transport turns an accepted socket into a [`Connection`]: a plain
//! duplex byte stream for the session, what the transport learned while
//! connecting ([`ConnectionInfo`]), and a [`Control`] handle for the window
//! size, binary mode, and idle tracking. Protocol framing (Telnet commands,
//! RLogin window messages, SSH packets) never reaches the session.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, DuplexStream};
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

pub use imp_config::Transport;

/// Size of the in-memory buffer between the pump and the session.
const STREAM_BUFFER: usize = 16 * 1024;

/// Size of one network read.
const READ_BUFFER: usize = 4096;

/// A caller's identity as supplied by the transport.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteUser {
    /// The names an RLogin client sent. Whether they are trusted for
    /// auto-login is the session's decision (`RLogin AutoLogin`).
    RLogin {
        /// The user name on the client machine.
        client_user: String,
        /// The user name requested on this system.
        server_user: String,
    },
    /// The user an SSH client authenticated as.
    Ssh {
        /// The SSH user name.
        user: String,
        /// How the user authenticated.
        method: SshMethod,
    },
}

/// How an SSH user authenticated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SshMethod {
    /// A password that the authenticator accepted.
    Password {
        /// Account identifier returned by the authenticator.
        account: i64,
    },
    /// A registered key accepted by the authenticator.
    PublicKey {
        /// Account identifier returned by the authenticator.
        account: i64,
        /// SHA-256 fingerprint of the verified key.
        fingerprint: String,
    },
    /// Guest access, without credentials that identify an account.
    Guest,
}

/// What the transport learned while the caller connected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionInfo {
    /// The transport.
    pub transport: Transport,
    /// The caller's address.
    pub peer: SocketAddr,
    /// Trusted PROXY v2 metadata, when supplied by an allowed proxy.
    pub proxy: Option<crate::proxy::ProxyInfo>,
    /// The Telnet TTYPE, RLogin terminal, or SSH `TERM` value.
    pub term_type: Option<String>,
    /// The SSH `COLORTERM` value.
    pub colorterm: Option<String>,
    /// The caller's identity, if the transport supplied one.
    pub remote_user: Option<RemoteUser>,
    /// The authenticated SSH file protocol, if this is not a terminal session.
    pub ssh_file: Option<SshFileRequest>,
}

/// File services accepted by the SSH listener.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SshFileRequest {
    /// The SFTP subsystem.
    Sftp,
    /// Legacy SCP source (`-f`).
    ScpDownload(String),
    /// Legacy SCP sink (`-t`).
    ScpUpload {
        /// The target's virtual path.
        path: String,
        /// Whether the client requires a directory target.
        directory: bool,
    },
}

impl ConnectionInfo {
    /// Information for `transport` with nothing learned yet.
    #[must_use]
    pub const fn new(transport: Transport, peer: SocketAddr) -> Self {
        Self {
            transport,
            peer,
            proxy: None,
            term_type: None,
            colorterm: None,
            remote_user: None,
            ssh_file: None,
        }
    }
}

/// The session's handle on transport state.
#[derive(Clone, Debug)]
pub struct Control {
    window: watch::Receiver<Option<(u16, u16)>>,
    activity: watch::Receiver<Instant>,
    binary: watch::Sender<(bool, Instant)>,
    exit_status: Arc<AtomicU32>,
}

/// Keeps the stream in binary mode and pauses the idle deadline until dropped.
pub struct BinaryMode(Control, bool);

impl Drop for BinaryMode {
    fn drop(&mut self) {
        self.0.set_binary(self.1);
    }
}

impl Control {
    /// Sets the exit status sent when an SSH channel closes.
    pub fn set_exit_status(&self, status: u32) {
        self.exit_status.store(status, Ordering::Relaxed);
    }

    pub(crate) fn exit_status(&self) -> Arc<AtomicU32> {
        Arc::clone(&self.exit_status)
    }

    /// The caller's window size as (rows, columns), if known.
    #[must_use]
    pub fn window_size(&self) -> Option<(u16, u16)> {
        *self.window.borrow()
    }

    /// A receiver that is notified when the window size changes.
    #[must_use]
    pub fn window_changes(&self) -> watch::Receiver<Option<(u16, u16)>> {
        self.window.clone()
    }

    /// Turns binary mode on or off. In binary mode (for file transfers)
    /// input is passed through exactly as received; otherwise the Telnet
    /// end-of-line forms CR NUL and CR LF arrive as a single CR.
    pub fn set_binary(&self, binary: bool) {
        self.binary.send_if_modified(|mode| {
            if mode.0 == binary {
                return false;
            }
            *mode = (binary, Instant::now());
            true
        });
    }

    /// Enables binary mode for the life of the returned guard.
    #[must_use]
    pub fn binary_mode(&self) -> BinaryMode {
        let previous = self.is_binary();
        self.set_binary(true);
        BinaryMode(self.clone(), previous)
    }

    /// Whether binary mode is on.
    #[must_use]
    pub fn is_binary(&self) -> bool {
        self.binary.borrow().0
    }

    /// When the caller last sent anything.
    #[must_use]
    pub fn last_input(&self) -> Instant {
        *self.activity.borrow()
    }

    /// Completes after `timeout` without input, excluding binary transfers.
    pub async fn idle(&self, timeout: Duration) {
        let mut activity = self.activity.clone();
        let mut binary = self.binary.subscribe();
        let mut activity_open = true;
        loop {
            let (transfer, changed_at) = *binary.borrow_and_update();
            let deadline = (*activity.borrow_and_update()).max(changed_at) + timeout;
            tokio::select! {
                biased;
                _ = binary.changed() => {}
                changed = activity.changed(), if activity_open => {
                    activity_open = changed.is_ok();
                }
                () = tokio::time::sleep_until(deadline), if !transfer => return,
            }
        }
    }
}

/// The pump's side of [`Control`].
#[derive(Debug)]
pub(crate) struct Link {
    pub(crate) window: watch::Sender<Option<(u16, u16)>>,
    pub(crate) activity: watch::Sender<Instant>,
    pub(crate) binary: watch::Receiver<(bool, Instant)>,
}

/// Creates a connected [`Control`] and [`Link`].
pub(crate) fn control(window: Option<(u16, u16)>) -> (Control, Link) {
    let (window_tx, window_rx) = watch::channel(window);
    let (activity_tx, activity_rx) = watch::channel(Instant::now());
    let (binary_tx, binary_rx) = watch::channel((false, Instant::now()));
    (
        Control {
            window: window_rx,
            activity: activity_rx,
            binary: binary_tx,
            exit_status: Arc::default(),
        },
        Link {
            window: window_tx,
            activity: activity_tx,
            binary: binary_rx,
        },
    )
}

/// A caller connected over one of the transports.
#[derive(Debug)]
pub struct Connection {
    /// What the transport learned while connecting.
    pub info: ConnectionInfo,
    /// The caller's data, with transport framing removed.
    pub stream: DuplexStream,
    /// Window size, binary mode, and idle tracking.
    pub control: Control,
}

impl Connection {
    pub(crate) fn local(window_size: (u16, u16)) -> (Self, DuplexStream) {
        let (terminal, bridge) = tokio::io::duplex(STREAM_BUFFER);
        let (read, write) = tokio::io::split(bridge);
        let (control, link) = control(Some(window_size));
        let stream = spawn_pump(read, write, Vec::new(), LocalInput, copy_bytes, link);
        let info = ConnectionInfo::new(Transport::Local, (Ipv4Addr::LOCALHOST, 0).into());
        (
            Self {
                info,
                stream,
                control,
            },
            terminal,
        )
    }

    /// What the terminal layer's capability detection needs to know.
    #[must_use]
    pub fn connect_info(&self) -> imp_term::ConnectInfo {
        imp_term::ConnectInfo {
            term_type: self.info.term_type.clone(),
            colorterm: self.info.colorterm.clone(),
            window_size: self.control.window_size(),
        }
    }
}

struct LocalInput;

impl Decoder for LocalInput {
    fn decode(&mut self, input: &[u8], _: bool, out: &mut Decoded) {
        out.data.extend_from_slice(input);
    }
}

fn copy_bytes(input: &[u8], output: &mut Vec<u8>) {
    output.extend_from_slice(input);
}

/// The result of decoding one network read.
#[derive(Debug, Default)]
pub(crate) struct Decoded {
    /// Bytes for the session.
    pub(crate) data: Vec<u8>,
    /// Protocol replies to send back to the caller.
    pub(crate) replies: Vec<u8>,
    /// A new window size as (rows, columns).
    pub(crate) window: Option<(u16, u16)>,
}

impl Decoded {
    pub(crate) fn clear(&mut self) {
        self.data.clear();
        self.replies.clear();
        self.window = None;
    }
}

/// Removes transport framing from network input.
pub(crate) trait Decoder: Send + 'static {
    /// Decodes `input`. `binary` is the session's binary-mode setting.
    fn decode(&mut self, input: &[u8], binary: bool, out: &mut Decoded);
}

/// Adds transport framing to session output.
pub(crate) type Encoder = fn(&[u8], &mut Vec<u8>);

/// Joins a network stream to a new session stream and returns the
/// session's end.
///
/// One task moves network input to the session (sending any protocol
/// replies through the other), and one moves session output to the
/// network. When the session drops its stream the network side is shut
/// down; when the caller disconnects the session reads end-of-file.
pub(crate) fn spawn_pump<R, W, D>(
    mut net_read: R,
    mut net_write: W,
    early_data: Vec<u8>,
    mut decoder: D,
    encode: Encoder,
    link: Link,
) -> DuplexStream
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
    D: Decoder,
{
    let (session, pump) = tokio::io::duplex(STREAM_BUFFER);
    let (mut pump_read, mut pump_write) = tokio::io::split(pump);
    let (reply_tx, mut reply_rx) = mpsc::channel::<Vec<u8>>(16);
    let Link {
        window,
        activity,
        binary,
    } = link;

    let inbound = tokio::spawn(async move {
        if !early_data.is_empty() && pump_write.write_all(&early_data).await.is_err() {
            return;
        }
        let mut buffer = vec![0; READ_BUFFER];
        let mut output = Decoded::default();
        loop {
            let count = match net_read.read(&mut buffer).await {
                Ok(0) | Err(_) => break,
                Ok(count) => count,
            };
            output.clear();
            decoder.decode(&buffer[..count], binary.borrow().0, &mut output);
            if !output.replies.is_empty()
                && reply_tx
                    .send(std::mem::take(&mut output.replies))
                    .await
                    .is_err()
            {
                break;
            }
            if let Some(size) = output.window {
                window.send_replace(Some(size));
            }
            if !output.data.is_empty() {
                activity.send_replace(Instant::now());
                if pump_write.write_all(&output.data).await.is_err() {
                    break;
                }
            }
        }
        let _ = pump_write.shutdown().await;
    });

    tokio::spawn(async move {
        let mut buffer = vec![0; READ_BUFFER];
        let mut encoded = Vec::with_capacity(READ_BUFFER * 2);
        let mut replies_open = true;
        loop {
            tokio::select! {
                read = pump_read.read(&mut buffer) => {
                    let count = match read {
                        Ok(0) | Err(_) => break,
                        Ok(count) => count,
                    };
                    encoded.clear();
                    encode(&buffer[..count], &mut encoded);
                    if net_write.write_all(&encoded).await.is_err()
                        || net_write.flush().await.is_err()
                    {
                        break;
                    }
                }
                reply = reply_rx.recv(), if replies_open => match reply {
                    Some(reply) => {
                        if net_write.write_all(&reply).await.is_err()
                            || net_write.flush().await.is_err()
                        {
                            break;
                        }
                    }
                    None => replies_open = false,
                },
            }
        }
        let _ = net_write.shutdown().await;
        inbound.abort();
    });

    session
}

/// Leaves session output unchanged.
pub(crate) fn encode_plain(data: &[u8], out: &mut Vec<u8>) {
    out.extend_from_slice(data);
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Upper;

    impl Decoder for Upper {
        fn decode(&mut self, input: &[u8], _binary: bool, out: &mut Decoded) {
            out.data.extend(input.iter().map(u8::to_ascii_uppercase));
            if input == b"size" {
                out.window = Some((24, 80));
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn idle_waits_for_silence() {
        let (control, link) = control(None);
        let started = Instant::now();
        let idle = control.idle(Duration::from_secs(10));
        tokio::pin!(idle);
        tokio::select! {
            () = &mut idle => panic!("idle too early"),
            () = tokio::time::sleep(Duration::from_secs(6)) => {}
        }
        link.activity.send_replace(Instant::now());
        idle.await;
        assert!(Instant::now() - started >= Duration::from_secs(16));
    }

    #[tokio::test(start_paused = true)]
    async fn idle_restarts_when_a_binary_guard_is_dropped() {
        let (control, _link) = control(None);
        let idle = control.idle(Duration::from_secs(5));
        tokio::pin!(idle);
        let transfer = control.binary_mode();
        tokio::select! {
            () = &mut idle => panic!("idled during transfer"),
            () = tokio::time::sleep(Duration::from_secs(20)) => {}
        }
        drop(transfer);
        assert!(!control.is_binary());
        let ended = Instant::now();
        idle.await;
        assert_eq!(Instant::now() - ended, Duration::from_secs(5));
    }

    #[tokio::test]
    async fn pump_moves_data_both_ways_and_closes() {
        let (network, far) = tokio::io::duplex(1024);
        let (net_read, net_write) = tokio::io::split(network);
        let (control, link) = control(None);
        let mut session = spawn_pump(
            net_read,
            net_write,
            b"early".to_vec(),
            Upper,
            encode_plain,
            link,
        );
        let (mut far_read, mut far_write) = tokio::io::split(far);

        let mut buffer = [0; 5];
        session.read_exact(&mut buffer).await.unwrap();
        assert_eq!(&buffer, b"early");
        far_write.write_all(b"size").await.unwrap();
        let mut buffer = [0; 4];
        session.read_exact(&mut buffer).await.unwrap();
        assert_eq!(&buffer, b"SIZE");
        assert_eq!(control.window_size(), Some((24, 80)));

        session.write_all(b"out").await.unwrap();
        let mut buffer = [0; 3];
        far_read.read_exact(&mut buffer).await.unwrap();
        assert_eq!(&buffer, b"out");

        drop(session);
        let mut rest = Vec::new();
        far_read.read_to_end(&mut rest).await.unwrap();
        assert_eq!(rest, Vec::new());
    }
}
