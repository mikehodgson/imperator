//! FidoNet 2D–5D addresses and relative/wildcard address forms.

use std::fmt;
use std::fmt::Write as _;
use std::str::FromStr;

/// FTN outbound delivery priority.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FtnFlavour {
    /// Regular delivery.
    Normal,
    /// Prompt delivery.
    Crash,
    /// Wait for pickup.
    Hold,
    /// Deliver directly.
    Direct,
    /// Deliver immediately.
    Immediate,
}

/// A complete FTN address.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FtnAddress {
    /// Zone number.
    pub zone: u16,
    /// Network number.
    pub net: u16,
    /// Node number.
    pub node: u16,
    /// Point number; zero denotes a boss node.
    pub point: u16,
    /// Optional FTN domain.
    pub domain: Option<String>,
}

/// A numeric address field, a wildcard, or an omitted field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddressPart {
    /// A concrete value.
    Value(u16),
    /// Match any value.
    Any,
    /// Take the corresponding value from a default address.
    Default,
}

/// A possibly partial or wildcard FTN address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FtnAddressPattern {
    /// Zone selector.
    pub zone: AddressPart,
    /// Network selector.
    pub net: AddressPart,
    /// Node selector.
    pub node: AddressPart,
    /// Point selector.
    pub point: AddressPart,
    /// Optional domain selector; `None` means the pattern has no domain constraint.
    pub domain: Option<String>,
}

/// A malformed address string.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FtnAddressError {
    /// Address syntax or a numeric field is invalid.
    #[error("invalid FTN address `{0}`")]
    Invalid(String),
    /// A wildcard cannot be converted to a complete address.
    #[error("FTN address `{0}` contains a wildcard")]
    Wildcard(String),
}

impl FtnAddress {
    /// Matches the numeric address and, when both wire addresses supply it, the domain.
    #[must_use]
    pub fn matches_aka(&self, other: &Self) -> bool {
        (self.zone, self.net, self.node, self.point)
            == (other.zone, other.net, other.node, other.point)
            && match (&self.domain, &other.domain) {
                (Some(left), Some(right)) => left.eq_ignore_ascii_case(right),
                _ => true,
            }
    }

    /// Parses a complete address. A 2D `net/node` address uses zone zero;
    /// use [`Self::parse_relative`] to inherit missing components.
    ///
    /// # Errors
    ///
    /// Returns [`FtnAddressError`] when the syntax or a numeric field is invalid.
    pub fn parse(input: &str) -> Result<Self, FtnAddressError> {
        let zero = Self {
            zone: 0,
            net: 0,
            node: 0,
            point: 0,
            domain: None,
        };
        Self::parse_relative(input, &zero)
    }

    /// Parses a complete or partial address, inheriting omitted fields from `default`.
    ///
    /// # Errors
    ///
    /// Returns [`FtnAddressError`] for malformed syntax or wildcard fields.
    pub fn parse_relative(input: &str, default: &Self) -> Result<Self, FtnAddressError> {
        let pattern = FtnAddressPattern::parse(input, default)?;
        pattern.resolve(default)
    }

    /// Formats the numeric address in the conventional Maximus `zone:net/node.point` form.
    #[must_use]
    pub fn display_v3(&self) -> String {
        let mut output = format!("{}:{}/{}", self.zone, self.net, self.node);
        if self.point != 0 {
            let _ = write!(output, ".{}", self.point);
        }
        output
    }
}

impl FtnAddressPattern {
    /// Parses complete, partial, wildcard, or domain-qualified address syntax.
    ///
    /// # Errors
    ///
    /// Returns [`FtnAddressError::Invalid`] for malformed syntax.
    pub fn parse(input: &str, default: &FtnAddress) -> Result<Self, FtnAddressError> {
        let input = input.trim();
        let invalid = || FtnAddressError::Invalid(input.to_owned());
        let (body, domain) = match input.split_once('@') {
            Some((body, domain)) if !domain.is_empty() && !domain.contains('@') => {
                (body, Some(domain.to_ascii_lowercase()))
            }
            Some(_) => return Err(invalid()),
            None => (input, default.domain.clone()),
        };
        let mut zone = AddressPart::Default;
        let mut net = AddressPart::Default;
        let mut node = AddressPart::Default;
        let mut point = AddressPart::Default;

        if body.eq_ignore_ascii_case("world") || body.eq_ignore_ascii_case("all") {
            zone = AddressPart::Any;
            net = AddressPart::Any;
            node = AddressPart::Any;
            point = AddressPart::Any;
        } else if let Some((zone_text, rest)) = body.split_once(':') {
            zone = parse_part(zone_text).ok_or_else(invalid)?;
            parse_network_node(rest, &mut net, &mut node, &mut point).ok_or_else(invalid)?;
        } else if body.contains('/') {
            parse_network_node(body, &mut net, &mut node, &mut point).ok_or_else(invalid)?;
        } else if let Some(point_text) = body.strip_prefix('.') {
            point = parse_part(point_text).ok_or_else(invalid)?;
        } else if !body.is_empty() {
            let (node_text, point_text) = match body.split_once('.') {
                Some((node, point)) => (node, Some(point)),
                None => (body, None),
            };
            node = parse_part(node_text).ok_or_else(invalid)?;
            if let Some(point_text) = point_text {
                point = parse_part(point_text).ok_or_else(invalid)?;
            }
        }

        if [zone, net, node].contains(&AddressPart::Any) && point == AddressPart::Default {
            point = AddressPart::Any;
        }

        Ok(Self {
            zone: with_default(zone, default.zone),
            net: with_default(net, default.net),
            node: with_default(node, default.node),
            point: with_default(point, default.point),
            domain,
        })
    }

    /// Resolves omitted fields from `default`; wildcards are not concrete values.
    ///
    /// # Errors
    ///
    /// Returns [`FtnAddressError::Wildcard`] if any component is a wildcard.
    pub fn resolve(&self, default: &FtnAddress) -> Result<FtnAddress, FtnAddressError> {
        let resolve = |part, value| match part {
            AddressPart::Value(value) => Ok(value),
            AddressPart::Default => Ok(value),
            AddressPart::Any => Err(FtnAddressError::Wildcard(self.to_string())),
        };
        Ok(FtnAddress {
            zone: resolve(self.zone, default.zone)?,
            net: resolve(self.net, default.net)?,
            node: resolve(self.node, default.node)?,
            point: resolve(self.point, default.point)?,
            domain: self.domain.clone().or_else(|| default.domain.clone()),
        })
    }

    /// Returns whether a complete address matches this pattern.
    #[must_use]
    pub fn matches(&self, address: &FtnAddress) -> bool {
        fn matches_part(part: AddressPart, value: u16) -> bool {
            match part {
                AddressPart::Value(expected) => expected == value,
                AddressPart::Any | AddressPart::Default => true,
            }
        }
        matches_part(self.zone, address.zone)
            && matches_part(self.net, address.net)
            && matches_part(self.node, address.node)
            && matches_part(self.point, address.point)
            && self.domain.as_ref().is_none_or(|domain| {
                address
                    .domain
                    .as_ref()
                    .is_some_and(|candidate| candidate.eq_ignore_ascii_case(domain))
            })
    }
}

fn parse_network_node(
    input: &str,
    net: &mut AddressPart,
    node: &mut AddressPart,
    point: &mut AddressPart,
) -> Option<()> {
    let (network, node_text) = input.split_once('/')?;
    *net = parse_part(network)?;
    let (node_text, point_text) = match node_text.split_once('.') {
        Some((node, point)) => (node, Some(point)),
        None => (node_text, None),
    };
    *node = parse_part(node_text)?;
    if let Some(point_text) = point_text {
        *point = parse_part(point_text)?;
    }
    Some(())
}

fn with_default(part: AddressPart, default: u16) -> AddressPart {
    match part {
        AddressPart::Default => AddressPart::Value(default),
        value => value,
    }
}

fn parse_part(input: &str) -> Option<AddressPart> {
    if input == "-1"
        || input == "*"
        || input.eq_ignore_ascii_case("a")
        || input.eq_ignore_ascii_case("all")
    {
        return Some(AddressPart::Any);
    }
    if input.is_empty() {
        return Some(AddressPart::Default);
    }
    input.parse::<u16>().ok().map(AddressPart::Value)
}

impl FromStr for FtnAddress {
    type Err = FtnAddressError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        Self::parse(input)
    }
}

impl fmt::Display for FtnAddress {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.display_v3())?;
        if let Some(domain) = &self.domain {
            write!(formatter, "@{domain}")?;
        }
        Ok(())
    }
}

impl fmt::Display for FtnAddressPattern {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fn part(part: AddressPart) -> String {
            match part {
                AddressPart::Value(value) => value.to_string(),
                AddressPart::Any => "*".to_owned(),
                AddressPart::Default => String::new(),
            }
        }
        write!(
            formatter,
            "{}:{}/{}",
            part(self.zone),
            part(self.net),
            part(self.node)
        )?;
        if self.point != AddressPart::Default && self.point != AddressPart::Value(0) {
            write!(formatter, ".{}", part(self.point))?;
        }
        if let Some(domain) = &self.domain {
            write!(formatter, "@{domain}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default_address() -> FtnAddress {
        FtnAddress {
            zone: 1,
            net: 234,
            node: 100,
            point: 0,
            domain: Some("fidonet".to_owned()),
        }
    }

    #[test]
    fn parses_and_formats_2d_through_5d_addresses() {
        assert_eq!(
            FtnAddress::parse("234/567").unwrap().to_string(),
            "0:234/567"
        );
        assert_eq!(
            FtnAddress::parse("1:234/567").unwrap().to_string(),
            "1:234/567"
        );
        assert_eq!(
            FtnAddress::parse("1:234/567.8@fidonet")
                .unwrap()
                .to_string(),
            "1:234/567.8@fidonet"
        );
    }

    #[test]
    fn partial_addresses_inherit_defaults() {
        let default = default_address();
        assert_eq!(
            FtnAddress::parse_relative("567.8", &default)
                .unwrap()
                .to_string(),
            "1:234/567.8@fidonet"
        );
        assert_eq!(
            FtnAddress::parse_relative("2:500/600", &default)
                .unwrap()
                .to_string(),
            "2:500/600@fidonet"
        );
        assert_eq!(
            FtnAddress::parse_relative("/567", &default)
                .unwrap()
                .to_string(),
            "1:234/567@fidonet"
        );
        assert_eq!(
            FtnAddress::parse_relative("@fidonet", &default).unwrap(),
            default
        );
    }

    #[test]
    fn wildcards_match_without_becoming_concrete_addresses() {
        let default = default_address();
        let pattern = FtnAddressPattern::parse("1:*/567.*@fidonet", &default).unwrap();
        let address = FtnAddress::parse("1:12/567.4@fidonet").unwrap();
        assert!(pattern.matches(&address));
        assert!(pattern.resolve(&default).is_err());
    }

    #[test]
    fn parses_v3_negative_all_and_world_wildcards() {
        let default = default_address();
        let primary = FtnAddressPattern::parse("1:-1/-1.0", &default).unwrap();
        assert_eq!(primary.zone, AddressPart::Value(1));
        assert_eq!(primary.net, AddressPart::Any);
        assert_eq!(primary.node, AddressPart::Any);
        assert_eq!(primary.point, AddressPart::Value(0));
        assert!(primary.matches(&FtnAddress::parse("1:234/567@fidonet").unwrap()));

        for wildcard in ["All", "World", "1:All/All", "1:234/All"] {
            assert!(
                FtnAddressPattern::parse(wildcard, &default).is_ok(),
                "{wildcard}"
            );
        }
        assert_eq!(
            FtnAddressPattern::parse("1:234/All", &default)
                .unwrap()
                .point,
            AddressPart::Any
        );
        let world = FtnAddressPattern::parse("World", &default).unwrap();
        assert!(world.matches(&FtnAddress::parse("99:99/99.99@fidonet").unwrap()));
    }

    #[test]
    fn rejects_malformed_and_overflowing_fields() {
        assert!(FtnAddress::parse("1:2/3/4").is_err());
        assert!(FtnAddress::parse("1:2/65536").is_err());
        assert!(FtnAddress::parse("1:2/3@").is_err());
    }
}
