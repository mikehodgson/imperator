//! Resolve a netmail's final destination to one configured transport hop.

use imp_config::squish::{Route, RouteAction};
use imp_core::ftn_address::{FtnAddress, FtnFlavour};
use imp_store::messages::Attributes;

/// Delivery decision for a single netmail message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivery {
    /// Immediate packet recipient.
    pub hop: FtnAddress,
    /// BSO queue priority.
    pub flavour: FtnFlavour,
    /// Keep a loose packet even when the link has an archiver.
    pub no_arc: bool,
}

/// Selects the first matching rule, or delivers directly with the message's default flavour.
#[must_use]
pub fn resolve(rules: &[Route], recipient: &FtnAddress, attributes: Attributes) -> Delivery {
    let default = if attributes.contains(Attributes::CRASH) {
        FtnFlavour::Crash
    } else if attributes.contains(Attributes::HOLD) {
        FtnFlavour::Hold
    } else {
        FtnFlavour::Normal
    };
    let Some(rule) = rules.iter().find(|rule| {
        !(matches!(rule.action, RouteAction::GateRoute(_)) && default != FtnFlavour::Normal)
            && rule.destinations.iter().any(|mask| mask.matches(recipient))
            && !rule.except.iter().any(|mask| mask.matches(recipient))
    }) else {
        return Delivery {
            hop: recipient.clone(),
            flavour: default,
            no_arc: false,
        };
    };
    let hop = match &rule.action {
        RouteAction::Send => recipient.clone(),
        RouteAction::HostRoute(_) => FtnAddress {
            node: 0,
            point: 0,
            ..recipient.clone()
        },
        RouteAction::Route(address)
        | RouteAction::GateRoute(address)
        | RouteAction::ZoneGate(address) => address.clone(),
    };
    Delivery {
        hop,
        flavour: rule.flavour.unwrap_or(default),
        no_arc: rule.no_arc,
    }
}
