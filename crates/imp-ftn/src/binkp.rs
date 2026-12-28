//! Optional CRAM-MD5 binkp/1.1 client and server for the `BinkleyTerm` outbound.

mod spool;
mod transfer;
mod wire;

use std::{net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};

use hmac::{Hmac, KeyInit as _, Mac as _};
use imp_config::{
    AreaDefinitions, Diagnostic, SystemConfig, V4Settings, binkp::Peer, squish::SquishConfig,
};
use imp_core::{
    ftn_address::FtnAddress,
    syslog::{Priority, SysLog},
};
use imp_paths::SysPath;
use imp_store::Database;
use md5::Md5;
use tokio::{net::TcpStream, time::timeout};

use self::{
    spool::Queue,
    wire::{Frame, Reader, command},
};
use crate::jobs::{self, Jobs};

const MAX_FILE: u64 = 64 * 1024 * 1024;
const SESSION_LIMIT: Duration = Duration::from_mins(15);
const CRAM: &str = "CRAM-MD5-";

/// Mailer configuration, connection, or spool failure.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// An essential setting is missing or unusable.
    #[error("binkp configuration: {0}")]
    Config(&'static str),
    /// The peer did not satisfy the configured authentication policy.
    #[error("binkp peer authentication failed")]
    Authentication,
    /// The remote peer rejected the session.
    #[error("binkp peer rejected the session (command {0})")]
    Rejected(u8),
    /// An unexpected or invalid wire value.
    #[error("binkp protocol: {0}")]
    Protocol(&'static str),
    /// A local queue entry could not be processed.
    #[error("binkp spool {0:?}: {1}")]
    Spool(PathBuf, &'static str),
    /// An operation exceeded its deadline.
    #[error("binkp session timed out")]
    Timeout(#[from] tokio::time::error::Elapsed),
    /// A configured path could not be resolved.
    #[error(transparent)]
    Path(#[from] imp_paths::PathError),
    /// Loading the Squish configuration failed.
    #[error(transparent)]
    Squish(#[from] imp_config::squish::LoadError),
    /// The BBS area configuration could not be loaded.
    #[error("load mailer message areas: {0}")]
    Areas(Box<Diagnostic>),
    /// Automatic processing could not be configured.
    #[error("configure automatic mail processing: {0}")]
    Jobs(#[from] jobs::Error),
    /// The outbound queue operation failed.
    #[error(transparent)]
    Bso(#[from] crate::bso::Error),
    /// A filesystem or TCP operation failed.
    #[error(transparent)]
    Io(#[from] std::io::Error),
    /// A filesystem worker could not finish.
    #[error(transparent)]
    Task(#[from] tokio::task::JoinError),
}

/// Validated configuration shared by incoming and outgoing sessions.
#[derive(Debug, Clone)]
pub struct Mailer {
    site: Arc<Site>,
    log: Option<Arc<SysLog>>,
    system_name: Option<String>,
}

#[derive(Default)]
struct SessionReport {
    address: Option<FtnAddress>,
    system: Option<String>,
    authenticated: bool,
    secure: Option<bool>,
    sent_files: u64,
    sent_bytes: u64,
    received_files: u64,
    received_bytes: u64,
}

impl SessionReport {
    fn record_system_bytes(&mut self, value: &[u8]) {
        if let Ok(value) = wire::text(value) {
            self.record_system(value);
        }
    }

    fn record_system(&mut self, value: &str) {
        if let Some(name) = value.strip_prefix("SYS ") {
            self.system = Some(
                name.chars()
                    .filter(|ch| !ch.is_control())
                    .take(128)
                    .collect(),
            );
        }
    }
}

#[derive(Debug)]
struct Site {
    paths: SysPath,
    config: SquishConfig,
    inbound: PathBuf,
    inbox_index: usize,
    peers: Vec<Peer>,
    jobs: Option<Jobs>,
}

impl Mailer {
    /// Reads the Squish addresses and validates the BSO and inbound paths.
    ///
    /// # Errors
    ///
    /// Returns configuration, path, and file errors.
    pub fn load(
        paths: SysPath,
        control: &SystemConfig,
        settings: &V4Settings,
        db: Option<Database>,
    ) -> Result<Self, Error> {
        let binkp = &settings.binkp;
        let mut config =
            SquishConfig::load(&paths, binkp.squish.as_deref().unwrap_or("squish.cfg"))?;
        if config.addresses.is_empty() || binkp.peers.is_empty() || config.outbound.is_empty() {
            return Err(Error::Config(
                "configure Squish Address and Outbound plus at least one Binkp Peer",
            ));
        }
        let inbox_index = config
            .inbound
            .iter()
            .position(|dir| !dir.no_arc && !dir.no_pkt && !dir.no_echo)
            .ok_or(Error::Config(
                "configure an unrestricted Squish NetFile inbound",
            ))?;
        let inbound = paths.resolve(&config.inbound[inbox_index].path)?;
        match std::fs::metadata(&inbound) {
            Ok(metadata) if !metadata.is_dir() => {
                return Err(Error::Spool(inbound, "inbound must be a directory"));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        for base in &config.outbound {
            paths.resolve(&base.path)?;
        }
        let adrs = addresses(&config);
        wire::frame(Some(wire::ADR), adrs.as_bytes())?;
        let jobs = if binkp.auto_toss {
            let areas =
                AreaDefinitions::parse(control).map_err(|error| Error::Areas(Box::new(error)))?;
            let db = if let Some(db) = db {
                db
            } else {
                let path = paths.resolve(&settings.database_path)?;
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                Database::open(&path).map_err(jobs::Error::from)?
            };
            Some(Jobs::new(db, areas, settings.areafix.clone(), &mut config)?)
        } else {
            None
        };
        Ok(Self {
            site: Arc::new(Site {
                paths,
                config,
                inbound,
                inbox_index,
                peers: binkp.peers.clone(),
                jobs,
            }),
            log: None,
            system_name: None,
        })
    }

    /// Configures the system log and local system name for BinkP sessions.
    #[must_use]
    pub fn with_system_log(mut self, log: Option<Arc<SysLog>>, name: Option<String>) -> Self {
        self.log = log;
        self.system_name = name;
        self
    }

    /// Accepts one authenticated incoming call and exchanges queued mail.
    ///
    /// # Errors
    ///
    /// Returns errors on authentication, deadlines, protocol, or spool I/O.
    pub async fn accept(&self, stream: TcpStream) -> Result<(), Error> {
        let remote = stream.peer_addr()?;
        self.accept_from(stream, remote).await
    }

    /// Accepts an incoming call using the verified original remote address.
    ///
    /// # Errors
    ///
    /// Returns errors on authentication, deadlines, protocol, or spool I/O.
    pub async fn accept_from(&self, stream: TcpStream, remote: SocketAddr) -> Result<(), Error> {
        self.exchange(stream, None, remote).await
    }

    /// Makes a single outgoing call, even when the peer's local queue is empty.
    ///
    /// # Errors
    ///
    /// Returns an error if the peer or its endpoint is not configured, or the exchange fails.
    pub async fn poll(&self, address: &FtnAddress) -> Result<(), Error> {
        let peer = self
            .site
            .peers
            .iter()
            .find(|peer| peer.address.matches_aka(address))
            .ok_or(Error::Config("unknown Binkp Peer"))?;
        let endpoint = peer
            .endpoint
            .as_deref()
            .ok_or(Error::Config("Binkp Peer has no outbound endpoint"))?;
        let stream = match timeout(Duration::from_secs(30), TcpStream::connect(endpoint)).await {
            Ok(Ok(stream)) => stream,
            Ok(Err(error)) => {
                self.log_session(
                    Priority::Critical,
                    format!("BinkP outgoing connection failed endpoint={endpoint} ftn={address}: {error}"),
                )
                .await;
                return Err(error.into());
            }
            Err(error) => {
                self.log_session(
                    Priority::Critical,
                    format!("BinkP outgoing connection failed endpoint={endpoint} ftn={address}: {error}"),
                )
                .await;
                return Err(error.into());
            }
        };
        let remote = stream.peer_addr()?;
        self.exchange(stream, Some(peer), remote).await
    }

    async fn exchange(
        &self,
        stream: TcpStream,
        caller: Option<&Peer>,
        remote: SocketAddr,
    ) -> Result<(), Error> {
        let ip = remote.ip().to_canonical();
        let direction = if caller.is_some() {
            "outgoing"
        } else {
            "incoming"
        };
        let mut report = SessionReport {
            address: caller.map(|peer| peer.address.clone()),
            ..SessionReport::default()
        };
        let started_at = std::time::Instant::now();
        self.log_session(
            Priority::Important,
            format!("BinkP {direction} connection ip={ip}"),
        )
        .await;
        let mut started = false;
        let result = match timeout(
            SESSION_LIMIT,
            self.session(stream, caller, remote, &mut started, &mut report),
        )
        .await
        {
            Ok(result) => result,
            Err(error) => Err(error.into()),
        };
        let address = report
            .address
            .as_ref()
            .map_or_else(|| "unknown".to_owned(), ToString::to_string);
        let system = report.system.as_deref().unwrap_or("unknown");
        let security = match report.secure {
            Some(true) => "secure",
            Some(false) => "unsecured",
            None => "unknown",
        };
        let outcome = match &result {
            Ok(()) => "completed".to_owned(),
            Err(error) => format!("failed: {error}"),
        };
        self.log_session(
            if result.is_ok() { Priority::Important } else { Priority::Critical },
            format!(
                "BinkP {direction} {outcome} ip={ip} ftn={address} system={system:?} authenticated={} security={security} duration={}s sent={} files/{} bytes received={} files/{} bytes",
                report.authenticated, started_at.elapsed().as_secs(), report.sent_files,
                report.sent_bytes, report.received_files, report.received_bytes
            ),
        ).await;
        // Even a failed exchange may already have published complete inbound files.
        if started {
            self.run_mail_job(true).await;
        }
        result
    }

    async fn log_session(&self, priority: Priority, message: String) {
        if let Some(log) = self.log.clone() {
            match tokio::task::spawn_blocking(move || log.log(priority, &message)).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => tracing::error!(%error, "could not write BinkP system log"),
                Err(error) => tracing::error!(%error, "BinkP system log worker failed"),
            }
        }
    }

    async fn send_system_name(
        &self,
        output: &mut tokio::net::tcp::OwnedWriteHalf,
    ) -> Result<(), Error> {
        if let Some(name) = &self.system_name {
            let clean: String = name
                .chars()
                .filter(|ch| !ch.is_control())
                .take(128)
                .collect();
            command(output, wire::NUL, &format!("SYS {clean}")).await?;
        }
        Ok(())
    }

    async fn run_mail_job(&self, inbound: bool) {
        if self.site.jobs.is_none() {
            return;
        }
        let site = Arc::clone(&self.site);
        let runtime = tokio::runtime::Handle::current();
        let result = tokio::task::spawn_blocking(move || {
            let Some(jobs) = &site.jobs else {
                return Ok(());
            };
            if inbound {
                runtime.block_on(jobs.toss(
                    &site.paths,
                    &site.config,
                    Some(&site.config.inbound[site.inbox_index]),
                ))
            } else {
                runtime.block_on(jobs.scan(&site.paths, &site.config, true))
            }
        })
        .await;
        let job = if inbound { "toss" } else { "scan" };
        match result {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::error!(job, %error, "automatic FTN mail pass failed"),
            Err(error) => tracing::error!(job, %error, "automatic FTN mail worker failed"),
        }
    }

    async fn session(
        &self,
        stream: TcpStream,
        caller: Option<&Peer>,
        remote: SocketAddr,
        started: &mut bool,
        report: &mut SessionReport,
    ) -> Result<(), Error> {
        let remote = SocketAddr::new(remote.ip().to_canonical(), remote.port());
        tracing::debug!(%remote, outgoing = caller.is_some(), "binkp session opened");
        let (mut input, mut output) = stream.into_split();
        let mut reader = Reader::default();
        let authorized = timeout(
            wire::IDLE,
            self.setup(&mut reader, &mut input, &mut output, caller, report),
        )
        .await?;
        let (peer, multiple) = match authorized {
            Ok(setup) => setup,
            Err(error) => {
                tracing::debug!(%remote, %error, "binkp handshake failed");
                if !matches!(error, Error::Rejected(_) | Error::Io(_)) {
                    note_error(&mut output, wire::ERR, "Authentication or setup failed").await;
                }
                return Err(error);
            }
        };
        report.address = Some(peer.address.clone());
        report.authenticated = true;
        report.secure = Some(peer.password().is_some());
        tracing::debug!(%remote, address = %peer.address, "binkp authenticated; scanning outbound mail");
        self.run_mail_job(false).await;
        let site = Arc::clone(&self.site);
        let address = peer.address.clone();
        let pickup = caller.is_none();
        tracing::debug!(%remote, pickup, "binkp opening outbound queue");
        let queue = tokio::task::spawn_blocking(move || {
            Queue::open(&site.paths, &site.config, &address, pickup)
        })
        .await?;
        let queue = match queue {
            Ok(queue) => queue,
            Err(error) => {
                note_error(&mut output, wire::BSY, "Outbound queue unavailable").await;
                return Err(error);
            }
        };
        let secure = peer.password().is_some();
        if pickup {
            let status = if secure { "secure" } else { "non-secure" };
            timeout(wire::IDLE, command(&mut output, wire::OK, status)).await??;
        }
        tracing::info!(%remote, address = %peer.address, pickup, secure, "binkp exchange started");
        *started = true;
        let result = transfer::exchange(
            reader,
            input,
            &mut output,
            queue,
            &self.site.inbound,
            multiple,
            report,
        )
        .await;
        if let Err(error) = &result
            && !matches!(error, Error::Rejected(_) | Error::Io(_))
        {
            note_error(&mut output, wire::ERR, "File exchange failed").await;
        }
        result
    }

    async fn setup<'a>(
        &'a self,
        reader: &mut Reader,
        input: &mut tokio::net::tcp::OwnedReadHalf,
        output: &mut tokio::net::tcp::OwnedWriteHalf,
        caller: Option<&'a Peer>,
        report: &mut SessionReport,
    ) -> Result<(&'a Peer, bool), Error> {
        self.send_system_name(output).await?;
        command(output, wire::NUL, "VER Imperator binkp/1.1").await?;
        let nonce = if caller.is_none() {
            let nonce: [u8; 32] = rand::random();
            command(
                output,
                wire::NUL,
                &format!("OPT MB {CRAM}{}", hex::encode(nonce)),
            )
            .await?;
            Some(nonce)
        } else {
            command(output, wire::NUL, "OPT MB").await?;
            None
        };
        command(output, wire::ADR, &addresses(&self.site.config)).await?;
        let mut advertised = Vec::<FtnAddress>::new();
        let mut multiple = false;
        let mut challenge = None;
        loop {
            match reader.next(input).await? {
                Frame::Command(wire::NUL, bytes) => {
                    let Ok(value) = wire::text(&bytes) else {
                        continue;
                    };
                    if let Some(options) = value.strip_prefix("OPT ") {
                        for option in options.split_ascii_whitespace() {
                            if option == "MB" {
                                multiple = true;
                            } else if let Some(value) = option.strip_prefix(CRAM) {
                                if !(2..=512).contains(&value.len()) {
                                    return Err(Error::Authentication);
                                }
                                challenge =
                                    Some(hex::decode(value).map_err(|_| Error::Authentication)?);
                            }
                        }
                    } else if value.starts_with("VER ") && value.ends_with(" binkp/1.1") {
                        multiple = true;
                    } else {
                        report.record_system(value);
                    }
                }
                Frame::Command(wire::ADR, bytes) if advertised.is_empty() => {
                    advertised = wire::text(&bytes)?
                        .split_ascii_whitespace()
                        .map(str::parse)
                        .collect::<Result<_, _>>()
                        .map_err(|_| Error::Authentication)?;
                    if advertised.is_empty() || advertised.len() > 64 {
                        return Err(Error::Authentication);
                    }
                    if caller.is_none() {
                        report.address = advertised.first().cloned();
                    }
                }
                Frame::Command(wire::PWD, bytes) if nonce.is_some() && !advertised.is_empty() => {
                    let nonce = nonce.ok_or(Error::Authentication)?;
                    let peer = self.authenticate(wire::text(&bytes)?, &advertised, &nonce)?;
                    return Ok((peer, multiple));
                }
                Frame::Command(opcode @ (wire::ERR | wire::BSY), _) => {
                    return Err(Error::Rejected(opcode));
                }
                Frame::Command(opcode, _) if opcode > wire::SKIP => {}
                _ => return Err(Error::Protocol("unexpected handshake frame")),
            }
            if let Some(peer) = caller
                && !advertised.is_empty()
                && (peer.password().is_none() || challenge.is_some())
            {
                if !advertised.iter().any(|aka| aka.matches_aka(&peer.address)) {
                    return Err(Error::Authentication);
                }
                let secure = if let (Some(password), Some(challenge)) =
                    (peer.password(), &challenge)
                {
                    let digest = hex::encode(cram(password, challenge)?.finalize().into_bytes());
                    command(output, wire::PWD, &format!("{CRAM}{digest}")).await?;
                    true
                } else {
                    command(output, wire::PWD, "-").await?;
                    false
                };
                loop {
                    match reader.next(input).await? {
                        Frame::Command(wire::OK, value) if !secure || value != b"non-secure" => {
                            return Ok((peer, multiple));
                        }
                        Frame::Command(wire::NUL, value) => report.record_system_bytes(&value),
                        Frame::Command(opcode @ (wire::ERR | wire::BSY), _) => {
                            return Err(Error::Rejected(opcode));
                        }
                        _ => return Err(Error::Authentication),
                    }
                }
            }
        }
    }

    /// Matches a caller's `PWD` against exactly one configured peer.
    fn authenticate(
        &self,
        value: &str,
        advertised: &[FtnAddress],
        nonce: &[u8],
    ) -> Result<&Peer, Error> {
        // `-` is the binkp "no password" value; only unsecured peers may use it.
        let digest = if value == "-" {
            None
        } else {
            Some(
                value
                    .strip_prefix(CRAM)
                    .and_then(|value| hex::decode(value).ok())
                    .filter(|digest| digest.len() == 16)
                    .ok_or(Error::Authentication)?,
            )
        };
        let matching: Vec<&Peer> =
            self.site
                .peers
                .iter()
                .filter(|peer| {
                    advertised.iter().any(|aka| aka.matches_aka(&peer.address))
                        && match (peer.password(), &digest) {
                            (None, None) => true,
                            (Some(password), Some(digest)) => cram(password, nonce)
                                .is_ok_and(|mac| mac.verify_slice(digest).is_ok()),
                            _ => false,
                        }
                })
                .collect();
        match matching.as_slice() {
            [peer] => Ok(peer),
            _ => Err(Error::Authentication),
        }
    }
}

fn addresses(config: &SquishConfig) -> String {
    config
        .addresses
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(" ")
}

fn cram(password: &str, nonce: &[u8]) -> Result<Hmac<Md5>, Error> {
    let mut mac = Hmac::<Md5>::new_from_slice(password.as_bytes())
        .map_err(|_| Error::Config("invalid CRAM-MD5 key"))?;
    mac.update(nonce);
    Ok(mac)
}

async fn note_error(output: &mut tokio::net::tcp::OwnedWriteHalf, opcode: u8, message: &str) {
    match timeout(Duration::from_secs(1), command(output, opcode, message)).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => tracing::debug!(%error, "could not send binkp error response"),
        Err(error) => tracing::debug!(%error, "binkp error response timed out"),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FileId {
    name: String,
    size: u64,
    stamp: u64,
}

impl FileId {
    fn parse(text: &str) -> Result<(Self, std::str::SplitAsciiWhitespace<'_>), Error> {
        let mut fields = text.split_ascii_whitespace();
        let name = fields
            .next()
            .filter(|name| name.len() <= 960)
            .ok_or(Error::Protocol("invalid filename field"))?
            .to_owned();
        let mut number = || {
            fields
                .next()
                .and_then(|value| value.parse().ok())
                .ok_or(Error::Protocol("invalid numeric file field"))
        };
        let id = Self {
            name,
            size: number()?,
            stamp: number()?,
        };
        Ok((id, fields))
    }

    fn args(&self) -> String {
        format!("{} {} {}", self.name, self.size, self.stamp)
    }
}

fn valid_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    !name.is_empty()
        && name.len() <= 240
        && !name.starts_with('.')
        && !name.ends_with(['.', ' '])
        && name
            .bytes()
            .all(|b| (b' '..=b'~').contains(&b) && !b"\\/:*?\"<>|".contains(&b))
        && !matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
        && !matches!(
            stem.as_bytes(),
            [b'C', b'O', b'M', b'1'..=b'9'] | [b'L', b'P', b'T', b'1'..=b'9']
        )
}

fn encode_name(name: &str) -> String {
    name.replace(' ', "\\x20")
}

fn decode_name(name: &str) -> Option<String> {
    let mut bytes = name.as_bytes();
    let mut decoded = Vec::new();
    while let Some((&byte, rest)) = bytes.split_first() {
        bytes = rest;
        if byte == b'\\' {
            bytes = bytes.strip_prefix(b"x").unwrap_or(bytes);
            let (digits, rest) = bytes.split_at_checked(2)?;
            decoded.push(u8::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok()?);
            bytes = rest;
        } else {
            decoded.push(byte);
        }
    }
    String::from_utf8(decoded)
        .ok()
        .filter(|name| valid_name(name))
}
