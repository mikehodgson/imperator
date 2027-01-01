//! Connection admission (REQ-NET-07): deny and allow lists, per-address
//! rate limiting, and temporary bans after failed logins.
//!
//! Checks run in this order: the deny list, the allow list (when it has
//! entries, only listed addresses may connect), temporary bans, and the
//! rate limit. IPv4 addresses that arrive as IPv4-mapped IPv6 addresses
//! are treated as IPv4.

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::str::FromStr;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::broadcast;
use tokio::time::Instant;

use crate::observe::{NetEvent, Observer};

/// An address or network in CIDR form, such as `192.0.2.0/24`,
/// `2001:db8::/32`, or a single address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IpNet {
    address: IpAddr,
    prefix: u8,
}

/// An address or network that is not valid CIDR.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid address or network `{0}`")]
pub struct IpNetError(String);

impl FromStr for IpNet {
    type Err = IpNetError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let error = || IpNetError(text.to_owned());
        let (address, prefix) = match text.split_once('/') {
            Some((address, prefix)) => (address, Some(prefix)),
            None => (text, None),
        };
        let address = canonical(address.trim().parse().map_err(|_| error())?);
        let width = if address.is_ipv4() { 32 } else { 128 };
        let prefix = match prefix {
            Some(prefix) => prefix.trim().parse::<u8>().map_err(|_| error())?,
            None => width,
        };
        if prefix > width {
            return Err(error());
        }
        Ok(Self { address, prefix })
    }
}

impl IpNet {
    /// Whether `address` is inside this network.
    #[must_use]
    pub fn contains(&self, address: IpAddr) -> bool {
        match (self.address, canonical(address)) {
            (IpAddr::V4(net), IpAddr::V4(address)) => {
                let mask = u32::MAX
                    .checked_shl(32 - u32::from(self.prefix))
                    .unwrap_or(0);
                u32::from(net) & mask == u32::from(address) & mask
            }
            (IpAddr::V6(net), IpAddr::V6(address)) => {
                let mask = u128::MAX
                    .checked_shl(128 - u32::from(self.prefix))
                    .unwrap_or(0);
                u128::from(net) & mask == u128::from(address) & mask
            }
            _ => false,
        }
    }
}

/// Treats IPv4-mapped IPv6 addresses as IPv4.
fn canonical(address: IpAddr) -> IpAddr {
    match address {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(address, IpAddr::V4),
        IpAddr::V4(_) => address,
    }
}

/// Admission settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateSettings {
    /// Addresses that may never connect.
    pub deny: Vec<IpNet>,
    /// When not empty, the only addresses that may connect.
    pub allow: Vec<IpNet>,
    /// Connections allowed from one address within `rate_window`.
    pub rate_limit: usize,
    /// The window for `rate_limit`.
    pub rate_window: Duration,
    /// Failed logins within `ban_window` that cause a ban.
    pub ban_attempts: u32,
    /// The window for `ban_attempts`.
    pub ban_window: Duration,
    /// How long a ban lasts.
    pub ban_duration: Duration,
}

impl Default for GateSettings {
    fn default() -> Self {
        Self {
            deny: Vec::new(),
            allow: Vec::new(),
            rate_limit: 10,
            rate_window: Duration::from_mins(1),
            ban_attempts: 5,
            ban_window: Duration::from_mins(15),
            ban_duration: Duration::from_hours(1),
        }
    }
}

impl GateSettings {
    /// Settings from the Imperator `Ban` keywords.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid deny or allow entry.
    pub fn from_config(v4: &imp_config::V4Settings) -> Result<Self, IpNetError> {
        let parse = |entries: &[String]| {
            entries
                .iter()
                .map(|entry| entry.parse())
                .collect::<Result<Vec<_>, _>>()
        };
        Ok(Self {
            deny: parse(&v4.ban_deny)?,
            allow: parse(&v4.ban_allow)?,
            rate_limit: v4.ban_rate,
            rate_window: v4.ban_rate_window,
            ban_attempts: v4.ban_attempts,
            ban_window: v4.ban_window,
            ban_duration: v4.ban_duration,
        })
    }
}

/// The result of an admission check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// The caller may connect.
    Admit,
    /// The address is on the deny list, or not on a non-empty allow list.
    Denied,
    /// The address is temporarily banned until the given time.
    Banned(Instant),
    /// The address has connected too often recently.
    RateLimited,
}

#[derive(Debug, Default)]
struct Peer {
    connections: VecDeque<Instant>,
    failures: VecDeque<Instant>,
    banned_until: Option<Instant>,
}

impl Peer {
    /// Forgets old history. Returns `true` if a ban has just expired.
    fn prune(&mut self, now: Instant, settings: &GateSettings) -> bool {
        let expired =
            |window: Duration| move |time: &Instant| now.saturating_duration_since(*time) >= window;
        while self
            .connections
            .front()
            .is_some_and(expired(settings.rate_window))
        {
            self.connections.pop_front();
        }
        while self
            .failures
            .front()
            .is_some_and(expired(settings.ban_window))
        {
            self.failures.pop_front();
        }
        let expired = self.banned_until.is_some_and(|until| until <= now);
        if expired {
            self.banned_until = None;
        }
        expired
    }

    fn is_idle(&self) -> bool {
        self.connections.is_empty() && self.failures.is_empty() && self.banned_until.is_none()
    }
}

/// Decides which callers may connect. Every method takes the current time
/// so that tests can control it.
#[derive(Debug)]
pub struct Gate {
    settings: GateSettings,
    peers: Mutex<HashMap<IpAddr, Peer>>,
    bans: broadcast::Sender<IpAddr>,
    observer: Observer,
}

impl Gate {
    /// A gate with `settings`.
    #[must_use]
    pub fn new(settings: GateSettings) -> Self {
        let (bans, _) = broadcast::channel(128);
        Self {
            settings,
            peers: Mutex::new(HashMap::new()),
            bans,
            observer: Observer::default(),
        }
    }

    /// Reports bans, and any later events about this gate's connections, to
    /// `observer`.
    #[must_use]
    pub fn with_observer(mut self, observer: Observer) -> Self {
        self.observer = observer;
        self
    }

    pub(crate) fn notify(&self, event: NetEvent) {
        self.observer.notify(event);
    }

    fn prune(&self, address: IpAddr, peer: &mut Peer, now: Instant) {
        if peer.prune(now, &self.settings) {
            self.notify(NetEvent::BanEnded {
                address,
                expired: true,
            });
        }
    }

    /// Ends every ban that has run out by `now`, so that its expiry is
    /// reported even if the address never returns.
    pub fn expire(&self, now: Instant) {
        for (address, peer) in self.lock().iter_mut() {
            if peer.banned_until.is_some() {
                self.prune(*address, peer, now);
            }
        }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<IpAddr, Peer>> {
        self.peers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Checks a new connection from `address`. An admitted connection
    /// counts towards the rate limit.
    pub fn check(&self, address: IpAddr, now: Instant) -> Verdict {
        let address = canonical(address);
        if self.settings.deny.iter().any(|net| net.contains(address))
            || (!self.settings.allow.is_empty()
                && !self.settings.allow.iter().any(|net| net.contains(address)))
        {
            return Verdict::Denied;
        }
        let mut peers = self.lock();
        if peers.len() > 4096 {
            peers.retain(|address, peer| {
                self.prune(*address, peer, now);
                !peer.is_idle()
            });
        }
        let peer = peers.entry(address).or_default();
        self.prune(address, peer, now);
        if let Some(until) = peer.banned_until {
            return Verdict::Banned(until);
        }
        if peer.connections.len() >= self.settings.rate_limit {
            return Verdict::RateLimited;
        }
        peer.connections.push_back(now);
        Verdict::Admit
    }

    /// Records a failed login from `address`. Returns the end of the ban
    /// if this failure caused one.
    pub fn record_failure(&self, address: IpAddr, now: Instant) -> Option<Instant> {
        let address = canonical(address);
        let mut peers = self.lock();
        let peer = peers.entry(address).or_default();
        self.prune(address, peer, now);
        peer.failures.push_back(now);
        let attempts = usize::try_from(self.settings.ban_attempts).unwrap_or(usize::MAX);
        if peer.failures.len() < attempts {
            return None;
        }
        peer.failures.clear();
        let until = now + self.settings.ban_duration;
        peer.banned_until = Some(until);
        self.notify(NetEvent::Banned {
            address,
            duration: self.settings.ban_duration,
        });
        let _ = self.bans.send(address);
        tracing::warn!(%address, "temporarily banned after failed logins");
        Some(until)
    }

    /// Whether an address is currently excluded by the deny/allow lists or
    /// a temporary ban, without consuming a connection-rate slot.
    #[must_use]
    pub fn is_blocked(&self, address: IpAddr, now: Instant) -> bool {
        let address = canonical(address);
        if self.settings.deny.iter().any(|net| net.contains(address))
            || (!self.settings.allow.is_empty()
                && !self.settings.allow.iter().any(|net| net.contains(address)))
        {
            return true;
        }
        self.lock().get_mut(&address).is_some_and(|peer| {
            self.prune(address, peer, now);
            peer.banned_until.is_some()
        })
    }

    pub(crate) async fn wait_until_blocked(&self, address: IpAddr) {
        let address = canonical(address);
        let mut bans = self.bans.subscribe();
        loop {
            if self.is_blocked(address, Instant::now()) {
                return;
            }
            match bans.recv().await {
                Ok(banned) if banned == address => return,
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => return,
            }
        }
    }

    /// Records a successful login from `address`, which forgives its
    /// earlier failures.
    pub fn record_success(&self, address: IpAddr) {
        if let Some(peer) = self.lock().get_mut(&canonical(address)) {
            peer.failures.clear();
        }
    }

    /// Bans `address` for `duration`.
    pub fn ban(&self, address: IpAddr, duration: Duration, now: Instant) {
        let address = canonical(address);
        self.lock().entry(address).or_default().banned_until = Some(now + duration);
        self.notify(NetEvent::Banned { address, duration });
        let _ = self.bans.send(address);
    }

    /// Lifts any ban on `address`.
    pub fn unban(&self, address: IpAddr) {
        let address = canonical(address);
        if let Some(peer) = self.lock().get_mut(&address)
            && peer.banned_until.take().is_some()
        {
            self.notify(NetEvent::BanEnded {
                address,
                expired: false,
            });
        }
    }

    /// The addresses banned at `now`, with the end of each ban.
    #[must_use]
    pub fn banned(&self, now: Instant) -> Vec<(IpAddr, Instant)> {
        let mut banned: Vec<_> = self
            .lock()
            .iter()
            .filter_map(|(address, peer)| {
                peer.banned_until
                    .filter(|until| *until > now)
                    .map(|until| (*address, until))
            })
            .collect();
        banned.sort();
        banned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    #[test]
    fn cidr_matching() {
        let net: IpNet = "192.0.2.0/24".parse().unwrap();
        assert!(net.contains(ip("192.0.2.200")));
        assert!(net.contains(ip("::ffff:192.0.2.9")));
        assert!(!net.contains(ip("192.0.3.1")));
        assert!(!net.contains(ip("2001:db8::1")));
        let net: IpNet = "2001:db8::/32".parse().unwrap();
        assert!(net.contains(ip("2001:db8:ffff::1")));
        assert!(!net.contains(ip("2001:db9::1")));
        let all: IpNet = "0.0.0.0/0".parse().unwrap();
        assert!(all.contains(ip("203.0.113.5")));
        let single: IpNet = "203.0.113.5".parse().unwrap();
        assert!(single.contains(ip("203.0.113.5")));
        assert!(!single.contains(ip("203.0.113.6")));
        for bad in ["", "10.0.0.0/33", "::/129", "host", "10.0.0.0/x"] {
            assert!(bad.parse::<IpNet>().is_err(), "{bad}");
        }
    }

    #[test]
    fn deny_and_allow_lists() {
        let gate = Gate::new(GateSettings {
            deny: vec!["10.0.0.5".parse().unwrap()],
            allow: vec!["10.0.0.0/8".parse().unwrap()],
            ..GateSettings::default()
        });
        let now = Instant::now();
        assert_eq!(gate.check(ip("10.1.2.3"), now), Verdict::Admit);
        assert_eq!(gate.check(ip("10.0.0.5"), now), Verdict::Denied);
        assert_eq!(gate.check(ip("192.0.2.1"), now), Verdict::Denied);
    }

    #[test]
    fn rate_limit_slides() {
        let gate = Gate::new(GateSettings {
            rate_limit: 2,
            rate_window: Duration::from_secs(10),
            ..GateSettings::default()
        });
        let start = Instant::now();
        let address = ip("192.0.2.1");
        assert_eq!(gate.check(address, start), Verdict::Admit);
        assert_eq!(
            gate.check(address, start + Duration::from_secs(4)),
            Verdict::Admit
        );
        assert_eq!(
            gate.check(address, start + Duration::from_secs(5)),
            Verdict::RateLimited
        );
        assert_eq!(
            gate.check(ip("192.0.2.2"), start + Duration::from_secs(5)),
            Verdict::Admit
        );
        assert_eq!(
            gate.check(address, start + Duration::from_secs(10)),
            Verdict::Admit
        );
    }

    #[test]
    fn bans_follow_failures_and_expire() {
        let gate = Gate::new(GateSettings {
            ban_attempts: 3,
            ban_window: Duration::from_secs(60),
            ban_duration: Duration::from_secs(300),
            ..GateSettings::default()
        });
        let start = Instant::now();
        let address = ip("198.51.100.7");
        assert_eq!(gate.record_failure(address, start), None);
        // An old failure falls out of the window.
        assert_eq!(
            gate.record_failure(address, start + Duration::from_secs(70)),
            None
        );
        assert_eq!(
            gate.record_failure(address, start + Duration::from_secs(80)),
            None
        );
        let banned_at = start + Duration::from_secs(90);
        let until = gate.record_failure(address, banned_at).unwrap();
        assert_eq!(until, banned_at + Duration::from_secs(300));
        assert_eq!(gate.check(address, banned_at), Verdict::Banned(until));
        assert_eq!(gate.banned(banned_at), [(address, until)]);
        assert_eq!(gate.check(address, until), Verdict::Admit);
        assert_eq!(gate.banned(until), []);

        // Success forgives failures; manual bans can be lifted.
        gate.record_failure(address, until);
        gate.record_failure(address, until);
        gate.record_success(address);
        assert_eq!(gate.record_failure(address, until), None);
        gate.ban(address, Duration::from_secs(5), until);
        assert!(matches!(gate.check(address, until), Verdict::Banned(_)));
        gate.unban(address);
        assert_eq!(gate.check(address, until), Verdict::Admit);
    }

    #[test]
    fn bans_and_their_expiry_are_reported_once() {
        let events = std::sync::Arc::new(Mutex::new(Vec::new()));
        let seen = std::sync::Arc::clone(&events);
        let gate = Gate::new(GateSettings {
            ban_attempts: 1,
            ban_duration: Duration::from_secs(60),
            ..GateSettings::default()
        })
        .with_observer(Observer::new(move |event| seen.lock().unwrap().push(event)));
        let start = Instant::now();
        let address = ip("198.51.100.7");
        gate.record_failure(address, start);
        gate.expire(start + Duration::from_secs(59));
        gate.expire(start + Duration::from_secs(60));
        gate.expire(start + Duration::from_secs(61));
        assert_eq!(
            gate.check(address, start + Duration::from_secs(61)),
            Verdict::Admit
        );
        gate.ban(address, Duration::from_secs(5), start);
        gate.unban(address);
        gate.unban(address);
        assert_eq!(
            *events.lock().unwrap(),
            [
                NetEvent::Banned {
                    address,
                    duration: Duration::from_secs(60)
                },
                NetEvent::BanEnded {
                    address,
                    expired: true
                },
                NetEvent::Banned {
                    address,
                    duration: Duration::from_secs(5)
                },
                NetEvent::BanEnded {
                    address,
                    expired: false
                },
            ]
        );
    }

    #[test]
    fn settings_from_config() {
        let mut v4 = imp_config::V4Settings {
            ban_deny: vec!["10.0.0.0/8".to_owned()],
            ban_attempts: 2,
            ban_rate: 3,
            ban_rate_window: Duration::from_secs(30),
            ..Default::default()
        };
        let settings = GateSettings::from_config(&v4).unwrap();
        assert_eq!(settings.deny.len(), 1);
        assert_eq!(settings.ban_attempts, 2);
        assert_eq!(settings.rate_limit, 3);
        assert_eq!(settings.rate_window, Duration::from_secs(30));
        v4.ban_allow = vec!["nonsense".to_owned()];
        assert!(GateSettings::from_config(&v4).is_err());
    }
}
