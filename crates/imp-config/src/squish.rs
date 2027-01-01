//! Legacy Squish site, area, and routing configuration.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use imp_core::ftn_address::{AddressPart, FtnAddress, FtnAddressPattern, FtnFlavour};
use imp_paths::{PathError, SysPath};

use crate::{
    AreaDefinitions, AreaEntry, Diagnostic, MessageArea, MessageBaseFormat, Severity,
    SourceLocation, Token, lex,
};

/// One `NetFile` directory and its restrictions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inbound {
    /// Raw directory name; resolve through `SysPath` before use.
    pub path: String,
    /// Disable loose packets.
    pub no_pkt: bool,
    /// Disable bundles.
    pub no_arc: bool,
    /// Disable echomail.
    pub no_echo: bool,
}

/// One `Outbound` declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outbound {
    /// Raw base directory; resolve through `SysPath` before use.
    pub path: String,
    /// Primary zone for this base, or `None` for the system's primary zone.
    pub zone: Option<u16>,
}

/// Purpose of a Squish message area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AreaKind {
    /// Echomail.
    Echo,
    /// Netmail.
    Net,
    /// Rejected mail.
    Bad,
    /// Duplicate mail.
    Dupe,
}

/// A configured message area with ordered FTN links.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SquishArea {
    /// Tag, normalized to ASCII uppercase.
    pub tag: String,
    /// Legacy message base path, kept for migration.
    pub path: String,
    /// Role of this area.
    pub kind: AreaKind,
    /// Legacy message base format.
    pub format: MessageBaseFormat,
    /// No local storage.
    pub passthrough: bool,
    /// Use this AKA in outgoing messages.
    pub primary: FtnAddress,
    /// Linked FTN nodes and points.
    pub links: Vec<FtnAddress>,
    /// Full BBS area name, populated by tag matching.
    pub message_area: Option<String>,
    /// Location of the original declaration.
    pub location: SourceLocation,
}

/// Duplicate detection method.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DupeCheck {
    /// Check the FTN message ID.
    MsgId,
    /// Check message headers.
    Header,
    /// Check both.
    Both,
}

/// Duplicate policy for a mail job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Duplicates {
    /// Number of recent entries to track per area.
    pub limit: u16,
    /// Method for identifying duplicates.
    pub check: DupeCheck,
    /// Discard duplicates instead of saving them in a duplicate area.
    pub kill: bool,
    /// Use the extended header signature.
    pub long_header: bool,
}

impl Default for Duplicates {
    fn default() -> Self {
        Self {
            limit: 1000,
            check: DupeCheck::Both,
            kill: false,
            long_header: false,
        }
    }
}

/// Legacy processing options recognized by the parser.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SquishOption {
    /// Verify that echomail came from an authorized link.
    Secure,
    /// Consider zones in the legacy routing checks.
    CheckZones,
    /// Preserve echomail control information.
    SaveControlInfo,
    /// Drop empty messages.
    KillBlank,
    /// Use point directories.
    BinkPoint,
    /// Cooperate with outbound busy flags.
    BusyFlags,
}

/// Packet authentication secret, redacted in debug and diagnostics.
#[derive(Clone, PartialEq, Eq)]
pub struct Password(String);

impl fmt::Debug for Password {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Password([redacted])")
    }
}

impl Password {
    /// Returns the configured secret for packet authentication.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A `Pack` rule mapping destinations to an archiver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackRule {
    /// Name from `compress.cfg`.
    pub archiver: String,
    /// Destination selectors.
    pub destinations: Vec<FtnAddressPattern>,
}

/// Routing rule action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RouteAction {
    /// Deliver directly to the matched destination.
    Send,
    /// Route via a specified hub.
    Route(FtnAddress),
    /// Route via a host, with legacy host-routing semantics.
    HostRoute(FtnAddress),
    /// Gateway for matching destinations.
    GateRoute(FtnAddress),
    /// Zone gate for matching destinations.
    ZoneGate(FtnAddress),
}

/// A routing rule in source order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    /// Delivery action.
    pub action: RouteAction,
    /// Delivery priority. Zone gates do not set a priority.
    pub flavour: Option<FtnFlavour>,
    /// Matching destinations.
    pub destinations: Vec<FtnAddressPattern>,
    /// Exclusions from matching destinations.
    pub except: Vec<FtnAddressPattern>,
    /// Applies to file attachments as well as packets.
    pub files: bool,
    /// Do not archive packets.
    pub no_arc: bool,
    /// Rule location.
    pub location: SourceLocation,
}

/// A parsed site configuration, before any mail is processed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SquishConfig {
    /// System addresses with the primary address first.
    pub addresses: Vec<FtnAddress>,
    /// Directories to scan for received mail.
    pub inbound: Vec<Inbound>,
    /// Outbound spool bases.
    pub outbound: Vec<Outbound>,
    /// Default echomail origin.
    pub origin: Option<String>,
    /// Optional `AREAS.BBS` path.
    pub areas_bbs: Option<String>,
    /// Optional `ROUTE.CFG` path.
    pub routing: Option<String>,
    /// Optional `compress.cfg` path.
    pub compress: Option<String>,
    /// Area definitions in declaration order.
    pub areas: Vec<SquishArea>,
    /// Duplicate settings.
    pub duplicates: Duplicates,
    /// Recognized processing flags.
    pub options: BTreeSet<SquishOption>,
    /// Packet credentials in declaration order; later entries take precedence.
    pub passwords: Vec<(FtnAddress, Password)>,
    /// Default archiver name, when specified.
    pub default_packer: Option<String>,
    /// Per-destination archiver rules.
    pub pack: Vec<PackRule>,
    /// Gateway and routing rules.
    pub routes: Vec<Route>,
    /// Source-located unsupported settings and message-area linkage warnings.
    pub diagnostics: Vec<Diagnostic>,
}

/// Squish config loading failure.
#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    /// A configured path could not be resolved under the system root.
    #[error(transparent)]
    Path(#[from] PathError),
    /// A control file could not be read.
    #[error("cannot read {path:?}: {source}")]
    Io {
        /// Affected file.
        path: PathBuf,
        /// OS error.
        source: io::Error,
    },
    /// A recognized control file statement was malformed.
    #[error(transparent)]
    Parse(#[from] Diagnostic),
}

const EMPTY_ADDRESS: FtnAddress = FtnAddress {
    zone: 0,
    net: 0,
    node: 0,
    point: 0,
    domain: None,
};

impl SquishConfig {
    /// Finds the outbound base for a zone using the same rules as the tosser.
    pub fn outbound_for(&self, zone: u16) -> Option<(&Outbound, u16)> {
        let primary = self.addresses.first()?.zone;
        let for_zone = |zone| {
            self.outbound
                .iter()
                .rev()
                .find(|base| base.zone.unwrap_or(primary) == zone)
        };
        let base = for_zone(zone)
            .or_else(|| for_zone(primary))
            .or_else(|| self.outbound.first())?;
        Some((base, base.zone.unwrap_or(primary)))
    }

    /// Resolves and reads `squish.cfg` and its optional area and route sidecars.
    ///
    /// # Errors
    ///
    /// Returns an error if a file cannot be resolved, read, or parsed.
    pub fn load(paths: &SysPath, path: &str) -> Result<Self, LoadError> {
        let (file, bytes) = read(paths, path)?;
        Self::load_bytes(paths, &file, &bytes)
    }

    /// Parses staged main-file bytes and loads their referenced sidecars.
    ///
    /// # Errors
    ///
    /// Returns an error if the bytes or a referenced sidecar cannot be parsed.
    pub fn load_bytes(paths: &SysPath, file: &Path, bytes: &[u8]) -> Result<Self, LoadError> {
        let mut config = Self::parse(file, bytes)?;
        if let Some(path) = &config.areas_bbs {
            let (file, bytes) = read(paths, path)?;
            config.read_areas_bbs(&file, &bytes)?;
        }
        if let Some(path) = &config.routing {
            let (file, bytes) = read(paths, path)?;
            for line in lex_squish(&file, &bytes)? {
                if matches!(
                    keyword(&line[0]).as_str(),
                    "send" | "route" | "hostroute" | "gateroute" | "zonegate"
                ) {
                    config.add_route(&line[0], &line[1..])?;
                } else {
                    config.warn(&line[0], "unsupported route keyword");
                }
            }
        }
        Ok(config)
    }

    /// Parses the main config without opening any referenced file.
    ///
    /// # Errors
    ///
    /// Returns a located diagnostic for malformed supported settings.
    pub fn parse(file: &Path, bytes: &[u8]) -> Result<Self, Diagnostic> {
        let mut config = Self::default();
        for line in lex_squish(file, bytes)? {
            config.directive(&line[0], &line[1..])?;
        }
        Ok(config)
    }

    /// Merges `AREAS.BBS` echo definitions and its optional origin line.
    ///
    /// # Errors
    ///
    /// Returns a located diagnostic for malformed area declarations.
    pub fn read_areas_bbs(&mut self, file: &Path, bytes: &[u8]) -> Result<(), Diagnostic> {
        for (index, line) in lex_squish(file, bytes)?.into_iter().enumerate() {
            if index == 0
                && let Some((origin, _)) = join(&line).rsplit_once('!')
            {
                self.origin = Some(origin.trim_end().to_owned());
                continue;
            }
            let mut tokens = line.iter();
            let mut path = tokens
                .next()
                .ok_or_else(|| error(&line[0], "missing area path"))?
                .clone();
            let mut markers = String::new();
            while let Some(mark) = path
                .text
                .chars()
                .next()
                .filter(|ch| matches!(ch, '#' | '$'))
            {
                markers.push(mark);
                path.text.remove(0);
                if path.text.is_empty() {
                    path = tokens
                        .next()
                        .ok_or_else(|| error(&line[0], "missing area path"))?
                        .clone();
                }
            }
            let tag = tokens
                .next()
                .ok_or_else(|| error(&path, "missing area tag"))?;
            self.add_area(AreaKind::Echo, tag, &path, tokens.as_slice(), &markers)?;
        }
        Ok(())
    }

    /// Associates local echoes with uniquely matching BBS message-area tags.
    /// Missing and ambiguous tags produce warnings, never arbitrary matches.
    pub fn link_message_areas(&mut self, definitions: &AreaDefinitions) {
        let mut tags = BTreeMap::new();
        index_tags(&definitions.message, &mut tags);
        for area in self
            .areas
            .iter_mut()
            .filter(|area| area.kind == AreaKind::Echo && !area.passthrough)
        {
            match tags.get(&area.tag).map(Vec::as_slice) {
                Some([name]) => area.message_area = Some((*name).to_owned()),
                names => {
                    area.message_area = None;
                    let problem = if names.is_some() {
                        "ambiguous"
                    } else {
                        "missing"
                    };
                    self.diagnostics.push(Diagnostic {
                        location: area.location.clone(),
                        severity: Severity::Warning,
                        message: format!("{problem} msgarea.ctl tag {}", area.tag),
                    });
                }
            }
        }
    }

    fn primary(&self) -> &FtnAddress {
        self.addresses.first().unwrap_or(&EMPTY_ADDRESS)
    }

    fn warn(&mut self, token: &Token, message: &str) {
        self.diagnostics.push(Diagnostic {
            location: token.location.clone(),
            severity: Severity::Warning,
            message: format!("{message}: {}", token.text),
        });
    }

    fn directive(&mut self, key: &Token, args: &[Token]) -> Result<(), Diagnostic> {
        match keyword(key).as_str() {
            "address" => {
                arg(key, args, 0)?;
                let mut previous = self.primary().clone();
                for token in args {
                    previous = address(token, &previous)?;
                    self.addresses.push(previous.clone());
                }
            }
            "netfile" => self.inbound.push(inbound(key, args)?),
            "outbound" => {
                let path = arg(key, args, 0)?.text.clone();
                let zone = args
                    .get(1)
                    .map(decimal)
                    .transpose()?
                    .filter(|zone| *zone != 0);
                self.outbound.push(Outbound { path, zone });
            }
            "areasbbs" => self.areas_bbs = Some(arg(key, args, 0)?.text.clone()),
            "routing" => self.routing = Some(arg(key, args, 0)?.text.clone()),
            "compress" => self.compress = Some(arg(key, args, 0)?.text.clone()),
            "origin" => {
                arg(key, args, 0)?;
                self.origin = Some(join(args));
            }
            "echoarea" | "netarea" | "badarea" | "dupearea" => {
                let kind = match keyword(key).as_str() {
                    "echoarea" => AreaKind::Echo,
                    "netarea" => AreaKind::Net,
                    "badarea" => AreaKind::Bad,
                    _ => AreaKind::Dupe,
                };
                self.add_area(kind, arg(key, args, 0)?, arg(key, args, 1)?, &args[2..], "")?;
            }
            "duplicates" => self.duplicates.limit = decimal(arg(key, args, 0)?)?,
            "dupecheck" => self.dupecheck(args),
            "killdupes" => self.duplicates.kill = true,
            "dupelongheader" => self.duplicates.long_header = true,
            "send" | "route" | "hostroute" | "gateroute" | "zonegate" => {
                self.add_route(key, args)?;
            }
            "password" => {
                let node = address(arg(key, args, 0)?, self.primary())?;
                let secret = arg(key, args, 1)?;
                self.passwords.push((node, Password(secret.text.clone())));
            }
            "defaultpacker" => self.default_packer = Some(arg(key, args, 0)?.text.clone()),
            "pack" => {
                let archiver = arg(key, args, 0)?.text.clone();
                arg(key, args, 1)?;
                let destinations = patterns(&args[1..], self.primary())?;
                self.pack.push(PackRule {
                    archiver,
                    destinations,
                });
            }
            "secure" => {
                self.options.insert(SquishOption::Secure);
            }
            "checkzones" => {
                self.options.insert(SquishOption::CheckZones);
            }
            "savecontrolinfo" => {
                self.options.insert(SquishOption::SaveControlInfo);
            }
            "killblank" => {
                self.options.insert(SquishOption::KillBlank);
            }
            "binkpoint" => {
                self.options.insert(SquishOption::BinkPoint);
            }
            "busyflags" => {
                self.options.insert(SquishOption::BusyFlags);
            }
            _ => self.warn(key, "unsupported Squish keyword"),
        }
        Ok(())
    }

    fn dupecheck(&mut self, args: &[Token]) {
        let mut msgid = false;
        let mut header = false;
        for token in args {
            match keyword(token).as_str() {
                "msgid" => msgid = true,
                "header" => header = true,
                _ => self.warn(token, "unknown duplicate check"),
            }
        }
        self.duplicates.check = match (msgid, header) {
            (true, false) => DupeCheck::MsgId,
            (false, true) => DupeCheck::Header,
            _ => DupeCheck::Both,
        };
    }

    fn add_area(
        &mut self,
        kind: AreaKind,
        tag: &Token,
        path: &Token,
        args: &[Token],
        markers: &str,
    ) -> Result<(), Diagnostic> {
        if self.addresses.is_empty() {
            return Err(error(tag, "declare Address before message areas"));
        }
        let name = tag.text.to_ascii_uppercase();
        let existing = self.areas.iter().position(|area| area.tag == name);
        let mut area = if let Some(index) = existing {
            if self.areas[index].kind != kind {
                return Err(error(tag, "area tag already has a different type"));
            }
            self.areas[index].clone()
        } else {
            SquishArea {
                tag: name,
                path: String::new(),
                kind,
                format: MessageBaseFormat::Sdm,
                passthrough: false,
                primary: self.primary().clone(),
                links: Vec::new(),
                message_area: None,
                location: tag.location.clone(),
            }
        };
        area.path.clone_from(&path.text);
        area.passthrough |= markers.contains('#');
        if markers.contains('$') {
            area.format = MessageBaseFormat::Squish;
        }
        let mut previous = area.primary.clone();
        for token in args {
            if token.is_keyword("#") {
                area.passthrough = true;
            } else if let Some(option) = token.text.strip_prefix(['-', '/']) {
                match option.to_ascii_lowercase().as_str() {
                    "0" => area.passthrough = true,
                    "$" => area.format = MessageBaseFormat::Squish,
                    "f" => area.format = MessageBaseFormat::Sdm,
                    _ if option.starts_with('$') => {
                        area.format = MessageBaseFormat::Squish;
                        self.warn(token, "unsupported Squish purge option");
                    }
                    _ if let Some(aka) = option
                        .strip_prefix(['p', 'P'])
                        .filter(|aka| !aka.is_empty()) =>
                    {
                        area.primary = relative(token, aka, &area.primary)?;
                        previous = area.primary.clone();
                    }
                    _ => self.warn(token, "unsupported Squish area option"),
                }
            } else {
                previous = address(token, &previous)?;
                if !area.links.contains(&previous) {
                    area.links.push(previous.clone());
                }
            }
        }
        if let Some(index) = existing {
            self.areas[index] = area;
        } else {
            self.areas.push(area);
        }
        Ok(())
    }

    fn add_route(&mut self, key: &Token, mut args: &[Token]) -> Result<(), Diagnostic> {
        let verb = keyword(key);
        let flavour = if verb == "zonegate" {
            None
        } else {
            let flavour = match keyword(arg(key, args, 0)?).as_str() {
                "normal" => FtnFlavour::Normal,
                "hold" => FtnFlavour::Hold,
                "direct" => FtnFlavour::Direct,
                "crash" | "express" => FtnFlavour::Crash,
                _ => return Err(error(&args[0], "invalid Squish route flavour")),
            };
            args = &args[1..];
            Some(flavour)
        };
        let mut files = false;
        let mut no_arc = false;
        while let Some((first, rest)) = args.split_first() {
            match keyword(first).as_str() {
                "file" => files = true,
                "noarc" => no_arc = true,
                _ => break,
            }
            args = rest;
        }
        let action = if verb == "send" {
            RouteAction::Send
        } else {
            let hub = address(arg(key, args, 0)?, self.primary())?;
            args = &args[1..];
            match verb.as_str() {
                "route" => RouteAction::Route(hub),
                "hostroute" => RouteAction::HostRoute(hub),
                "gateroute" => RouteAction::GateRoute(hub),
                _ => RouteAction::ZoneGate(hub),
            }
        };
        let split = args.iter().position(|token| token.is_keyword("except"));
        let (destinations, except) = if let Some(index) = split {
            (&args[..index], &args[index + 1..])
        } else {
            (args, &[][..])
        };
        if destinations.is_empty() || (split.is_some() && except.is_empty()) {
            return Err(error(key, "route requires destination patterns"));
        }
        self.routes.push(Route {
            action,
            flavour,
            destinations: patterns(destinations, self.primary())?,
            except: patterns(except, self.primary())?,
            files,
            no_arc,
            location: key.location.clone(),
        });
        Ok(())
    }
}

fn index_tags<'a>(
    entries: &'a [AreaEntry<MessageArea>],
    tags: &mut BTreeMap<String, Vec<&'a str>>,
) {
    for entry in entries {
        match entry {
            AreaEntry::Area(area) => {
                if let Some(tag) = &area.tag {
                    tags.entry(tag.to_ascii_uppercase())
                        .or_default()
                        .push(&area.name);
                }
            }
            AreaEntry::Division(division) => index_tags(&division.children, tags),
        }
    }
}

fn read(paths: &SysPath, path: &str) -> Result<(PathBuf, Vec<u8>), LoadError> {
    let path = paths.resolve_existing(path)?;
    let data = fs::read(&path).map_err(|source| LoadError::Io {
        path: path.clone(),
        source,
    })?;
    Ok((path, data))
}

fn lex_squish(file: &Path, bytes: &[u8]) -> Result<Vec<Vec<Token>>, Diagnostic> {
    let mut source = Vec::with_capacity(bytes.len());
    // Legacy files may have DOS EOF markers and arbitrary bytes inside comments.
    let bytes = bytes.split(|byte| *byte == 0x1a).next().unwrap_or(bytes);
    for line in bytes.split_inclusive(|byte| *byte == b'\n') {
        if let Some(index) = line.iter().position(|byte| *byte == b';') {
            source.extend_from_slice(&line[..index]);
            source.push(b'\n');
        } else {
            source.extend_from_slice(line);
        }
    }
    lex(file, &source)
}

fn error(token: &Token, message: &str) -> Diagnostic {
    Diagnostic::error(token.location.clone(), message)
}

fn arg<'a>(key: &Token, args: &'a [Token], index: usize) -> Result<&'a Token, Diagnostic> {
    args.get(index)
        .filter(|token| !token.text.is_empty())
        .ok_or_else(|| {
            error(
                key,
                &format!("{} requires argument {}", key.text, index + 1),
            )
        })
}

fn keyword(token: &Token) -> String {
    if token.quoted {
        String::new()
    } else {
        token.text.to_ascii_lowercase()
    }
}

fn join(tokens: &[Token]) -> String {
    tokens
        .iter()
        .map(|token| token.text.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

fn decimal(token: &Token) -> Result<u16, Diagnostic> {
    token
        .text
        .parse()
        .map_err(|_| error(token, "expected a decimal number"))
}

fn relative(token: &Token, text: &str, previous: &FtnAddress) -> Result<FtnAddress, Diagnostic> {
    let default = FtnAddress {
        point: 0,
        ..previous.clone()
    };
    FtnAddress::parse_relative(text, &default)
        .ok()
        .filter(|address| !text.is_empty() && address.zone != 0)
        .ok_or_else(|| error(token, "expected an FTN address with a nonzero zone"))
}

fn address(token: &Token, previous: &FtnAddress) -> Result<FtnAddress, Diagnostic> {
    relative(token, &token.text, previous)
}

fn patterns(args: &[Token], primary: &FtnAddress) -> Result<Vec<FtnAddressPattern>, Diagnostic> {
    let mut previous = FtnAddress {
        point: 0,
        ..primary.clone()
    };
    args.iter()
        .map(|token| {
            let pattern = FtnAddressPattern::parse(&token.text, &previous)
                .map_err(|_| error(token, "invalid FTN destination pattern"))?;
            if token.text.is_empty()
                || pattern.zone == AddressPart::Default
                || pattern.zone == AddressPart::Value(0)
            {
                return Err(error(
                    token,
                    "expected a destination pattern with a nonzero zone",
                ));
            }
            if let AddressPart::Value(zone) = pattern.zone {
                previous.zone = zone;
            }
            if let AddressPart::Value(net) = pattern.net {
                previous.net = net;
            }
            if let AddressPart::Value(node) = pattern.node {
                previous.node = node;
            }
            previous.domain.clone_from(&pattern.domain);
            Ok(pattern)
        })
        .collect()
}

fn inbound(key: &Token, mut args: &[Token]) -> Result<Inbound, Diagnostic> {
    let mut result = Inbound {
        path: String::new(),
        no_pkt: false,
        no_arc: false,
        no_echo: false,
    };
    while let Some((option, rest)) = args.split_first() {
        match keyword(option).as_str() {
            "nopkt" => result.no_pkt = true,
            "noarc" => result.no_arc = true,
            "noecho" => result.no_echo = true,
            _ => break,
        }
        args = rest;
    }
    result.path.clone_from(&arg(key, args, 0)?.text);
    Ok(result)
}
