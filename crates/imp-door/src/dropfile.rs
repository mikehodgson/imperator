//! Metadata and lifecycle for an invocation's drop file.

mod encode;

use std::fs::{self, File};
use std::io::{self, Write};
use std::net::IpAddr;
use std::num::{NonZeroU8, NonZeroU32};
use std::path::{Path, PathBuf};
use std::process::Command;

use jiff::{Timestamp, civil::Date, tz::TimeZone};

/// Format selected for an external program.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Format {
    /// The 31-line legacy DOOR.SYS format.
    DoorSys,
    /// DORINFOx.DEF, where x is the current node number.
    Dorinfo,
    /// WWIV CHAIN.TXT.
    Chain,
    /// DOOR32.SYS Revision 1.
    Door32,
    /// BBSDEV.DRP 1.0.
    Bbsdev,
    /// DOORDROP.INI 1.0, with optional opt-in UTF-8 file text.
    Ini {
        /// Encode text in UTF-8 rather than the default CP437.
        utf8: bool,
    },
}

impl Format {
    fn filename(self, node: u16) -> String {
        match self {
            Self::DoorSys => "DOOR.SYS".into(),
            Self::Dorinfo => format!("DORINFO{node}.DEF"),
            Self::Chain => "CHAIN.TXT".into(),
            Self::Door32 => "door32.sys".into(),
            Self::Bbsdev => "BBSDEV.DRP".into(),
            Self::Ini { .. } => "DOORDROP.INI".into(),
        }
    }

    fn env(self) -> Option<&'static str> {
        match self {
            Self::Bbsdev => Some("BBSDEV_DRP"),
            Self::Ini { .. } => Some("DOORDROP_INI"),
            _ => None,
        }
    }
}

/// Door-facing I/O, independently of the caller's original connection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DoorIo {
    /// The program uses a local console without a remote caller.
    Local,
    /// Standard input and output carry terminal bytes.
    Stdio,
    /// An inherited, connected, blocking socket.
    Socket {
        /// Handle value that the child will see.
        handle: usize,
        /// Whether the stream includes Telnet framing.
        telnet: bool,
    },
    /// Virtual COM information for legacy files; does not launch an emulator.
    LegacyCom {
        /// One-based guest COM port.
        port: NonZeroU8,
        /// Guest DTE speed.
        rate: NonZeroU32,
        /// Whether an initialized guest FOSSIL is available.
        fossil: bool,
    },
}

/// The transport the caller actually used.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Transport {
    /// Telnet.
    Telnet,
    /// RLogin.
    Rlogin,
    /// SSH.
    Ssh,
}

impl Transport {
    fn name(self) -> &'static str {
        match self {
            Self::Telnet => "telnet",
            Self::Rlogin => "rlogin",
            Self::Ssh => "ssh",
        }
    }
}

/// Terminal mode active for the door.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Video {
    /// Plain text.
    #[default]
    Tty,
    /// ANSI.
    Ansi,
    /// AVATAR with ANSI fallback.
    Avatar,
    /// RIP with ANSI fallback.
    Rip,
}

/// Character set used on the door stream or the caller's terminal.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Encoding {
    /// IBM PC code page 437.
    #[default]
    Cp437,
    /// UTF-8.
    Utf8,
}

impl Encoding {
    fn name(self) -> &'static str {
        match self {
            Self::Cp437 => "CP437",
            Self::Utf8 => "UTF-8",
        }
    }
}

/// Terminal details the host knows and is prepared to use.
#[derive(Clone, Debug)]
pub struct Terminal<'a> {
    /// Usable width and height in cells.
    pub size: (u16, u16),
    /// Active output mode.
    pub video: Video,
    /// Encoding on the door-facing I/O.
    pub encoding: Encoding,
    /// Actual terminal encoding, if different from the door stream.
    pub caller_encoding: Option<Encoding>,
    /// Detected terminal client name.
    pub name: Option<&'a str>,
    /// Detected CTerm revision.
    pub cterm: Option<&'a str>,
    /// Detected RIP revision; RIP mode alone advertises an unknown revision.
    pub rip: Option<&'a str>,
    /// ANSI palette size if known.
    pub colors: Option<u32>,
    /// Whether iCE colors are available.
    pub bright_bg: bool,
    /// Whether CTerm font selection is available.
    pub font_select: bool,
}

impl Default for Terminal<'_> {
    fn default() -> Self {
        Self {
            size: (80, 24),
            video: Video::Tty,
            encoding: Encoding::Cp437,
            caller_encoding: None,
            name: None,
            cterm: None,
            rip: None,
            colors: None,
            bright_bg: false,
            font_select: false,
        }
    }
}

/// Portable door role; numeric access remains board-specific.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Role {
    /// Registered caller.
    #[default]
    User,
    /// Shared guest account.
    Guest,
    /// Assistant sysop.
    Cosysop,
    /// System operator.
    Sysop,
}

/// Explicit opt-in identifying fields. The defaults disclose none of them.
#[derive(Clone, Debug, Default)]
pub struct Disclosure<'a> {
    /// Real name, when the sysop allows this program to see it.
    pub real_name: Option<&'a str>,
    /// Caller-supplied location, if allowed.
    pub location: Option<&'a str>,
    /// Birth date, if allowed.
    pub birth_date: Option<Date>,
    /// Gender, if allowed.
    pub gender: Option<&'a str>,
    /// Connection address, if allowed.
    pub ip: Option<IpAddr>,
}

/// User preferences actually known to the host.
#[allow(clippy::struct_field_names)]
#[derive(Clone, Debug, Default)]
pub struct Preferences {
    /// Whether the caller wants More prompts.
    pub pause: Option<bool>,
    /// Whether the caller prefers abbreviated prompts.
    pub expert: Option<bool>,
    /// Whether the caller accepts pages.
    pub pageable: Option<bool>,
    /// Whether to announce the caller's activity.
    pub quiet: Option<bool>,
}

/// Drop metadata deliberately does not contain passwords or authentication material.
#[derive(Clone, Debug)]
pub struct Caller<'a> {
    /// Caller display alias.
    pub alias: &'a str,
    /// One-based record number.
    pub number: u64,
    /// Stable, non-reused account key.
    pub key: &'a str,
    /// Numeric access level.
    pub access: u16,
    /// Portable role.
    pub role: Role,
    /// Known language tag (currently a simple language or language-region tag).
    pub language: Option<&'a str>,
    /// Total calls, used by legacy applications.
    pub calls: u32,
    /// Last call date, for legacy applications.
    pub last_call: Option<Date>,
    /// Account expiry, if known.
    pub expires: Option<Date>,
    /// Personal information the sysop chose to share.
    pub disclosure: Disclosure<'a>,
    /// User interface preferences.
    pub preferences: Preferences,
}

/// Identity of the board and configured door.
#[derive(Clone, Debug)]
pub struct Board<'a> {
    /// Product name and version.
    pub software: &'a str,
    /// BBS name.
    pub name: &'a str,
    /// Name of the system operator.
    pub sysop: &'a str,
    /// Highest configured node number.
    pub nodes: Option<u16>,
    /// Public QWK ID, when configured.
    pub qwk_id: Option<&'a str>,
    /// Configured external program code.
    pub door_code: Option<&'a str>,
    /// Configured external program display name.
    pub door_name: Option<&'a str>,
}

/// A snapshot made immediately before the door starts.
#[derive(Clone, Debug)]
pub struct Session<'a> {
    /// System/program identity.
    pub board: Board<'a>,
    /// Caller identity.
    pub caller: Caller<'a>,
    /// Terminal capabilities.
    pub terminal: Terminal<'a>,
    /// Current node number, starting at one.
    pub node: u16,
    /// Original protocol (`None` for a genuinely local console).
    pub transport: Option<Transport>,
    /// Time when the remaining duration was measured.
    pub now: Timestamp,
    /// Time zone used for DOORDROP's file time.
    pub zone: TimeZone,
    /// Absolute forced logoff, if any.
    pub deadline: Option<Timestamp>,
    /// Inactivity limit in seconds, if enforced.
    pub idle_limit: Option<u32>,
    /// Show a separate operator-side display, if supported.
    pub local_display: bool,
}

/// Errors creating the selected file.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The supplied I/O cannot be used with the selected format or caller.
    #[error("{format:?} cannot describe {io:?} for this caller")]
    Mode {
        /// Requested format.
        format: Format,
        /// Actual I/O.
        io: DoorIo,
    },
    /// A required metadata value is invalid.
    #[error("invalid door metadata: {0}")]
    Invalid(&'static str),
    /// The invocation directory or file could not be written.
    #[error("drop file I/O: {0}")]
    Io(#[from] io::Error),
}

/// An open lifetime, not an open file: retain this until the child is reaped.
#[derive(Debug)]
pub struct DropFile {
    dir: PathBuf,
    path: PathBuf,
    format: Format,
}

/// Encoded metadata ready to be written on a filesystem worker.
pub struct Prepared {
    format: Format,
    node: u16,
    bytes: Vec<u8>,
}

impl Prepared {
    /// Validates and encodes the drop file without touching the filesystem.
    ///
    /// # Errors
    ///
    /// Returns an error for inconsistent metadata or unsupported I/O.
    pub fn new(format: Format, mode: DoorIo, session: &Session<'_>) -> Result<Self, Error> {
        Ok(Self {
            format,
            node: session.node,
            bytes: encode::encode(format, mode, session)?,
        })
    }

    /// Writes and closes the file in a new private invocation directory.
    ///
    /// # Errors
    ///
    /// Returns an error if the directory or file could not be created.
    pub fn write(self, node_dir: &Path) -> Result<DropFile, Error> {
        let dir =
            std::path::absolute(node_dir)?.join(format!("door-{:032x}", rand::random::<u128>()));
        fs::create_dir_all(node_dir)?;
        imp_paths::private::create_dir(&dir)?;
        let dropfile = DropFile {
            path: dir.join(self.format.filename(self.node)),
            dir,
            format: self.format,
        };
        let mut file = File::create_new(&dropfile.path)?;
        file.write_all(&self.bytes)?;
        file.flush()?;
        drop(file);
        Ok(dropfile)
    }
}

impl DropFile {
    /// Creates a private invocation directory under a trusted, resolved node path.
    /// The file is fully written and closed on return.
    ///
    /// # Errors
    ///
    /// Returns an error for inconsistent metadata, unsupported I/O, or filesystem errors.
    pub fn create(
        node_dir: &Path,
        format: Format,
        mode: DoorIo,
        session: &Session<'_>,
    ) -> Result<Self, Error> {
        Prepared::new(format, mode, session)?.write(node_dir)
    }

    /// Absolute platform-native filename, suitable for a command argument as-is.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Sets the discovery variable for this file, clearing the other format's variable.
    pub fn configure(&self, command: &mut Command) {
        command.env_remove("BBSDEV_DRP").env_remove("DOORDROP_INI");
        if let Some(name) = self.format.env() {
            command.env(name, self.path());
        }
    }
}

impl Drop for DropFile {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.dir)
            && error.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(path = %self.dir.display(), %error, "could not remove door workspace");
        }
    }
}
