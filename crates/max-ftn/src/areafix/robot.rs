use std::io::Read as _;

use hmac::{Hmac, KeyInit, Mac};
use max_config::{
    areafix::Settings,
    squish::{AreaKind, SquishConfig},
};
use max_core::ftn_address::FtnAddress;
use max_paths::SysPath;
use max_store::{
    Result, ftn,
    ftn_links::{self, Link},
    messages::{self, Attributes, MessageData},
    rusqlite::Transaction,
};
use sha2::Sha256;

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
}

impl<'a> Robot<'a> {
    /// Loads the robot's optional help from a system-relative UTF-8 file.
    ///
    /// # Errors
    /// Returns an error when the help path cannot be resolved, or the file is unreadable,
    /// oversized, or not UTF-8.
    pub fn load(settings: &'a Settings, paths: &SysPath) -> std::io::Result<Self> {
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
        Ok(Self { settings, help })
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
            return Err(max_store::Error::NotFound("AreaFix request addresses"));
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
            let report = self.commands(tx, config, link.clone(), &data.body)?;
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
    }

    fn commands(
        &self,
        tx: &Transaction<'_>,
        config: &SquishConfig,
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
        let tags = config
            .areas
            .iter()
            .filter(|area| area.kind == AreaKind::Echo)
            .map(|area| area.tag.as_str())
            .collect::<std::collections::BTreeSet<_>>();
        for line in lines() {
            let verb = line.split_ascii_whitespace().next().unwrap_or_default();
            let argument = line[verb.len()..].trim();
            match verb.to_ascii_uppercase().as_str() {
                "%HELP" if argument.is_empty() => report.line(self.help.as_deref().unwrap_or(HELP)),
                list @ ("%LIST" | "%QUERY" | "%UNLINKED") if argument.is_empty() => {
                    report.line(list);
                    for &tag in &tags {
                        if self.allowed(tag, &link)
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
                _ => self.change_subscriptions(tx, &link, &tags, verb, &mut report)?,
            }
        }
        if report.text.is_empty() {
            report.line("No AreaFix commands; use %HELP.");
        }
        Ok(report.text)
    }

    fn allowed(&self, tag: &str, link: &Link) -> bool {
        self.settings.groups.get(tag).is_none_or(|required| {
            link.groups
                .split_ascii_whitespace()
                .any(|group| group.eq_ignore_ascii_case(required))
        })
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

    fn change_subscriptions(
        &self,
        tx: &Transaction<'_>,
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
        let mut matched = false;
        for &tag in tags {
            if !(if wildcard {
                matches_mask(mask.as_bytes(), tag.as_bytes())
            } else {
                mask == tag
            }) {
                continue;
            }
            if add && !self.allowed(tag, link) {
                if !wildcard {
                    report.line(&format!("{tag}: access denied."));
                    return Ok(());
                }
                continue;
            }
            if !add
                && wildcard
                && !self.allowed(tag, link)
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
            report.line(if wildcard {
                "No accessible echoes matched."
            } else {
                "Unknown echo area."
            });
        }
        Ok(())
    }
}

pub(super) fn queue(tx: &Transaction<'_>, netmail: &str, data: &MessageData) -> Result<()> {
    let area = messages::ensure_area(tx, netmail)?;
    let reply = messages::append(tx, area, data)?;
    ftn::queue_local_export(tx, reply.id, "NETMAIL", ftn::ExportKind::Netmail)
}

fn password_matches(expected: &str, provided: &str) -> bool {
    let Ok(mut expected_mac) =
        Hmac::<Sha256>::new_from_slice(b"Maximus AreaFix credential comparison")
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
