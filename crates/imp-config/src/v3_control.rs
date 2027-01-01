//! Typed settings and Imperator extensions for `max.ctl`.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};
use std::path::PathBuf;
use std::str::FromStr;
use std::time::Duration;

use imp_core::charset::Charset;
use imp_paths::PathRemap;

use crate::{
    ConfigItem, Diagnostic, Section, SectionKind, Severity, SourceLocation, SystemConfig, Token,
};

/// A Maximus path category configured by `Path`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SystemPath {
    /// Root of the BBS installation.
    System,
    /// Miscellaneous display files.
    Misc,
    /// Language sources and translations.
    Language,
    /// Temporary files.
    Temp,
    /// Legacy FTN outbound path.
    Outbound,
    /// Legacy inbound file path.
    Inbound,
    /// Legacy inter-process communication directory.
    Ipc,
}

/// A Maximus filename configured by `File` or `Uses`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SystemFile {
    /// User/password database.
    Password,
    /// Access-class database.
    Access,
    /// Optional caller log.
    Callers,
}

/// The legacy log verbosity. The Maximus default is terse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogMode {
    /// Essential events only.
    Terse,
    /// Normal operational detail.
    Verbose,
    /// Detailed tracing.
    Trace,
    /// A legacy numeric level.
    Numeric(u8),
}

impl From<LogMode> for imp_core::syslog::LogMode {
    fn from(mode: LogMode) -> Self {
        match mode {
            LogMode::Terse => Self::TERSE,
            LogMode::Verbose => Self::VERBOSE,
            LogMode::Trace => Self::TRACE,
            LogMode::Numeric(level) => Self(level),
        }
    }
}

/// A decoded legacy setting with its source location and remaining values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedSetting<K> {
    /// Typed setting name.
    pub keyword: K,
    /// Values after the complete keyword.
    pub arguments: Vec<Token>,
    /// Source location of the setting.
    pub location: SourceLocation,
}

/// The typed settings supported by the Maximus System section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SystemKeyword {
    /// `Name`.
    Name,
    /// `SysOp`.
    Sysop,
    /// `Snoop`.
    Snoop,
    /// `Path <category>`.
    Path(SystemPath),
    /// `File|Uses <category>`.
    File(SystemFile),
    /// `Log File`.
    LogFile,
    /// `Log Mode|Level`.
    LogMode,
    /// `Task`.
    Task,
    /// `No Password Encryption`.
    NoPasswordEncryption,
    /// `No Share[.Exe]`, retained as a legacy compatibility setting.
    NoShare,
    /// `Application`/`App`, a SILT annotation.
    Application,
    /// An extension keyword not interpreted by Imperator.
    Unknown(String),
}

/// Typed values from the Maximus System section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemSettings {
    /// BBS display name, if specified.
    pub name: Option<String>,
    /// `SysOp` display name, if specified.
    pub sysop: Option<String>,
    /// Whether local snooping is enabled.
    pub snoop: bool,
    /// Paths explicitly set in `max.ctl`.
    pub paths: Vec<(SystemPath, String)>,
    /// Filenames explicitly set in `max.ctl`.
    pub files: Vec<(SystemFile, String)>,
    /// Optional Maximus-format system log path.
    pub log_file: Option<String>,
    /// Maximus log mode, defaulting to terse.
    pub log_mode: LogMode,
    /// Task number; the Maximus zero-initialized default is `0`.
    pub task: u8,
    /// Whether Maximus-compatible password encryption remains enabled.
    pub password_encryption: bool,
    /// Other recognized System directives in source order.
    pub other: Vec<ParsedSetting<SystemKeyword>>,
}

impl Default for SystemSettings {
    fn default() -> Self {
        Self {
            name: None,
            sysop: None,
            snoop: false,
            paths: Vec::new(),
            files: Vec::new(),
            log_file: None,
            log_mode: LogMode::Terse,
            task: 0,
            password_encryption: true,
            other: Vec::new(),
        }
    }
}

/// How a caller reaches the BBS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    /// Telnet.
    Telnet,
    /// RLogin.
    RLogin,
    /// SSH.
    Ssh,
    /// An interactive system console (not a `Listen` transport).
    Local,
}

/// The SSH guest identity used for passwordless guest access.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SshGuest {
    /// Start the normal new-user flow.
    NewUser,
    /// Use this SSH username for the guest login path, never as BBS authentication.
    Account(String),
}

/// An Imperator action mapped to a legacy nonzero event errorlevel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventAction {
    /// Value of `exit=` in the task's event file.
    pub errorlevel: u16,
    /// Operator-readable job name.
    pub name: String,
    /// Whether callers are kept off the BBS while the event runs.
    pub exclusive: bool,
    /// Operation to perform at the event start.
    pub kind: EventActionKind,
}

/// Supported scheduled operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventActionKind {
    /// Start a program without invoking a shell.
    Command {
        /// Program path, resolved using the system path rules.
        program: String,
        /// Literal arguments in source order.
        args: Vec<String>,
    },
    /// Run FidoNet mail processing.
    Maxtoss {
        /// Direction of the mail flow.
        direction: TossDirection,
        /// Optional standalone executable; defaults to `imp-tools imptoss`.
        program: Option<String>,
    },
    /// Apply message-area retention and renumber the remaining messages.
    Maintenance,
}

/// Maximus `maxtoss` event action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TossDirection {
    /// Toss inbound mail.
    In,
    /// Scan outbound mail.
    Out,
}

/// Validated settings introduced by Imperator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct V4Settings {
    /// Listener addresses. `None` means disabled.
    pub listeners: Vec<(Transport, Option<SocketAddr>)>,
    /// Host-key path; a missing key may be generated by the server.
    pub ssh_host_key: Option<String>,
    /// Optional additional ECDSA P-256 SSH host key file.
    pub ssh_ecdsa_host_key: Option<String>,
    /// Optional SSH guest account.
    pub ssh_guest: Option<SshGuest>,
    /// Whether authenticated SSH credentials may log in directly.
    pub ssh_auto_login: bool,
    /// Deprecated RLogin setting; retained for parsing but never authenticates a caller.
    pub rlogin_auto_login: bool,
    /// SQLite path, defaulting to `Imperator.db`.
    pub database_path: String,
    /// DOS-prefix remaps, in source order.
    pub path_remaps: Vec<PathRemap>,
    /// Maximum concurrent nodes.
    pub nodes: usize,
    /// Disconnect idle sessions after this duration.
    pub idle_timeout: Duration,
    /// Connections allowed per address within the rate window.
    pub ban_rate: usize,
    /// Window in which connections are counted.
    pub ban_rate_window: Duration,
    /// Failed logins before a temporary ban.
    pub ban_attempts: u32,
    /// Window in which failed logins are counted.
    pub ban_window: Duration,
    /// Default temporary-ban duration.
    pub ban_duration: Duration,
    /// CIDR deny-list entries.
    pub ban_deny: Vec<String>,
    /// CIDR allow-list entries.
    pub ban_allow: Vec<String>,
    /// Trusted PROXY protocol sender addresses and networks.
    pub proxy_allow: Vec<String>,
    /// Optional local admin endpoint override.
    pub admin_socket: Option<String>,
    /// Default legacy/display text charset.
    pub charset_default: Charset,
    /// Scheduled actions keyed by legacy errorlevel.
    pub event_actions: Vec<EventAction>,
    /// Native door profiles.
    pub doors: Vec<crate::doors::DoorProfile>,
    /// Optional FidoNet mailer settings.
    pub binkp: crate::binkp::Settings,
    /// Optional echo subscription manager.
    pub areafix: crate::areafix::Settings,
    /// Optional diagnostic log file.
    pub debug_log: Option<DebugLog>,
}

/// `Debug Log <path> [filter]`: a diagnostic trace file written alongside the console log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugLog {
    /// Path relative to the system directory.
    pub path: String,
    /// `tracing` filter directives, such as `info,imp_ftn=trace`.
    pub filter: String,
}

impl DebugLog {
    /// Debug events from every Imperator crate, `info` from dependencies.
    pub const DEFAULT_FILTER: &str = "info,imp=debug";
}

impl Default for V4Settings {
    fn default() -> Self {
        Self {
            listeners: vec![
                (
                    Transport::Telnet,
                    Some(SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 23))),
                ),
                (Transport::RLogin, None),
                (Transport::Ssh, None),
            ],
            ssh_host_key: None,
            ssh_ecdsa_host_key: None,
            ssh_guest: None,
            ssh_auto_login: true,
            rlogin_auto_login: false,
            database_path: "Imperator.db".to_owned(),
            path_remaps: Vec::new(),
            nodes: 32,
            idle_timeout: Duration::from_mins(15),
            ban_rate: 10,
            ban_rate_window: Duration::from_mins(1),
            ban_attempts: 5,
            ban_window: Duration::from_mins(15),
            ban_duration: Duration::from_hours(1),
            ban_deny: Vec::new(),
            ban_allow: Vec::new(),
            proxy_allow: Vec::new(),
            admin_socket: None,
            charset_default: Charset::Cp437,
            event_actions: Vec::new(),
            doors: Vec::new(),
            binkp: crate::binkp::Settings::default(),
            areafix: crate::areafix::Settings::default(),
            debug_log: None,
        }
    }
}

/// The semantic view of `max.ctl`; included files remain available on [`SystemConfig`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaxCtlSettings {
    /// Parsed Maximus System section.
    pub system: SystemSettings,
    /// Typed Matrix directives. Their remaining values retain source tokens.
    pub matrix: Vec<ParsedSetting<MatrixKeyword>>,
    /// Nodelist format; Maximus defaults to version 6.
    pub nodelist_version: NodelistVersion,
    /// Typed Session directives. Their remaining values retain source tokens.
    pub session: Vec<ParsedSetting<SessionKeyword>>,
    /// Login-time limit in minutes; Maximus defaults to 10.
    pub logon_time_limit_minutes: u16,
    /// Imperator-only settings and defaults.
    pub v4: V4Settings,
    /// Semantic warnings for unknown subkeywords within known System settings.
    pub diagnostics: Vec<Diagnostic>,
}

/// Typed Matrix section keyword families.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MatrixKeyword {
    /// `Address`.
    Address,
    /// `Gate NetMail`.
    Gate,
    /// `Path NetInfo`.
    NetInfoPath,
    /// `FidoUser`.
    FidoUser,
    /// `Nodelist Version`.
    NodelistVersion,
    /// `Log EchoMail`.
    EchoMailLog,
    /// `After Edit|EchoMail|Local`.
    After,
    /// `Message Show|Send|Edit`.
    Message,
    /// `Application`/`App`, a SILT annotation.
    Application,
    /// An extension keyword not interpreted by Imperator.
    Unknown(String),
}

/// Nodelist format selector with the Maximus default applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodelistVersion {
    /// Version 5 format.
    V5,
    /// Version 6 format (Maximus default).
    V6,
    /// Version 7 format.
    V7,
    /// `FrontDoor` format.
    FrontDoor,
}

macro_rules! display_file_keywords {
    ($($variant:ident => [$($name:literal),+]),+ $(,)?) => {
        /// A named display file accepted by a Maximus Session `Uses` or `File` setting.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum DisplayFileKeyword {
            $(
                #[doc = stringify!($variant)]
                $variant,
            )+
        }

        impl DisplayFileKeyword {
            fn parse(name: &str) -> Option<Self> {
                match name.to_ascii_lowercase().as_str() {
                    $($($name)|+ => Some(Self::$variant),)+
                    _ => None,
                }
            }
        }
    };
}

display_file_keywords! {
    Logo => ["logo"],
    Application => ["application"],
    NewUser1 => ["newuser1"],
    NewUser2 => ["newuser2"],
    Welcome => ["welcome"],
    Rookie => ["rookie"],
    Quote => ["quote"],
    DayLimit => ["daylimit"],
    TimeWarn => ["timewarn"],
    TooSlow => ["tooslow"],
    LocateHelp => ["locatehelp"],
    ContentsHelp => ["contentshelp"],
    XferBaud => ["xferbaud"],
    FileAreas => ["fileareas"],
    MsgAreas => ["msgareas"],
    OpedHelp => ["opedhelp"],
    MagnetHelp => ["magnethelp"],
    MaxedHelp => ["maxedhelp", "maxed"],
    LoreHelp => ["lorehelp"],
    BoredHelp => ["boredhelp"],
    ReplaceHelp => ["replacehelp"],
    InquireHelp => ["inquirehelp"],
    Leaving => ["leaving"],
    Returning => ["returning"],
    ByeBye => ["byebye"],
    Barricade => ["barricade"],
    BadLogon => ["badlogon"],
    NoSpace => ["nospace"],
    BeginChat => ["beginchat"],
    EndChat => ["endchat"],
    ShellLeaving => ["shell_leaving"],
    ShellReturning => ["shell_returning"],
    NoMail => ["nomail"],
    NotFound => ["notfound"],
    CantEnterArea => ["cant_enter_area"],
    FilenameFormat => ["filename_format"],
    ScanHelp => ["scanhelp"],
    ProtocolDump => ["protocoldump"],
    Tunes => ["tunes"],
    ListHelp => ["listhelp"],
    HeaderHelp => ["headerhelp"],
    EntryHelp => ["entryhelp"],
    Configure => ["configure"],
}

macro_rules! session_keywords {
    ($($variant:ident => $keyword:literal),+ $(,)?) => {
        /// A typed Session setting name; unmatched source keywords remain `Unknown`.
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub enum SessionKeyword {
            $(
                #[doc = $keyword]
                $variant,
            )+
            /// A named `Uses` or `File` display file.
            DisplayFile(DisplayFileKeyword),
            /// `File Date`.
            FileDate,
            /// An extension keyword not interpreted by Imperator.
            Unknown(String),
        }

        impl SessionKeyword {
            fn parse_root(keyword: &str) -> Option<Self> {
                Some(match keyword {
                    $($keyword => Self::$variant,)+
                    _ => return None,
                })
            }
        }
    };
}

session_keywords! {
    Minimum => "min",
    Track => "track",
    Attach => "attach",
    Logon => "logon",
    Kill => "kill",
    FileList => "filelist",
    After => "after",
    Edit => "edit",
    Format => "format",
    Define => "define",
    Ratio => "ratio",
    Upload => "upload",
    MailChecker => "mailchecker",
    Local => "local",
    Comment => "comment",
    UserList => "userlist",
    No => "no",
    Ask => "ask",
    Alias => "alias",
    Chat => "chat",
    External => "external",
    Yell => "yell",
    Highest => "highest",
    Single => "single",
    ProtocolCtl => "protocolctl",
    MessageData => "messagedata",
    FileData => "filedata",
    Area => "area",
    Global => "global",
    Rip => "rip",
    Menu => "menu",
    First => "first",
    Compatible => "compatible",
    StatusLine => "statusline",
    Charset => "charset",
    Input => "input",
    Save => "save",
    Arrow => "arrow",
    Strict => "strict",
    Stage => "stage",
    MaxMessageSize => "maxmsgsize",
    Use => "use",
    Check => "check",
    Application => "application",
    App => "app",
}

impl MaxCtlSettings {
    /// Builds typed settings from a structurally loaded control tree.
    ///
    /// # Errors
    ///
    /// Returns a source-located error for malformed or conflicting settings.
    pub fn parse(config: &SystemConfig) -> Result<Self, Diagnostic> {
        let mut settings = Self {
            system: SystemSettings::default(),
            matrix: Vec::new(),
            nodelist_version: NodelistVersion::V6,
            session: Vec::new(),
            logon_time_limit_minutes: 10,
            v4: V4Settings::default(),
            diagnostics: Vec::new(),
        };
        parse_items(&mut settings, config)?;
        validate_ssh_listener(&settings, config)?;
        Ok(settings)
    }
}

fn parse_items(settings: &mut MaxCtlSettings, config: &SystemConfig) -> Result<(), Diagnostic> {
    let (mut system, mut matrix, mut session) = (false, false, false);
    for item in &config.items {
        match item {
            ConfigItem::Directive(directive) if is_v4_root(directive) => {
                parse_v4(&mut settings.v4, directive)?;
            }
            ConfigItem::Section(section) => match section.kind {
                SectionKind::System => {
                    if std::mem::replace(&mut system, true) {
                        return Err(at_section(section, "multiple System sections"));
                    }
                    parse_system(
                        &mut settings.system,
                        &mut settings.v4,
                        &mut settings.diagnostics,
                        section,
                    )?;
                }
                SectionKind::Matrix => {
                    if std::mem::replace(&mut matrix, true) {
                        return Err(at_section(section, "multiple Matrix sections"));
                    }
                    parse_matrix_section(settings, section)?;
                }
                SectionKind::Session => {
                    if std::mem::replace(&mut session, true) {
                        return Err(at_section(section, "multiple Session sections"));
                    }
                    parse_session_section(settings, section)?;
                }
                _ => {}
            },
            ConfigItem::Directive(_) => {}
        }
    }
    Ok(())
}

fn parse_matrix_section(
    settings: &mut MaxCtlSettings,
    section: &Section,
) -> Result<(), Diagnostic> {
    for directive in &section.directives {
        let parsed = parse_matrix(directive);
        if parsed.keyword == MatrixKeyword::NodelistVersion {
            let token = parsed.arguments.first().ok_or_else(|| {
                Diagnostic::error(
                    parsed.location.clone(),
                    "Nodelist Version requires a version",
                )
            })?;
            settings.nodelist_version = match token.text.to_ascii_lowercase().as_str() {
                "5" => NodelistVersion::V5,
                "6" => NodelistVersion::V6,
                "7" => NodelistVersion::V7,
                "fd" => NodelistVersion::FrontDoor,
                _ => {
                    return Err(invalid_value(
                        directive,
                        Some(token),
                        "unsupported Nodelist Version",
                    ));
                }
            };
        }
        settings.matrix.push(parsed);
    }
    Ok(())
}

fn parse_session_section(
    settings: &mut MaxCtlSettings,
    section: &Section,
) -> Result<(), Diagnostic> {
    for directive in &section.directives {
        if directive.keyword.is_keyword("logon")
            && directive
                .arguments
                .first()
                .is_some_and(|token| token.is_keyword("timelimit"))
        {
            let minutes = argument(directive, 1, "login time limit")?;
            settings.logon_time_limit_minutes = minutes
                .text
                .parse::<u16>()
                .map_err(|_| invalid_value(directive, Some(minutes), "invalid Logon Timelimit"))?;
        }
        let parsed = parse_session(directive, &mut settings.diagnostics);
        match &parsed.keyword {
            SessionKeyword::DisplayFile(_) => {
                nonempty_argument(directive, 1, "display-file path")?;
            }
            SessionKeyword::FileDate => validate_file_date(directive, &parsed.arguments)?,
            _ => {}
        }
        settings.session.push(parsed);
    }
    Ok(())
}

fn validate_ssh_listener(
    settings: &MaxCtlSettings,
    config: &SystemConfig,
) -> Result<(), Diagnostic> {
    if settings.v4.listener(Transport::Ssh).is_none() || settings.v4.ssh_host_key.is_some() {
        return Ok(());
    }
    let location = config
        .items
        .iter()
        .find_map(|item| match item {
            ConfigItem::Section(section) if section.kind == SectionKind::System => {
                section.directives.iter().find_map(|directive| {
                    (directive.keyword.is_keyword("listen")
                        && directive
                            .arguments
                            .first()
                            .is_some_and(|token| token.is_keyword("ssh")))
                    .then(|| directive.keyword.location.clone())
                })
            }
            _ => None,
        })
        .unwrap_or_else(|| SourceLocation {
            file: config.entry.clone(),
            line: 1,
            column: 1,
        });
    Err(Diagnostic::error(
        location,
        "Listen SSH requires SSH HostKey",
    ))
}

impl V4Settings {
    /// Returns the configured listener address, or `None` when disabled.
    pub fn listener(&self, transport: Transport) -> Option<SocketAddr> {
        self.listeners
            .iter()
            .find_map(|(kind, address)| (*kind == transport).then_some(*address).flatten())
    }
}

fn parse_system(
    system: &mut SystemSettings,
    v4: &mut V4Settings,
    diagnostics: &mut Vec<Diagnostic>,
    section: &Section,
) -> Result<(), Diagnostic> {
    for directive in &section.directives {
        if is_v4_root(directive) {
            parse_v4(v4, directive)?;
            continue;
        }
        let (keyword, consumed) = classify_system(directive);
        let arguments = directive.arguments[consumed..].to_vec();
        match keyword {
            SystemKeyword::Name => system.name = Some(join_values(&arguments)),
            SystemKeyword::Sysop => system.sysop = Some(join_values(&arguments)),
            SystemKeyword::Snoop => system.snoop = true,
            SystemKeyword::Path(kind) => {
                let path = required_joined_value(directive, &arguments, "path")?;
                system.paths.push((kind, path));
            }
            SystemKeyword::File(kind) => {
                let path = required_joined_value(directive, &arguments, "filename")?;
                system.files.push((kind, path));
            }
            SystemKeyword::LogFile => {
                system.log_file = Some(required_joined_value(
                    directive,
                    &arguments,
                    "log filename",
                )?);
            }
            SystemKeyword::LogMode => {
                let mode = required_value(directive, &arguments, "log mode")?;
                system.log_mode = match mode.to_ascii_lowercase().as_str() {
                    "terse" => LogMode::Terse,
                    "verbose" => LogMode::Verbose,
                    "trace" => LogMode::Trace,
                    _ => LogMode::Numeric(mode.parse::<u8>().map_err(|_| {
                        invalid_value(directive, arguments.first(), "invalid Log Mode")
                    })?),
                };
            }
            SystemKeyword::Task => {
                let task = required_value(directive, &arguments, "task number")?;
                system.task = task.parse::<u8>().map_err(|_| {
                    invalid_value(directive, arguments.first(), "invalid Task number")
                })?;
            }
            SystemKeyword::NoPasswordEncryption => system.password_encryption = false,
            SystemKeyword::NoShare | SystemKeyword::Application => {
                system.other.push(ParsedSetting {
                    keyword,
                    arguments,
                    location: directive.keyword.location.clone(),
                });
            }
            SystemKeyword::Unknown(_) => {
                if matches!(
                    directive.keyword.text.to_ascii_lowercase().as_str(),
                    "path"
                        | "file"
                        | "uses"
                        | "log"
                        | "no"
                        | "listen"
                        | "ssh"
                        | "rlogin"
                        | "idle"
                        | "ban"
                        | "admin"
                        | "charset"
                ) {
                    let token = directive.arguments.first().unwrap_or(&directive.keyword);
                    diagnostics.push(Diagnostic {
                        location: token.location.clone(),
                        severity: Severity::Warning,
                        message: format!("unknown keyword: {}", token.text),
                    });
                }
                system.other.push(ParsedSetting {
                    keyword,
                    arguments,
                    location: directive.keyword.location.clone(),
                });
            }
        }
    }
    Ok(())
}

fn classify_system(directive: &crate::Directive) -> (SystemKeyword, usize) {
    let first = &directive.keyword;
    let second = directive.arguments.first();
    let third = directive.arguments.get(1);
    let simple = match first.text.to_ascii_lowercase().as_str() {
        "name" => Some((SystemKeyword::Name, 0)),
        "sysop" => Some((SystemKeyword::Sysop, 0)),
        "snoop" => Some((SystemKeyword::Snoop, 0)),
        "task" => Some((SystemKeyword::Task, 0)),
        "app" | "application" => Some((SystemKeyword::Application, 0)),
        _ => None,
    };
    if let Some(setting) = simple {
        return setting;
    }
    match first.text.to_ascii_lowercase().as_str() {
        "path" => {
            let kind = match second
                .map(|token| token.text.to_ascii_lowercase())
                .as_deref()
            {
                Some("system") => SystemPath::System,
                Some("misc") => SystemPath::Misc,
                Some("language") => SystemPath::Language,
                Some("temp") => SystemPath::Temp,
                Some("outbound") => SystemPath::Outbound,
                Some("inbound") => SystemPath::Inbound,
                Some("ipc") => SystemPath::Ipc,
                _ => return (SystemKeyword::Unknown("Path".to_owned()), 0),
            };
            (SystemKeyword::Path(kind), 1)
        }
        "file" | "uses" => {
            let kind = match second
                .map(|token| token.text.to_ascii_lowercase())
                .as_deref()
            {
                Some("password") => SystemFile::Password,
                Some("access") => SystemFile::Access,
                Some("callers") => SystemFile::Callers,
                _ => return (SystemKeyword::Unknown("File".to_owned()), 0),
            };
            (SystemKeyword::File(kind), 1)
        }
        "log" => match second
            .map(|token| token.text.to_ascii_lowercase())
            .as_deref()
        {
            Some("file") => (SystemKeyword::LogFile, 1),
            Some("mode" | "level") => (SystemKeyword::LogMode, 1),
            _ => (SystemKeyword::Unknown("Log".to_owned()), 0),
        },
        "no" => match second
            .map(|token| token.text.to_ascii_lowercase())
            .as_deref()
        {
            Some("password") if third.is_some_and(|token| token.is_keyword("encryption")) => {
                (SystemKeyword::NoPasswordEncryption, 2)
            }
            Some("share" | "share.exe") => (SystemKeyword::NoShare, 1),
            _ => (SystemKeyword::Unknown("No".to_owned()), 0),
        },
        _ => (SystemKeyword::Unknown(first.text.clone()), 0),
    }
}

fn parse_matrix(directive: &crate::Directive) -> ParsedSetting<MatrixKeyword> {
    let second = directive.arguments.first();
    let keyword = match directive.keyword.text.to_ascii_lowercase().as_str() {
        "address" => MatrixKeyword::Address,
        "gate" => MatrixKeyword::Gate,
        "fidouser" => MatrixKeyword::FidoUser,
        "path" if second.is_some_and(|token| token.is_keyword("netinfo")) => {
            MatrixKeyword::NetInfoPath
        }
        "nodelist" if second.is_some_and(|token| token.is_keyword("version")) => {
            MatrixKeyword::NodelistVersion
        }
        "log" if second.is_some_and(|token| token.is_keyword("echomail")) => {
            MatrixKeyword::EchoMailLog
        }
        "after" => MatrixKeyword::After,
        "message" => MatrixKeyword::Message,
        "app" | "application" => MatrixKeyword::Application,
        _ => MatrixKeyword::Unknown(directive.keyword.text.clone()),
    };
    let consumed = usize::from(matches!(
        &keyword,
        MatrixKeyword::NetInfoPath | MatrixKeyword::NodelistVersion | MatrixKeyword::EchoMailLog
    ));
    ParsedSetting {
        keyword,
        arguments: directive.arguments[consumed..].to_vec(),
        location: directive.keyword.location.clone(),
    }
}

fn parse_session(
    directive: &crate::Directive,
    diagnostics: &mut Vec<Diagnostic>,
) -> ParsedSetting<SessionKeyword> {
    let root = directive.keyword.text.to_ascii_lowercase();
    if matches!(root.as_str(), "uses" | "file") {
        let Some(file) = directive.arguments.first() else {
            diagnostics.push(Diagnostic {
                location: directive.keyword.location.clone(),
                severity: Severity::Warning,
                message: format!("{} requires a file keyword", directive.keyword.text),
            });
            return ParsedSetting {
                keyword: SessionKeyword::Unknown(directive.keyword.text.clone()),
                arguments: Vec::new(),
                location: directive.keyword.location.clone(),
            };
        };
        if root == "file" && file.is_keyword("date") {
            return ParsedSetting {
                keyword: SessionKeyword::FileDate,
                arguments: directive.arguments[1..].to_vec(),
                location: directive.keyword.location.clone(),
            };
        }
        if !file.quoted
            && let Some(keyword) = DisplayFileKeyword::parse(&file.text)
        {
            return ParsedSetting {
                keyword: SessionKeyword::DisplayFile(keyword),
                arguments: directive.arguments[1..].to_vec(),
                location: directive.keyword.location.clone(),
            };
        }
        diagnostics.push(Diagnostic {
            location: file.location.clone(),
            severity: Severity::Warning,
            message: format!("unknown display-file keyword: {}", file.text),
        });
        return ParsedSetting {
            keyword: SessionKeyword::Unknown(file.text.clone()),
            arguments: directive.arguments[1..].to_vec(),
            location: directive.keyword.location.clone(),
        };
    }
    let keyword = SessionKeyword::parse_root(&root)
        .unwrap_or_else(|| SessionKeyword::Unknown(directive.keyword.text.clone()));
    ParsedSetting {
        keyword,
        arguments: directive.arguments.clone(),
        location: directive.keyword.location.clone(),
    }
}

fn validate_file_date(directive: &crate::Directive, arguments: &[Token]) -> Result<(), Diagnostic> {
    let mode = argument(directive, 1, "date mode or format")?;
    let valid_mode = matches!(
        mode.text.to_ascii_lowercase().as_str(),
        "automatic" | "manual" | "none" | "yymmdd" | "mm/dd/yy" | "mm-dd-yy" | "dd"
    );
    if !valid_mode {
        return Err(invalid_value(
            directive,
            Some(mode),
            "invalid File Date mode or format",
        ));
    }
    if arguments.len() > 2 {
        return Err(invalid_value(
            directive,
            arguments.get(2),
            "too many File Date values",
        ));
    }
    if let Some(style) = arguments.get(1)
        && !matches!(
            style.text.to_ascii_lowercase().as_str(),
            "mm-dd-yy" | "dd-mm-yy" | "yy-mm-dd" | "yymmdd"
        )
    {
        return Err(invalid_value(
            directive,
            Some(style),
            "invalid File Date style",
        ));
    }
    Ok(())
}

pub(crate) fn is_v4_root(directive: &crate::Directive) -> bool {
    match directive.keyword.text.to_ascii_lowercase().as_str() {
        "listen" | "nodes" | "admin" | "door" | "binkp" | "areafix" => true,
        "ssh" | "rlogin" | "idle" | "ban" | "proxy" | "charset" | "event" | "debug" => {
            directive.arguments.first().is_some_and(|token| {
                match directive.keyword.text.to_ascii_lowercase().as_str() {
                    "ssh" => matches!(
                        token.text.to_ascii_lowercase().as_str(),
                        "hostkey" | "ecdsahostkey" | "guest" | "autologin"
                    ),
                    "rlogin" => token.is_keyword("autologin"),
                    "idle" => token.is_keyword("timeout"),
                    "ban" => matches!(
                        token.text.to_ascii_lowercase().as_str(),
                        "attempts"
                            | "window"
                            | "duration"
                            | "deny"
                            | "allow"
                            | "rate"
                            | "ratewindow"
                    ),
                    "proxy" => token.is_keyword("allow"),
                    "charset" => token.is_keyword("default"),
                    "event" => token.is_keyword("action"),
                    "debug" => token.is_keyword("log"),
                    _ => false,
                }
            })
        }
        "path" => directive
            .arguments
            .first()
            .is_some_and(|token| token.is_keyword("database") || token.is_keyword("remap")),
        _ => false,
    }
}

fn parse_v4(v4: &mut V4Settings, directive: &crate::Directive) -> Result<(), Diagnostic> {
    match directive.keyword.text.to_ascii_lowercase().as_str() {
        "listen" => parse_listener(v4, directive),
        "ssh" => parse_ssh(v4, directive),
        "rlogin" => {
            v4.rlogin_auto_login = parse_switch(directive)?;
            Ok(())
        }
        "path" => parse_v4_path(v4, directive),
        "nodes" => {
            require_argument_count(directive, 1)?;
            v4.nodes = parse_positive(
                argument(directive, 0, "node count")?,
                directive,
                "Nodes must be greater than zero",
            )?;
            Ok(())
        }
        "idle" => {
            require_argument_count(directive, 2)?;
            v4.idle_timeout = parse_duration(argument(directive, 1, "duration")?, directive)?;
            Ok(())
        }
        "ban" => parse_ban(v4, directive),
        "proxy" => {
            require_argument_count(directive, 2)?;
            let cidr = argument(directive, 1, "IP address or CIDR")?;
            validate_cidr(cidr, directive)?;
            v4.proxy_allow.push(cidr.text.clone());
            Ok(())
        }
        "event" => parse_event_action(v4, directive),
        "door" => crate::doors::apply(&mut v4.doors, directive),
        "binkp" => crate::binkp::apply(&mut v4.binkp, directive),
        "areafix" => crate::areafix::apply(&mut v4.areafix, directive),
        "debug" => parse_debug(v4, directive),
        "admin" => {
            require_argument_count(directive, 2)?;
            v4.admin_socket = Some(nonempty_argument(directive, 1, "socket path")?.text.clone());
            Ok(())
        }
        "charset" => {
            require_argument_count(directive, 2)?;
            let charset = argument(directive, 1, "charset")?;
            v4.charset_default = charset.text.parse::<Charset>().map_err(|_| {
                invalid_value(directive, Some(charset), "unsupported Charset Default")
            })?;
            Ok(())
        }
        _ => Err(unknown_v4_setting(directive)),
    }
}

fn parse_event_action(v4: &mut V4Settings, directive: &crate::Directive) -> Result<(), Diagnostic> {
    let number = argument(directive, 1, "event errorlevel")?;
    let errorlevel = parse_positive(
        number,
        directive,
        "Event Action requires a nonzero errorlevel",
    )?;
    let name = nonempty_argument(directive, 2, "event action name")?;
    if v4
        .event_actions
        .iter()
        .any(|action| action.errorlevel == errorlevel)
    {
        return Err(invalid_value(
            directive,
            Some(number),
            "duplicate Event Action errorlevel",
        ));
    }
    if v4
        .event_actions
        .iter()
        .any(|action| action.name.eq_ignore_ascii_case(&name.text))
    {
        return Err(invalid_value(
            directive,
            Some(name),
            "duplicate Event Action name",
        ));
    }
    let mode = argument(directive, 3, "event action mode")?;
    let exclusive = if mode.is_keyword("exclusive") {
        true
    } else if mode.is_keyword("shared") {
        false
    } else {
        return Err(invalid_value(
            directive,
            Some(mode),
            "event mode must be shared or exclusive",
        ));
    };
    let kind = argument(directive, 4, "event action kind")?;
    let kind = if kind.is_keyword("command") {
        let program = nonempty_argument(directive, 5, "event program")?
            .text
            .clone();
        let args = directive.arguments[6..]
            .iter()
            .map(|arg| arg.text.clone())
            .collect();
        EventActionKind::Command { program, args }
    } else if kind.is_keyword("maxtoss") {
        let direction = argument(directive, 5, "maxtoss direction")?;
        let direction = if direction.is_keyword("in") {
            TossDirection::In
        } else if direction.is_keyword("out") {
            TossDirection::Out
        } else {
            return Err(invalid_value(
                directive,
                Some(direction),
                "maxtoss direction must be in or out",
            ));
        };
        let program = if directive.arguments.len() > 6 {
            require_argument_count(directive, 7)?;
            Some(
                nonempty_argument(directive, 6, "maxtoss program")?
                    .text
                    .clone(),
            )
        } else {
            None
        };
        EventActionKind::Maxtoss { direction, program }
    } else if kind.is_keyword("maintenance") && exclusive {
        require_argument_count(directive, 5)?;
        EventActionKind::Maintenance
    } else {
        return Err(invalid_value(
            directive,
            Some(kind),
            "expected command, maxtoss, or exclusive maintenance",
        ));
    };
    v4.event_actions.push(EventAction {
        errorlevel,
        name: name.text.clone(),
        exclusive,
        kind,
    });
    Ok(())
}

fn parse_listener(v4: &mut V4Settings, directive: &crate::Directive) -> Result<(), Diagnostic> {
    let transport = match argument(directive, 0, "transport")?
        .text
        .to_ascii_lowercase()
        .as_str()
    {
        "telnet" => Transport::Telnet,
        "rlogin" => Transport::RLogin,
        "ssh" => Transport::Ssh,
        _ => {
            return Err(invalid_value(
                directive,
                directive.arguments.first(),
                "unknown listener transport",
            ));
        }
    };
    let address = argument(directive, 1, "address or off")?;
    require_argument_count(directive, 2)?;
    let address =
        if address.is_keyword("off") {
            None
        } else {
            Some(parse_listen_address(&address.text).ok_or_else(|| {
                invalid_value(directive, Some(address), "invalid listener address")
            })?)
        };
    set_listener(v4, transport, address, directive)
}

/// Parses `address:port`, where `*:port` means every IPv4 and IPv6 address.
/// The server binds `[::]` as a dual-stack socket and falls back to IPv4
/// when the host has no IPv6.
pub(crate) fn parse_listen_address(text: &str) -> Option<SocketAddr> {
    match text.strip_prefix("*:") {
        Some(port) => Some(SocketAddr::new(
            std::net::Ipv6Addr::UNSPECIFIED.into(),
            port.parse().ok()?,
        )),
        None => SocketAddr::from_str(text).ok(),
    }
}

fn parse_debug(v4: &mut V4Settings, directive: &crate::Directive) -> Result<(), Diagnostic> {
    let path = argument(directive, 1, "log path or off")?;
    if path.is_keyword("off") {
        require_argument_count(directive, 2)?;
        v4.debug_log = None;
        return Ok(());
    }
    if directive.arguments.len() > 3 {
        return Err(invalid_value(
            directive,
            directive.arguments.get(3),
            "expected Debug Log <path> [filter]",
        ));
    }
    v4.debug_log = Some(DebugLog {
        path: nonempty_argument(directive, 1, "log path")?.text.clone(),
        filter: directive.arguments.get(2).map_or_else(
            || DebugLog::DEFAULT_FILTER.to_owned(),
            |filter| filter.text.clone(),
        ),
    });
    Ok(())
}

fn parse_ssh(v4: &mut V4Settings, directive: &crate::Directive) -> Result<(), Diagnostic> {
    match directive
        .arguments
        .first()
        .map(|token| token.text.to_ascii_lowercase())
        .as_deref()
    {
        Some("hostkey") => {
            require_argument_count(directive, 2)?;
            v4.ssh_host_key = Some(
                nonempty_argument(directive, 1, "host-key path")?
                    .text
                    .clone(),
            );
            Ok(())
        }
        Some("ecdsahostkey") => {
            require_argument_count(directive, 2)?;
            v4.ssh_ecdsa_host_key = Some(
                nonempty_argument(directive, 1, "ECDSA host-key path")?
                    .text
                    .clone(),
            );
            Ok(())
        }
        Some("guest") => {
            require_argument_count(directive, 2)?;
            let guest = nonempty_argument(directive, 1, "guest name or new")?;
            v4.ssh_guest = Some(if guest.is_keyword("new") {
                SshGuest::NewUser
            } else {
                SshGuest::Account(guest.text.clone())
            });
            Ok(())
        }
        Some("autologin") => {
            v4.ssh_auto_login = parse_switch(directive)?;
            Ok(())
        }
        _ => Err(unknown_v4_setting(directive)),
    }
}

fn parse_v4_path(v4: &mut V4Settings, directive: &crate::Directive) -> Result<(), Diagnostic> {
    match directive
        .arguments
        .first()
        .map(|token| token.text.to_ascii_lowercase())
        .as_deref()
    {
        Some("database") => {
            require_argument_count(directive, 2)?;
            v4.database_path
                .clone_from(&nonempty_argument(directive, 1, "database path")?.text);
        }
        Some("remap") => {
            require_argument_count(directive, 3)?;
            let source = argument(directive, 1, "DOS path prefix")?;
            let target = argument(directive, 2, "native path prefix")?;
            if source.text.is_empty() || target.text.is_empty() {
                return Err(invalid_value(
                    directive,
                    Some(source),
                    "Path Remap prefixes cannot be empty",
                ));
            }
            v4.path_remaps
                .push(PathRemap::new(&source.text, PathBuf::from(&target.text)));
        }
        _ => return Err(unknown_v4_setting(directive)),
    }
    Ok(())
}

fn parse_ban(v4: &mut V4Settings, directive: &crate::Directive) -> Result<(), Diagnostic> {
    match directive
        .arguments
        .first()
        .map(|token| token.text.to_ascii_lowercase())
        .as_deref()
    {
        Some("rate") => {
            require_argument_count(directive, 2)?;
            v4.ban_rate = parse_positive(
                argument(directive, 1, "connection count")?,
                directive,
                "Ban Rate must be greater than zero",
            )?;
        }
        Some("ratewindow") => {
            require_argument_count(directive, 2)?;
            v4.ban_rate_window = parse_duration(argument(directive, 1, "duration")?, directive)?;
        }
        Some("attempts") => {
            require_argument_count(directive, 2)?;
            v4.ban_attempts = parse_positive(
                argument(directive, 1, "attempt count")?,
                directive,
                "Ban Attempts must be greater than zero",
            )?;
        }
        Some("window") => {
            require_argument_count(directive, 2)?;
            v4.ban_window = parse_duration(argument(directive, 1, "duration")?, directive)?;
        }
        Some("duration") => {
            require_argument_count(directive, 2)?;
            v4.ban_duration = parse_duration(argument(directive, 1, "duration")?, directive)?;
        }
        Some("deny" | "allow") => {
            require_argument_count(directive, 2)?;
            let cidr = argument(directive, 1, "IP address or CIDR")?;
            validate_cidr(cidr, directive)?;
            if directive.arguments[0].is_keyword("deny") {
                v4.ban_deny.push(cidr.text.clone());
            } else {
                v4.ban_allow.push(cidr.text.clone());
            }
        }
        _ => return Err(unknown_v4_setting(directive)),
    }
    Ok(())
}

fn unknown_v4_setting(directive: &crate::Directive) -> Diagnostic {
    Diagnostic::error(
        directive.keyword.location.clone(),
        "unknown Imperator max.ctl setting",
    )
}

fn set_listener(
    v4: &mut V4Settings,
    transport: Transport,
    address: Option<SocketAddr>,
    directive: &crate::Directive,
) -> Result<(), Diagnostic> {
    let Some((_, current)) = v4.listeners.iter_mut().find(|(kind, _)| *kind == transport) else {
        return Err(Diagnostic::error(
            directive.keyword.location.clone(),
            "listener is missing its default entry",
        ));
    };
    *current = address;
    Ok(())
}

fn parse_switch(directive: &crate::Directive) -> Result<bool, Diagnostic> {
    match directive.arguments.get(1) {
        None => Ok(true),
        Some(value) if directive.arguments.len() == 2 => {
            match value.text.to_ascii_lowercase().as_str() {
                "on" | "yes" | "true" => Ok(true),
                "off" | "no" | "false" => Ok(false),
                _ => Err(invalid_value(directive, Some(value), "expected on or off")),
            }
        }
        Some(value) => Err(invalid_value(directive, Some(value), "expected on or off")),
    }
}

fn parse_duration(token: &Token, directive: &crate::Directive) -> Result<Duration, Diagnostic> {
    let value = token.text.as_str();
    let (digits, multiplier) = match value.chars().last() {
        Some('s' | 'S') => (&value[..value.len() - 1], 1_u64),
        Some('m' | 'M') => (&value[..value.len() - 1], 60),
        Some('h' | 'H') => (&value[..value.len() - 1], 60 * 60),
        _ => (value, 1),
    };
    let seconds = digits
        .parse::<u64>()
        .ok()
        .and_then(|amount| amount.checked_mul(multiplier))
        .filter(|seconds| *seconds > 0)
        .ok_or_else(|| invalid_value(directive, Some(token), "invalid positive duration"))?;
    Ok(Duration::from_secs(seconds))
}

fn validate_cidr(token: &Token, directive: &crate::Directive) -> Result<(), Diagnostic> {
    let Some((address, prefix)) = token.text.split_once('/') else {
        return IpAddr::from_str(&token.text)
            .map(|_| ())
            .map_err(|_| invalid_value(directive, Some(token), "invalid IP address or CIDR"));
    };
    let ip = IpAddr::from_str(address)
        .map_err(|_| invalid_value(directive, Some(token), "invalid IP address or CIDR"))?;
    let bits = if ip.is_ipv4() { 32 } else { 128 };
    let prefix = prefix
        .parse::<u8>()
        .ok()
        .filter(|prefix| u32::from(*prefix) <= bits);
    if prefix.is_some() {
        Ok(())
    } else {
        Err(invalid_value(
            directive,
            Some(token),
            "invalid CIDR prefix length",
        ))
    }
}

fn parse_positive<T>(
    token: &Token,
    directive: &crate::Directive,
    message: &str,
) -> Result<T, Diagnostic>
where
    T: FromStr + PartialEq + Default,
{
    token
        .text
        .parse::<T>()
        .ok()
        .filter(|value| *value != T::default())
        .ok_or_else(|| invalid_value(directive, Some(token), message))
}

fn required_value(
    directive: &crate::Directive,
    values: &[Token],
    expected: &str,
) -> Result<String, Diagnostic> {
    values
        .first()
        .map(|token| token.text.clone())
        .ok_or_else(|| {
            Diagnostic::error(
                directive.keyword.location.clone(),
                format!("{} requires {expected}", directive.keyword.text),
            )
        })
}

fn required_joined_value(
    directive: &crate::Directive,
    values: &[Token],
    expected: &str,
) -> Result<String, Diagnostic> {
    let value = join_values(values);
    if value.is_empty() {
        Err(Diagnostic::error(
            directive.keyword.location.clone(),
            format!("{} requires {expected}", directive.keyword.text),
        ))
    } else {
        Ok(value)
    }
}

fn nonempty_argument<'a>(
    directive: &'a crate::Directive,
    index: usize,
    expected: &str,
) -> Result<&'a Token, Diagnostic> {
    let token = argument(directive, index, expected)?;
    if token.text.is_empty() {
        Err(invalid_value(
            directive,
            Some(token),
            &format!("{expected} cannot be empty"),
        ))
    } else {
        Ok(token)
    }
}

fn join_values(values: &[Token]) -> String {
    values
        .iter()
        .map(|token| token.text.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

fn argument<'a>(
    directive: &'a crate::Directive,
    index: usize,
    expected: &str,
) -> Result<&'a Token, Diagnostic> {
    directive.arguments.get(index).ok_or_else(|| {
        Diagnostic::error(
            directive.keyword.location.clone(),
            format!("{} requires {expected}", directive.keyword.text),
        )
    })
}

fn require_argument_count(directive: &crate::Directive, expected: usize) -> Result<(), Diagnostic> {
    if directive.arguments.len() == expected {
        Ok(())
    } else {
        let token = directive
            .arguments
            .get(expected)
            .or_else(|| directive.arguments.last())
            .unwrap_or(&directive.keyword);
        Err(Diagnostic::error(
            token.location.clone(),
            format!(
                "{} expects {} argument{}",
                directive.keyword.text,
                expected,
                if expected == 1 { "" } else { "s" }
            ),
        ))
    }
}

fn invalid_value(directive: &crate::Directive, token: Option<&Token>, message: &str) -> Diagnostic {
    Diagnostic::error(
        token.map_or_else(
            || directive.keyword.location.clone(),
            |value| value.location.clone(),
        ),
        message,
    )
}

fn at_section(section: &Section, message: &str) -> Diagnostic {
    Diagnostic::error(section.header.keyword.location.clone(), message)
}
