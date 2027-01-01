//! Connection lifecycle events, reported to whoever keeps the system log.
//!
//! No event carries a password, key, or other authentication material.

use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use crate::connection::Transport;
use crate::gate::Verdict;

/// Something that happened to a connection or to the admission gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetEvent {
    /// The gate refused a connection.
    Refused {
        /// The transport the caller used.
        transport: Transport,
        /// The caller's address.
        peer: SocketAddr,
        /// Why it was refused.
        verdict: Verdict,
    },
    /// A trusted proxy sent an unusable PROXY header.
    ProxyFailed {
        /// The transport the caller used.
        transport: Transport,
        /// The proxy's address.
        peer: SocketAddr,
        /// What went wrong.
        error: String,
    },
    /// The transport handshake failed.
    SetupFailed {
        /// The transport the caller used.
        transport: Transport,
        /// The caller's address.
        peer: SocketAddr,
        /// What went wrong.
        error: String,
    },
    /// Every node was in use.
    Busy {
        /// The transport the caller used.
        transport: Transport,
        /// The caller's address.
        peer: SocketAddr,
    },
    /// A caller was given a node.
    SessionStarted {
        /// The transport the caller used.
        transport: Transport,
        /// The caller's address.
        peer: SocketAddr,
        /// The node number.
        node: u16,
    },
    /// A session ended and freed its node.
    SessionEnded {
        /// The transport the caller used.
        transport: Transport,
        /// The caller's address.
        peer: SocketAddr,
        /// The node number.
        node: u16,
    },
    /// An SSH authentication attempt was decided.
    SshAuth {
        /// The caller's address.
        peer: SocketAddr,
        /// The user name the client sent, which is not trustworthy.
        user: String,
        /// `password`, `public key`, or `guest`.
        method: &'static str,
        /// Whether the attempt succeeded.
        accepted: bool,
    },
    /// An address was temporarily banned.
    Banned {
        /// The banned address.
        address: IpAddr,
        /// How long the ban lasts.
        duration: Duration,
    },
    /// A temporary ban expired or was lifted.
    BanEnded {
        /// The formerly banned address.
        address: IpAddr,
        /// Whether it ran out rather than being lifted.
        expired: bool,
    },
}

/// Receives every [`NetEvent`]. The default discards them.
#[derive(Clone, Default)]
pub struct Observer(Option<Arc<dyn Fn(NetEvent) + Send + Sync>>);

impl Observer {
    /// An observer calling `receive`, which must not block or call back
    /// into the server or gate.
    #[must_use]
    pub fn new(receive: impl Fn(NetEvent) + Send + Sync + 'static) -> Self {
        Self(Some(Arc::new(receive)))
    }

    pub(crate) fn notify(&self, event: NetEvent) {
        if let Some(receive) = &self.0 {
            receive(event);
        }
    }
}

impl fmt::Debug for Observer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Observer").finish_non_exhaustive()
    }
}
