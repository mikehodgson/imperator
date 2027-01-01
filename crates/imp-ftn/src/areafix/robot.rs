use std::io::Read as _;

use hmac::{Hmac, KeyInit, Mac};
use imp_config::{
    AreaDefinitions,
    areafix::Settings,
    squish::{AreaKind, SquishConfig},
};
use imp_core::ftn_address::FtnAddress;
use imp_paths::SysPath;
use imp_store::{
    Database, Result, ftn, ftn_areafix, ftn_echoes,
    ftn_links::{self, Link},
    messages::{self, Attributes, MessageData},
    rusqlite::Transaction,
};
use sha2::Sha256;

use super::uplink::{Uplinks, allowed};

const HELP: &str = "+TAG (or TAG) links an echo; -TAG unlinks it.\r\
    * matches any text and ? matches one character.\r\
    %LIST lists available echoes; %QUERY lists subscriptions;\r\
    %UNLINKED lists echoes you have not linked; %HELP shows this help.";
const MAX_REQUEST: usize = 8192;
const MAX_COMMANDS: usize = 64;
const MAX_REPORT: usize = 12000;

/// Site settings and the operator's bounded help text for one mail job.
pub struct Robot<'a> {
    settings: &'a Settings,
    help: Option<String>,
    uplinks: Uplinks<'a>,
}

struct ReplyRoute<'a> {
    netmail: &'a str,
    local: &'a FtnAddress,
}

impl<'a> Robot<'a> {
    /// Loads the robot's optional help and uplink lists using system-relative paths.
    ///
    /// # Errors
    /// Returns an error for an invalid path, policy, or file.
    pub fn load(
        settings: &'a Settings,
        paths: &SysPath,
        areas: &'a AreaDefinitions,
    ) -> std::io::Result<Self> {
        let help = settings
            .help
            .as_ref()
            .map(|name| {
                let path = paths
                    .resolve_existing(name)
                    .map_err(std::io::Error::other)?;
                let mut help = String::new();
                std::fs::File::open(path)?
                    .take(MAX_REPORT as u64 + 1)
                    .read_to_string(&mut help)?;
                if help.len() > MAX_REPORT {
                    return Err(std::io::Error::other("AreaFix help exceeds 12000 bytes"));
                }
                Ok(help)
            })
            .transpose()?;
        let uplinks = Uplinks::load(settings, paths, areas)?;
        Ok(Self {
            settings,
            help,
            uplinks,
        })
    }

    /// Atomically materializes the generated message-area include from committed state.
    ///
    /// # Errors
    /// Returns a database or filesystem error; the database can be used to retry.
    pub fn sync_include(&self, db: &Database) -> std::result::Result<(), crate::toss::Error> {
        self.uplinks.sync_include(db)
    }

    pub(crate) fn auto_create(
        &self,
        tx: &Transaction<'_>,
        tag: &str,
        peer: &FtnAddress,
        local: &FtnAddress,
    ) -> Result<Option<ftn_echoes::Echo>> {
        self.uplinks.auto_create(tx, tag, peer, local)
    }

    pub(crate) fn matches(&self, name: &str) -> bool {
        self.settings.enabled
            && self
                .settings
                .names
                .iter()
                .any(|alias| alias.eq_ignore_ascii_case(name.trim()))
    }

    pub(crate) fn kill_requests(&self) -> bool {
        self.settings.kill_requests
    }

    pub(crate) fn handle(
        &self,
        tx: &Transaction<'_>,
        config: &SquishConfig,
        netmail: &str,
        data: &MessageData,
        verified_peer: Option<&FtnAddress>,
    ) -> Result<()> {
        let (Some(source), Some(local)) = (&data.orig, &data.dest) else {
            return Err(imp_store::Error::NotFound("AreaFix request addresses"));
        };
        let links = ftn_links::list(tx)?;
        let link = ftn_links::find(&links, source)?;
        let provided = data
            .subject
            .split_ascii_whitespace()
            .next()
            .unwrap_or_default();
        let authenticated = link.filter(|link| {
            link.credentials
                .robot
                .as_deref()
                .is_some_and(|expected| password_matches(expected, provided))
        });
        let (recipient, report) = if let Some(link) = authenticated {
            let report = self.commands(
                tx,
                config,
                &ReplyRoute { netmail, local },
                link.clone(),
                &data.body,
            )?;
            tracing::info!(link = %link.address, "AreaFix request processed");
            (&link.address, report)
        } else {
            tracing::warn!(link = %source, "AreaFix request authentication failed");
            if !verified_peer.is_some_and(|peer| peer.matches_aka(source)) {
                return Ok(());
            }
            (source, "AreaFix authentication failed.\r".to_owned())
        };
        queue(
            tx,
            netmail,
            &MessageData {
                from_name: data.to_name.trim().to_owned(),
                to_name: if data.from_name.trim().is_empty() {
                    "Sysop".into()
                } else {
                    data.from_name.clone()
                },
                subject: "AreaFix report".into(),
                body: report,
                orig: Some(local.clone()),
                dest: Some(recipient.clone()),
                attributes: Attributes::PRIVATE | Attributes::LOCAL,
                ..MessageData::default()
            },
        )
        .map(|_| ())
    }

    fn commands(
        &self,
        tx: &Transaction<'_>,
        config: &SquishConfig,
        route: &ReplyRoute<'_>,
        mut link: Link,
        body: &str,
    ) -> Result<String> {
        let lines = || {
            body.split(['\r', '\n'])
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .take_while(|line| *line != "---" && !line.starts_with("--- "))
        };
        let mut report = Report::default();
        if body.len() > MAX_REQUEST || lines().take(MAX_COMMANDS + 1).count() > MAX_COMMANDS {
            report.line("AreaFix request exceeds the command limit; no changes made.");
            return Ok(report.text);
        }
        let generated = ftn_echoes::list(tx, None)?;
        let tags = config
            .areas
            .iter()
            .filter(|area| area.kind == AreaKind::Echo)
            .map(|area| area.tag.as_str())
            .chain(generated.iter().map(|area| area.tag.as_str()))
            .collect::<std::collections::BTreeSet<_>>();
        for line in lines() {
            let verb = line.split_ascii_whitespace().next().unwrap_or_default();
            let argument = line[verb.len()..].trim();
            match verb.to_ascii_uppercase().as_str() {
                "%HELP" if argument.is_empty() => report.line(self.help.as_deref().unwrap_or(HELP)),
                list @ ("%LIST" | "%QUERY" | "%UNLINKED") if argument.is_empty() => {
                    report.line(list);
                    for &tag in &tags {
                        if allowed(self.settings, tag, &link)
                            && (list == "%LIST"
                                || ftn_links::subscribed(tx, tag, &link.address)?
                                    == (list == "%QUERY"))
                        {
                            report.line(tag);
                        }
                    }
                }
                kind @ ("%PWD" | "%PKTPWD") => {
                    self.change_password(tx, &mut link, kind, argument, &mut report)?;
                }
                _ if verb.starts_with('%') || !argument.is_empty() => {
                    report.line("Unknown AreaFix command.");
                }
                _ => self.change_subscriptions(tx, route, &link, &tags, verb, &mut report)?,
            }
        }
        if report.text.is_empty() {
            report.line("No AreaFix commands; use %HELP.");
        }
        Ok(report.text)
    }

    fn change_password(
        &self,
        tx: &Transaction<'_>,
        link: &mut Link,
        kind: &str,
        argument: &str,
        report: &mut Report,
    ) -> Result<()> {
        if !self.settings.change_passwords {
            report.line("Remote password changes are disabled.");
        } else if kind == "%PWD" && ftn_links::valid_robot_password(argument) {
            link.credentials.robot = Some(argument.to_owned());
            ftn_links::put(tx, link)?;
            report.line("AreaFix password changed.");
        } else if kind == "%PKTPWD"
            && !argument.is_empty()
            && !argument.bytes().any(|byte| byte.is_ascii_whitespace())
            && ftn_links::valid_packet_password(argument)
        {
            link.credentials.packet = Some(argument.to_owned());
            ftn_links::put(tx, link)?;
            report.line("Packet password changed.");
        } else {
            report.line("Invalid password format.");
        }
        Ok(())
    }

    pub(crate) fn handle_uplink_reply(
        &self,
        tx: &Transaction<'_>,
        data: &MessageData,
        verified: bool,
    ) -> Result<bool> {
        if !verified
            || !self
                .settings
                .names
                .iter()
                .any(|name| name.eq_ignore_ascii_case(data.from_name.trim()))
        {
            return Ok(false);
        }
        let Some(source) = &data.orig else {
            return Ok(false);
        };
        ftn_areafix::expire_requests(tx, 600)?;
        let requests = ftn_areafix::pending_requests(tx, source)?;
        let Some(request) = requests.first() else {
            return Ok(false);
        };
        let request_message_id = request.message_id;
        match request.action.as_str() {
            "list" => {
                let tags = match parse_list_reply(&data.body) {
                    Ok(Some(tags)) => tags,
                    Ok(None) => return Ok(false),
                    Err(()) => {
                        ftn_areafix::fail_list(tx, source, "parse")?;
                        ftn_areafix::finish_request(tx, request.id, "failed", "parse")?;
                        tracing::warn!(uplink = %source, "AreaFix list reply could not be parsed");
                        return Ok(true);
                    }
                };
                if ftn_areafix::complete_list(tx, source, &tags)? {
                    ftn_areafix::finish_request(tx, request.id, "confirmed", "confirmed")?;
                    tracing::info!(uplink = %source, areas = tags.len(), "AreaFix list reply cached");
                    Ok(true)
                } else {
                    Ok(false)
                }
            }
            "subscribe" | "unsubscribe" => {
                let mut matched = false;
                for request in requests
                    .iter()
                    .filter(|request| request.message_id == request_message_id)
                {
                    let Some(tag) = request.tag.as_deref() else {
                        ftn_areafix::finish_request(tx, request.id, "failed", "parse")?;
                        continue;
                    };
                    if let Some(state) = parse_change_reply(&data.body, tag, &request.action) {
                        ftn_areafix::finish_request(tx, request.id, state, state)?;
                        tracing::info!(uplink = %source, %tag, %state, "AreaFix change reply processed");
                        matched = true;
                    }
                }
                Ok(matched)
            }
            _ => Ok(false),
        }
    }

    fn change_subscriptions(
        &self,
        tx: &Transaction<'_>,
        route: &ReplyRoute<'_>,
        link: &Link,
        tags: &std::collections::BTreeSet<&str>,
        verb: &str,
        report: &mut Report,
    ) -> Result<()> {
        let add = !verb.starts_with('-');
        let mask = verb
            .strip_prefix(['+', '-'])
            .unwrap_or(verb)
            .to_ascii_uppercase();
        if mask.is_empty() || mask.len() > 128 || !mask.bytes().all(|byte| byte.is_ascii_graphic())
        {
            report.line("Invalid echo tag or wildcard.");
            return Ok(());
        }

        let wildcard = mask.contains(['*', '?']);
        if !wildcard && !tags.contains(mask.as_str()) {
            if !add && ftn_echoes::cancel(tx, &mask, &link.address)? {
                report.line("Pending subscription canceled.");
            } else if add && !allowed(self.settings, &mask, link) {
                report.line("Echo area access denied.");
            } else if add
                && self
                    .uplinks
                    .forward(tx, route.netmail, route.local, link, &mask)?
            {
                report.line(&format!(
                    "{mask}: requested from uplink; waiting for echomail."
                ));
            } else {
                report.line("Unknown echo area.");
            }
            return Ok(());
        }
        let mut matched = false;
        for &tag in tags {
            if !(if wildcard {
                matches_mask(mask.as_bytes(), tag.as_bytes())
            } else {
                mask == tag
            }) {
                continue;
            }
            if add && !allowed(self.settings, tag, link) {
                if !wildcard {
                    report.line(&format!("{tag}: access denied."));
                    return Ok(());
                }
                continue;
            }
            if !add
                && wildcard
                && !allowed(self.settings, tag, link)
                && !ftn_links::subscribed(tx, tag, &link.address)?
            {
                continue;
            }
            matched = true;
            let changed = ftn_links::subscribe(tx, tag, &link.address, add)?;
            let status = match (add, changed) {
                (true, true) => "linked",
                (true, false) => "already linked",
                (false, true) => "unlinked",
                (false, false) => "not linked",
            };
            report.line(&format!("{tag}: {status}."));
        }
        if !matched {
            report.line("No accessible echoes matched.");
        }
        Ok(())
    }
}

fn parse_list_reply(body: &str) -> std::result::Result<Option<Vec<String>>, ()> {
    let lines = body
        .split(['\r', '\n'])
        .map(str::trim)
        .filter(|line| !line.is_empty());
    let mut tags = std::collections::BTreeSet::new();
    let mut started = false;
    let mut marker = false;
    for line in lines {
        if line.eq_ignore_ascii_case("%LIST") {
            started = true;
            marker = true;
            continue;
        }
        if !started && !valid_area_tag(line) {
            if line.contains(':') {
                return Ok(None);
            }
            continue;
        }
        started = true;
        let mut words = line.split_ascii_whitespace();
        let tag = words.next().ok_or(())?;
        if words.next().is_some() || !valid_area_tag(tag) {
            return Err(());
        }
        tags.insert(tag.to_ascii_uppercase());
    }
    if marker || started {
        Ok(Some(tags.into_iter().collect()))
    } else {
        Ok(None)
    }
}

fn parse_change_reply(body: &str, expected: &str, action: &str) -> Option<&'static str> {
    for line in body.split(['\r', '\n']) {
        let Some((tag, detail)) = line.trim().split_once(':') else {
            continue;
        };
        if !tag.trim().eq_ignore_ascii_case(expected) {
            continue;
        }
        let detail = detail.trim().to_ascii_lowercase();
        if action == "subscribe" {
            if detail.starts_with("linked")
                || detail.starts_with("already linked")
                || detail.starts_with("added")
                || detail.starts_with("subscribed")
            {
                return Some("confirmed");
            }
        } else if detail.starts_with("unlinked")
            || detail.starts_with("not linked")
            || detail.starts_with("removed")
            || detail.starts_with("deleted")
            || detail.starts_with("unsubscribed")
        {
            return Some("confirmed");
        }
        if detail.contains("denied")
            || detail.contains("unknown")
            || detail.contains("rejected")
            || detail.contains("not permitted")
            || detail.contains("not available")
        {
            return Some("rejected");
        }
        return Some("failed");
    }
    None
}

fn valid_area_tag(tag: &str) -> bool {
    (1..=64).contains(&tag.len())
        && tag.as_bytes()[0].is_ascii_alphanumeric()
        && tag
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

pub(super) fn queue(tx: &Transaction<'_>, netmail: &str, data: &MessageData) -> Result<i64> {
    let area = messages::ensure_area(tx, netmail)?;
    let reply = messages::append(tx, area, data)?;
    ftn::queue_local_export(tx, reply.id, "NETMAIL", ftn::ExportKind::Netmail)?;
    Ok(reply.id)
}

fn password_matches(expected: &str, provided: &str) -> bool {
    let Ok(mut expected_mac) =
        Hmac::<Sha256>::new_from_slice(b"Imperator AreaFix credential comparison")
    else {
        return false;
    };
    let mut provided_mac = expected_mac.clone();
    expected_mac.update(expected.as_bytes());
    provided_mac.update(provided.as_bytes());
    provided_mac
        .verify_slice(&expected_mac.finalize().into_bytes())
        .is_ok()
}

fn matches_mask(mut pattern: &[u8], mut tag: &[u8]) -> bool {
    let mut retry: Option<(&[u8], &[u8])> = None;
    while let Some((&ch, next)) = tag.split_first() {
        match pattern.split_first() {
            Some((b'*', suffix)) => {
                pattern = suffix;
                retry = Some((suffix, tag));
            }
            Some((&part, suffix)) if part == b'?' || part == ch => {
                pattern = suffix;
                tag = next;
            }
            _ => {
                let Some((suffix, [_, rest @ ..])) = retry else {
                    return false;
                };
                pattern = suffix;
                tag = rest;
                retry = Some((suffix, rest));
            }
        }
    }
    pattern.iter().all(|&part| part == b'*')
}

#[derive(Default)]
struct Report {
    text: String,
    truncated: bool,
}

impl Report {
    fn line(&mut self, line: &str) {
        const MARKER: &str = "AreaFix report truncated.\r";
        if self.truncated {
            return;
        }
        if self.text.len() + line.len() + 1 > MAX_REPORT - MARKER.len() {
            self.text.push_str(MARKER);
            self.truncated = true;
        } else {
            self.text.push_str(line);
            self.text.push('\r');
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use imp_store::{Database, ftn_areafix, ftn_links};

    #[test]
    fn asynchronous_list_replies_are_cached_per_verified_uplink()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let db = Database::open(directory.path().join("test.db"))?;
        let first: FtnAddress = "2:244/1".parse()?;
        let second: FtnAddress = "2:244/2".parse()?;
        let local: FtnAddress = "2:244/10".parse()?;
        db.write(|tx| {
            for address in [&first, &second] {
                let mut link = Link::new(address.clone());
                link.credentials.robot = Some("not-displayed-secret".into());
                ftn_links::put(tx, &link)?;
                ftn_areafix::begin_list(tx, address)?;
            }
            ftn_areafix::record_request(tx, &first, None, "list", 101)?;
            ftn_areafix::record_request(tx, &second, None, "list", 102)?;
            Ok(())
        })?;

        let settings = Settings {
            uplinks: vec![(first.clone(), None), (second.clone(), None)],
            ..Settings::default()
        };
        let paths = SysPath::new(directory.path())?;
        let areas = AreaDefinitions::default();
        let robot = Robot::load(&settings, &paths, &areas)?;
        let reply = MessageData {
            from_name: "AreaFix".into(),
            subject: "AreaFix report".into(),
            orig: Some(first.clone()),
            dest: Some(local),
            body: "%LIST\rSame.Tag\rOTHER\r".into(),
            ..MessageData::default()
        };
        assert!(db.write(|tx| robot.handle_uplink_reply(tx, &reply, true))?);
        let lists = db.read(ftn_areafix::lists)?;
        assert_eq!(lists.len(), 2);
        assert_eq!(lists[0].address, first);
        assert_eq!(lists[0].tags, ["OTHER", "SAME.TAG"]);
        assert_eq!(lists[0].request_state, ftn_areafix::RequestState::Ready);
        assert_eq!(lists[1].tags, Vec::<String>::new());
        assert_eq!(lists[1].request_state, ftn_areafix::RequestState::Pending);

        db.write(|tx| ftn_areafix::begin_list(tx, &first))?;
        db.write(|tx| ftn_areafix::record_request(tx, &first, None, "list", 103).map(|_| ()))?;
        let malformed = MessageData {
            body: "%LIST\rinvalid tag\r".into(),
            ..reply
        };
        assert!(db.write(|tx| robot.handle_uplink_reply(tx, &malformed, true))?);
        let lists = db.read(ftn_areafix::lists)?;
        assert_eq!(lists[0].tags, ["OTHER", "SAME.TAG"]);
        assert_eq!(lists[0].request_state, ftn_areafix::RequestState::Failed);
        let requests = db.read(ftn_areafix::recent_requests)?;
        assert_eq!(requests[0].state, "failed");
        assert!(
            !requests[0]
                .outcome
                .as_deref()
                .unwrap_or_default()
                .contains("secret")
        );
        Ok(())
    }

    #[test]
    fn unverified_uplink_replies_cannot_confirm_a_request()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let db = Database::open(directory.path().join("test.db"))?;
        let uplink: FtnAddress = "2:244/1".parse()?;
        let local: FtnAddress = "2:244/10".parse()?;
        db.write(|tx| {
            ftn_links::put(tx, &Link::new(uplink.clone()))?;
            ftn_areafix::begin_list(tx, &uplink)?;
            ftn_areafix::record_request(tx, &uplink, None, "list", 100)?;
            Ok(())
        })?;
        let settings = Settings::default();
        let paths = SysPath::new(directory.path())?;
        let areas = AreaDefinitions::default();
        let robot = Robot::load(&settings, &paths, &areas)?;
        let reply = MessageData {
            from_name: "AreaFix".into(),
            orig: Some(uplink.clone()),
            dest: Some(local),
            body: "%LIST\rTAG\r".into(),
            ..MessageData::default()
        };
        assert!(!db.write(|tx| robot.handle_uplink_reply(tx, &reply, false))?);
        assert_eq!(
            db.read(ftn_areafix::lists)?[0].request_state,
            ftn_areafix::RequestState::Pending
        );
        Ok(())
    }

    #[test]
    fn change_replies_report_confirmation_and_rejection_per_echo()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let db = Database::open(directory.path().join("test.db"))?;
        let uplink: FtnAddress = "2:244/1".parse()?;
        let local: FtnAddress = "2:244/10".parse()?;
        db.write(|tx| {
            ftn_links::put(tx, &Link::new(uplink.clone()))?;
            ftn_areafix::record_request(tx, &uplink, Some("ACCEPTED"), "subscribe", 101)?;
            ftn_areafix::record_request(tx, &uplink, Some("REJECTED"), "unsubscribe", 101)?;
            Ok(())
        })?;
        let settings = Settings::default();
        let paths = SysPath::new(directory.path())?;
        let areas = AreaDefinitions::default();
        let robot = Robot::load(&settings, &paths, &areas)?;
        let reply = MessageData {
            from_name: "AreaFix".into(),
            orig: Some(uplink.clone()),
            dest: Some(local),
            body: "ACCEPTED: linked.\rREJECTED: access denied.\r".into(),
            ..MessageData::default()
        };
        assert!(db.write(|tx| robot.handle_uplink_reply(tx, &reply, true))?);
        let requests = db.read(ftn_areafix::recent_requests)?;
        assert_eq!(requests[0].tag.as_deref(), Some("REJECTED"));
        assert_eq!(requests[0].state, "rejected");
        assert_eq!(requests[1].tag.as_deref(), Some("ACCEPTED"));
        assert_eq!(requests[1].state, "confirmed");
        Ok(())
    }
}
