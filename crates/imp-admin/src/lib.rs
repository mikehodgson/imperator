//! Versioned local administration messages and length-prefixed framing.
//!
//! The transport is a Unix domain socket on Unix and a named pipe on
//! Windows. Access is restricted by local operating-system permissions.

use std::io;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

mod config;
mod transport;

pub use config::configured_endpoint;
pub use transport::{AdminListener, AdminStream, Endpoint, connect};

/// Current wire-protocol version.
pub const PROTOCOL_VERSION: u16 = 1;
/// Largest encoded message accepted by either side.
pub const MAX_FRAME_SIZE: usize = 1024 * 1024;

/// One versioned protocol frame.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "body", rename_all = "snake_case")]
pub enum Message {
    /// A client request.
    Request(Request),
    /// A response to one request.
    Response(Response),
    /// An asynchronous event for a subscribed client.
    Event(EventMessage),
}

/// A client command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    /// Protocol version.
    pub version: u16,
    /// Correlates this request and its response.
    pub id: u64,
    /// Operation to perform.
    pub command: Command,
}

/// Supported administrative operations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum Command {
    /// Get server uptime, listener addresses, and node totals.
    Status,
    /// List currently allocated nodes.
    Nodes,
    /// Get the most recent system log lines.
    LogTail,
    /// Get a page of system log lines older than the supplied byte offset.
    LogPage {
        /// Exclusive byte offset; `None` requests the newest page.
        before: Option<u64>,
    },
    /// Stream one authenticated terminal session on this connection.
    Snoop {
        /// Target node number.
        node: u16,
    },
    /// Change one live terminal call selected in snoop.
    Operate {
        /// Target node number.
        node: u16,
        /// Live call identity from the snoop subscription response.
        session: u64,
        /// Action to apply at a safe prompt.
        action: NodeAction,
    },
    /// Open an operator chat connection.
    OperatorChat {
        /// Node to chat with.
        node: u16,
        /// Live call identity from the snoop subscription response.
        session: u64,
    },
    /// Answer a pending sysop page on a dedicated operator chat connection.
    AcceptPage {
        /// Target node number.
        node: u16,
        /// Pending page identity from the node snapshot.
        page: u64,
    },
    /// Submit a line on an operator chat connection.
    ChatLine {
        /// Line of text.
        text: String,
    },
    /// Send a message to every active session.
    Broadcast {
        /// Message displayed to connected callers.
        message: String,
    },
    /// Disconnect one node.
    Kick {
        /// Node number to disconnect.
        node: u16,
    },
    /// Reload the system configuration.
    Reload,
    /// Gracefully stop the server.
    Shutdown {
        /// Message shown to callers.
        message: String,
        /// Maximum time to let sessions finish.
        grace_seconds: u64,
    },
    /// Subscribe to server control events.
    Subscribe,
}

/// One response to a request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Response {
    /// Protocol version.
    pub version: u16,
    /// Request identifier being answered.
    pub id: u64,
    /// Result, or a human-readable error.
    pub result: Result<Reply, String>,
}

/// Successful operation result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", content = "body", rename_all = "snake_case")]
pub enum Reply {
    /// Server status snapshot.
    Status(Status),
    /// Current active nodes.
    Nodes(Vec<Node>),
    /// Recent system log lines, oldest first; `None` when logging is disabled.
    LogTail(Option<Vec<String>>),
    /// A bounded page of system log lines, oldest first; `None` when logging is disabled.
    LogPage(Option<SystemLogPage>),
    /// Snoop is attached to one specific call, not the next user of the node.
    Snooping {
        /// Live call identity.
        session: u64,
    },
    /// Operation was accepted.
    Accepted {
        /// Human-readable confirmation.
        message: String,
    },
    /// The event subscription is active.
    Subscribed,
}

/// One bounded page of the configured system log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemLogPage {
    /// Log entries in chronological order.
    pub lines: Vec<String>,
    /// Byte offset to use when requesting the preceding page.
    pub before: Option<u64>,
}

/// Server status snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    /// Server package version.
    pub version: String,
    /// Seconds since process start.
    pub uptime_seconds: u64,
    /// Configured number of nodes.
    pub node_capacity: usize,
    /// Number of active callers.
    pub nodes_in_use: usize,
    /// Active network listeners as `Transport address` strings.
    pub listeners: Vec<String>,
}

/// Public information about one active node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Node {
    /// One-based node number.
    pub number: u16,
    /// Transport name.
    pub transport: String,
    /// Remote address.
    pub peer: String,
    /// Seconds since the node was allocated.
    pub connected_seconds: u64,
    /// Caller name (or system alias), when signed in.
    #[serde(default)]
    pub user: Option<String>,
    /// Caller location.
    #[serde(default)]
    pub location: Option<String>,
    /// Current activity.
    #[serde(default)]
    pub activity: Option<String>,
    /// Remaining call time in seconds.
    #[serde(default)]
    pub remaining_seconds: Option<u64>,
    /// Pending sysop page identity, if the caller is still waiting for an answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sysop_page: Option<u64>,
}

/// An event sent after a client subscribes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventMessage {
    /// Protocol version.
    pub version: u16,
    /// The subscription request ID.
    pub subscription_id: u64,
    /// Monotonically increasing sequence number for this server process.
    pub sequence: u64,
    /// Event details.
    pub event: Event,
}

/// Events visible to local administration clients.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// A caller's line on an operator chat connection.
    OperatorLine {
        /// Caller text.
        text: String,
    },
    /// Terminal data from the node selected with `snoop`.
    Snoop(SnoopData),
    /// Frames were dropped because the console could not keep up.
    SnoopLagged {
        /// Number of dropped frames.
        dropped: u64,
    },
    /// A broadcast was sent.
    Broadcast {
        /// The broadcast text.
        message: String,
        /// Number of sessions it was sent to.
        recipients: usize,
    },
    /// A node was disconnected.
    NodeKicked {
        /// Disconnected node number.
        node: u16,
    },
    /// A reload was requested.
    ReloadRequested,
    /// Server shutdown was requested.
    Shutdown {
        /// Caller-facing shutdown message.
        message: String,
    },
}

/// Operator controls scoped to one live call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum NodeAction {
    /// Disconnect the active call.
    Kick,
    /// Disable the caller's account and disconnect the call.
    Lockout,
    /// Adjust the current call allowance without changing account credits.
    Time {
        /// Signed number of minutes to add.
        minutes: i16,
    },
    /// Set a temporary menu privilege, or restore the account's level.
    Privilege {
        /// Temporary level.
        level: Option<u16>,
    },
}

/// One bounded piece of a snooped session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "direction", rename_all = "snake_case")]
pub enum SnoopData {
    /// Bytes written to the caller.
    Output {
        /// Terminal bytes.
        bytes: Vec<u8>,
        /// Whether the caller uses UTF-8 rather than CP437.
        utf8: bool,
        /// Whether the caller uses AVATAR control sequences.
        avatar: bool,
    },
    /// A decoded key at a public prompt.
    Key {
        /// Readable key label; never a password key.
        label: String,
    },
}

/// Reads one length-prefixed JSON message.
///
/// Returns `None` when the peer closes before sending a frame.
///
/// # Errors
///
/// Returns `InvalidData` for an oversized or malformed frame, and propagates
/// transport errors.
pub async fn read_frame<R>(reader: &mut R) -> io::Result<Option<Message>>
where
    R: AsyncRead + Unpin,
{
    let mut prefix = [0u8; 4];
    let first = reader.read(&mut prefix[..1]).await?;
    if first == 0 {
        return Ok(None);
    }
    reader.read_exact(&mut prefix[1..]).await?;
    let length = usize::try_from(u32::from_be_bytes(prefix))
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "frame length overflow"))?;
    if length == 0 || length > MAX_FRAME_SIZE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid admin frame length: {length}"),
        ));
    }
    let mut bytes = vec![0; length];
    reader.read_exact(&mut bytes).await?;
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

/// Writes one length-prefixed JSON message.
///
/// # Errors
///
/// Returns `InvalidData` if the encoded message exceeds the frame limit, and
/// propagates serialization and transport errors.
pub async fn write_frame<W>(writer: &mut W, message: &Message) -> io::Result<()>
where
    W: AsyncWrite + Unpin,
{
    let bytes = serde_json::to_vec(message)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if bytes.is_empty() || bytes.len() > MAX_FRAME_SIZE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid admin frame length: {}", bytes.len()),
        ));
    }
    let length = u32::try_from(bytes.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "frame length overflow"))?;
    writer.write_all(&length.to_be_bytes()).await?;
    writer.write_all(&bytes).await?;
    writer.flush().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::duplex;

    #[tokio::test]
    async fn framed_request_round_trips() {
        let expected = Message::Request(Request {
            version: PROTOCOL_VERSION,
            id: 17,
            command: Command::Broadcast {
                message: "Back in five".to_owned(),
            },
        });
        let (mut client, mut server) = duplex(1024);
        write_frame(&mut client, &expected).await.unwrap();
        assert_eq!(read_frame(&mut server).await.unwrap(), Some(expected));
    }

    #[tokio::test]
    async fn clean_eof_is_not_a_protocol_error() {
        let (client, mut server) = duplex(32);
        drop(client);
        assert_eq!(read_frame(&mut server).await.unwrap(), None);
    }

    #[tokio::test]
    async fn rejects_oversized_frame_before_allocating_its_payload() {
        let (mut client, mut server) = duplex(8);
        client
            .write_all(&(u32::try_from(MAX_FRAME_SIZE + 1).unwrap()).to_be_bytes())
            .await
            .unwrap();
        assert_eq!(
            read_frame(&mut server).await.unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[tokio::test]
    async fn rejects_truncated_frame() {
        let (mut client, mut server) = duplex(8);
        client.write_all(&[0, 0, 0, 5, b'{']).await.unwrap();
        drop(client);
        assert_eq!(
            read_frame(&mut server).await.unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
    }
}
