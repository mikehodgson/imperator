//! Settings for the optional binkp listener and outbound calls.

use std::{fmt, net::SocketAddr};

use imp_core::ftn_address::FtnAddress;

use crate::{Diagnostic, Directive};

/// Site-local mailer configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// Address to listen on, if enabled.
    pub listen: Option<SocketAddr>,
    /// Site-relative Squish control file override.
    pub squish: Option<String>,
    /// Scan before exchanges and toss received mail afterwards.
    pub auto_toss: bool,
    /// Authorized mailer peers.
    pub peers: Vec<Peer>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            listen: None,
            squish: None,
            auto_toss: true,
            peers: Vec::new(),
        }
    }
}

/// A configured binkp peer.
#[derive(Clone, PartialEq, Eq)]
pub struct Peer {
    /// Peer whose BSO queue this session may use.
    pub address: FtnAddress,
    /// Host and port for outgoing polls (absent for pickup-only peers).
    pub endpoint: Option<String>,
    password: Option<String>,
}

impl fmt::Debug for Peer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Peer")
            .field("address", &self.address)
            .field("endpoint", &self.endpoint)
            .finish_non_exhaustive()
    }
}

impl Peer {
    /// Case-sensitive session password, independent of the FTN packet password.
    /// `None` for an unsecured peer configured with `-`.
    pub fn password(&self) -> Option<&str> {
        self.password.as_deref()
    }
}

pub(crate) fn apply(settings: &mut Settings, directive: &Directive) -> Result<(), Diagnostic> {
    let error = |message| Diagnostic::error(directive.keyword.location.clone(), message);
    match directive.arguments.as_slice() {
        [kind, value] if kind.is_keyword("listen") => {
            settings.listen = if value.is_keyword("off") {
                None
            } else {
                // `*:port` listens on all IPv4 addresses.
                let text = match value.text.strip_prefix("*:") {
                    Some(port) => format!("0.0.0.0:{port}"),
                    None => value.text.clone(),
                };
                Some(
                    text.parse()
                        .map_err(|_| error("invalid Binkp Listen address"))?,
                )
            };
        }
        [kind, path] if kind.is_keyword("squish") && !path.text.is_empty() => {
            settings.squish = Some(path.text.clone());
        }
        [kind, value] if kind.is_keyword("auto-toss") => {
            settings.auto_toss = if value.is_keyword("on") {
                true
            } else if value.is_keyword("off") {
                false
            } else {
                return Err(error("expected Binkp Auto-Toss On or Off"));
            };
        }
        [kind, aka, endpoint, password] if kind.is_keyword("peer") => {
            let address: FtnAddress = aka
                .text
                .parse()
                .map_err(|_| error("Binkp Peer requires a complete FTN address"))?;
            if address.zone == 0
                || address.net == 0
                || settings.peers.iter().any(|peer| {
                    let other = &peer.address;
                    (other.zone, other.net, other.node, other.point)
                        == (address.zone, address.net, address.node, address.point)
                })
            {
                return Err(error(
                    "Binkp Peer address is incomplete or shares a BSO queue",
                ));
            }
            let endpoint = if endpoint.text == "-" {
                None
            } else {
                let (host, port) = endpoint
                    .text
                    .rsplit_once(':')
                    .ok_or_else(|| error("Binkp Peer requires host:port or -"))?;
                if host.is_empty()
                    || host.contains(char::is_whitespace)
                    || port.parse::<u16>().map_or(true, |port| port == 0)
                    || (host.contains(':') && endpoint.text.parse::<SocketAddr>().is_err())
                {
                    return Err(error("invalid Binkp Peer endpoint"));
                }
                Some(endpoint.text.clone())
            };
            let password = if password.text == "-" {
                None
            } else if !(1..=128).contains(&password.text.len())
                || !password.text.bytes().all(|byte| byte.is_ascii_graphic())
            {
                return Err(error(
                    "Binkp Peer requires a printable session password or -",
                ));
            } else {
                Some(password.text.clone())
            };
            settings.peers.push(Peer {
                address,
                endpoint,
                password,
            });
        }
        _ => return Err(error("expected Binkp Listen, Squish, Auto-Toss, or Peer")),
    }
    Ok(())
}
