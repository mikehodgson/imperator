//! The Maximus v4 server: loads a system's configuration, opens its
//! database, and serves callers over Telnet, RLogin, and SSH.
//!
//! Until the login flow exists (M4), each caller gets a placeholder session
//! that shows the logo and waits for a key.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use max_config::{Diagnostic, MaxCtlSettings, Severity, SystemConfig, Transport, system_resolver};
use max_net::ssh::{self, AllowGuests, SshServer};
use max_net::{GateSettings, Server, ServerSettings, Session};
use max_store::Database;
use max_term::{ColourDepth, ProbeOptions};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

/// What sessions are told when the server shuts down.
pub const SHUTDOWN_MESSAGE: &str = "The system is shutting down. Please call back later.";

/// A running server.
#[derive(Debug)]
pub struct Daemon {
    server: Server,
    listeners: Vec<(Transport, SocketAddr)>,
    accept_tasks: Vec<JoinHandle<()>>,
    database: Database,
}

impl Daemon {
    /// Loads the system at `system` (a directory holding `max.ctl`, or the
    /// entry control file itself), opens its database, and starts the
    /// configured listeners.
    ///
    /// # Errors
    ///
    /// Returns an error if the configuration is invalid, the database or
    /// SSH host key cannot be opened, or a listener cannot be bound.
    pub async fn start(system: &Path) -> Result<Self> {
        let entry = if system.is_dir() {
            system.join("max.ctl")
        } else {
            system.to_path_buf()
        };
        let (config, diagnostics) =
            SystemConfig::load(&entry).map_err(|error| diagnostic_error(&error))?;
        let settings = MaxCtlSettings::parse(&config).map_err(|error| diagnostic_error(&error))?;
        for diagnostic in diagnostics.iter().chain(&settings.diagnostics) {
            log_diagnostic(diagnostic);
        }
        let resolver = system_resolver(&config, Some(&settings))
            .with_context(|| format!("cannot use {} as the system directory", entry.display()))?;
        let v4 = &settings.v4;

        let database_path = resolver
            .resolve(&v4.database_path)
            .with_context(|| format!("invalid Path Database {:?}", v4.database_path))?;
        let database = open_database(database_path).await?;

        let ssh = match v4.listener(Transport::Ssh) {
            Some(_) => {
                let key = v4
                    .ssh_host_key
                    .as_deref()
                    .ok_or_else(|| anyhow!("Listen SSH requires SSH HostKey"))?;
                let path = resolver
                    .resolve(key)
                    .with_context(|| format!("invalid SSH HostKey {key:?}"))?;
                Some(ssh_server(&path)?)
            }
            None => None,
        };

        let name: Arc<str> = settings.system.name.as_deref().unwrap_or("Maximus").into();
        let server = Server::new(
            ServerSettings {
                nodes: v4.nodes,
                idle_timeout: v4.idle_timeout,
                gate: GateSettings::from_config(v4)
                    .context("invalid Ban Deny or Ban Allow entry")?,
                ssh,
                ..ServerSettings::default()
            },
            Arc::new(move |session| placeholder(Arc::clone(&name), session)),
        );

        let mut listeners = Vec::new();
        let mut accept_tasks = Vec::new();
        for &(transport, address) in &v4.listeners {
            let Some(address) = address else { continue };
            let listener = TcpListener::bind(address).await.with_context(|| {
                format!(
                    "cannot listen for {} on {address}",
                    transport_name(transport)
                )
            })?;
            let address = listener.local_addr()?;
            tracing::info!(transport = %transport_name(transport), %address, "listening");
            accept_tasks.push(server.serve(transport, listener)?);
            listeners.push((transport, address));
        }
        if listeners.is_empty() {
            bail!("no listeners are enabled; add a Listen line to max.ctl");
        }
        Ok(Self {
            server,
            listeners,
            accept_tasks,
            database,
        })
    }

    /// The bound listener addresses.
    #[must_use]
    pub fn listeners(&self) -> &[(Transport, SocketAddr)] {
        &self.listeners
    }

    /// The bound address for `transport`, if it is enabled.
    #[must_use]
    pub fn address(&self, transport: Transport) -> Option<SocketAddr> {
        self.listeners
            .iter()
            .find(|(each, _)| *each == transport)
            .map(|&(_, address)| address)
    }

    /// The server.
    #[must_use]
    pub fn server(&self) -> &Server {
        &self.server
    }

    /// The system database.
    #[must_use]
    pub fn database(&self) -> &Database {
        &self.database
    }

    /// Stops accepting callers, warns every session with `message`, waits
    /// up to `grace` for them to finish, and closes the rest. Returns the
    /// number of sessions that had to be closed.
    pub async fn shutdown(self, message: &str, grace: Duration) -> usize {
        let closed = self.server.shutdown(message, grace).await;
        for task in self.accept_tasks {
            let _ = task.await;
        }
        closed
    }
}

/// Completes when the process is asked to stop: Ctrl-C everywhere,
/// SIGTERM on Unix, and Ctrl-Break on Windows.
///
/// # Errors
///
/// Returns an error if the signal handlers cannot be installed.
pub async fn shutdown_requested() -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut terminate = signal(SignalKind::terminate())?;
        tokio::select! {
            result = tokio::signal::ctrl_c() => result,
            _ = terminate.recv() => Ok(()),
        }
    }
    #[cfg(windows)]
    {
        let mut ctrl_break = tokio::signal::windows::ctrl_break()?;
        tokio::select! {
            result = tokio::signal::ctrl_c() => result,
            _ = ctrl_break.recv() => Ok(()),
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        tokio::signal::ctrl_c().await
    }
}

fn diagnostic_error(diagnostic: &Diagnostic) -> anyhow::Error {
    anyhow!("{}: {}", diagnostic.location, diagnostic.message)
}

fn log_diagnostic(diagnostic: &Diagnostic) {
    let location = &diagnostic.location;
    let message = &diagnostic.message;
    match diagnostic.severity {
        Severity::Error => tracing::error!(%location, "{message}"),
        Severity::Warning => tracing::warn!(%location, "{message}"),
        Severity::Info => tracing::info!(%location, "{message}"),
    }
}

async fn open_database(path: PathBuf) -> Result<Database> {
    let shown = path.display().to_string();
    tokio::task::spawn_blocking(move || {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        Ok::<_, anyhow::Error>(Database::open(&path)?)
    })
    .await?
    .with_context(|| format!("cannot open the database {shown}"))
}

fn ssh_server(path: &Path) -> Result<SshServer> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let (key, generated) = ssh::load_or_generate_host_key(path)
        .with_context(|| format!("cannot load the SSH host key {}", path.display()))?;
    if generated {
        tracing::info!(path = %path.display(), "generated an SSH host key");
    }
    // Until accounts exist (M4), every SSH caller is a guest.
    Ok(SshServer::new(key, Arc::new(AllowGuests)))
}

/// The display name of a transport.
#[must_use]
pub const fn transport_name(transport: Transport) -> &'static str {
    match transport {
        Transport::Telnet => "Telnet",
        Transport::RLogin => "RLogin",
        Transport::Ssh => "SSH",
    }
}

enum Ending {
    Key,
    Idle,
    Shutdown(String),
    Hangup,
}

/// The placeholder session: the logo, then "press any key".
async fn placeholder(name: Arc<str>, session: Session) {
    let Session {
        mut connection,
        node,
        idle_timeout,
        mut shutdown,
        gate: _,
    } = session;
    let info = connection.connect_info();
    let transport = connection.info.transport;
    let (mut reader, mut writer) = tokio::io::split(&mut connection.stream);
    let Ok(detection) =
        max_term::detect(&mut reader, &mut writer, &info, &ProbeOptions::default()).await
    else {
        return;
    };
    let capabilities = &detection.capabilities;
    let logo = logo(&name, node.node(), transport, capabilities);
    if writer.write_all(logo.as_bytes()).await.is_err() {
        return;
    }

    let ending = if detection.other_input.is_empty() {
        let mut key = [0u8; 1];
        tokio::select! {
            read = reader.read(&mut key) => match read {
                Ok(0) | Err(_) => Ending::Hangup,
                Ok(_) => Ending::Key,
            },
            () = connection.control.idle(idle_timeout) => Ending::Idle,
            message = shutdown.wait() => Ending::Shutdown(message),
        }
    } else {
        Ending::Key
    };
    let farewell = match ending {
        Ending::Hangup => return,
        Ending::Key => "Goodbye!".to_owned(),
        Ending::Idle => "You have been idle too long. Goodbye!".to_owned(),
        Ending::Shutdown(message) => message,
    };
    let _ = writer
        .write_all(format!("\r\n\r\n{farewell}\r\n").as_bytes())
        .await;
    let _ = writer.flush().await;
}

fn logo(
    name: &str,
    node: u16,
    transport: Transport,
    capabilities: &max_term::Capabilities,
) -> String {
    let (title, reset) = if capabilities.ansi {
        ("\x1b[0;1;36m", "\x1b[0m")
    } else {
        ("", "")
    };
    let colours = match capabilities.colour_depth {
        ColourDepth::Classic16 => "16 colours",
        ColourDepth::Indexed256 => "256 colours",
        ColourDepth::TrueColor => "true colour",
    };
    let terminal = if capabilities.rip.is_some() {
        format!("RIPscrip, {colours}")
    } else if capabilities.ansi {
        format!("ANSI, {colours}")
    } else {
        "TTY".to_owned()
    };
    format!(
        "\r\n{title}Maximus v4 {version}{reset}\r\n{name}\r\n\r\n\
         You are on node {node}, connected by {transport}.\r\n\
         Terminal: {terminal}.\r\n\r\n\
         Press any key to disconnect.",
        version = env!("CARGO_PKG_VERSION"),
        transport = transport_name(transport),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logo_names_the_node_and_transport() {
        let capabilities = max_term::Capabilities::default();
        let text = logo("Test BBS", 3, Transport::RLogin, &capabilities);
        assert!(text.contains("Test BBS"));
        assert!(text.contains("node 3, connected by RLogin"));
        assert!(text.contains("Terminal: TTY."));
        assert!(!text.contains('\x1b'));
    }
}
