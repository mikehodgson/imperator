//! Site policy for the optional AreaFix robot.

use max_core::ftn_address::FtnAddress;

use crate::{Diagnostic, Directive};

/// AreaFix policy from `max.ctl`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // Independent operator switches.
pub struct Settings {
    /// Process locally addressed robot requests.
    pub enabled: bool,
    /// Inbound robot names.
    pub names: Vec<String>,
    /// Optional site-relative help text file.
    pub help: Option<String>,
    /// Permit a link to change its own credentials.
    pub change_passwords: bool,
    /// Do not retain processed requests.
    pub kill_requests: bool,
    /// Allow trusted links to introduce new echoes.
    pub auto_create: bool,
    /// Automatically maintained include file, if configured.
    pub include: Option<String>,
    /// Link address and optional list of offered echo tags, in priority order.
    pub uplinks: Vec<(FtnAddress, Option<String>)>,
    /// Echo tag to required FTN access group.
    pub groups: std::collections::BTreeMap<String, String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            names: vec!["AreaFix".into(), "AreaMgr".into()],
            help: None,
            change_passwords: false,
            kill_requests: true,
            auto_create: false,
            include: None,
            uplinks: Vec::new(),
            groups: std::collections::BTreeMap::new(),
        }
    }
}

pub(crate) fn apply(settings: &mut Settings, directive: &Directive) -> Result<(), Diagnostic> {
    let error = |message| Diagnostic::error(directive.keyword.location.clone(), message);
    match directive.arguments.as_slice() {
        [kind, value]
            if kind.is_keyword("enable")
                || kind.is_keyword("change-passwords")
                || kind.is_keyword("kill-requests")
                || kind.is_keyword("auto-create") =>
        {
            let enabled = if value.is_keyword("on") {
                true
            } else if value.is_keyword("off") {
                false
            } else {
                return Err(error("AreaFix switch requires on or off"));
            };
            if kind.is_keyword("enable") {
                settings.enabled = enabled;
            } else if kind.is_keyword("change-passwords") {
                settings.change_passwords = enabled;
            } else if kind.is_keyword("kill-requests") {
                settings.kill_requests = enabled;
            } else {
                settings.auto_create = enabled;
            }
        }
        [kind, names @ ..] if kind.is_keyword("names") && !names.is_empty() => {
            if names.iter().any(|name| {
                name.text.is_empty()
                    || name.text.len() > 35
                    || !name.text.bytes().all(|byte| (32..127).contains(&byte))
            }) {
                return Err(error(
                    "AreaFix names require 1 to 35 printable ASCII characters",
                ));
            }
            settings.names = names.iter().map(|name| name.text.clone()).collect();
        }
        [kind, path] if kind.is_keyword("help") || kind.is_keyword("include") => {
            if path.text.is_empty() {
                return Err(error("AreaFix path must not be empty"));
            }
            if kind.is_keyword("help") {
                settings.help = Some(path.text.clone());
            } else {
                settings.include = Some(path.text.clone());
            }
        }
        [kind, address, rest @ ..] if kind.is_keyword("uplink") && rest.len() <= 1 => {
            let address: FtnAddress = address
                .text
                .parse()
                .map_err(|_| error("AreaFix Uplink requires a complete FTN address"))?;
            if address.zone == 0
                || address.net == 0
                || settings
                    .uplinks
                    .iter()
                    .any(|(other, _)| other.matches_aka(&address))
            {
                return Err(error("AreaFix Uplink address is incomplete or duplicated"));
            }
            settings
                .uplinks
                .push((address, rest.first().map(|file| file.text.clone())));
        }
        [kind, tag, group]
            if kind.is_keyword("group") && token(&tag.text) && token(&group.text) =>
        {
            settings.groups.insert(
                tag.text.to_ascii_uppercase(),
                group.text.to_ascii_uppercase(),
            );
        }
        _ => return Err(error("invalid AreaFix directive")),
    }
    Ok(())
}

fn token(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}
