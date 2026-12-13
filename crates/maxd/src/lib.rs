//! The Maximus v4 server: loads a system's configuration, opens its
//! database, and serves callers over Telnet, RLogin, and SSH.
//!
//! Until the login flow exists (M4), each caller gets a placeholder session
//! that shows the logo and waits for a key.

pub mod admin;
mod application;
mod login;
mod login_display;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use admin::{AdminService, AdminState, ShutdownRequest};
use anyhow::{Context, Result, anyhow, bail};
use login::{Login, LoginIo};
use max_admin::{AdminListener, Endpoint};
use max_config::{
    Diagnostic, DisplayFileKeyword, MaxCtlSettings, Severity, SystemConfig, Transport,
    system_resolver,
};
use max_net::ssh::{self, AllowGuests, SshServer};
use max_net::{GateSettings, Server, ServerSettings, Session};
use max_store::Database;
use max_term::{ColourDepth, Key, KeyDecoder, KeyReader, OutputCharset, ProbeOptions};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio::task::JoinHandle;

/// What sessions are told when the server shuts down.
pub const SHUTDOWN_MESSAGE: &str = "The system is shutting down. Please call back later.";

/// A running server.
#[derive(Debug)]
pub struct Daemon {
    server: Server,
    listeners: Vec<(Transport, SocketAddr)>,
    accept_tasks: Vec<JoinHandle<()>>,
    admin: AdminService,
    admin_shutdown: watch::Receiver<Option<ShutdownRequest>>,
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
        let (config, diagnostics) =
            SystemConfig::load(system).map_err(|error| diagnostic_error(&error))?;
        let settings = MaxCtlSettings::parse(&config).map_err(|error| diagnostic_error(&error))?;
        for diagnostic in diagnostics.iter().chain(&settings.diagnostics) {
            log_diagnostic(diagnostic);
        }
        let resolver = system_resolver(&config, Some(&settings))
            .with_context(|| format!("cannot use {} as the system directory", system.display()))?;
        let v4 = &settings.v4;

        let database_path = resolver
            .resolve(&v4.database_path)
            .with_context(|| format!("invalid Path Database {:?}", v4.database_path))?;
        let database = open_database(database_path).await?;
        let system_root = config.entry.parent().unwrap_or(&config.entry);
        #[cfg(unix)]
        let admin_endpoint =
            resolve_admin_endpoint(system_root, v4.admin_socket.as_deref(), &resolver)?;
        #[cfg(windows)]
        let admin_endpoint = resolve_admin_endpoint(system_root, v4.admin_socket.as_deref())?;
        let admin_listener = AdminListener::bind(&admin_endpoint)
            .with_context(|| format!("cannot bind admin endpoint {}", admin_endpoint.address()))?;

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
        let login = Arc::new(Login::new(&config, &settings, resolver, database.clone()).await?);
        let server = Server::new(
            ServerSettings {
                nodes: v4.nodes,
                idle_timeout: v4.idle_timeout,
                gate: GateSettings::from_config(v4)
                    .context("invalid Ban Deny or Ban Allow entry")?,
                ssh,
                ..ServerSettings::default()
            },
            Arc::new(move |session| run_session(Arc::clone(&name), Arc::clone(&login), session)),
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
        let (shutdown_tx, admin_shutdown) = watch::channel(None);
        let admin_state = Arc::new(AdminState::new(
            server.clone(),
            listeners.clone(),
            shutdown_tx,
        ));
        let admin = AdminService::start(admin_listener, &admin_endpoint, admin_state);
        Ok(Self {
            server,
            listeners,
            accept_tasks,
            admin,
            admin_shutdown,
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

    /// The local admin endpoint address or named-pipe name.
    #[must_use]
    pub fn admin_endpoint(&self) -> &str {
        self.admin.endpoint()
    }

    /// Completes when a local administrator requests a shutdown.
    pub async fn wait_for_admin_shutdown(&mut self) -> Option<ShutdownRequest> {
        match self.admin_shutdown.wait_for(Option::is_some).await {
            Ok(request) => request.clone(),
            Err(_) => None,
        }
    }

    /// Stops accepting callers, warns every session with `message`, waits
    /// up to `grace` for them to finish, and closes the rest. Returns the
    /// number of sessions that had to be closed.
    pub async fn shutdown(self, message: &str, grace: Duration) -> usize {
        self.admin.stop().await;
        let closed = self.server.shutdown(message, grace).await;
        for task in self.accept_tasks {
            let _ = task.await;
        }
        closed
    }
}

#[cfg(unix)]
fn resolve_admin_endpoint(
    system_root: &Path,
    configured: Option<&str>,
    resolver: &max_paths::SysPath,
) -> Result<Endpoint> {
    match configured {
        Some(path) => {
            let path = resolver
                .resolve(path)
                .with_context(|| format!("invalid Admin Socket {path:?}"))?;
            Ok(Endpoint::Unix(path))
        }
        None => Ok(Endpoint::for_system(system_root, None)?),
    }
}

#[cfg(windows)]
fn resolve_admin_endpoint(system_root: &Path, configured: Option<&str>) -> Result<Endpoint> {
    Ok(Endpoint::for_system(system_root, configured)?)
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
    LogonTimeout,
    Kick,
    Shutdown(String),
    Hangup,
}

#[allow(clippy::too_many_lines)]
async fn run_session(name: Arc<str>, login: Arc<Login>, session: Session) {
    let Session {
        mut connection,
        node,
        idle_timeout,
        mut shutdown,
        gate,
        mut events,
    } = session;
    let info = connection.connect_info();
    let transport = connection.info.transport;
    let (mut reader, mut writer) = tokio::io::split(&mut connection.stream);
    let options = ProbeOptions {
        rip: login.displays.check_rip,
        ..ProbeOptions::default()
    };
    let detection = match max_term::detect(&mut reader, &mut writer, &info, &options).await {
        Ok(detection) => detection,
        Err(error) => {
            tracing::debug!(%error, "terminal detection ended");
            return;
        }
    };
    let capabilities = detection.capabilities;
    let charset = if capabilities.utf8 == Some(true) {
        OutputCharset::Utf8
    } else {
        OutputCharset::Cp437
    };
    let mut decoder = KeyDecoder::new(charset);
    let mut pending = Vec::new();
    decoder.feed(&detection.other_input, &mut pending);
    let mut keys = KeyReader::new(reader, decoder);
    keys.push_front(pending);
    let peer = connection.info.peer.ip();
    let mut io = LoginIo {
        keys,
        writer,
        caps: capabilities,
        charset,
    };
    let start = async {
        if let Some(version) = io.caps.rip.take() {
            io.write(b"\r\nEnable RIP graphics? [Y/n] ").await?;
            loop {
                match io.keys.read_key().await? {
                    Key::Enter | Key::Char('y' | 'Y') => {
                        io.caps.rip = Some(version);
                        break;
                    }
                    Key::Char('n' | 'N') | Key::Escape => {
                        io.caps.rip = None;
                        break;
                    }
                    _ => {}
                }
            }
        }
        if !io
            .show(&login.displays, DisplayFileKeyword::Logo, None)
            .await
        {
            io.write(logo(&name, node.node(), transport, &io.caps).as_bytes())
                .await?;
        }
        io.write(b"\r\n").await?;
        let Some(user) = login.authenticate(&mut io, peer, &gate).await? else {
            return Ok(false);
        };
        io.apply_terminal(&user).await?;
        io.show(&login.displays, DisplayFileKeyword::Welcome, Some(&user))
            .await;
        tracing::info!(user = user.id, "caller authenticated");
        io.prompt(
            &login.displays,
            max_display::language::StringId::SignedIn,
            &[],
            b"\r\nSigned in. Press any key to disconnect.\r\n",
        )
        .await?;
        Ok::<_, anyhow::Error>(true)
    };
    let initial_ending = tokio::select! {
        result = start => match result {
            Ok(true) => None,
            Ok(false) => Some(Ending::Key),
            Err(error) => {
                tracing::debug!(%error, "initial display ended");
                Some(Ending::Hangup)
            }
        },
        () = tokio::time::sleep(login.time_limit) => Some(Ending::LogonTimeout),
        () = connection.control.idle(idle_timeout) => Some(Ending::Idle),
        message = shutdown.wait() => Some(Ending::Shutdown(message)),
    };
    let ending = if let Some(ending) = initial_ending {
        ending
    } else {
        loop {
            tokio::select! {
                read = io.keys.read_key() => break match read {
                    Err(_) => Ending::Hangup,
                    Ok(_) => Ending::Key,
                },
                () = connection.control.idle(idle_timeout) => break Ending::Idle,
                message = shutdown.wait() => break Ending::Shutdown(message),
                event = events.recv() => match event {
                    Some(max_net::SessionEvent::Broadcast(message)) => {
                        if io.write(format!("\r\n{message}\r\n").as_bytes()).await.is_err() {
                            break Ending::Hangup;
                        }
                    }
                    Some(max_net::SessionEvent::Kick) => break Ending::Kick,
                    None => break Ending::Hangup,
                }
            }
        }
    };
    let farewell = match ending {
        Ending::Hangup => return,
        Ending::Key => "Goodbye!".to_owned(),
        Ending::Idle => "You have been idle too long. Goodbye!".to_owned(),
        Ending::LogonTimeout => "Login time has expired. Goodbye!".to_owned(),
        Ending::Kick => "You have been disconnected by the SysOp.".to_owned(),
        Ending::Shutdown(message) => message,
    };
    if io.caps.rip.is_some()
        && let Err(error) = io.write(max_term::rip::RIP_RESET.as_bytes()).await
    {
        tracing::debug!(%error, "could not reset RIP at logoff");
        return;
    }
    if let Err(error) = io.write(format!("\r\n\r\n{farewell}\r\n").as_bytes()).await {
        tracing::debug!(%error, "could not write farewell");
    }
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
         Terminal: {terminal}.\r\n",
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
