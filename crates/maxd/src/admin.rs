//! Local administration endpoint and command dispatch.

use std::io::{self, Read, Seek, SeekFrom};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use max_admin::{
    AdminListener, AdminStream, Command, Endpoint, Event, EventMessage, Message, Node,
    PROTOCOL_VERSION, Reply, Request, Response, Status, read_frame, write_frame,
};
use max_config::Transport;
use max_net::Server;
use tokio::io::AsyncReadExt;
use tokio::sync::{broadcast, watch};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::Instant;

/// A shutdown requested by a local administrator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShutdownRequest {
    /// Message shown to active callers.
    pub message: String,
    /// Maximum time to let sessions finish.
    pub grace: Duration,
}

/// Shared state used by admin request handlers.
pub struct AdminState {
    server: Server,
    listeners: Vec<(Transport, SocketAddr)>,
    started: Instant,
    shutdown: watch::Sender<Option<ShutdownRequest>>,
    events: broadcast::Sender<EventMessage>,
    sequence: AtomicU64,
    chat: Arc<crate::chat::ChatHub>,
    log_path: Option<PathBuf>,
}

impl AdminState {
    /// Creates admin state for a running daemon.
    #[must_use]
    pub fn new(
        server: Server,
        listeners: Vec<(Transport, SocketAddr)>,
        shutdown: watch::Sender<Option<ShutdownRequest>>,
    ) -> Self {
        let (events, _) = broadcast::channel(128);
        Self {
            server,
            listeners,
            started: Instant::now(),
            shutdown,
            events,
            sequence: AtomicU64::new(0),
            chat: Arc::default(),
            log_path: None,
        }
    }

    pub(crate) fn with_console(
        mut self,
        chat: Arc<crate::chat::ChatHub>,
        log_path: Option<PathBuf>,
    ) -> Self {
        self.chat = chat;
        self.log_path = log_path;
        self
    }

    fn publish(&self, event: Event) {
        let sequence = self.sequence.fetch_add(1, Ordering::Relaxed) + 1;
        let _ = self.events.send(EventMessage {
            version: PROTOCOL_VERSION,
            subscription_id: 0,
            sequence,
            event,
        });
    }
}

/// The running local admin listener.
#[derive(Debug)]
pub struct AdminService {
    endpoint: String,
    stop: watch::Sender<bool>,
    task: Option<JoinHandle<()>>,
}

impl AdminService {
    /// Starts serving a previously bound local endpoint.
    pub fn start(mut listener: AdminListener, endpoint: &Endpoint, state: Arc<AdminState>) -> Self {
        let endpoint = endpoint.address();
        let (stop, mut stopped) = watch::channel(false);
        let task = tokio::spawn(async move {
            let mut clients = JoinSet::new();
            loop {
                tokio::select! {
                    accepted = listener.accept() => match accepted {
                        Ok(stream) => {
                            let state = Arc::clone(&state);
                            clients.spawn(async move {
                                if let Err(error) = serve_client(stream, state).await {
                                    tracing::debug!(%error, "admin client disconnected");
                                }
                            });
                        }
                        Err(error) => {
                            tracing::warn!(%error, "admin endpoint accept failed");
                            tokio::time::sleep(Duration::from_millis(100)).await;
                        }
                    },
                    Some(_) = clients.join_next(), if !clients.is_empty() => {},
                    changed = stopped.changed() => {
                        if changed.is_err() || *stopped.borrow() {
                            break;
                        }
                    }
                }
            }
            clients.abort_all();
            while clients.join_next().await.is_some() {}
        });
        tracing::info!(address = %endpoint, "admin endpoint ready");
        Self {
            endpoint,
            stop,
            task: Some(task),
        }
    }

    /// The bound local address or named-pipe name.
    #[must_use]
    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    /// Stops the admin endpoint and waits for its handlers to finish.
    pub async fn stop(mut self) {
        self.stop.send_replace(true);
        if let Some(task) = self.task.take()
            && let Err(error) = task.await
        {
            tracing::warn!(%error, "admin listener task failed");
        }
    }
}

impl Drop for AdminService {
    fn drop(&mut self) {
        self.stop.send_replace(true);
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

async fn serve_client(mut stream: AdminStream, state: Arc<AdminState>) -> io::Result<()> {
    let mut subscription: Option<broadcast::Receiver<EventMessage>> = None;
    let mut subscription_id = 0;
    loop {
        tokio::select! {
            result = read_frame(&mut stream) => {
                let Some(Message::Request(request)) = result? else {
                    return Ok(());
                };
                if request.version == PROTOCOL_VERSION {
                    match request.command {
                        Command::Snoop { node } => return stream_snoop(stream, &state, request.id, node).await,
                        Command::OperatorChat { node, session } => {
                            return stream_operator_chat(stream, &state, request.id, ChatTarget::Call { node, session }).await;
                        }
                        Command::AcceptPage { node, page } => {
                            return stream_operator_chat(stream, &state, request.id, ChatTarget::Page { node, page }).await;
                        }
                        _ => {}
                    }
                }
                let id = request.id;
                let (result, shutdown) = dispatch(request, &state, &mut subscription).await;
                if matches!(result, Ok(Reply::Subscribed)) {
                    subscription_id = id;
                }
                let response = Message::Response(Response {
                    version: PROTOCOL_VERSION,
                    id,
                    result,
                });
                write_frame(&mut stream, &response).await?;
                if let Some(shutdown) = shutdown {
                    state.shutdown.send_replace(Some(shutdown));
                }
            }
            event = receive_event(&mut subscription), if subscription.is_some() => {
                match event {
                    Ok(mut event) => {
                        event.version = PROTOCOL_VERSION;
                        event.subscription_id = subscription_id;
                        write_frame(&mut stream, &Message::Event(event)).await?;
                    }
                    Err(broadcast::error::RecvError::Lagged(missed)) => {
                        tracing::warn!(missed, "admin event subscriber fell behind");
                    }
                    Err(broadcast::error::RecvError::Closed) => return Ok(()),
                }
            }
        }
    }
}

async fn stream_snoop(
    mut stream: AdminStream,
    state: &AdminState,
    id: u64,
    node: u16,
) -> io::Result<()> {
    let tap = state.chat.snoop(node);
    write_frame(
        &mut stream,
        &Message::Response(Response {
            version: PROTOCOL_VERSION,
            id,
            result: if let Some((session, _)) = &tap {
                Ok(Reply::Snooping { session: *session })
            } else {
                Err(format!("node {node} has no signed-in terminal caller"))
            },
        }),
    )
    .await?;
    let Some((_, mut tap)) = tap else {
        return Ok(());
    };
    let (mut reader, mut writer) = tokio::io::split(stream);
    let mut input = [0];
    let mut sequence = 0;
    loop {
        let event = tokio::select! {
            read = reader.read(&mut input) => {
                if read? == 0 { return Ok(()); }
                return Err(io::Error::other("snoop streams do not accept requests"));
            }
            frame = tap.recv() => match frame {
                Ok(frame) => Event::Snoop((*frame).clone()),
                Err(broadcast::error::RecvError::Lagged(dropped)) => Event::SnoopLagged { dropped },
                Err(broadcast::error::RecvError::Closed) => return Ok(()),
            }
        };
        sequence += 1;
        write_frame(
            &mut writer,
            &Message::Event(EventMessage {
                version: PROTOCOL_VERSION,
                subscription_id: id,
                sequence,
                event,
            }),
        )
        .await?;
    }
}

fn operator_handle(
    state: &AdminState,
    node: u16,
    session: u64,
) -> Result<crate::operator::Handle, String> {
    state
        .chat
        .operator(node, session)
        .ok_or_else(|| format!("the selected call on node {node} has ended"))
}

enum ChatTarget {
    Call { node: u16, session: u64 },
    Page { node: u16, page: u64 },
}

async fn stream_operator_chat(
    mut stream: AdminStream,
    state: &AdminState,
    id: u64,
    target: ChatTarget,
) -> io::Result<()> {
    use crate::operator::{Action, Peer, submit};

    let (caller, mut admin) = Peer::pair();
    let connect = async {
        let action = Action::Chat(caller);
        match target {
            ChatTarget::Call { node, session } => {
                operator_handle(state, node, session)?.request(action).await
            }
            ChatTarget::Page { node, page } => {
                submit(action, |request| {
                    state.chat.answer_sysop_page(node, page, request)
                })
                .await
            }
        }
    };
    let mut unexpected = [0];
    let result = tokio::select! {
        result = connect => result.map(|()| Reply::Subscribed),
        read = stream.read(&mut unexpected) => {
            if read? == 0 { return Ok(()); }
            return Err(io::Error::other("wait for the chat response before sending chat lines"));
        }
    };
    let connected = result.is_ok();
    write_frame(
        &mut stream,
        &Message::Response(Response {
            version: PROTOCOL_VERSION,
            id,
            result,
        }),
    )
    .await?;
    if !connected {
        return Ok(());
    }
    let (mut reader, mut writer) = tokio::io::split(stream);
    let mut sequence = 0;
    loop {
        let request = read_frame(&mut reader);
        tokio::pin!(request);
        let message = loop {
            tokio::select! {
                result = &mut request => break result?,
                line = admin.receive.recv() => {
                    let Some(text) = line else { return Ok(()) };
                    sequence += 1;
                    write_frame(&mut writer, &Message::Event(EventMessage {
                        version: PROTOCOL_VERSION, subscription_id: id, sequence, event: Event::OperatorLine { text },
                    })).await?;
                }
            }
        };
        let Some(Message::Request(request)) = message else {
            return Ok(());
        };
        let result = match request.command {
            Command::ChatLine { text }
                if request.version == PROTOCOL_VERSION
                    && !text.trim().is_empty()
                    && text.chars().count() <= 256
                    && !text.chars().any(char::is_control) =>
            {
                admin
                    .send
                    .try_send(text)
                    .map(|()| Reply::Accepted {
                        message: "Line sent".into(),
                    })
                    .map_err(|error| error.to_string())
            }
            _ => Err("expected a non-empty chat line up to 256 characters".into()),
        };
        write_frame(
            &mut writer,
            &Message::Response(Response {
                version: PROTOCOL_VERSION,
                id: request.id,
                result,
            }),
        )
        .await?;
    }
}

async fn receive_event(
    subscription: &mut Option<broadcast::Receiver<EventMessage>>,
) -> Result<EventMessage, broadcast::error::RecvError> {
    match subscription {
        Some(receiver) => receiver.recv().await,
        None => std::future::pending().await,
    }
}

async fn dispatch(
    request: Request,
    state: &AdminState,
    subscription: &mut Option<broadcast::Receiver<EventMessage>>,
) -> (Result<Reply, String>, Option<ShutdownRequest>) {
    if request.version != PROTOCOL_VERSION {
        return (
            Err(format!(
                "unsupported admin protocol version {}; server supports {}",
                request.version, PROTOCOL_VERSION
            )),
            None,
        );
    }
    let mut shutdown = None;
    let result = match request.command {
        Command::Status => Ok(Reply::Status(status(state))),
        Command::Nodes => Ok(Reply::Nodes(nodes(state))),
        Command::LogTail => log_tail(state.log_path.clone()).await.map(Reply::LogTail),
        Command::Snoop { .. }
        | Command::OperatorChat { .. }
        | Command::AcceptPage { .. }
        | Command::ChatLine { .. } => Err("command requires a dedicated connection".to_owned()),
        Command::Operate {
            node,
            session,
            action,
        } => match operator_handle(state, node, session) {
            Ok(handle) => handle
                .request(crate::operator::Action::Control(action))
                .await
                .map(|()| Reply::Accepted {
                    message: format!("Action applied to node {node}"),
                }),
            Err(error) => Err(error),
        },
        Command::Broadcast { message } => {
            if message.trim().is_empty() {
                Err("broadcast message cannot be empty".to_owned())
            } else if message.len() > 1024 {
                Err("broadcast message cannot exceed 1024 bytes".to_owned())
            } else {
                let recipients = state.server.broadcast(&message);
                state.publish(Event::Broadcast {
                    message,
                    recipients,
                });
                Ok(Reply::Accepted {
                    message: format!("broadcast sent to {recipients} session(s)"),
                })
            }
        }
        Command::Kick { node } => {
            if state.server.kick(node) {
                state.publish(Event::NodeKicked { node });
                Ok(Reply::Accepted {
                    message: format!("node {node} disconnected"),
                })
            } else {
                Err(format!("node {node} is not active"))
            }
        }
        Command::Reload => {
            state.publish(Event::ReloadRequested);
            Ok(Reply::Accepted {
                message: "reload request recorded; restart maxd to apply configuration changes"
                    .to_owned(),
            })
        }
        Command::Shutdown {
            message,
            grace_seconds,
        } => {
            let message = if message.trim().is_empty() {
                "The system is shutting down.".to_owned()
            } else {
                message
            };
            if message.len() > 1024 {
                Err("shutdown message cannot exceed 1024 bytes".to_owned())
            } else {
                let request = ShutdownRequest {
                    message: message.clone(),
                    grace: Duration::from_secs(grace_seconds),
                };
                shutdown = Some(request);
                state.publish(Event::Shutdown { message });
                Ok(Reply::Accepted {
                    message: "shutdown requested".to_owned(),
                })
            }
        }
        Command::Subscribe => {
            *subscription = Some(state.events.subscribe());
            Ok(Reply::Subscribed)
        }
    };
    (result, shutdown)
}

fn status(state: &AdminState) -> Status {
    Status {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        uptime_seconds: state.started.elapsed().as_secs(),
        node_capacity: state.server.nodes().capacity(),
        nodes_in_use: state.server.nodes().in_use(),
        listeners: state
            .listeners
            .iter()
            .map(|(transport, address)| format!("{} {address}", crate::transport_name(*transport)))
            .collect(),
    }
}

fn nodes(state: &AdminState) -> Vec<Node> {
    let now = SystemTime::now();
    let mut callers = state.chat.status();
    state
        .server
        .nodes()
        .online()
        .into_iter()
        .map(|node| {
            let caller = callers.remove(&node.node);
            let activity =
                caller
                    .as_ref()
                    .map_or("Signing in", |(caller, _, _)| match caller.activity {
                        crate::chat::Activity::Menu => "At a menu",
                        crate::chat::Activity::Messages => "Message area",
                        crate::chat::Activity::Files => "File area",
                        crate::chat::Activity::Transfer => "SSH file transfer",
                        crate::chat::Activity::Chat => "In chat",
                    });
            let (user, location, remaining_seconds, sysop_page) =
                caller.map_or((None, None, None, None), |(caller, remaining, page)| {
                    (
                        Some(caller.name),
                        Some(caller.location),
                        Some(remaining),
                        page,
                    )
                });
            Node {
                number: node.node,
                transport: crate::transport_name(node.transport).to_owned(),
                peer: if node.transport == Transport::Local {
                    "-".into()
                } else {
                    node.peer.to_string()
                },
                connected_seconds: now.duration_since(node.since).unwrap_or_default().as_secs(),
                user,
                location,
                activity: Some(activity.to_owned()),
                remaining_seconds,
                sysop_page,
            }
        })
        .collect()
}

async fn log_tail(path: Option<PathBuf>) -> Result<Option<Vec<String>>, String> {
    let Some(path) = path else { return Ok(None) };
    tokio::task::spawn_blocking(move || read_tail(&path))
        .await
        .map_err(|error| error.to_string())?
        .map(Some)
        .map_err(|error| format!("cannot read system log: {error}"))
}

fn read_tail(path: &Path) -> io::Result<Vec<String>> {
    const LIMIT: u64 = 16 * 1024;
    let mut log = std::fs::File::open(path)?;
    let offset = log.metadata()?.len().saturating_sub(LIMIT);
    log.seek(SeekFrom::Start(offset))?;
    let mut bytes = Vec::new();
    log.take(LIMIT).read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    let text = if offset == 0 {
        &text
    } else {
        text.split_once('\n').map_or("", |(_, tail)| tail)
    };
    let mut tail: Vec<_> = text.lines().rev().take(40).map(str::to_owned).collect();
    tail.reverse();
    Ok(tail)
}

#[cfg(test)]
mod tests {
    use super::*;
    use max_admin::{Command, PROTOCOL_VERSION};
    use max_net::{ServerSettings, Session};
    use std::sync::Arc;
    use tokio::sync::watch;

    fn state() -> AdminState {
        let server = Server::new(
            ServerSettings::default(),
            Arc::new(|_session: Session| async {}),
        );
        let (shutdown, _) = watch::channel(None);
        AdminState::new(server, Vec::new(), shutdown)
    }

    #[tokio::test]
    async fn dispatch_rejects_unknown_protocol_versions() {
        let state = state();
        let mut subscription = None;
        let (result, shutdown) = dispatch(
            Request {
                version: PROTOCOL_VERSION + 1,
                id: 1,
                command: Command::Status,
            },
            &state,
            &mut subscription,
        )
        .await;
        assert!(
            result
                .unwrap_err()
                .contains("unsupported admin protocol version")
        );
        assert_eq!(shutdown, None);
    }

    #[test]
    fn status_reports_listener_and_node_counts() {
        let server = Server::new(
            ServerSettings {
                nodes: 7,
                ..ServerSettings::default()
            },
            Arc::new(|_session: Session| async {}),
        );
        let (shutdown, _) = watch::channel(None);
        let state = AdminState::new(
            server,
            vec![(Transport::Telnet, "127.0.0.1:2323".parse().unwrap())],
            shutdown,
        );
        let response = status(&state);
        assert_eq!(response.node_capacity, 7);
        assert_eq!(response.nodes_in_use, 0);
        assert_eq!(response.listeners, ["Telnet 127.0.0.1:2323"]);
    }
}
