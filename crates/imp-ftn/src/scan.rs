//! Export and forward echomail to a BinkleyTerm-style outbound.

use std::fmt::Write as _;
use std::fs::{File, OpenOptions};
use std::io;

use imp_config::{
    ArchiverDefinitions,
    squish::{AreaKind, SquishConfig},
};
use imp_core::{
    charset::{Charset, CharsetError, ControlMode},
    ftn_address::{FtnAddress, FtnAddressError},
    timestamp::FtsDate,
};
use imp_paths::SysPath;
use imp_store::{
    Database, ftn, ftn_areafix, ftn_echoes, ftn_links,
    messages::{self, Attributes, Message, MessageData},
};
use jiff::civil::{DateTime, Weekday};
use sha2::{Digest, Sha256};

use crate::{bso, bundle, packet, route, toss};

/// Why an outbound operation failed.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// There is no configured local address.
    #[error("configure at least one local FTN address before scanning mail")]
    NoAddress,
    /// A locally queued echo has no Squish definition.
    #[error("no configured FTN echo {0}")]
    Echo(String),
    /// There is no configured outbound base.
    #[error("no BSO outbound configured for {0}")]
    NoOutbound(FtnAddress),
    /// Netmail has no complete logical origin or destination.
    #[error("netmail needs a logical origin and destination with valid zones")]
    MissingAddress,
    /// A routing rule would deliver back here or to the inbound link.
    #[error("netmail route loops through {0}")]
    RouteLoop(FtnAddress),
    /// File operations cannot be passed through as ordinary text netmail.
    #[error("FTN file attaches, requests and updates are not supported by native routing")]
    FileMail,
    /// Configured packer is unknown.
    #[error("unknown FTN packer {0}")]
    Packer(String),
    /// Another scan holds the database's spool lock.
    #[error("outbound FTN scan is already running for this database")]
    Busy,
    /// I/O error acquiring a scan lock.
    #[error("cannot lock outbound FTN scanner: {0}")]
    Lock(io::Error),
    /// Address syntax was invalid.
    #[error(transparent)]
    Address(#[from] FtnAddressError),
    /// Packet encoding or hop information failed.
    #[error(transparent)]
    Packet(#[from] packet::Error),
    /// Validation or packet credentials failed.
    #[error(transparent)]
    Password(#[from] toss::Error),
    /// Bundle creation failed.
    #[error(transparent)]
    Bundle(#[from] bundle::Error),
    /// The BSO could not be updated.
    #[error(transparent)]
    Bso(#[from] bso::Error),
    /// A message could not be encoded.
    #[error(transparent)]
    Charset(#[from] CharsetError),
    /// An export database operation failed.
    #[error(transparent)]
    Store(#[from] imp_store::Error),
}

/// One unsuccessful outbound delivery or message preparation.
#[derive(Debug)]
pub struct Failure {
    /// Message row ID.
    pub message_id: i64,
    /// Link, when already selected.
    pub link: Option<FtnAddress>,
    /// Reason it remains pending.
    pub error: Error,
}

/// Results from an outbound pass.
#[derive(Debug, Default)]
pub struct Report {
    /// New message/link deliveries queued in the BSO.
    pub deliveries: usize,
    /// Messages that finished scanning, including those without eligible links.
    pub completed: usize,
    /// Failures requiring retry or operator attention.
    pub failures: Vec<Failure>,
}

/// An outbound mail-job worker. Use it off the interactive session runtime.
pub struct Scanner<'a> {
    db: &'a Database,
    config: &'a SquishConfig,
    paths: &'a SysPath,
    archivers: &'a ArchiverDefinitions,
}

impl<'a> Scanner<'a> {
    /// Creates a scanner using the active site's configuration.
    pub fn new(
        db: &'a Database,
        config: &'a SquishConfig,
        paths: &'a SysPath,
        archivers: &'a ArchiverDefinitions,
    ) -> Self {
        Self {
            db,
            config,
            paths,
            archivers,
        }
    }

    /// Publishes new and forwarded echoes, retaining work for failed links.
    ///
    /// # Errors
    ///
    /// Returns an error if no pass can start or the database cannot list or update the queue.
    pub async fn scan_echoes(&self) -> Result<Report, Error> {
        let _lock = self.lock()?;
        self.primary()?;
        let mut report = Report::default();
        for pending in self.db.read(ftn::pending_echoes)? {
            if let Err(error) = self.scan_echo(&pending, &mut report).await {
                report.failures.push(Failure {
                    message_id: pending.id,
                    link: None,
                    error,
                });
            }
        }
        Ok(report)
    }

    /// Routes new local and in-transit netmail to its next BSO hop.
    ///
    /// # Errors
    ///
    /// Returns an error if no pass can start or the database cannot list its queue.
    pub async fn route_netmail(&self) -> Result<Report, Error> {
        let _lock = self.lock()?;
        self.primary()?;
        let mut report = Report::default();
        for (id, received_from) in self.db.read(ftn::netmail_exports)? {
            let Some(mut message) = self.db.read(|conn| messages::by_id(conn, id))? else {
                continue;
            };
            let mut hop = None;
            match self
                .send_netmail(&mut message, received_from.as_deref(), &mut hop)
                .await
            {
                Ok(()) => {
                    report.deliveries += 1;
                    report.completed += 1;
                }
                Err(error) => {
                    if let Err(store_error) = self
                        .db
                        .write(|tx| ftn_areafix::record_delivery_failure(tx, id).map(|_| ()))
                    {
                        tracing::warn!(message_id = id, %store_error, "could not record AreaFix delivery failure");
                    }
                    report.failures.push(Failure {
                        message_id: id,
                        link: hop,
                        error,
                    });
                }
            }
        }
        Ok(report)
    }

    async fn send_netmail(
        &self,
        message: &mut Message,
        received_from: Option<&str>,
        hop: &mut Option<FtnAddress>,
    ) -> Result<(), Error> {
        let data = &message.data;
        if data.attributes.intersects(
            Attributes::FILE_ATTACH | Attributes::FILE_REQUEST | Attributes::FILE_UPDATE_REQUEST,
        ) || self
            .db
            .read(|conn| messages::attachment(conn, message.id))?
            .is_some()
        {
            return Err(Error::FileMail);
        }
        let recipient = data
            .dest
            .clone()
            .filter(|address| address.zone != 0)
            .ok_or(Error::MissingAddress)?;
        let origin = data
            .orig
            .clone()
            .filter(|address| address.zone != 0)
            .ok_or(Error::MissingAddress)?;
        let delivery = route::resolve(&self.config.routes, &recipient, data.attributes);
        let link = &delivery.hop;
        *hop = Some(link.clone());
        let received_from = received_from.map(FtnAddress::parse).transpose()?;
        if self.is_local(&recipient)
            || self.is_local(link)
            || received_from
                .as_ref()
                .is_some_and(|sender| sender.matches_aka(link))
        {
            return Err(Error::RouteLoop(link.clone()));
        }
        if received_from.is_none() {
            self.set_ids(message, &origin)?;
        }
        let source = self
            .config
            .addresses
            .iter()
            .find(|aka| same_zone(aka, link))
            .unwrap_or(self.primary()?);
        let mut data = message.data.clone();
        if let Some(subject) = self
            .db
            .read(|conn| ftn_echoes::uplink_subject(conn, message.id))?
        {
            data.subject = subject;
        }
        data.kludges.retain(|line| {
            !["INTL", "FMPT", "TOPT"]
                .iter()
                .any(|keyword| toss::kludge_value(line, keyword).is_some())
        });
        let mut from = origin.clone();
        let mut to = recipient.clone();
        from.point = 0;
        to.point = 0;
        data.kludges.insert(0, format!("INTL {to} {from}"));
        if origin.point != 0 {
            data.kludges.push(format!("FMPT {}", origin.point));
        }
        if recipient.point != 0 {
            data.kludges.push(format!("TOPT {}", recipient.point));
        }
        let payload = packed_message(&data, &origin, &recipient, "", &data.body, "")?;
        let packet = self.packet(source, link, &data, payload)?;
        let destination = self.destination(link)?;
        let locked = destination.lock()?;
        if !delivery.no_arc && self.packer(link).is_some() {
            self.queue_bundle(
                &locked,
                delivery.flavour,
                link,
                timestamp(&data).date().weekday(),
                message.id,
                packet.encode()?,
            )
            .await?;
        } else {
            locked.publish_packet(delivery.flavour, packet)?;
        }
        self.db.write(|tx| ftn::finish_netmail(tx, message.id))?;
        locked.release()?;
        Ok(())
    }

    fn lock(&self) -> Result<File, Error> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.db.path().with_added_extension("ftn.lock"))
            .map_err(Error::Lock)?;
        file.try_lock().map_err(|error| match error {
            std::fs::TryLockError::WouldBlock => Error::Busy,
            std::fs::TryLockError::Error(error) => Error::Lock(error),
        })?;
        Ok(file)
    }

    fn primary(&self) -> Result<&FtnAddress, Error> {
        self.config.addresses.first().ok_or(Error::NoAddress)
    }

    async fn scan_echo(
        &self,
        pending: &ftn::PendingEcho,
        report: &mut Report,
    ) -> Result<(), Error> {
        let (Some(mut message), sent) = self.db.read(|conn| {
            Ok((
                messages::by_id(conn, pending.id)?,
                ftn::echo_links(conn, pending.id)?,
            ))
        })?
        else {
            return Ok(());
        };
        let area = self.echo_route(&pending.tag)?;
        let previous = pending
            .received_from
            .as_deref()
            .map(FtnAddress::parse)
            .transpose()?;
        let mut seen = routing("SEEN-BY", &message.data.seen_by)?;
        let path = routing("PATH", &message.data.path)?;
        if let Some(previous) = &previous
            && previous.point == 0
        {
            seen.push(net_node(previous));
        }
        let seen_scope = previous.as_ref().unwrap_or(&area.primary);
        let mut links = Vec::<&(FtnAddress, bso::Flavour)>::new();
        for recipient in &area.links {
            let (link, _) = recipient;
            let seen_node =
                link.point == 0 && same_zone(seen_scope, link) && seen.contains(&net_node(link));
            if self.is_local(link)
                || previous
                    .as_ref()
                    .is_some_and(|sender| sender.matches_aka(link))
                || seen_node
                || links.iter().any(|(other, _)| other.matches_aka(link))
            {
                continue;
            }
            links.push(recipient);
        }
        if previous.is_none() && !links.is_empty() {
            self.set_ids(&mut message, &area.primary)?;
        }
        let mut failed = false;
        for &(link, flavour) in &links {
            if sent
                .iter()
                .any(|address| address.eq_ignore_ascii_case(&link.to_string()))
            {
                continue;
            }
            let result = self
                .send_echo(
                    &message,
                    EchoDelivery {
                        area: &area,
                        link,
                        flavour: *flavour,
                        seen_scope,
                        seen: &seen,
                        path: &path,
                        recipients: &links,
                        local: previous.is_none(),
                    },
                )
                .await;
            match result {
                Ok(()) => report.deliveries += 1,
                Err(error) => {
                    failed = true;
                    report.failures.push(Failure {
                        message_id: message.id,
                        link: Some(link.clone()),
                        error,
                    });
                }
            }
        }
        if !failed {
            self.db.write(|tx| ftn::finish_echo(tx, message.id))?;
            report.completed += 1;
        }
        Ok(())
    }

    fn echo_route(&self, tag: &str) -> Result<EchoRoute, Error> {
        let configured = self
            .config
            .areas
            .iter()
            .find(|area| area.kind == AreaKind::Echo && area.tag.eq_ignore_ascii_case(tag));
        self.db
            .read(|conn| {
                let (tag, primary) = if let Some(area) = configured {
                    (area.tag.clone(), area.primary.clone())
                } else if let Some(echo) = ftn_echoes::list(conn, Some(tag))?.pop() {
                    (echo.tag, echo.primary)
                } else {
                    return Ok(None);
                };
                if !ftn_links::initialized(conn)?
                    && let Some(area) = configured
                {
                    let links = area
                        .links
                        .iter()
                        .cloned()
                        .map(|link| (link, bso::Flavour::Normal))
                        .collect();
                    return Ok(Some(EchoRoute {
                        tag,
                        primary,
                        links,
                    }));
                }
                let mut links = Vec::new();
                for link in ftn_links::list(conn)? {
                    if ftn_links::subscribed(conn, &tag, &link.address)? {
                        links.push((link.address, link.flavour));
                    }
                }
                Ok(Some(EchoRoute {
                    tag,
                    primary,
                    links,
                }))
            })?
            .ok_or_else(|| Error::Echo(tag.to_owned()))
    }

    fn is_local(&self, link: &FtnAddress) -> bool {
        self.config
            .addresses
            .iter()
            .any(|aka| aka.matches_aka(link))
    }

    fn set_ids(&self, message: &mut Message, fallback: &FtnAddress) -> Result<(), Error> {
        if id_kludge(&message.data, "MSGID").is_some()
            && (message.data.reply_to_uid.is_none() || id_kludge(&message.data, "REPLY").is_some())
        {
            return Ok(());
        }
        self.db.write(|tx| {
            let mut current = messages::by_id(tx, message.id)?
                .ok_or(imp_store::Error::NotFound("FTN export message"))?;
            if id_kludge(&current.data, "MSGID").is_none() {
                current
                    .data
                    .kludges
                    .retain(|line| toss::kludge_value(line, "MSGID").is_none());
                let serial = messages::next_msgid_serial(tx)?;
                let orig = current.data.orig.as_ref().unwrap_or(fallback);
                current
                    .data
                    .kludges
                    .push(format!("MSGID: {orig} {serial:08x}"));
            }
            if id_kludge(&current.data, "REPLY").is_none()
                && let Some(uid) = current.data.reply_to_uid
                && let Some(parent) = messages::by_uid(tx, current.area_id, uid)?
                && let Some(value) = id_kludge(&parent.data, "MSGID")
            {
                current
                    .data
                    .kludges
                    .retain(|line| toss::kludge_value(line, "REPLY").is_none());
                current.data.kludges.push(format!("REPLY: {value}"));
            }
            messages::update(tx, current.area_id, current.uid, &current.data)?;
            *message = current;
            Ok(())
        })?;
        Ok(())
    }

    async fn send_echo(&self, message: &Message, delivery: EchoDelivery<'_>) -> Result<(), Error> {
        let EchoDelivery {
            area,
            link,
            flavour,
            seen_scope,
            seen,
            path,
            recipients,
            local,
        } = delivery;
        let mut seen = if same_zone(seen_scope, link) {
            seen.to_vec()
        } else {
            Vec::new()
        };
        let mut path = path.to_vec();
        seen.extend(
            recipients
                .iter()
                .map(|(peer, _)| peer)
                .filter(|peer| peer.point == 0 && same_zone(peer, link))
                .map(net_node),
        );
        let primary_node = net_node(&area.primary);
        if area.primary.point == 0 {
            if same_zone(&area.primary, link) {
                seen.push(primary_node);
            }
            if path.last() != Some(&primary_node) {
                path.push(primary_node);
            }
        }
        seen.sort_unstable_by_key(|address| (address.net, address.node));
        seen.dedup();
        let mut suffix = String::new();
        write_route(&mut suffix, "SEEN-BY:", &seen);
        write_route(&mut suffix, "\x01PATH:", &path);
        let mut body = message.data.body.replace("\r\n", "\r").replace('\n', "\r");
        if local && !body.split('\r').any(|line| line.starts_with(" * Origin:")) {
            terminate_line(&mut body);
            if !body
                .split('\r')
                .any(|line| line.starts_with("--- ") || line == "---")
            {
                body.push_str("--- Imperator\r");
            }
            let origin = self.config.origin.as_deref().unwrap_or("Imperator");
            if origin.contains(['\r', '\n', '\0']) {
                return Err(packet::Error::Field("origin text").into());
            }
            let address = message.data.orig.as_ref().unwrap_or(&area.primary);
            write!(body, " * Origin: {origin} ({})\r", address.display_v3())
                .map_err(|_| packet::Error::Field("origin text"))?;
        }
        let payload = packed_message(
            &message.data,
            message.data.orig.as_ref().unwrap_or(&area.primary),
            link,
            &format!("AREA:{}\r", area.tag),
            &body,
            &suffix,
        )?;
        let day = timestamp(&message.data).date().weekday();
        let packet = self.packet(&area.primary, link, &message.data, payload)?;
        let destination = self.destination(link)?;
        let locked = destination.lock()?;
        self.queue_bundle(&locked, flavour, link, day, message.id, packet.encode()?)
            .await?;
        self.db
            .write(|tx| ftn::mark_echo_link(tx, message.id, &link.to_string()))?;
        locked.release()?;
        Ok(())
    }

    fn destination(&self, link: &FtnAddress) -> Result<bso::Destination, Error> {
        self.primary()?;
        let (base, zone) = self
            .config
            .outbound_for(link.zone)
            .ok_or_else(|| Error::NoOutbound(link.clone()))?;
        Ok(bso::Destination::new(self.paths, &base.path, zone, link)?)
    }

    fn packet(
        &self,
        source: &FtnAddress,
        link: &FtnAddress,
        data: &MessageData,
        message: packet::Message,
    ) -> Result<packet::Packet, Error> {
        let clock = timestamp(data);
        let domains = source.domain.is_some() || link.domain.is_some();
        let header = packet::Header {
            kind: if domains {
                packet::Kind::Type22
            } else {
                packet::Kind::Type2Plus
            },
            origin: source.clone(),
            destination: link.clone(),
            password: self
                .db
                .read(|conn| Ok(toss::Tosser::link_password(conn, self.config, link)))??
                .unwrap_or_default(),
            timestamp: (!domains).then_some([
                clock.year().unsigned_abs(),
                clock.month().unsigned_abs().saturating_sub(1).into(),
                clock.day().unsigned_abs().into(),
                clock.hour().unsigned_abs().into(),
                clock.minute().unsigned_abs().into(),
                clock.second().unsigned_abs().into(),
            ]),
            product: 0,
            revision: [4, 0],
        };
        Ok(packet::Packet {
            header,
            messages: vec![message],
        })
    }

    async fn queue_bundle(
        &self,
        locked: &bso::Busy,
        flavour: bso::Flavour,
        link: &FtnAddress,
        day: Weekday,
        message_id: i64,
        bytes: Vec<u8>,
    ) -> Result<(), Error> {
        let archiver = self
            .packer(link)
            .filter(|name| !name.eq_ignore_ascii_case("ZIP"))
            .map(|name| {
                self.archivers
                    .find(name)
                    .ok_or_else(|| Error::Packer(name.to_owned()))
            })
            .transpose()?;
        let day = match day {
            Weekday::Monday => "mo",
            Weekday::Tuesday => "tu",
            Weekday::Wednesday => "we",
            Weekday::Thursday => "th",
            Weekday::Friday => "fr",
            Weekday::Saturday => "sa",
            Weekday::Sunday => "su",
        };
        let mut digest = Sha256::new();
        digest.update(message_id.to_le_bytes());
        digest.update(&bytes);
        let digest = digest.finalize();
        let key = format!(
            "{:032x}",
            u128::from_be_bytes(std::array::from_fn(|i| digest[i]))
        );
        let archive = bundle::pack(
            &[bundle::Member {
                name: format!("{}.pkt", &key[..8]),
                bytes,
            }],
            archiver,
            self.paths,
        )
        .await?;
        locked.publish_bundle(flavour, &key, day, &archive)?;
        Ok(())
    }

    fn packer(&self, link: &FtnAddress) -> Option<&str> {
        self.config
            .pack
            .iter()
            .rev()
            .find(|rule| rule.destinations.iter().any(|mask| mask.matches(link)))
            .map(|rule| rule.archiver.as_str())
            .or(self.config.default_packer.as_deref())
    }
}

struct EchoRoute {
    tag: String,
    primary: FtnAddress,
    links: Vec<(FtnAddress, bso::Flavour)>,
}

struct EchoDelivery<'a> {
    area: &'a EchoRoute,
    link: &'a FtnAddress,
    flavour: bso::Flavour,
    seen_scope: &'a FtnAddress,
    seen: &'a [packet::NetNode],
    path: &'a [packet::NetNode],
    recipients: &'a [&'a (FtnAddress, bso::Flavour)],
    local: bool,
}

fn routing(name: &'static str, lines: &[String]) -> Result<Vec<packet::NetNode>, packet::Error> {
    let mut nodes = Vec::new();
    for line in lines {
        packet::parse_route(name, line.as_bytes(), &mut nodes)?;
    }
    Ok(nodes)
}

fn write_route(output: &mut String, prefix: &str, nodes: &[packet::NetNode]) {
    let mut length = 0;
    for node in nodes {
        let address = format!("{}/{}", node.net, node.node);
        if length == 0 || length + address.len() + 1 > 78 {
            terminate_line(output);
            output.push_str(prefix);
            length = prefix.len();
        }
        output.push(' ');
        output.push_str(&address);
        length += address.len() + 1;
    }
    terminate_line(output);
}

fn net_node(address: &FtnAddress) -> packet::NetNode {
    packet::NetNode {
        net: address.net,
        node: address.node,
    }
}

fn same_zone(a: &FtnAddress, b: &FtnAddress) -> bool {
    a.zone == b.zone
        && match (&a.domain, &b.domain) {
            (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
            _ => true,
        }
}

fn id_kludge<'a>(data: &'a MessageData, name: &str) -> Option<&'a str> {
    data.kludges
        .iter()
        .find_map(|line| toss::kludge_value(line, name).filter(|value| !value.is_empty()))
}

fn timestamp(data: &MessageData) -> DateTime {
    data.written_at
        .or(data.arrived_at)
        .unwrap_or(jiff::civil::date(1980, 1, 1).at(0, 0, 0, 0))
}

fn terminate_line(body: &mut String) {
    if !body.is_empty() && !body.ends_with('\r') {
        body.push('\r');
    }
}

fn packed_message(
    data: &MessageData,
    origin: &FtnAddress,
    to: &FtnAddress,
    prefix: &str,
    body: &str,
    suffix: &str,
) -> Result<packet::Message, Error> {
    let mut text = prefix.to_owned();
    for kludge in &data.kludges {
        if kludge.contains(['\r', '\n', '\0']) {
            return Err(packet::Error::Field("message kludge").into());
        }
        if toss::kludge_value(kludge, "CHRS").is_none() {
            text.push('\x01');
            text.push_str(kludge);
            text.push('\r');
        }
    }
    let marker = text.len();
    text.push_str(&body.replace("\r\n", "\r").replace('\n', "\r"));
    terminate_line(&mut text);
    text.push_str(suffix);
    let mut charset = data
        .charset
        .as_deref()
        .map_or(Ok(Charset::Cp437), str::parse)?;
    if [&data.to_name, &data.from_name, &data.subject, &text]
        .iter()
        .any(|field| charset.encode(field, ControlMode::Text).is_err())
    {
        charset = Charset::Utf8;
    }
    let chrs = match charset {
        Charset::Cp437 => "CP437 2",
        Charset::Cp850 => "CP850 2",
        Charset::Latin1 => "LATIN-1 2",
        Charset::Utf8 => "UTF-8 4",
    };
    text.insert_str(marker, &format!("\x01CHRS: {chrs}\r"));
    let encode = |field: &str| charset.encode(field, ControlMode::Text);
    let original_stamp = data
        .fts_date
        .as_deref()
        .filter(|date| date.is_ascii() && date.len() == 19);
    let formatted = FtsDate(timestamp(data)).to_string();
    let wire_stamp = original_stamp
        .unwrap_or(&formatted)
        .as_bytes()
        .try_into()
        .map_err(|_| packet::Error::Field("message date"))?;
    let attributes = data
        .attributes
        .without(
            Attributes::LOCAL | Attributes::IN_TRANSIT | Attributes::SENT | Attributes::RECEIVED,
        )
        .bits()
        & u32::from(u16::MAX);
    Ok(packet::Message {
        origin: net_node(origin),
        destination: net_node(to),
        attributes: u16::try_from(attributes)
            .map_err(|_| packet::Error::Field("message attributes"))?,
        cost: 0,
        date: wire_stamp,
        to: encode(&data.to_name)?,
        from: encode(&data.from_name)?,
        subject: encode(&data.subject)?,
        text: encode(&text)?,
    })
}
