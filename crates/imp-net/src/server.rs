//! The listener loop that joins the transports, the admission gate, and
//! node allocation, and hands each caller to a session handler.
//!
//! The [`Server`] tracks every connection it accepts, so a shutdown can
//! warn the sessions, wait a bounded time for them to finish, and then
//! close the rest (REQ-NET-10).

use std::collections::HashMap;
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::io::{AsyncWriteExt, DuplexStream};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, mpsc, watch};
use tokio::task::{AbortHandle, JoinHandle};
use tokio::time::Instant;

use crate::connection::{Connection, Transport};
use crate::gate::{Gate, GateSettings, IpNet, Verdict};
use crate::nodes::{NodeLease, NodeManager};
use crate::observe::{NetEvent, Observer};
use crate::rlogin::{self, RloginOptions};
use crate::ssh::SshServer;
use crate::telnet::{self, TelnetOptions};

/// What a caller sees when every node is in use.
pub const DEFAULT_BUSY_MESSAGE: &[u8] = b"\r\nAll lines are busy. Please try again later.\r\n";

/// How long the busy message may take to send.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// How long aborted sessions get to finish closing.
const ABORT_TIMEOUT: Duration = Duration::from_secs(2);

/// Server settings.
#[derive(Debug, Clone)]
pub struct ServerSettings {
    /// The number of nodes.
    pub nodes: usize,
    /// Disconnect callers idle for this long.
    pub idle_timeout: Duration,
    /// Admission settings.
    pub gate: GateSettings,
    /// Peers allowed to supply PROXY v2 headers.
    pub proxy_allow: Vec<IpNet>,
    /// Telnet settings.
    pub telnet: TelnetOptions,
    /// RLogin settings.
    pub rlogin: RloginOptions,
    /// SSH settings; required to serve SSH.
    pub ssh: Option<SshServer>,
    /// What a caller sees when every node is in use.
    pub busy_message: Vec<u8>,
    /// Receives connection and ban events.
    pub observer: Observer,
}

impl Default for ServerSettings {
    fn default() -> Self {
        Self {
            nodes: 32,
            idle_timeout: Duration::from_mins(15),
            gate: GateSettings::default(),
            proxy_allow: Vec::new(),
            telnet: TelnetOptions::default(),
            rlogin: RloginOptions::default(),
            ssh: None,
            busy_message: DEFAULT_BUSY_MESSAGE.to_vec(),
            observer: Observer::default(),
        }
    }
}

/// Tells sessions that the server is shutting down.
#[derive(Debug, Clone)]
pub struct ShutdownSignal(watch::Receiver<Option<String>>);

impl ShutdownSignal {
    /// The warning, if a shutdown has started.
    #[must_use]
    pub fn message(&self) -> Option<String> {
        self.0.borrow().clone()
    }

    /// Completes with the warning when a shutdown starts.
    pub async fn wait(&mut self) -> String {
        match self.0.wait_for(Option::is_some).await {
            Ok(message) => message.clone().unwrap_or_default(),
            Err(_) => String::new(),
        }
    }
}

/// A caller with a node, ready for the session.
#[derive(Debug)]
pub struct Session {
    /// The caller's connection.
    pub connection: Connection,
    /// The caller's node.
    pub node: NodeLease,
    /// Disconnect the caller after this much inactivity.
    pub idle_timeout: Duration,
    /// Notifies the session of a server shutdown.
    pub shutdown: ShutdownSignal,
    /// Admission state, for recording failed and successful logins.
    pub gate: Arc<Gate>,
    /// Messages sent by local administrators and a request to disconnect.
    pub events: mpsc::UnboundedReceiver<SessionEvent>,
}

impl Session {
    /// Completes once the caller has been idle for the idle timeout.
    pub async fn idle(&self) {
        self.connection.control.idle(self.idle_timeout).await;
    }
}

/// An event directed to an active session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionEvent {
    /// Display a message to the caller.
    Broadcast(String),
    /// Disconnect this caller.
    Kick,
}

/// A boxed session future.
pub type SessionFuture = Pin<Box<dyn Future<Output = ()> + Send>>;

/// Runs the session for each caller.
pub trait SessionHandler: Send + Sync + 'static {
    /// Runs a session until the caller leaves. Dropping the session's
    /// connection disconnects the caller and dropping its node frees it.
    fn run(&self, session: Session) -> SessionFuture;
}

impl<F, Fut> SessionHandler for F
where
    F: Fn(Session) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    fn run(&self, session: Session) -> SessionFuture {
        Box::pin(self(session))
    }
}

#[derive(Default)]
struct Tasks {
    running: Mutex<HashMap<u64, AbortHandle>>,
    next: AtomicU64,
    empty: Notify,
}

impl Tasks {
    fn lock(&self) -> MutexGuard<'_, HashMap<u64, AbortHandle>> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn spawn<F>(self: &Arc<Self>, future: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let guard = TaskGuard {
            tasks: Arc::clone(self),
            id,
        };
        // Holding the lock keeps a fast task from removing itself before
        // it has been added.
        let mut running = self.lock();
        let handle = tokio::spawn(async move {
            let _guard = guard;
            future.await;
        });
        running.insert(id, handle.abort_handle());
    }

    async fn wait_empty(&self) {
        loop {
            let notified = self.empty.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.lock().is_empty() {
                return;
            }
            notified.await;
        }
    }
}

struct TaskGuard {
    tasks: Arc<Tasks>,
    id: u64,
}

impl Drop for TaskGuard {
    fn drop(&mut self) {
        let mut running = self.tasks.lock();
        running.remove(&self.id);
        if running.is_empty() {
            self.tasks.empty.notify_waiters();
        }
    }
}

struct Inner {
    settings: ServerSettings,
    nodes: NodeManager,
    gate: Arc<Gate>,
    handler: Arc<dyn SessionHandler>,
    shutdown: watch::Sender<Option<String>>,
    tasks: Arc<Tasks>,
    sessions: Mutex<HashMap<u16, mpsc::UnboundedSender<SessionEvent>>>,
}

/// Accepts callers on any number of listeners.
#[derive(Clone)]
pub struct Server {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Server")
            .field("nodes", &self.inner.nodes)
            .finish_non_exhaustive()
    }
}

impl Server {
    /// A server that runs `handler` for each caller.
    #[must_use]
    pub fn new(mut settings: ServerSettings, handler: Arc<dyn SessionHandler>) -> Self {
        let (shutdown, _) = watch::channel(None);
        let gate =
            Arc::new(Gate::new(settings.gate.clone()).with_observer(settings.observer.clone()));
        if let Some(ssh) = settings.ssh.take() {
            settings.ssh = Some(ssh.with_gate(Arc::clone(&gate)));
        }
        Self {
            inner: Arc::new(Inner {
                nodes: NodeManager::new(settings.nodes),
                gate,
                settings,
                handler,
                shutdown,
                tasks: Arc::default(),
                sessions: Mutex::default(),
            }),
        }
    }

    /// The node table.
    #[must_use]
    pub fn nodes(&self) -> &NodeManager {
        &self.inner.nodes
    }

    /// The admission gate.
    #[must_use]
    pub fn gate(&self) -> &Arc<Gate> {
        &self.inner.gate
    }

    /// The number of connections being set up or in a session.
    #[must_use]
    pub fn active(&self) -> usize {
        self.inner.tasks.lock().len()
    }

    /// Sends `message` to every active session and returns the number of
    /// sessions that accepted it.
    pub fn broadcast(&self, message: &str) -> usize {
        let mut sessions = self
            .inner
            .sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mut recipients = 0;
        sessions.retain(|_, sender| {
            if sender
                .send(SessionEvent::Broadcast(message.to_owned()))
                .is_ok()
            {
                recipients += 1;
                true
            } else {
                false
            }
        });
        recipients
    }

    /// Requests that `node` be disconnected. Returns `false` if the node
    /// is not currently running a session.
    pub fn kick(&self, node: u16) -> bool {
        self.inner
            .sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&node)
            .is_some_and(|sender| sender.send(SessionEvent::Kick).is_ok())
    }

    /// A signal that fires when a shutdown starts.
    #[must_use]
    pub fn shutdown_signal(&self) -> ShutdownSignal {
        ShutdownSignal(self.inner.shutdown.subscribe())
    }

    /// Accepts `transport` callers on `listener` until a shutdown starts.
    ///
    /// # Errors
    ///
    /// Returns an error for a local transport or SSH without SSH settings.
    pub fn serve(
        &self,
        transport: Transport,
        listener: TcpListener,
    ) -> std::io::Result<JoinHandle<()>> {
        if transport == Transport::Ssh && self.inner.settings.ssh.is_none() {
            return Err(std::io::Error::other("SSH is not configured"));
        }
        if transport == Transport::Local {
            return Err(std::io::Error::other(
                "local nodes do not use a TCP listener",
            ));
        }
        let server = self.clone();
        let mut shutdown = self.shutdown_signal();
        Ok(tokio::spawn(async move {
            loop {
                let accepted = tokio::select! {
                    accepted = listener.accept() => accepted,
                    _ = shutdown.wait() => break,
                };
                match accepted {
                    Ok((stream, peer)) => {
                        server.admit(transport, stream, crate::listen::canonical(peer));
                    }
                    Err(error) => {
                        tracing::warn!(?transport, %error, "accept failed");
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                }
            }
        }))
    }

    /// Starts a console call and returns its terminal byte stream.
    pub fn open_local(&self, window_size: (u16, u16)) -> DuplexStream {
        let (connection, terminal) = Connection::local(window_size);
        let server = self.clone();
        self.inner.tasks.spawn(async move {
            server.run_connection(connection).await;
        });
        terminal
    }

    fn admit(&self, transport: Transport, mut stream: TcpStream, peer: SocketAddr) {
        let server = self.clone();
        if !self
            .inner
            .settings
            .proxy_allow
            .iter()
            .any(|net| net.contains(peer.ip()))
        {
            if self.permit(transport, peer) {
                self.inner.tasks.spawn(async move {
                    server.connect(transport, stream, peer, None).await;
                });
            }
            return;
        }
        self.inner.tasks.spawn(async move {
            let proxy =
                match crate::proxy::receive(&mut stream, peer, &server.inner.settings.proxy_allow)
                    .await
                {
                    Ok(proxy) => proxy,
                    Err(error) => {
                        tracing::warn!(?transport, %peer, %error, "PROXY header failed");
                        server.inner.gate.notify(NetEvent::ProxyFailed {
                            transport,
                            peer,
                            error: error.to_string(),
                        });
                        return;
                    }
                };
            let client = proxy.as_ref().and_then(|info| info.source).unwrap_or(peer);
            if server.permit(transport, client) {
                server.connect(transport, stream, client, proxy).await;
            }
        });
    }

    fn permit(&self, transport: Transport, peer: SocketAddr) -> bool {
        match self.inner.gate.check(peer.ip(), Instant::now()) {
            Verdict::Admit => {}
            verdict => {
                tracing::info!(?transport, %peer, ?verdict, "connection refused");
                self.inner.gate.notify(NetEvent::Refused {
                    transport,
                    peer,
                    verdict,
                });
                return false;
            }
        }
        tracing::info!(?transport, %peer, "connection");
        true
    }

    async fn connect(
        &self,
        transport: Transport,
        stream: TcpStream,
        peer: SocketAddr,
        proxy: Option<crate::proxy::ProxyInfo>,
    ) {
        let settings = &self.inner.settings;
        let connection = match transport {
            Transport::Telnet => telnet::accept(stream, peer, &settings.telnet).await,
            Transport::RLogin => rlogin::accept(stream, peer, &settings.rlogin).await,
            Transport::Ssh => match &settings.ssh {
                Some(ssh) => ssh.accept(stream, peer).await,
                None => return,
            },
            Transport::Local => return,
        };
        match connection {
            Ok(mut connection) => {
                connection.info.proxy = proxy;
                self.run_connection(connection).await;
            }
            Err(error) => {
                tracing::info!(?transport, %peer, %error, "connection setup failed");
                self.inner.gate.notify(NetEvent::SetupFailed {
                    transport,
                    peer,
                    error: error.to_string(),
                });
            }
        }
    }

    async fn run_connection(&self, mut connection: Connection) {
        let settings = &self.inner.settings;
        let Connection { info, .. } = &connection;
        let (transport, peer) = (info.transport, info.peer);
        let Some(node) = self.inner.nodes.allocate(transport, peer) else {
            tracing::info!(?transport, %peer, "all nodes busy");
            self.inner.gate.notify(NetEvent::Busy { transport, peer });
            if connection.info.ssh_file.is_some() {
                return;
            }
            let busy = async {
                connection.stream.write_all(&settings.busy_message).await?;
                connection.stream.shutdown().await
            };
            let _ = tokio::time::timeout(BUSY_TIMEOUT, busy).await;
            return;
        };
        tracing::info!(?transport, %peer, node = node.node(), "session start");
        let node_number = node.node();
        let (events_tx, events_rx) = mpsc::unbounded_channel();
        self.inner
            .sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(node_number, events_tx);
        self.inner.gate.notify(NetEvent::SessionStarted {
            transport,
            peer,
            node: node_number,
        });
        let _registration = SessionRegistration {
            sessions: &self.inner.sessions,
            gate: &self.inner.gate,
            transport,
            peer,
            node: node_number,
        };
        let session = Session {
            connection,
            node,
            idle_timeout: settings.idle_timeout,
            shutdown: self.shutdown_signal(),
            gate: Arc::clone(&self.inner.gate),
            events: events_rx,
        };
        let handler = self.inner.handler.run(session);
        tokio::select! {
            () = handler => {}
            () = self.inner.gate.wait_until_blocked(peer.ip()) => {
                tracing::info!(?transport, %peer, "disconnecting banned address");
            }
        }
        tracing::info!(?transport, %peer, "session end");
    }

    /// Shuts down: stops accepting callers, sends `message` to the
    /// sessions through their [`ShutdownSignal`], waits up to `grace` for
    /// them to finish, and then closes the rest. Returns the number of
    /// connections that had to be closed.
    pub async fn shutdown(&self, message: &str, grace: Duration) -> usize {
        self.inner.shutdown.send_replace(Some(message.to_owned()));
        if tokio::time::timeout(grace, self.inner.tasks.wait_empty())
            .await
            .is_ok()
        {
            return 0;
        }
        let aborted: Vec<AbortHandle> = self.inner.tasks.lock().values().cloned().collect();
        for handle in &aborted {
            handle.abort();
        }
        let _ = tokio::time::timeout(ABORT_TIMEOUT, self.inner.tasks.wait_empty()).await;
        aborted.len()
    }
}

struct SessionRegistration<'a> {
    sessions: &'a Mutex<HashMap<u16, mpsc::UnboundedSender<SessionEvent>>>,
    gate: &'a Gate,
    transport: Transport,
    peer: SocketAddr,
    node: u16,
}

impl Drop for SessionRegistration<'_> {
    fn drop(&mut self) {
        // Reported on drop so that sessions aborted by a shutdown are included.
        self.gate.notify(NetEvent::SessionEnded {
            transport: self.transport,
            peer: self.peer,
            node: self.node,
        });
        self.sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.node);
    }
}
