//! Type-2 family packet framing and byte-preserving message metadata.

use max_core::ftn_address::FtnAddress;

const HEADER_LEN: usize = 58;
const TYPE: u16 = 2;

/// FTN header variant.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    /// Original Type-2 (up to 3D addressing).
    Type2,
    /// Extended Type-2 (up to 4D addressing).
    Type2Plus,
    /// Type-2.2 (up to 5D addressing).
    Type22,
}

/// Packet authentication bytes, never shown by `Debug`.
#[derive(Clone, Default, Eq, PartialEq)]
pub struct Password([u8; 8]);

impl std::fmt::Debug for Password {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Password([redacted])")
    }
}

impl Password {
    /// Creates a password from at most eight non-NUL bytes.
    ///
    /// # Errors
    ///
    /// Returns an error when the password is not representable.
    pub fn new(value: &[u8]) -> Result<Self, Error> {
        padded(value).map(Self).ok_or(Error::Field("password"))
    }

    /// Returns the password without wire padding.
    pub fn as_bytes(&self) -> &[u8] {
        unpad(&self.0)
    }
}

/// Packet transport header, independent of individual message addresses.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Header {
    /// Header format.
    pub kind: Kind,
    /// Sending link address.
    pub origin: FtnAddress,
    /// Receiving link address.
    pub destination: FtnAddress,
    /// Packet password, if agreed with the link.
    pub password: Password,
    /// Raw year, zero-based month, day, hour, minute and second (not in Type-2.2).
    pub timestamp: Option<[u16; 6]>,
    /// Producer code (low byte only outside Type-2+).
    pub product: u16,
    /// Major/revision byte and Type-2+ minor byte.
    pub revision: [u8; 2],
}

/// A 2D address as found in a packed message or a routing list.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NetNode {
    /// FTN network number.
    pub net: u16,
    /// FTN node number.
    pub node: u16,
}

/// A packed message. Text is preserved until the caller chooses a charset.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Message {
    /// Message origin, not necessarily the sending link.
    pub origin: NetNode,
    /// Message destination, not necessarily the receiving link.
    pub destination: NetNode,
    /// Wire attribute flags.
    pub attributes: u16,
    /// Legacy postage field.
    pub cost: u16,
    /// Original 19-byte FTN date field, without its terminator.
    pub date: [u8; 19],
    /// Recipient.
    pub to: Vec<u8>,
    /// Sender.
    pub from: Vec<u8>,
    /// Subject.
    pub subject: Vec<u8>,
    /// Complete message text, including control lines.
    pub text: Vec<u8>,
}

/// A packet comprising its link header and all messages.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Packet {
    /// Transport header.
    pub header: Header,
    /// Packed messages in delivery order.
    pub messages: Vec<Message>,
}

/// Malformed or unrepresentable packet data.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A fixed field or terminator was cut short.
    #[error("truncated FTN packet at byte {0}")]
    Truncated(usize),
    /// Packet header or message type is unsupported.
    #[error("unsupported FTN type {value:#06x} at byte {offset}")]
    Type {
        /// Position of the version/type word.
        offset: usize,
        /// Value read.
        value: u16,
    },
    /// Data appeared beyond the final marker.
    #[error("nonzero data after FTN packet terminator at byte {0}")]
    Trailing(usize),
    /// A field cannot be represented or was malformed.
    #[error("invalid FTN {0}")]
    Field(&'static str),
    /// A compressed routing list has an invalid token or no initial net.
    #[error("invalid FTN {0} routing list")]
    Routing(&'static str),
}

impl Packet {
    /// Decodes one complete packet.
    ///
    /// # Errors
    ///
    /// Returns an error for malformed framing or fields.
    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        let mut reader = Reader { bytes, pos: 0 };
        let header = decode_header(reader.take::<HEADER_LEN>()?)?;
        let mut messages = Vec::new();
        loop {
            let offset = reader.pos;
            match u16::from_le_bytes(reader.take()?) {
                0 => break,
                TYPE => messages.push(reader.message()?),
                value => return Err(Error::Type { value, offset }),
            }
        }
        if let Some(extra) = bytes[reader.pos..].iter().position(|&b| b != 0) {
            return Err(Error::Trailing(reader.pos + extra));
        }
        Ok(Self { header, messages })
    }

    /// Encodes a canonical packet in the selected variant.
    ///
    /// # Errors
    ///
    /// Returns an error if a field cannot be represented without losing data.
    pub fn encode(&self) -> Result<Vec<u8>, Error> {
        let mut bytes = encode_header(&self.header)?.to_vec();
        for msg in &self.messages {
            for value in [
                TYPE,
                msg.origin.node,
                msg.destination.node,
                msg.origin.net,
                msg.destination.net,
                msg.attributes,
                msg.cost,
            ] {
                bytes.extend(value.to_le_bytes());
            }
            if msg.date.contains(&0) {
                return Err(Error::Field("message date"));
            }
            bytes.extend(msg.date);
            bytes.push(0);
            for (name, field, limit) in [
                ("recipient", &msg.to, 35),
                ("sender", &msg.from, 35),
                ("subject", &msg.subject, 71),
                ("body", &msg.text, usize::MAX),
            ] {
                if field.len() > limit || field.contains(&0) {
                    return Err(Error::Field(name));
                }
                bytes.extend(field);
                bytes.push(0);
            }
        }
        bytes.extend([0, 0]);
        Ok(bytes)
    }
}

fn word(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn set_word(bytes: &mut [u8], offset: usize, value: u16) {
    bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

fn unpad(value: &[u8]) -> &[u8] {
    value.split(|&b| b == 0).next().unwrap_or_default()
}

fn padded(value: &[u8]) -> Option<[u8; 8]> {
    let mut field = [0; 8];
    if value.contains(&0) {
        return None;
    }
    field.get_mut(..value.len())?.copy_from_slice(value);
    Some(field)
}

fn domain_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"-_.".contains(&b)
}

fn decode_domain(bytes: &[u8]) -> Result<Option<String>, Error> {
    let value = unpad(bytes);
    if value.is_empty() {
        Ok(None)
    } else if value.iter().copied().all(domain_char) {
        Ok(Some(String::from_utf8_lossy(value).into_owned()))
    } else {
        Err(Error::Field("packet domain"))
    }
}

fn decode_header(bytes: [u8; HEADER_LEN]) -> Result<Header, Error> {
    let get = |offset| word(&bytes, offset);
    let value = get(18);
    if value != TYPE {
        return Err(Error::Type { offset: 18, value });
    }
    let caps = get(44);
    let validation = get(40).swap_bytes();
    let kind = if get(16) == TYPE {
        Kind::Type22
    } else if caps & 1 != 0 && (caps == validation || caps & 0x7fff == validation) {
        Kind::Type2Plus
    } else {
        Kind::Type2
    };
    let address = |side: usize| {
        let zone = get(34 + side);
        let net = get(20 + side);
        let (zone, net, point, domain) = match kind {
            Kind::Type2 => (zone, net, 0, None),
            Kind::Type2Plus => (
                match get(46 + side) {
                    0 => zone,
                    extension => extension,
                },
                if side == 0 && net == u16::MAX {
                    get(38)
                } else {
                    net
                },
                get(50 + side),
                None,
            ),
            Kind::Type22 => {
                let offset = 38 + side * 4;
                (
                    zone,
                    net,
                    get(4 + side),
                    decode_domain(&bytes[offset..offset + 8])?,
                )
            }
        };
        Ok(FtnAddress {
            zone,
            net,
            node: get(side),
            point,
            domain,
        })
    };
    let plus = kind == Kind::Type2Plus;
    Ok(Header {
        kind,
        origin: address(0)?,
        destination: address(2)?,
        password: Password::new(unpad(&bytes[26..34]))?,
        timestamp: (kind != Kind::Type22).then(|| [4, 6, 8, 10, 12, 14].map(get)),
        product: u16::from_le_bytes([bytes[24], if plus { bytes[42] } else { 0 }]),
        revision: [bytes[25], if plus { bytes[43] } else { 0 }],
    })
}

fn encode_header(header: &Header) -> Result<[u8; HEADER_LEN], Error> {
    let mut bytes = [0; HEADER_LEN];
    let plus = header.kind == Kind::Type2Plus;
    let full = header.kind == Kind::Type22;
    for (side, address) in [(0, &header.origin), (2, &header.destination)] {
        set_word(&mut bytes, side, address.node);
        set_word(&mut bytes, 20 + side, address.net);
        set_word(&mut bytes, 34 + side, address.zone);
        if plus {
            set_word(&mut bytes, 46 + side, address.zone);
            set_word(&mut bytes, 50 + side, address.point);
            if side == 0 && (address.point != 0 || address.net == u16::MAX) {
                set_word(&mut bytes, 20, u16::MAX);
                set_word(&mut bytes, 38, address.net);
            }
        } else if full {
            set_word(&mut bytes, 4 + side, address.point);
        } else if address.point != 0 {
            return Err(Error::Field("point in Type-2 header"));
        }
        if let Some(domain) = &address.domain {
            if !full || domain.is_empty() || !domain.bytes().all(domain_char) {
                return Err(Error::Field("packet domain"));
            }
            let offset = 38 + side * 4;
            let value = padded(domain.as_bytes()).ok_or(Error::Field("packet domain"))?;
            bytes[offset..offset + 8].copy_from_slice(&value);
        }
    }
    let [low, high] = header.product.to_le_bytes();
    bytes[24] = low;
    bytes[25] = header.revision[0];
    if plus {
        bytes[42] = high;
        bytes[43] = header.revision[1];
        set_word(&mut bytes, 40, 0x0100);
        set_word(&mut bytes, 44, 1);
    } else if high != 0 || header.revision[1] != 0 {
        return Err(Error::Field("extended product code or revision"));
    }
    match (full, header.timestamp) {
        (true, None) => set_word(&mut bytes, 16, TYPE),
        (false, Some(clock)) => {
            for (offset, value) in [4, 6, 8, 10, 12, 14].into_iter().zip(clock) {
                set_word(&mut bytes, offset, value);
            }
        }
        _ => return Err(Error::Field("packet timestamp for header type")),
    }
    set_word(&mut bytes, 18, TYPE);
    bytes[26..34].copy_from_slice(&header.password.0);
    Ok(bytes)
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        let tail = &self.bytes[self.pos..];
        let (field, _) = tail.split_first_chunk().ok_or(Error::Truncated(self.pos))?;
        self.pos += N;
        Ok(*field)
    }

    fn string(&mut self, field: &'static str, limit: usize) -> Result<Vec<u8>, Error> {
        let tail = &self.bytes[self.pos..];
        let window = &tail[..tail.len().min(limit.saturating_add(1))];
        let count = window.iter().position(|&b| b == 0).ok_or({
            if tail.len() > limit {
                Error::Field(field)
            } else {
                Error::Truncated(self.pos)
            }
        })?;
        self.pos += count + 1;
        Ok(window[..count].to_vec())
    }

    fn message(&mut self) -> Result<Message, Error> {
        let fixed: [u8; 12] = self.take()?;
        let date: [u8; 19] = self.take()?;
        if self.take::<1>()? != [0] || date.contains(&0) {
            return Err(Error::Field("message date"));
        }
        Ok(Message {
            origin: NetNode {
                net: word(&fixed, 4),
                node: word(&fixed, 0),
            },
            destination: NetNode {
                net: word(&fixed, 6),
                node: word(&fixed, 2),
            },
            attributes: word(&fixed, 8),
            cost: word(&fixed, 10),
            date,
            to: self.string("recipient", 35)?,
            from: self.string("sender", 35)?,
            subject: self.string("subject", 71)?,
            text: self.string("body", usize::MAX)?,
        })
    }
}

/// A Ctrl-A line, excluding the control byte and separating colon/whitespace.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Kludge<'a> {
    /// Original keyword bytes.
    pub name: &'a [u8],
    /// Original argument bytes.
    pub value: &'a [u8],
}

/// Parsed metadata, without altering the underlying message body.
#[derive(Debug, Default, Eq, PartialEq)]
pub struct Metadata<'a> {
    /// Echo tag, or `None` for netmail.
    pub area: Option<&'a [u8]>,
    /// All Ctrl-A lines, including unknown extensions.
    pub kludges: Vec<Kludge<'a>>,
    /// Expanded SEEN-BY addresses.
    pub seen_by: Vec<NetNode>,
    /// Expanded PATH addresses in delivery order.
    pub path: Vec<NetNode>,
}

impl Message {
    /// Parses echomail and routing metadata in the raw text.
    ///
    /// # Errors
    ///
    /// Returns an error on a malformed SEEN-BY or PATH list. Other kludges
    /// remain opaque for higher layers.
    pub fn metadata(&self) -> Result<Metadata<'_>, Error> {
        let mut result = Metadata::default();
        for (index, line) in self.text.split(|&b| matches!(b, b'\r' | b'\n')).enumerate() {
            if index == 0
                && let Some(area) = line.strip_prefix(b"AREA:")
            {
                result.area = Some(area.trim_ascii());
            } else if let Some(value) = line.strip_prefix(b"SEEN-BY:") {
                parse_route("SEEN-BY", value, &mut result.seen_by)?;
            } else if let Some(line) = line.strip_prefix(b"\x01") {
                let end = line
                    .iter()
                    .position(|&b| b == b':' || b.is_ascii_whitespace())
                    .unwrap_or(line.len());
                let (name, rest) = line.split_at(end);
                let value = rest.strip_prefix(b":").unwrap_or(rest).trim_ascii_start();
                if name.eq_ignore_ascii_case(b"PATH") {
                    parse_route("PATH", value, &mut result.path)?;
                }
                result.kludges.push(Kludge { name, value });
            }
        }
        Ok(result)
    }
}

pub(crate) fn parse_route(
    name: &'static str,
    value: &[u8],
    out: &mut Vec<NetNode>,
) -> Result<(), Error> {
    fn number(value: &[u8]) -> Option<u16> {
        if value.is_empty() || !value.iter().all(u8::is_ascii_digit) {
            return None;
        }
        std::str::from_utf8(value).ok()?.parse().ok()
    }
    let mut net = None;
    for token in value
        .split(u8::is_ascii_whitespace)
        .filter(|word| !word.is_empty())
    {
        let node = if let Some(slash) = token.iter().position(|&b| b == b'/') {
            net = number(&token[..slash]);
            &token[slash + 1..]
        } else {
            token
        };
        out.push(NetNode {
            net: net.ok_or(Error::Routing(name))?,
            node: number(node).ok_or(Error::Routing(name))?,
        });
    }
    Ok(())
}
