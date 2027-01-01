//! The Imperator server: loads a system's configuration, opens its
//! database, and serves callers over Telnet, RLogin, SSH, or a local console.

pub mod admin;
mod application;
mod binkp;
mod call;
mod chat;
mod event_actions;
mod journal;
mod login;
mod login_display;
mod menu;
mod mex;
mod operator;
mod schedule;
mod snoop;
mod ssh_auth;
mod transfer;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use admin::{AdminService, AdminState, ShutdownRequest};
use anyhow::{Context, Result, anyhow, bail};
use call::{Boundary, Call};
use event_actions::Runner;
use imp_admin::{AdminListener, Endpoint};
use imp_config::{
    Diagnostic, DisplayFileKeyword, MaxCtlSettings, Severity, SystemConfig, Transport, V4Settings,
    system_resolver,
};
use imp_core::syslog::Priority;
use imp_net::ssh::{self, SshServer};
use imp_net::{
    ConnectionInfo, Control, GateSettings, Observer, Server, ServerSettings, Session, SessionEvent,
    ShutdownSignal,
};
use imp_store::Database;
use imp_store::callers::{self, CallerFlags};
use imp_store::users::User;
use imp_term::{
    Capabilities, ColourDepth, Detection, Key, KeyDecoder, KeyReader, OutputCharset, ProbeOptions,
};
use login::{Login, LoginIo};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt as _, DuplexStream};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time;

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
    runner: Option<Runner>,
    mailer: Option<binkp::Listener>,
    journal: journal::Journal,
}

enum StartupMode {
    Foreground,
    Local,
    #[cfg(windows)]
    WindowsService,
}

impl StartupMode {
    fn bind_admin(&self, endpoint: &Endpoint) -> Result<AdminListener> {
        match self {
            #[cfg(windows)]
            Self::WindowsService => AdminListener::bind_windows_service(endpoint),
            Self::Foreground | Self::Local => AdminListener::bind(endpoint),
        }
        .with_context(|| format!("cannot bind admin endpoint {}", endpoint.address()))
    }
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
        Self::start_mode(system, StartupMode::Foreground).await
    }

    /// Starts the daemon for the Windows Service Control Manager, allowing
    /// elevated local administrators to use its admin pipe.
    ///
    /// # Errors
    ///
    /// Returns the same startup errors as [`Self::start`].
    #[cfg(windows)]
    pub async fn start_windows_service(system: &Path) -> Result<Self> {
        Self::start_mode(system, StartupMode::WindowsService).await
    }

    /// Opens one console call using the system database and admin endpoint,
    /// without binding any TCP listeners. `window_size` is (rows, columns).
    ///
    /// # Errors
    ///
    /// Returns an error if the system or database cannot be opened, or
    /// if the protected admin endpoint cannot be bound.
    pub async fn start_local(
        system: &Path,
        window_size: (u16, u16),
    ) -> Result<(Self, DuplexStream)> {
        let daemon = Self::start_mode(system, StartupMode::Local).await?;
        let terminal = daemon.server.open_local(window_size);
        Ok((daemon, terminal))
    }

    #[allow(clippy::too_many_lines)]
    async fn start_mode(system: &Path, mode: StartupMode) -> Result<Self> {
        let local = matches!(mode, StartupMode::Local);
        let (config, diagnostics) =
            SystemConfig::load(system).map_err(|error| diagnostic_error(&error))?;
        let settings = MaxCtlSettings::parse(&config).map_err(|error| diagnostic_error(&error))?;
        let resolver = system_resolver(&config, Some(&settings))
            .with_context(|| format!("cannot use {} as the system directory", system.display()))?;
        start_logging(&settings, &diagnostics, &resolver)?;
        let event_root = resolver.resolve(".")?;
        let v4 = &settings.v4;
        let proxy_allow = v4
            .proxy_allow
            .iter()
            .map(|entry| entry.parse())
            .collect::<Result<Vec<_>, _>>()
            .context("invalid Proxy Allow entry")?;
        let database_path = resolver
            .resolve(&v4.database_path)
            .with_context(|| format!("invalid Path Database {:?}", v4.database_path))?;
        let database = open_database(database_path).await?;
        let mailer = if let Some(address) = v4.binkp.listen.filter(|_| !local) {
            Some(
                binkp::Listener::bind(address, resolver.clone(), &config, v4, database.clone())
                    .await?,
            )
        } else {
            None
        };
        let system_root = config.entry.parent().unwrap_or(&config.entry);
        #[cfg(unix)]
        let admin_endpoint =
            resolve_admin_endpoint(system_root, v4.admin_socket.as_deref(), &resolver)?;
        #[cfg(windows)]
        let admin_endpoint = resolve_admin_endpoint(system_root, v4.admin_socket.as_deref())?;
        let admin_listener = mode.bind_admin(&admin_endpoint)?;
        database
            .write_async(|tx| callers::clear_sessions(tx))
            .await?;

        let ssh = if local {
            None
        } else {
            ssh_server(v4, &resolver, &database)?
        };

        let name: Arc<str> = Arc::from(settings.system.name.as_deref().unwrap_or("Imperator"));
        let login =
            Arc::new(Login::new(&config, &settings, resolver.clone(), database.clone()).await?);
        let mailer = mailer.map(|listener| {
            binkp::Listener::configure(listener, &login, settings.system.name.as_deref())
        });
        let event_login = Arc::clone(&login);
        let console = (Arc::clone(&login.chat), login.log_path.clone());
        let ssh = ssh.map(|ssh| ssh.with_file_transfers(login.menus.is_enabled()));
        let journal = login.journal.clone();
        let observed = journal.clone();
        let server = Server::new(
            ServerSettings {
                nodes: if local { 1 } else { v4.nodes },
                idle_timeout: v4.idle_timeout,
                gate: GateSettings::from_config(v4)
                    .context("invalid Ban Deny or Ban Allow entry")?,
                proxy_allow: proxy_allow.clone(),
                ssh,
                observer: Observer::new(move |event| observed.network(event)),
                ..ServerSettings::default()
            },
            Arc::new(move |session| run_session(Arc::clone(&name), Arc::clone(&login), session)),
        );

        let mut listeners = Vec::new();
        let mut accept_tasks = vec![expire_bans(&server)];
        for &(transport, address) in v4.listeners.iter().filter(|_| !local) {
            let Some(address) = address else { continue };
            let listener = imp_net::listen::bind(address).with_context(|| {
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
        if !local && listeners.is_empty() && mailer.is_none() {
            bail!("no listeners are enabled; add a Listen or Binkp Listen line to max.ctl");
        }
        let runner = Runner::start(
            event_login,
            resolver,
            event_root,
            config.entry,
            settings.system.task,
        );
        let (shutdown_tx, admin_shutdown) = watch::channel(None);
        let admin_state = Arc::new(
            AdminState::new(server.clone(), listeners.clone(), shutdown_tx)
                .with_console(console.0, console.1),
        );
        let admin = AdminService::start(admin_listener, &admin_endpoint, admin_state);
        Ok(Self {
            server,
            listeners,
            accept_tasks,
            admin,
            admin_shutdown,
            database,
            runner,
            mailer: mailer
                .map(|listener| binkp::Listener::start(listener, proxy_allow, journal.clone())),
            journal,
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

    /// The separately bound FTN mailer address, if enabled.
    #[must_use]
    pub fn binkp_address(&self) -> Option<SocketAddr> {
        self.mailer.as_ref().map(binkp::Listener::address)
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
        if let Some(runner) = &self.runner {
            runner.stop();
        }
        if let Some(mailer) = self.mailer {
            mailer.stop().await;
        }
        self.admin.stop().await;
        let closed = self.server.shutdown(message, grace).await;
        if closed != 0
            && let Err(error) = self
                .database
                .write_async(|tx| callers::clear_sessions(tx))
                .await
        {
            tracing::error!(%error, "could not clear presence records after forced shutdown");
        }
        for task in self.accept_tasks {
            let _ = task.await;
        }
        if let Some(runner) = self.runner {
            runner.join().await;
        }
        self.journal.flush().await;
        closed
    }
}

/// Ends temporary bans on time, so their expiry reaches the system log.
fn expire_bans(server: &Server) -> JoinHandle<()> {
    let gate = Arc::clone(server.gate());
    let mut shutdown = server.shutdown_signal();
    tokio::spawn(async move {
        let mut tick = time::interval(Duration::from_secs(1));
        loop {
            tokio::select! {
                _ = shutdown.wait() => break,
                _ = tick.tick() => gate.expire(time::Instant::now()),
            }
        }
    })
}

#[cfg(unix)]
fn resolve_admin_endpoint(
    system_root: &Path,
    configured: Option<&str>,
    resolver: &imp_paths::SysPath,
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

/// Opens any `Debug Log` first so it also records the configuration diagnostics.
fn start_logging(
    settings: &MaxCtlSettings,
    diagnostics: &[Diagnostic],
    resolver: &imp_paths::SysPath,
) -> Result<()> {
    if let Some(log) = &settings.v4.debug_log {
        let path = resolver
            .resolve(&log.path)
            .with_context(|| format!("invalid Debug Log path {:?}", log.path))?;
        if imp_core::telemetry::log_to_file(&path, &log.filter)
            .with_context(|| format!("cannot start Debug Log {}", path.display()))?
        {
            tracing::info!(path = %path.display(), filter = %log.filter, "debug log enabled");
        }
    }
    diagnostics
        .iter()
        .chain(&settings.diagnostics)
        .for_each(log_diagnostic);
    Ok(())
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

fn ssh_server(
    settings: &V4Settings,
    resolver: &imp_paths::SysPath,
    database: &Database,
) -> Result<Option<SshServer>> {
    if settings.listener(Transport::Ssh).is_none() {
        return Ok(None);
    }
    let key = settings
        .ssh_host_key
        .as_deref()
        .context("Listen SSH requires SSH HostKey")?;
    let path = resolver
        .resolve(key)
        .with_context(|| format!("invalid SSH HostKey {key:?}"))?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let (key, generated) = ssh::load_or_generate_host_key(&path)
        .with_context(|| format!("cannot load the SSH host key {}", path.display()))?;
    if generated {
        tracing::info!(path = %path.display(), "generated an SSH host key");
    }
    let mut keys = vec![key];
    if let Some(key) = &settings.ssh_ecdsa_host_key {
        let path = resolver
            .resolve(key)
            .with_context(|| format!("invalid SSH ECDSAHostKey {key:?}"))?;
        let (key, _) = ssh::load_or_generate_ecdsa_host_key(&path)
            .with_context(|| format!("cannot load the SSH ECDSA host key {}", path.display()))?;
        keys.push(key);
    }
    let accounts = ssh_auth::SshAccounts::new(database.clone(), settings.ssh_guest.clone());
    Ok(Some(SshServer::with_host_keys(keys, Arc::new(accounts))))
}

/// The display name of a transport.
#[must_use]
pub const fn transport_name(transport: Transport) -> &'static str {
    match transport {
        Transport::Telnet => "Telnet",
        Transport::RLogin => "RLogin",
        Transport::Ssh => "SSH",
        Transport::Local => "Local",
    }
}

enum Ending {
    Key,
    Logoff,
    Idle,
    LogonTimeout,
    Kick,
    Shutdown(String),
    Hangup,
    Limit(Boundary),
    Expired,
}

impl Ending {
    const fn description(&self) -> &'static str {
        match self {
            Self::Key => "session closed",
            Self::Logoff => "caller logged off",
            Self::Idle => "idle timeout",
            Self::LogonTimeout => "login time expired",
            Self::Kick => "disconnected by the SysOp",
            Self::Shutdown(_) => "system shutdown",
            Self::Hangup => "connection lost",
            Self::Limit(Boundary::Event) => "scheduled event due",
            Self::Limit(_) => "time limit reached",
            Self::Expired => "subscription expired",
        }
    }

    const fn caller_flags(&self) -> CallerFlags {
        match self {
            Self::Hangup => CallerFlags::LOST_CARRIER,
            Self::Kick => CallerFlags::EJECTED,
            Self::Limit(_) | Self::Idle => CallerFlags::TIME_LIMIT,
            Self::Expired => CallerFlags::EXPIRED,
            _ => CallerFlags::NONE,
        }
    }
}

#[allow(clippy::too_many_lines)]
async fn run_session(name: Arc<str>, login: Arc<Login>, mut session: Session) {
    let admission = match login.limits.schedule.admit() {
        Ok(Some(admission)) => admission,
        Ok(None) => {
            deny_during_event(&login, &mut session).await;
            return;
        }
        Err(error) => {
            tracing::error!(%error, "could not check scheduled event admission");
            login.journal.log(
                Priority::Critical,
                format!(
                    "Connection refused: could not check events [node {}]",
                    session.node.node()
                ),
            );
            return;
        }
    };
    if session.connection.info.ssh_file.is_some() {
        let node = session.node.node();
        if let Err(error) =
            menu::run_ssh_files(Arc::clone(&login), session, admission.deadline).await
        {
            tracing::warn!(%error, "SSH file session failed");
            login.journal.log(
                Priority::Critical,
                format!("SSH file session failed: {error} [node {node}]"),
            );
        }
        return;
    }
    let Session {
        mut connection,
        node,
        idle_timeout,
        mut shutdown,
        gate,
        events,
    } = session;
    let info = connection.connect_info();
    let transport = connection.info.transport;
    let mut session_log = journal::SessionLog::new(
        login.journal.clone(),
        node.node(),
        transport,
        connection.info.peer.ip(),
    );
    let (mut reader, mut writer) = tokio::io::split(&mut connection.stream);
    let options = ProbeOptions {
        rip: login.displays.check_rip,
        ..ProbeOptions::default()
    };
    let event_timeout = async {
        if let Some(deadline) = admission.deadline {
            time::sleep_until(deadline).await;
        } else {
            std::future::pending::<()>().await;
        }
    };
    tokio::pin!(event_timeout);
    let local = transport == Transport::Local;
    let detection = if local {
        Detection {
            capabilities: Capabilities {
                ansi: true,
                utf8: Some(true),
                colour_depth: ColourDepth::Classic16,
                screen_size: info.window_size,
                ..Capabilities::default()
            },
            replies: Vec::new(),
            other_input: Vec::new(),
        }
    } else {
        let result = tokio::select! {
            biased;
            () = &mut event_timeout => {
                session_log.ending = "scheduled event due";
                return;
            }
            result = imp_term::detect(&mut reader, &mut writer, &info, &options) => result,
        };
        match result {
            Ok(detection) => detection,
            Err(error) => {
                tracing::debug!(%error, "terminal detection ended");
                session_log.ending = "terminal detection failed";
                return;
            }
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
    let (broadcast_tx, broadcasts) = mpsc::channel(32);
    let tap = Arc::new(snoop::Tap::default());
    tap.format(charset, capabilities.video_mode());
    let mut io = LoginIo {
        mex: mex::State::new(node.node(), admission.deadline),
        keys,
        writer: snoop::Writer {
            inner: writer,
            tap: Arc::clone(&tap),
            control: connection.control.clone(),
        },
        rip_assets_sent: std::collections::HashSet::new(),
        detected: capabilities.clone(),
        caps: capabilities,
        charset,
        local,
        transport: connection.info.transport,
        peer,
        idle_timeout,
        language: 0,
        control: Some(connection.control.clone()),
        broadcasts,
        snoop: tap,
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
        if !io.show(&login, DisplayFileKeyword::Logo, None).await {
            io.write(logo(&name, node.node(), transport, &io.caps).as_bytes())
                .await?;
        }
        io.write(b"\r\n").await?;
        login
            .authenticate(&mut io, peer, &gate, connection.info.remote_user.as_ref())
            .await
    };
    let authenticated = tokio::select! {
        () = &mut event_timeout => Err(Ending::Limit(Boundary::Event)),
        result = start => match result {
            Ok(Some(user)) => Ok(user),
            Ok(None) => Err(Ending::Key),
            Err(error) => {
                tracing::debug!(%error, "initial display ended");
                Err(Ending::Hangup)
            }
        },
        () = time::sleep(login.time_limit) => Err(Ending::LogonTimeout),
        () = connection.control.idle(idle_timeout) => Err(Ending::Idle),
        message = shutdown.wait() => Err(Ending::Shutdown(message)),
    };
    let (ending, caller) = match authenticated {
        Err(ending) => (ending, None),
        Ok(user) => match login
            .limits
            .begin(&login.database, user.id, admission.deadline)
            .await
        {
            Ok(Some(mut call)) => {
                let mut online = Online {
                    connection: &connection.info,
                    node: node.node(),
                    control: &connection.control,
                    idle_timeout,
                    shutdown,
                    events,
                    broadcast_tx,
                    session_log: &mut session_log,
                };
                let ending = match run_call(&login, &mut io, &mut call, &mut online).await {
                    Ok(ending) => ending,
                    Err(error) => {
                        tracing::warn!(user = user.id, %error, "authenticated session ended with an error");
                        session_log.failure("Session ended with an error");
                        Ending::Hangup
                    }
                };
                if let Err(error) = call.finish(&login.database, ending.caller_flags()).await {
                    tracing::error!(user = user.id, %error, "could not save call accounting");
                    session_log.failure("Could not save call accounting");
                }
                (ending, Some(call.user.clone()))
            }
            Ok(None) => {
                tracing::info!(
                    user = user.id,
                    node = node.node(),
                    transport = transport_name(transport),
                    %peer,
                    "account unavailable or already online"
                );
                session_log.failure(&format!(
                    "Login refused for {}: unavailable or already online",
                    user.name
                ));
                let _ = time::timeout(
                    Duration::from_secs(2),
                    io.write(b"\r\nThis account is unavailable or already online.\r\n"),
                )
                .await;
                (Ending::Key, None)
            }
            Err(error) => {
                tracing::error!(user = user.id, %error, "could not evaluate call limits");
                session_log.failure(&format!(
                    "Login failed for {}: could not evaluate call limits",
                    user.name
                ));
                (Ending::Hangup, None)
            }
        },
    };
    session_log.ending = ending.description();
    let result = time::timeout(
        Duration::from_secs(2),
        farewell(&login, &mut io, ending, caller.as_ref()),
    )
    .await;
    if let Err(error) = result
        .context("farewell timed out")
        .and_then(std::convert::identity)
    {
        tracing::debug!(%error, "could not complete farewell");
    }
}

async fn deny_during_event(login: &Login, session: &mut Session) {
    tracing::info!("caller admission blocked by scheduled event");
    let info = &session.connection.info;
    login.journal.log(
        Priority::Important,
        format!(
            "Connection refused: scheduled event [{}]",
            login::attempt_context(session.node.node(), info.transport, info.peer.ip())
        ),
    );
    if session.connection.info.ssh_file.is_some() {
        return;
    }
    let result = time::timeout(Duration::from_secs(2), async {
        let notice = login.displays.text(
            imp_display::language::StringId::ScheduledEventClosed,
            &[],
            b"\r\nThe system is closed for a scheduled event. Please call back later.\r\n",
            &Capabilities::default(),
            OutputCharset::Cp437,
        )?;
        session.connection.stream.write_all(&notice).await?;
        Ok::<_, anyhow::Error>(())
    })
    .await;
    if let Err(error) = result
        .context("event notice timed out")
        .and_then(std::convert::identity)
    {
        tracing::debug!(%error, "could not send scheduled event notice");
    }
}

async fn farewell<R, W>(
    login: &Login,
    io: &mut LoginIo<R, W>,
    ending: Ending,
    user: Option<&User>,
) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    if matches!(ending, Ending::Logoff)
        && time::timeout(
            Duration::from_secs(1),
            io.show(login, DisplayFileKeyword::ByeBye, user),
        )
        .await
        .is_err()
    {
        tracing::debug!("goodbye display timed out");
    }
    let farewell = match ending {
        Ending::Hangup => return Ok(()),
        Ending::Key | Ending::Logoff => "Goodbye!".to_owned(),
        Ending::Idle => "You have been idle too long. Goodbye!".to_owned(),
        Ending::LogonTimeout => "Login time has expired. Goodbye!".to_owned(),
        Ending::Kick => "You have been disconnected by the SysOp.".to_owned(),
        Ending::Limit(Boundary::Event) => {
            if io.caps.rip.is_some() {
                io.write(imp_term::rip::RIP_RESET.as_bytes()).await?;
            }
            return io
                .prompt(
                    &login.displays,
                    imp_display::language::StringId::ScheduledEventDue,
                    &[],
                    b"\r\nA scheduled event is due. Goodbye!\r\n",
                )
                .await;
        }
        Ending::Limit(_) => "Your call time limit has been reached. Goodbye!".to_owned(),
        Ending::Expired => "Your account subscription has expired. Goodbye!".to_owned(),
        Ending::Shutdown(message) => message,
    };
    if io.caps.rip.is_some() {
        io.write(imp_term::rip::RIP_RESET.as_bytes()).await?;
    }
    io.write(format!("\r\n\r\n{farewell}\r\n").as_bytes())
        .await?;
    Ok(())
}

struct Online<'a> {
    connection: &'a ConnectionInfo,
    node: u16,
    control: &'a Control,
    idle_timeout: Duration,
    shutdown: ShutdownSignal,
    events: mpsc::UnboundedReceiver<SessionEvent>,
    broadcast_tx: mpsc::Sender<String>,
    session_log: &'a mut journal::SessionLog,
}

async fn run_call<R, W>(
    login: &Login,
    io: &mut LoginIo<R, W>,
    call: &mut Call<'_>,
    online: &mut Online<'_>,
) -> Result<Ending>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    if call.already_expired() && !call.expire(&login.database).await? {
        return Ok(Ending::Expired);
    }
    let (deadline, boundary) = call.boundary()?;
    if boundary == Boundary::Event && deadline <= time::Instant::now() {
        return Ok(Ending::Limit(boundary));
    }
    if boundary == Boundary::Time && deadline <= call.started {
        let _ = time::timeout(Duration::from_secs(2), async {
            io.show(login, DisplayFileKeyword::DayLimit, Some(&call.user))
                .await;
            io.write(b"\r\nYour daily call allowance has been reached.\r\n")
                .await
        })
        .await;
        return Ok(Ending::Limit(boundary));
    }
    call.admit(
        &login.database,
        online.connection,
        online.node,
        login.aliases,
    )
    .await?;
    online.session_log.login(call.display_name(login.aliases));
    io.mex.authenticated = Some(call.user.id);
    io.mex.time = Some(Arc::clone(&call.time));
    io.mex.deadline = Some(deadline);
    let presence = login.chat.join(
        online.node,
        &call.user,
        login.aliases,
        chat::Activity::Menu,
        deadline,
    );
    tracing::info!(
        user = call.user.id,
        node = online.node,
        transport = transport_name(online.connection.transport),
        peer = %online.connection.peer.ip(),
        "caller authenticated"
    );
    let (operator, mut commands) = operator::Handle::new();
    presence.enable_console(Arc::clone(&io.snoop), operator);
    tokio::select! {
        biased;
        message = online.shutdown.wait() => Ok(Ending::Shutdown(message)),
        () = online.control.idle(online.idle_timeout) => Ok(Ending::Idle),
        ending = handle_admin(&mut online.events, &online.broadcast_tx) => Ok(ending),
        ending = wait_online(login, io, call, deadline, online.node, &presence, &mut commands) => ending,
    }
}

async fn handle_admin(
    events: &mut mpsc::UnboundedReceiver<SessionEvent>,
    broadcasts: &mpsc::Sender<String>,
) -> Ending {
    while let Some(event) = events.recv().await {
        match event {
            SessionEvent::Kick => return Ending::Kick,
            SessionEvent::Broadcast(message) => {
                if let Err(error) = broadcasts.try_send(message) {
                    tracing::warn!(%error, "could not queue broadcast for caller");
                }
            }
        }
    }
    Ending::Hangup
}

#[expect(
    clippy::too_many_lines,
    reason = "single owner of the authenticated prompt and input"
)]
async fn wait_online<R, W>(
    login: &Login,
    io: &mut LoginIo<R, W>,
    call: &mut Call<'_>,
    deadline: time::Instant,
    node: u16,
    presence: &chat::Presence<'_>,
    commands: &mut mpsc::Receiver<operator::Request>,
) -> Result<Ending>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let mut menu = login.menus.session(&call.user);
    if let Some(menu) = &mut menu {
        menu.set_node(node);
        menu.set_call_activity(call.activity());
    }
    if let Ok(result) = time::timeout_at(deadline, welcome(login, io, &call.user)).await {
        result?;
    }
    mex::reload(login, io, &mut call.user).await?;
    if io.mex.logoff {
        return Ok(Ending::Logoff);
    }
    let mut warned = false;
    let mut confirming = false;
    loop {
        let (deadline, _) = call.boundary()?;
        io.mex.deadline = Some(deadline);
        presence.update(
            &call.user,
            menu.as_ref()
                .map_or(chat::Activity::Menu, menu::Session::chat_activity),
            deadline,
        );
        if let Some(menu) = &mut menu
            && let Ok(result) =
                time::timeout_at(deadline, menu.show(login, io, &call.user, deadline)).await
        {
            result?;
        }
        mex::reload(login, io, &mut call.user).await?;
        if io.mex.logoff {
            return Ok(Ending::Logoff);
        }
        let (deadline, boundary) = call.boundary()?;
        io.mex.deadline = Some(deadline);
        let warning = deadline
            .checked_sub(Duration::from_mins(5))
            .unwrap_or(call.started);
        tokio::select! {
            biased;
            () = time::sleep_until(deadline) => {
                if boundary != Boundary::Subscription {
                    return Ok(Ending::Limit(boundary));
                }
                if !call.expire(&login.database).await? {
                    return Ok(Ending::Expired);
                }
                let (next_deadline, _) = call.boundary()?;
                if let Ok(result) = time::timeout_at(next_deadline, io.write(
                    b"\r\nYour subscription has expired. Your call allowance may have changed.\r\n"
                )).await {
                    result?;
                }
                warned = false;
            }
            () = time::sleep_until(warning), if !warned => {
                warned = true;
                if let Ok(result) = time::timeout_at(deadline, show_time_warning(login, io, &call.user, boundary)).await {
                    result?;
                }
            }
            Some(request) = commands.recv() => {
                if matches!(request.action, operator::Action::Control(imp_admin::NodeAction::Time { .. })) {
                    warned = false;
                }
                if let Some(ending) = apply_operator(login, io, call, presence, &mut menu, request).await? {
                    return Ok(ending);
                }
            }
            caller = presence.page_notice(), if menu.is_some() => {
                if let Ok(result) = time::timeout_at(deadline, menu::chat::page_notice(login, io, &caller)).await {
                    result?;
                }
                if let Some(menu) = &mut menu {
                    menu.refresh();
                }
            }
            Some(message) = io.broadcasts.recv() => {
                if let Ok(result) = time::timeout_at(deadline, async {
                    menu::show_broadcast(io, &message).await?;
                    if confirming { logoff_prompt(login, io, false).await?; }
                    Ok::<_, anyhow::Error>(())
                }).await {
                    result?;
                }
                if let Some(menu) = &mut menu {
                    menu.refresh();
                }
            }
            read = next_online_key(menu.as_ref(), &mut io.keys, &io.snoop) => {
                let key = match read {
                    Ok(key) => key,
                    Err(error) => {
                        tracing::debug!(%error, "caller input ended");
                        return Ok(Ending::Hangup);
                    }
                };
                if let Some(menu) = &mut menu {
                    if let Ok(result) = time::timeout_at(
                        deadline, menu.accept(login, io, &mut call.user, key)
                    ).await {
                        match result {
                            Ok(true) => return Ok(Ending::Logoff),
                            Ok(false) => {}
                            Err(error) => return match error.downcast::<menu::ProgramEndedCall>() {
                                Ok(menu::ProgramEndedCall::Idle) => Ok(Ending::Idle),
                                Ok(menu::ProgramEndedCall::Hangup) => Ok(Ending::Hangup),
                                Err(error) => Err(error),
                            },
                        }
                    }
                    continue;
                }
                if let Ok(result) = time::timeout_at(deadline, poll_logoff(login, io, &mut confirming, key)).await
                    && result? {
                    return Ok(Ending::Logoff);
                }
            }
        }
    }
}

async fn apply_operator<R, W>(
    login: &Login,
    io: &mut LoginIo<R, W>,
    call: &mut Call<'_>,
    presence: &chat::Presence<'_>,
    menu: &mut Option<menu::Session<'_>>,
    request: operator::Request,
) -> Result<Option<Ending>>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    use imp_admin::NodeAction;
    use operator::Action;
    if request.response.is_closed() {
        return Ok(None);
    }
    if matches!(
        request.action,
        Action::Control(NodeAction::Privilege { .. })
    ) && menu.is_none()
    {
        let _ = request.response.send(Err("caller has no menu".into()));
        return Ok(None);
    }
    let Some(request) = request
        .authorize(&login.database, presence.node(), call.user.id)
        .await
    else {
        return Ok(None);
    };
    match request.action {
        Action::Control(NodeAction::Kick | NodeAction::Lockout) => {
            let _ = request.response.send(Ok(()));
            return Ok(Some(Ending::Kick));
        }
        Action::Control(NodeAction::Time { minutes }) => call.adjust_time(minutes),
        Action::Control(NodeAction::Privilege { level }) => {
            if let Some(menu) = menu {
                menu.set_operator_level(level);
            }
        }
        Action::Chat(peer) => {
            let _ = request.response.send(Ok(()));
            if let Some(menu) = menu {
                menu.reset_yell_quota();
            }
            let (deadline, _) = call.boundary()?;
            presence.update(&call.user, chat::Activity::Chat, deadline);
            if let Ok(result) =
                time::timeout_at(deadline, menu::chat::operator_chat(login, io, peer)).await
            {
                result?;
            }
            if let Some(menu) = menu {
                menu.refresh();
            }
            return Ok(None);
        }
    }
    let _ = request.response.send(Ok(()));
    Ok(None)
}

async fn poll_logoff<R, W>(
    login: &Login,
    io: &mut LoginIo<R, W>,
    confirming: &mut bool,
    key: Key,
) -> Result<bool>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    match (*confirming, key) {
        (true, Key::Char('y' | 'Y')) => return Ok(true),
        (true, Key::Enter | Key::Escape | Key::Char('n' | 'N')) | (false, _) => {
            logoff_prompt(login, io, *confirming).await?;
            *confirming = !*confirming;
        }
        (true, _) => {}
    }
    Ok(false)
}

async fn next_online_key<R: AsyncRead + Unpin>(
    menu: Option<&menu::Session<'_>>,
    keys: &mut KeyReader<R>,
    snoop: &snoop::Tap,
) -> std::result::Result<Key, imp_term::TerminalError> {
    if let Some(key) = menu.and_then(menu::Session::queued) {
        Ok(key)
    } else {
        let key = keys.read_key().await?;
        snoop.key(key);
        Ok(key)
    }
}

async fn logoff_prompt<R, W>(login: &Login, io: &mut LoginIo<R, W>, confirming: bool) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    if confirming {
        signed_in(login, io).await
    } else {
        io.prompt(
            &login.displays,
            imp_display::language::StringId::ConfirmLogoff,
            &[],
            b"\r\nLog off now? [y/N] ",
        )
        .await
    }
}

async fn welcome<R, W>(login: &Login, io: &mut LoginIo<R, W>, user: &User) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    io.apply_terminal(user).await?;
    io.show(login, DisplayFileKeyword::Welcome, Some(user))
        .await;
    if login.menus.is_enabled() {
        Ok(())
    } else {
        signed_in(login, io).await
    }
}

async fn signed_in<R, W>(login: &Login, io: &mut LoginIo<R, W>) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    io.prompt(
        &login.displays,
        imp_display::language::StringId::SignedIn,
        &[],
        b"\r\nSigned in. Press any key to log off.\r\n",
    )
    .await
}

async fn show_time_warning<R, W>(
    login: &Login,
    io: &mut LoginIo<R, W>,
    user: &User,
    boundary: Boundary,
) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    if boundary == Boundary::Event {
        return io
            .prompt(
                &login.displays,
                imp_display::language::StringId::ScheduledEventWarning,
                &[],
                b"\r\nA scheduled event will end this call within five minutes.\r\n",
            )
            .await;
    }
    if !io
        .show(login, DisplayFileKeyword::TimeWarn, Some(user))
        .await
    {
        io.write(b"\r\nYour remaining call time is under five minutes.\r\n")
            .await?;
    }
    Ok(())
}

fn logo(name: &str, node: u16, transport: Transport, capabilities: &Capabilities) -> String {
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
        "\r\n{title}Imperator {version}{reset}\r\n{name}\r\n\r\n\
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
        let capabilities = Capabilities::default();
        let text = logo("Test BBS", 3, Transport::RLogin, &capabilities);
        assert!(text.contains("Imperator"));
        assert!(text.contains("Test BBS"));
        assert!(text.contains("node 3, connected by RLogin"));
        assert!(text.contains("Terminal: TTY."));
        assert!(!text.contains('\x1b'));
    }
}
