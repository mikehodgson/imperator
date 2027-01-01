//! Queued system log entries for connection and session events.
//!
//! Queuing never blocks or waits, so entries can be recorded from network
//! callbacks and while a session is being torn down.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use imp_core::syslog::{Priority, SysLog};
use imp_net::{NetEvent, Transport, Verdict};
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;

use crate::login::attempt_context;
use crate::transport_name;

/// Longest client-supplied user name copied into the log.
const MAX_LOGGED_NAME: usize = 64;

enum Entry {
    Line(Priority, String),
    Flush(oneshot::Sender<()>),
}

/// A handle to the system log writer; does nothing without a `Log File`.
#[derive(Clone, Debug, Default)]
pub(crate) struct Journal(Option<mpsc::UnboundedSender<Entry>>);

impl Journal {
    pub(crate) fn start(log: Option<Arc<SysLog>>) -> Self {
        let Some(log) = log else {
            return Self::default();
        };
        let (sender, mut entries) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Some(entry) = entries.recv().await {
                match entry {
                    Entry::Line(priority, line) => {
                        let log = Arc::clone(&log);
                        match tokio::task::spawn_blocking(move || log.log(priority, &line)).await {
                            Ok(Ok(())) => {}
                            Ok(Err(error)) => {
                                tracing::error!(%error, "could not write the system log");
                            }
                            Err(error) => tracing::error!(%error, "system log worker failed"),
                        }
                    }
                    Entry::Flush(done) => {
                        let _ = done.send(());
                    }
                }
            }
        });
        Self(Some(sender))
    }

    pub(crate) fn log(&self, priority: Priority, line: String) {
        if let Some(sender) = &self.0 {
            let _ = sender.send(Entry::Line(priority, line));
        }
    }

    /// Waits until everything queued so far has been written.
    pub(crate) async fn flush(&self) {
        if let Some(sender) = &self.0 {
            let (done, wait) = oneshot::channel();
            if sender.send(Entry::Flush(done)).is_ok() {
                let _ = wait.await;
            }
        }
    }

    pub(crate) fn network(&self, event: NetEvent) {
        let (priority, line) = describe(event);
        self.log(priority, line);
    }
}

fn describe(event: NetEvent) -> (Priority, String) {
    let at = |transport, peer: SocketAddr| {
        format!(
            "[{}, {}]",
            transport_name(transport),
            peer.ip().to_canonical()
        )
    };
    let node_at = |node, transport, peer: SocketAddr| {
        format!(
            "[{}]",
            attempt_context(node, transport, peer.ip().to_canonical())
        )
    };
    match event {
        NetEvent::Refused {
            transport,
            peer,
            verdict,
        } => {
            let reason = match verdict {
                Verdict::Admit => "admitted",
                Verdict::Denied => "address not allowed",
                Verdict::Banned(_) => "address banned",
                Verdict::RateLimited => "too many connections",
            };
            (
                Priority::Detail,
                format!("Connection refused: {reason} {}", at(transport, peer)),
            )
        }
        NetEvent::ProxyFailed {
            transport,
            peer,
            error,
        } => (
            Priority::Critical,
            format!("PROXY header failed: {error} {}", at(transport, peer)),
        ),
        NetEvent::SetupFailed {
            transport,
            peer,
            error,
        } => (
            Priority::Detail,
            format!("Connection setup failed: {error} {}", at(transport, peer)),
        ),
        NetEvent::Busy { transport, peer } => (
            Priority::Important,
            format!("Connection refused: all nodes busy {}", at(transport, peer)),
        ),
        NetEvent::SessionStarted {
            transport,
            peer,
            node,
        } => (
            Priority::Detail,
            format!("Connection opened {}", node_at(node, transport, peer)),
        ),
        NetEvent::SessionEnded {
            transport,
            peer,
            node,
        } => (
            Priority::Detail,
            format!("Connection closed {}", node_at(node, transport, peer)),
        ),
        NetEvent::SshAuth {
            peer,
            user,
            method,
            accepted,
        } => describe_ssh_auth(peer, &user, method, accepted),
        NetEvent::Banned { address, duration } => (
            Priority::Important,
            format!("Banned {address} for {}s", duration.as_secs()),
        ),
        NetEvent::BanEnded { address, expired } => {
            let how = if expired { "expired" } else { "lifted" };
            (Priority::Important, format!("Ban on {address} {how}"))
        }
    }
}

fn describe_ssh_auth(
    peer: SocketAddr,
    user: &str,
    method: &str,
    accepted: bool,
) -> (Priority, String) {
    let user: String = user.chars().take(MAX_LOGGED_NAME).collect();
    // Clients routinely offer several keys, so a refused key is only detail.
    let (priority, outcome) = match (accepted, method) {
        (true, _) => (Priority::Detail, "accepted"),
        (false, "password") => (Priority::Critical, "rejected"),
        (false, _) => (Priority::Detail, "rejected"),
    };
    (
        priority,
        format!(
            "SSH {method} authentication {outcome} for {user:?} [SSH, {}]",
            peer.ip().to_canonical()
        ),
    )
}

/// Records how one session logged in and ended. The closing entry is written
/// on drop, so a session cancelled by a ban or shutdown still gets one.
pub(crate) struct SessionLog {
    journal: Journal,
    context: String,
    caller: Option<(String, Instant)>,
    pub(crate) ending: &'static str,
}

impl SessionLog {
    pub(crate) fn new(journal: Journal, node: u16, transport: Transport, peer: IpAddr) -> Self {
        Self {
            journal,
            context: attempt_context(node, transport, peer),
            caller: None,
            ending: "closed by the server",
        }
    }

    pub(crate) fn login(&mut self, name: &str) {
        self.journal.log(
            Priority::Important,
            format!("{name} logged in [{}]", self.context),
        );
        self.caller = Some((name.to_owned(), Instant::now()));
    }

    /// Records a failure during this session.
    pub(crate) fn failure(&self, message: &str) {
        self.journal
            .log(Priority::Critical, format!("{message} [{}]", self.context));
    }
}

impl Drop for SessionLog {
    fn drop(&mut self) {
        let Self {
            context, ending, ..
        } = self;
        match &self.caller {
            Some((name, since)) => self.journal.log(
                Priority::Important,
                format!(
                    "{name} logged off: {ending}, after {}s [{context}]",
                    since.elapsed().as_secs()
                ),
            ),
            None => self.journal.log(
                Priority::Detail,
                format!("Disconnected before login: {ending} [{context}]"),
            ),
        }
    }
}
