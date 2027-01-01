//! Listeners and transports: Telnet, RLogin, and SSH (including SFTP/SCP), node allocation, rate
//! limits, and bans.
//!
//! Each transport turns an accepted socket into a [`Connection`]: a plain
//! duplex byte stream for the session plus what the transport learned (the
//! terminal type, window size, and any remote user name).

pub mod connection;
pub mod gate;
pub mod listen;
pub mod nodes;
pub mod observe;
pub mod proxy;
pub mod rlogin;
pub mod server;
pub mod ssh;
pub mod telnet;

pub use connection::{
    BinaryMode, Connection, ConnectionInfo, Control, RemoteUser, SshFileRequest, SshMethod,
    Transport,
};
pub use gate::{Gate, GateSettings, IpNet, Verdict};
pub use nodes::{NodeInfo, NodeLease, NodeManager};
pub use observe::{NetEvent, Observer};
pub use rlogin::RloginOptions;
pub use server::{Server, ServerSettings, Session, SessionEvent, SessionHandler, ShutdownSignal};
pub use ssh::{Authenticator, SshServer};
pub use telnet::TelnetOptions;
