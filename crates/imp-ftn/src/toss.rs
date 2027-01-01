//! Authenticated, transactional inbound FTN mail processing.

use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use imp_config::ArchiverDefinitions;
use imp_config::squish::{AreaKind, DupeCheck, Inbound, SquishConfig, SquishOption};
use imp_core::charset::{Charset, CharsetError, ControlMode};
use imp_core::ftn_address::FtnAddress;
use imp_core::timestamp::FtsDate;
use imp_paths::{PathError, SysPath};
use imp_store::ftn::NetmailDelivery;
use imp_store::messages::{self, Attributes, MessageData, MessageKey};
use imp_store::rusqlite::{Connection, Transaction};
use imp_store::{Database, ftn, ftn_echoes, ftn_links};
use jiff::ZonedDateTime;
use sha2::{Digest, Sha256};

use crate::{areafix::Robot, bundle, packet};

const MAX_INBOUND_BYTES: u64 = 64 * 1024 * 1024;

/// Why an inbound file or packet could not be tossed.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// There is no configured local address.
    #[error("configure at least one local FTN address before tossing mail")]
    NoAddress,
    /// The packet envelope names a different recipient.
    #[error("packet is addressed to {0}, not a local FTN address")]
    Recipient(FtnAddress),
    /// Packet authentication did not match the sending link.
    #[error("packet password did not match for link {0}")]
    Password(FtnAddress),
    /// The link has conflicting credentials or an invalid configured password.
    #[error("invalid or ambiguous packet password configuration for link {0}")]
    PasswordConfig(FtnAddress),
    /// The packet is too large to stage.
    #[error("inbound FTN file exceeds {MAX_INBOUND_BYTES} bytes")]
    Limit,
    /// Invalid packet framing.
    #[error(transparent)]
    Packet(#[from] packet::Error),
    /// Invalid or unsupported bundle.
    #[error(transparent)]
    Bundle(#[from] bundle::Error),
    /// Configured inbound path failed resolution.
    #[error(transparent)]
    Path(#[from] PathError),
    /// Filesystem operation failed.
    #[error(transparent)]
    Io(#[from] io::Error),
    /// Message text could not be decoded.
    #[error(transparent)]
    Charset(#[from] CharsetError),
    /// The database transaction did not commit.
    #[error(transparent)]
    Store(#[from] imp_store::Error),
}

/// Results of successful packet transactions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    /// Newly accepted messages.
    pub accepted: usize,
    /// Duplicate messages (saved or discarded according to policy).
    pub duplicates: usize,
    /// Messages stored in the bad-message area.
    pub bad: usize,
    /// Messages excluded by the inbound directory's configuration.
    pub skipped: usize,
    /// Byte-identical packets previously committed.
    pub replayed_packets: usize,
    /// Accepted netmail for a local AKA, also included in `accepted`.
    pub local_netmail: usize,
    /// Accepted netmail queued for routing, also included in `accepted`.
    pub transit_netmail: usize,
}

impl Counts {
    fn add(&mut self, other: Self) {
        self.accepted += other.accepted;
        self.duplicates += other.duplicates;
        self.bad += other.bad;
        self.skipped += other.skipped;
        self.replayed_packets += other.replayed_packets;
        self.local_netmail += other.local_netmail;
        self.transit_netmail += other.transit_netmail;
    }
}

/// An inbox failure, reported without removing the input.
#[derive(Debug)]
pub struct Failure {
    /// Inbound path, or the directory if scanning it failed.
    pub path: PathBuf,
    /// Name of the packet inside a bundle, if applicable.
    pub member: Option<String>,
    /// Reason the input failed.
    pub error: Error,
}

/// Results for a complete inbox pass. Independent packets may succeed even if some fail.
#[derive(Debug, Default)]
pub struct Report {
    /// Counts from committed transactions.
    pub counts: Counts,
    /// Failures requiring operator attention.
    pub failures: Vec<Failure>,
}

impl Report {
    fn record(&mut self, path: &Path, member: Option<String>, result: Result<Counts, Error>) {
        match result {
            Ok(counts) => self.counts.add(counts),
            Err(error) => self.failures.push(Failure {
                path: path.to_owned(),
                member,
                error,
            }),
        }
    }
}

/// An inbound mail-job worker using existing Squish settings.
pub struct Tosser<'a> {
    db: &'a Database,
    config: &'a SquishConfig,
    robot: Option<&'a Robot<'a>>,
}

impl<'a> Tosser<'a> {
    /// Creates a tosser. Link the Squish areas to the BBS areas before constructing it.
    pub fn new(db: &'a Database, config: &'a SquishConfig) -> Self {
        Self {
            db,
            config,
            robot: None,
        }
    }

    /// Enables local AreaFix processing with the already loaded site policy.
    #[must_use]
    pub fn with_robot(mut self, robot: &'a Robot<'a>) -> Self {
        self.robot = Some(robot);
        self
    }

    /// Tosses one loose packet. This is a blocking mail-job operation.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid or unauthorized packet or failed transaction.
    pub fn toss_packet(&self, bytes: &[u8]) -> Result<Counts, Error> {
        self.toss(bytes, false)
    }

    /// Processes positively identified inbox files in the configured directories.
    /// Run this on a mail-job worker, not a session runtime thread. The caller or
    /// mailer manages file claiming and removal; this function never mutates the inbox.
    pub async fn toss_inbound(&self, paths: &SysPath, archivers: &ArchiverDefinitions) -> Report {
        self.toss_inboxes(paths, archivers, &self.config.inbound, false)
            .await
    }

    pub(crate) async fn toss_mailer_inbox(
        &self,
        paths: &SysPath,
        archivers: &ArchiverDefinitions,
        inbox: &Inbound,
    ) -> Report {
        self.toss_inboxes(paths, archivers, std::slice::from_ref(inbox), true)
            .await
    }

    async fn toss_inboxes(
        &self,
        paths: &SysPath,
        archivers: &ArchiverDefinitions,
        inboxes: &[Inbound],
        consume: bool,
    ) -> Report {
        let mut report = Report::default();
        for inbound in inboxes {
            match files(paths, inbound) {
                Ok(files) => {
                    for (path, bundled) in files {
                        let failures_before = report.failures.len();
                        match read_bounded(&path) {
                            Ok(bytes) if bundled => {
                                match bundle::unpack(&bytes, archivers, paths).await {
                                    Ok(members) => {
                                        for member in members {
                                            report.record(
                                                &path,
                                                Some(member.name),
                                                self.toss(&member.bytes, inbound.no_echo),
                                            );
                                        }
                                    }
                                    Err(error) => report.record(&path, None, Err(error.into())),
                                }
                            }
                            Ok(bytes) => {
                                report.record(&path, None, self.toss(&bytes, inbound.no_echo));
                            }
                            Err(error) => report.record(&path, None, Err(error)),
                        }
                        if consume
                            && failures_before == report.failures.len()
                            && let Err(error) = std::fs::remove_file(&path)
                        {
                            report.record(&path, None, Err(error.into()));
                        }
                    }
                }
                Err(error) => report.record(Path::new(&inbound.path), None, Err(error)),
            }
        }
        report
    }

    fn toss(&self, bytes: &[u8], no_echo: bool) -> Result<Counts, Error> {
        if bytes.len() as u64 > MAX_INBOUND_BYTES {
            return Err(Error::Limit);
        }
        let mut packet = packet::Packet::decode(bytes)?;
        let digest = Sha256::digest(bytes).into();
        self.db.write(|tx| {
            if ftn::packet_committed(tx, &digest)? {
                return Ok(Ok(Counts {
                    replayed_packets: 1,
                    ..Counts::default()
                }));
            }
            let verified = match self.authenticate(tx, &mut packet.header) {
                Ok(verified) => verified,
                Err(error) => return Ok(Err(error)),
            };
            let items = match self.decode_items(&packet) {
                Ok(items) => items,
                Err(error) => return Ok(Err(error)),
            };
            ftn::record_packet(tx, &digest)?;
            let mut counts = Counts::default();
            let link = &packet.header.origin;
            let peer = PacketPeer {
                address: link,
                local: &packet.header.destination,
                verified,
            };
            for item in &items {
                if item.tag.is_some() {
                    self.store_echo(tx, item, &peer, no_echo, &mut counts)?;
                } else {
                    self.store_netmail(tx, item, link, verified, &mut counts)?;
                }
            }
            Ok(Ok(counts))
        })?
    }

    fn decode_items(&self, packet: &packet::Packet) -> Result<Vec<Incoming>, Error> {
        let arrived = ZonedDateTime::now().datetime();
        packet
            .messages
            .iter()
            .map(|message| {
                let mut item = decode_message(message, &packet.header)?;
                item.data.arrived_at = Some(arrived);
                if item.tag.is_none() && item.problem.is_none() {
                    if let Err(problem) = netmail_addresses(&mut item.data) {
                        item.problem = Some(problem);
                    } else if !item.data.dest.as_ref().is_some_and(|dest| {
                        self.config
                            .addresses
                            .iter()
                            .any(|aka| aka.matches_aka(dest))
                    }) {
                        item.data.attributes |= Attributes::IN_TRANSIT;
                    }
                }
                Ok(item)
            })
            .collect()
    }

    fn authenticate(&self, conn: &Connection, header: &mut packet::Header) -> Result<bool, Error> {
        let primary = self.config.addresses.first().ok_or(Error::NoAddress)?;
        for address in [&mut header.origin, &mut header.destination] {
            if address.zone == 0 {
                address.zone = primary.zone;
            }
        }
        if !self
            .config
            .addresses
            .iter()
            .any(|aka| aka.matches_aka(&header.destination))
        {
            return Err(Error::Recipient(header.destination.clone()));
        }
        let link = &header.origin;
        if let Some(secret) = Self::link_password(conn, self.config, link)? {
            if !secret
                .as_bytes()
                .eq_ignore_ascii_case(header.password.as_bytes())
            {
                return Err(Error::Password(link.clone()));
            }
            return Ok(!secret.as_bytes().is_empty());
        }
        Ok(false)
    }

    pub(crate) fn link_password(
        conn: &Connection,
        config: &SquishConfig,
        link: &FtnAddress,
    ) -> Result<Option<packet::Password>, Error> {
        let encode = |secret: &str| {
            Charset::Cp437
                .encode(secret, ControlMode::Text)
                .ok()
                .and_then(|bytes| packet::Password::new(&bytes).ok())
                .ok_or_else(|| Error::PasswordConfig(link.clone()))
        };
        if ftn_links::initialized(conn)? {
            return ftn_links::find(&ftn_links::list(conn)?, link)?
                .and_then(|link| link.credentials.packet.as_deref())
                .map(encode)
                .transpose();
        }
        let mut expected = config
            .passwords
            .iter()
            .rev()
            .find(|(address, _)| address == link);
        if expected.is_none() {
            for entry in config
                .passwords
                .iter()
                .rev()
                .filter(|(address, _)| address.matches_aka(link))
            {
                if let Some((address, _)) = expected {
                    if address != &entry.0 {
                        return Err(Error::PasswordConfig(link.clone()));
                    }
                } else {
                    expected = Some(entry);
                }
            }
        }
        expected
            .map(|(_, secret)| encode(secret.as_str()))
            .transpose()
    }

    fn subscribed(conn: &Connection, tag: &str, peer: &FtnAddress) -> imp_store::Result<bool> {
        let links = ftn_links::list(conn)?;
        if let Some(link) = ftn_links::find(&links, peer)? {
            ftn_links::subscribed(conn, tag, &link.address)
        } else {
            Ok(false)
        }
    }

    fn echo_target(
        &self,
        tx: &Transaction<'_>,
        tag: &str,
        peer: &PacketPeer<'_>,
    ) -> imp_store::Result<Option<(String, bool)>> {
        if let Some(area) = self
            .config
            .areas
            .iter()
            .find(|area| area.kind == AreaKind::Echo && area.tag.eq_ignore_ascii_case(tag))
        {
            let authorized = if !self.config.options.contains(&SquishOption::Secure) {
                true
            } else if ftn_links::initialized(tx)? {
                Self::subscribed(tx, tag, peer.address)?
            } else {
                area.links.iter().any(|link| link.matches_aka(peer.address))
            };
            let name = area.message_area.as_deref().unwrap_or(&area.tag).to_owned();
            return Ok(Some((name, authorized)));
        }
        if let Some(echo) = ftn_echoes::list(tx, Some(tag))?.pop() {
            return Ok(Some((echo.area, Self::subscribed(tx, tag, peer.address)?)));
        }
        if let Some(robot) = self.robot
            && peer.verified
        {
            return Ok(robot
                .auto_create(tx, tag, peer.address, peer.local)?
                .map(|echo| (echo.area, true)));
        }
        Ok(None)
    }

    fn store_echo(
        &self,
        tx: &Transaction<'_>,
        item: &Incoming,
        peer: &PacketPeer<'_>,
        no_echo: bool,
        counts: &mut Counts,
    ) -> imp_store::Result<()> {
        if no_echo {
            counts.skipped += 1;
            return Ok(());
        }
        if let Some(problem) = item.problem {
            counts.bad += 1;
            return self.store_bad(tx, item, peer.address, problem);
        }
        let tag = item
            .tag
            .as_deref()
            .ok_or(imp_store::Error::NotFound("FTN echo tag"))?;
        let Some((destination, authorized)) = self.echo_target(tx, tag, peer)? else {
            counts.bad += 1;
            return self.store_bad(tx, item, peer.address, "unknown echo tag");
        };
        if !authorized {
            counts.bad += 1;
            return self.store_bad(tx, item, peer.address, "echo link is not authorized");
        }
        let dedupe = &self.config.duplicates;
        if dedupe.limit != 0 {
            let msgid = item.msgid.as_deref();
            let header = header_hash(&item.data, dedupe.long_header);
            let duplicate = ftn::is_duplicate(
                tx,
                tag,
                if dedupe.check == DupeCheck::Header {
                    None
                } else {
                    msgid
                },
                (dedupe.check != DupeCheck::MsgId).then_some(&header),
            )?;
            if duplicate {
                counts.duplicates += 1;
                if !dedupe.kill {
                    store_message(
                        tx,
                        self.special(AreaKind::Dupe, "DUPES"),
                        item,
                        peer.address,
                        Some("duplicate echo"),
                    )?;
                }
                return Ok(());
            }
            ftn::remember_echo(tx, tag, msgid, &header, dedupe.limit)?;
        }
        counts.accepted += 1;
        store_message(tx, &destination, item, peer.address, None).map(|_| ())
    }

    fn store_netmail(
        &self,
        tx: &Transaction<'_>,
        item: &Incoming,
        link: &FtnAddress,
        verified: bool,
        counts: &mut Counts,
    ) -> imp_store::Result<()> {
        let mut netmail = self
            .config
            .areas
            .iter()
            .filter(|area| area.kind == AreaKind::Net);
        let zone = item.data.orig.as_ref().map(|orig| orig.zone);
        let area = netmail
            .clone()
            .find(|area| Some(area.primary.zone) == zone)
            .or_else(|| netmail.next());
        let destination = area.map_or("NETMAIL", |area| {
            area.message_area.as_deref().unwrap_or(&area.tag)
        });
        if let Some(robot) = self.robot
            && item.data.dest.as_ref().is_some_and(|destination| {
                self.config
                    .addresses
                    .iter()
                    .any(|aka| aka.matches_aka(destination))
            })
        {
            robot.handle_uplink_reply(tx, &item.data, verified)?;
        }
        if let Some(robot) = self.robot
            && robot.matches(&item.data.to_name)
            && item.data.dest.as_ref().is_some_and(|dest| {
                self.config
                    .addresses
                    .iter()
                    .any(|aka| aka.matches_aka(dest))
            })
        {
            if item.problem.is_none() {
                robot.handle(
                    tx,
                    self.config,
                    destination,
                    &item.data,
                    verified.then_some(link),
                )?;
            } else {
                tracing::warn!(%link, "malformed AreaFix request discarded");
            }
            if !robot.kill_requests() {
                let mut data = item.data.clone();
                data.attributes = Attributes::RECEIVED | Attributes::PRIVATE;
                data.subject = "AreaFix request (redacted)".into();
                data.body.clear();
                data.kludges.clear();
                data.seen_by.clear();
                data.path.clear();
                let request = Incoming {
                    data,
                    tag: None,
                    msgid: None,
                    problem: None,
                };
                let stored = store_message(tx, destination, &request, link, None)?;
                ftn::record_netmail(tx, stored.id, NetmailDelivery::Local)?;
            }
            counts.local_netmail += 1;
            counts.accepted += 1;
            return Ok(());
        }
        if let Some(problem) = item.problem {
            counts.bad += 1;
            return self.store_bad(tx, item, link, problem);
        }
        let delivery = if item.data.attributes.contains(Attributes::IN_TRANSIT) {
            counts.transit_netmail += 1;
            NetmailDelivery::Transit
        } else {
            counts.local_netmail += 1;
            NetmailDelivery::Local
        };
        let stored = store_message(tx, destination, item, link, None)?;
        ftn::record_netmail(tx, stored.id, delivery)?;
        counts.accepted += 1;
        Ok(())
    }

    fn store_bad(
        &self,
        tx: &Transaction<'_>,
        item: &Incoming,
        link: &FtnAddress,
        problem: &str,
    ) -> imp_store::Result<()> {
        store_message(
            tx,
            self.special(AreaKind::Bad, "BAD_MSGS"),
            item,
            link,
            Some(problem),
        )
        .map(|_| ())
    }

    fn special(&self, kind: AreaKind, fallback: &'static str) -> &str {
        self.config
            .areas
            .iter()
            .find(|area| area.kind == kind)
            .map_or(fallback, |area| {
                area.message_area.as_deref().unwrap_or(&area.tag)
            })
    }
}

fn files(paths: &SysPath, config: &Inbound) -> Result<Vec<(PathBuf, bool)>, Error> {
    let dir = paths.resolve_existing(&config.path)?;
    let mut result = Vec::new();
    for entry in dir.read_dir()? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let bundle = !config.no_arc && bundle::is_bundle_name(name);
        let packet = !config.no_pkt
            && Path::new(name)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("pkt"));
        if (packet || bundle) && entry.file_type()?.is_file() {
            result.push((entry.path(), bundle));
        }
    }
    result.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    Ok(result)
}

fn read_bounded(path: &Path) -> Result<Vec<u8>, Error> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_INBOUND_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_INBOUND_BYTES {
        return Err(Error::Limit);
    }
    Ok(bytes)
}

struct PacketPeer<'a> {
    address: &'a FtnAddress,
    local: &'a FtnAddress,
    verified: bool,
}

struct Incoming {
    data: MessageData,
    tag: Option<String>,
    msgid: Option<String>,
    problem: Option<&'static str>,
}

fn decode_message(message: &packet::Message, header: &packet::Header) -> Result<Incoming, Error> {
    let mut problem = message.metadata().err().map(|_| "malformed routing list");
    let raw_chrs = message
        .text
        .split(|&byte| matches!(byte, b'\r' | b'\n'))
        .find_map(|line| {
            let (keyword, value) = line.split_at_checked(6)?;
            keyword.eq_ignore_ascii_case(b"\x01CHRS:").then_some(value)
        });
    let announced = raw_chrs
        .map(|value| Charset::Cp437.decode(value, ControlMode::Text))
        .transpose()?;
    let declared = announced
        .as_deref()
        .and_then(|value| value.split_ascii_whitespace().next());
    let mut charset = Charset::Cp437;
    if let Some(chrs) = announced.as_deref() {
        match chrs.parse::<Charset>() {
            Ok(value) => charset = value,
            Err(_) => problem = Some("unknown CHRS encoding"),
        }
    }
    if charset == Charset::Utf8
        && [&message.text, &message.from, &message.to, &message.subject]
            .iter()
            .any(|bytes| std::str::from_utf8(bytes).is_err())
    {
        problem = Some("invalid UTF-8 message");
        charset = Charset::Cp437;
    }
    let decode = |bytes| charset.decode(bytes, ControlMode::Text);
    let wire_date = Charset::Cp437.decode(&message.date, ControlMode::Text)?;
    let written_at = wire_date.parse::<FtsDate>().ok().map(|date| date.0);
    let mut data = MessageData {
        from_name: decode(&message.from)?,
        to_name: decode(&message.to)?,
        subject: decode(&message.subject)?,
        orig: Some(message_address(message.origin, &header.origin)),
        dest: Some(message_address(message.destination, &header.destination)),
        attributes: Attributes(u32::from(message.attributes)).without(
            Attributes::LOCAL | Attributes::IN_TRANSIT | Attributes::SENT | Attributes::RECEIVED,
        ),
        written_at,
        charset: Some(
            if problem.is_some() && charset == Charset::Cp437 {
                "CP437"
            } else {
                declared.unwrap_or("CP437")
            }
            .to_owned(),
        ),
        fts_date: Some(wire_date),
        ..MessageData::default()
    };
    let body = decode(&message.text)?
        .replace("\r\n", "\r")
        .replace('\n', "\r");
    let mut tag = None;
    let mut msgid = None;
    for (index, line) in body.split_inclusive('\r').enumerate() {
        let text = line.trim_end_matches('\r');
        if index == 0
            && let Some(echo) = text.strip_prefix("AREA:")
        {
            tag = Some(echo.trim().to_ascii_uppercase());
        } else if let Some(seen) = text.strip_prefix("SEEN-BY:") {
            data.seen_by.push(seen.trim().to_owned());
        } else if let Some(kludge) = text.strip_prefix('\x01') {
            if let Some(value) = kludge_value(kludge, "PATH") {
                data.path.push(value.to_owned());
            } else {
                if msgid.is_none()
                    && let Some(value) = kludge_value(kludge, "MSGID")
                    && !value.is_empty()
                {
                    msgid = Some(normalize_id(value));
                }
                data.kludges.push(kludge.to_owned());
            }
        } else {
            data.body.push_str(line);
        }
    }
    Ok(Incoming {
        data,
        tag,
        msgid,
        problem,
    })
}

pub(crate) fn normalize_id(value: &str) -> String {
    value
        .split_ascii_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

pub(crate) fn kludge_value<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let (key, value) = line.split_at_checked(name.len())?;
    if !key.eq_ignore_ascii_case(name) {
        return None;
    }
    if value.is_empty() {
        return Some(value);
    }
    value
        .strip_prefix(|ch: char| ch == ':' || ch.is_ascii_whitespace())
        .map(str::trim)
}

fn message_address(address: packet::NetNode, envelope: &FtnAddress) -> FtnAddress {
    FtnAddress {
        zone: envelope.zone,
        net: address.net,
        node: address.node,
        point: 0,
        domain: envelope.domain.clone(),
    }
}

fn netmail_addresses(data: &mut MessageData) -> Result<(), &'static str> {
    let (Some(mut origin), Some(mut destination)) = (data.orig.clone(), data.dest.clone()) else {
        return Err("missing netmail address");
    };
    let mut intl = None;
    let mut from_point = None;
    let mut to_point = None;
    for kludge in &data.kludges {
        if let Some(value) = kludge_value(kludge, "INTL") {
            let mut parts = value.split_ascii_whitespace();
            let to = parts
                .next()
                .and_then(|part| intl_address(part, &destination));
            let from = parts.next().and_then(|part| intl_address(part, &origin));
            let (Some(to), Some(from), None, None) = (to, from, parts.next(), &intl) else {
                return Err("invalid or repeated INTL");
            };
            intl = Some((to, from));
        } else if let Some(value) = kludge_value(kludge, "FMPT") {
            read_point(value, &mut from_point).map_err(|()| "invalid or repeated FMPT")?;
        } else if let Some(value) = kludge_value(kludge, "TOPT") {
            read_point(value, &mut to_point).map_err(|()| "invalid or repeated TOPT")?;
        }
    }
    if let Some((to, from)) = intl {
        destination = to;
        origin = from;
    }
    if let Some(point) = from_point {
        origin.point = point;
    }
    if let Some(point) = to_point {
        destination.point = point;
    }
    data.orig = Some(origin);
    data.dest = Some(destination);
    Ok(())
}

fn intl_address(value: &str, fallback: &FtnAddress) -> Option<FtnAddress> {
    let numeric = value.split_once('@').map_or(value, |(address, _)| address);
    let (zone, rest) = numeric.split_once(':')?;
    let (net, node) = rest.split_once('/')?;
    if zone.is_empty() || net.is_empty() || node.split('.').any(str::is_empty) {
        return None;
    }
    let mut address = FtnAddress::parse(value)
        .ok()
        .filter(|address| address.zone != 0)?;
    if address.zone == fallback.zone && address.domain.is_none() {
        address.domain.clone_from(&fallback.domain);
    }
    Some(address)
}

fn read_point(value: &str, point: &mut Option<u16>) -> Result<(), ()> {
    if point.is_some() {
        return Err(());
    }
    *point = Some(value.parse().map_err(|_| ())?);
    Ok(())
}

fn header_hash(data: &MessageData, long: bool) -> [u8; 32] {
    let subject = data.subject.trim().to_ascii_lowercase();
    let subject = subject
        .trim_start_matches("re: ")
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .take(if long { usize::MAX } else { 23 })
        .collect::<String>();
    let written = data.written_at.map_or_else(
        || data.fts_date.clone().unwrap_or_default(),
        |date| date.to_string(),
    );
    let mut hash = Sha256::new();
    for field in [
        data.from_name.trim().to_ascii_lowercase(),
        data.to_name.trim().to_ascii_lowercase(),
        subject,
        written,
    ] {
        hash.update((field.len() as u64).to_le_bytes());
        hash.update(field.as_bytes());
    }
    hash.finalize().into()
}

fn store_message(
    tx: &Transaction<'_>,
    destination: &str,
    item: &Incoming,
    link: &FtnAddress,
    rejection: Option<&str>,
) -> imp_store::Result<MessageKey> {
    let area = messages::ensure_area(tx, destination)?;
    let stored = messages::append(tx, area, &item.data)?;
    ftn::record_received(
        tx,
        stored.id,
        &link.to_string(),
        item.tag.as_deref(),
        rejection,
    )?;
    Ok(stored)
}
