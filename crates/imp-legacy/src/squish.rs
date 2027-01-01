//! Squish message bases: `<base>.SQD`, `<base>.SQI` (see `docs/v3-reference/squish.md`).
//!
//! The reader never trusts a single structure. It reads messages in index order, walks the
//! message and free chains separately, and reports every inconsistency as a [`Diagnostic`]
//! while keeping whatever it could decode.

use std::collections::BTreeSet;

use imp_core::timestamp::DosStamp;

use crate::read::{i16_at, raw_field, slice, stamp_at, str_field, u16_at, u32_at, until_nul};
use crate::text::control_kludges;
use crate::{Diagnostic, LegacyError, max_hash};

/// The frame-header `id` value.
pub const FRAME_ID: u32 = 0xAFAE_4453;
/// The size of the XMSG header at the start of every message payload.
pub const XMSG_LEN: usize = 238;
/// The size of one `.SQI` entry.
pub const INDEX_ENTRY_LEN: usize = 12;
/// XMSG `attr` bit: `umsgid` holds this message's UMSGID.
pub const ATTR_UID_VALID: u32 = 0x0002_0000;
/// `.SQI` To-hash bit set once the addressee has received the message.
pub const RECEIVED_BIT: u32 = 0x8000_0000;

const HEADER_MIN_LEN: usize = 132;
const FRAME_HEADER_MIN_LEN: u16 = 28;

/// The `.SQD` base header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SquishHeader {
    /// Size of the base header (256).
    pub len: u16,
    /// Live messages.
    pub num_msg: u32,
    /// Highest message number.
    pub high_msg: u32,
    /// Messages to keep when packing by count.
    pub skip_msg: u32,
    /// High-water mark, as a message number.
    pub high_water: u32,
    /// The next UMSGID to assign.
    pub next_uid: u32,
    /// Base path the area was created with.
    pub base: String,
    /// First message frame, or 0.
    pub begin_frame: u32,
    /// Last message frame, or 0.
    pub last_frame: u32,
    /// First free frame, or 0.
    pub free_frame: u32,
    /// Last free frame, or 0.
    pub last_free_frame: u32,
    /// Logical end of file.
    pub end_frame: u32,
    /// Message limit; 0 is unlimited.
    pub max_msg: u32,
    /// Age limit in days; 0 is unlimited.
    pub keep_days: u16,
    /// Frame-header size (28).
    pub sz_sqhdr: u16,
}

impl SquishHeader {
    /// Decodes the base header at the start of a `.SQD`.
    ///
    /// # Errors
    ///
    /// Returns [`LegacyError::Truncated`] when the file is too short to hold a header.
    pub fn parse(sqd: &[u8]) -> Result<Self, LegacyError> {
        slice(sqd, 0, HEADER_MIN_LEN)?;
        Ok(Self {
            len: u16_at(sqd, 0)?,
            num_msg: u32_at(sqd, 4)?,
            high_msg: u32_at(sqd, 8)?,
            skip_msg: u32_at(sqd, 12)?,
            high_water: u32_at(sqd, 16)?,
            next_uid: u32_at(sqd, 20)?,
            base: str_field(sqd, 24, 80)?,
            begin_frame: u32_at(sqd, 104)?,
            last_frame: u32_at(sqd, 108)?,
            free_frame: u32_at(sqd, 112)?,
            last_free_frame: u32_at(sqd, 116)?,
            end_frame: u32_at(sqd, 120)?,
            max_msg: u32_at(sqd, 124)?,
            keep_days: u16_at(sqd, 128)?,
            sz_sqhdr: u16_at(sqd, 130)?,
        })
    }
}

/// A frame header (SQHDR).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameHeader {
    /// [`FRAME_ID`] in a valid frame.
    pub id: u32,
    /// Next frame in this chain, or 0.
    pub next_frame: u32,
    /// Previous frame in this chain, or 0.
    pub prev_frame: u32,
    /// Payload space after the header.
    pub frame_length: u32,
    /// Payload bytes in use.
    pub msg_length: u32,
    /// Control-information bytes.
    pub clen: u32,
    /// 0 normal, 1 free, 2 LZSS, 3 being updated.
    pub frame_type: u16,
}

/// Frame types.
pub mod frame_type {
    /// A live message.
    pub const NORMAL: u16 = 0;
    /// On the free chain.
    pub const FREE: u16 = 1;
    /// LZSS-compressed; never implemented by Maximus.
    pub const LZSS: u16 = 2;
    /// Being rewritten when Maximus stopped.
    pub const UPDATE: u16 = 3;
}

impl FrameHeader {
    fn parse(data: &[u8]) -> Result<Self, LegacyError> {
        Ok(Self {
            id: u32_at(data, 0)?,
            next_frame: u32_at(data, 4)?,
            prev_frame: u32_at(data, 8)?,
            frame_length: u32_at(data, 12)?,
            msg_length: u32_at(data, 16)?,
            clen: u32_at(data, 20)?,
            frame_type: u16_at(data, 24)?,
        })
    }
}

/// A 4D FidoNet address as stored in XMSG.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NetAddr {
    /// Zone.
    pub zone: u16,
    /// Net.
    pub net: u16,
    /// Node.
    pub node: u16,
    /// Point.
    pub point: u16,
}

impl NetAddr {
    fn parse(data: &[u8], offset: usize) -> Result<Self, LegacyError> {
        Ok(Self {
            zone: u16_at(data, offset)?,
            net: u16_at(data, offset + 2)?,
            node: u16_at(data, offset + 4)?,
            point: u16_at(data, offset + 6)?,
        })
    }
}

impl std::fmt::Display for NetAddr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}/{}", self.zone, self.net, self.node)?;
        if self.point != 0 {
            write!(f, ".{}", self.point)?;
        }
        Ok(())
    }
}

/// The XMSG message header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Xmsg {
    /// Attribute bits (`docs/v3-reference/msg-attributes.md`).
    pub attr: u32,
    /// Sender.
    pub from: String,
    /// Addressee.
    pub to: String,
    /// Subject.
    pub subject: String,
    /// Origin address.
    pub orig: NetAddr,
    /// Destination address.
    pub dest: NetAddr,
    /// When the message was written.
    pub date_written: DosStamp,
    /// When the message arrived here.
    pub date_arrived: DosStamp,
    /// Writer's offset from UTC in minutes.
    pub utc_ofs: i16,
    /// UMSGID of the parent, or 0.
    pub reply_to: u32,
    /// UMSGIDs of up to nine replies; 0 is empty.
    pub replies: [u32; 9],
    /// This message's UMSGID when `attr` has [`ATTR_UID_VALID`].
    pub umsgid: Option<u32>,
    /// FTS-0001 date string.
    pub ftsc_date: String,
}

impl Xmsg {
    /// Decodes a 238-byte XMSG header.
    ///
    /// # Errors
    ///
    /// Returns [`LegacyError::Truncated`] when `data` is shorter than [`XMSG_LEN`].
    pub fn parse(data: &[u8]) -> Result<Self, LegacyError> {
        let x = slice(data, 0, XMSG_LEN)?;
        let attr = u32_at(x, 0)?;
        let mut replies = [0; 9];
        for (i, reply) in replies.iter_mut().enumerate() {
            *reply = u32_at(x, 178 + 4 * i)?;
        }
        Ok(Self {
            attr,
            from: str_field(x, 4, 36)?,
            to: str_field(x, 40, 36)?,
            subject: str_field(x, 76, 72)?,
            orig: NetAddr::parse(x, 148)?,
            dest: NetAddr::parse(x, 156)?,
            date_written: stamp_at(x, 164)?,
            date_arrived: stamp_at(x, 168)?,
            utc_ofs: i16_at(x, 172)?,
            reply_to: u32_at(x, 174)?,
            replies,
            umsgid: (attr & ATTR_UID_VALID != 0)
                .then(|| u32_at(x, 214))
                .transpose()?,
            ftsc_date: str_field(x, 218, 20)?,
        })
    }
}

/// A live message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SquishMessage {
    /// Message number: the 1-based position in the index (or the chain, if the index is
    /// short).
    pub number: u32,
    /// UMSGID.
    pub uid: u32,
    /// Offset of the frame in the `.SQD`.
    pub frame: u32,
    /// Whether the `.SQI` received bit is set.
    pub received: bool,
    /// The XMSG header.
    pub header: Xmsg,
    /// Control-information kludges, without the leading SOH.
    pub kludges: Vec<String>,
    /// Message text as stored: CP437, lines ending in CR, up to the first NUL.
    pub text: Vec<u8>,
}

/// A decoded Squish area.
#[derive(Debug, Clone)]
pub struct SquishBase {
    /// The `.SQD` header.
    pub header: SquishHeader,
    /// Live messages in message order.
    pub messages: Vec<SquishMessage>,
    /// Offsets of the frames on the free chain.
    pub free_frames: Vec<u32>,
    /// Every inconsistency found.
    pub diagnostics: Vec<Diagnostic>,
}

/// One `.SQI` entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndexEntry {
    /// Frame offset.
    pub frame: u32,
    /// UMSGID.
    pub uid: u32,
    /// To-hash; bit 31 is [`RECEIVED_BIT`].
    pub to_hash: u32,
}

/// Decodes every whole entry of a `.SQI`, including unused space beyond `num_msg`.
pub fn read_index(sqi: &[u8]) -> Vec<IndexEntry> {
    sqi.as_chunks::<INDEX_ENTRY_LEN>()
        .0
        .iter()
        .map(|&[a, b, c, d, e, f, g, h, i, j, k, l]| IndexEntry {
            frame: u32::from_le_bytes([a, b, c, d]),
            uid: u32::from_le_bytes([e, f, g, h]),
            to_hash: u32::from_le_bytes([i, j, k, l]),
        })
        .collect()
}

/// Decodes a Squish area from the contents of its `.SQD` and `.SQI`.
///
/// # Errors
///
/// Fails only when the base header is unreadable. Damage elsewhere is reported in
/// [`SquishBase::diagnostics`].
pub fn read_squish(sqd: &[u8], sqi: &[u8]) -> Result<SquishBase, LegacyError> {
    let header = SquishHeader::parse(sqd)?;
    if header.sz_sqhdr < FRAME_HEADER_MIN_LEN {
        return Err(LegacyError::Format(format!(
            "frame-header size {} is below {FRAME_HEADER_MIN_LEN}",
            header.sz_sqhdr
        )));
    }
    let reader = Reader {
        sqd,
        header: &header,
    };
    let mut diagnostics = Vec::new();

    let chain = reader.walk(
        header.begin_frame,
        header.last_frame,
        "message",
        &mut diagnostics,
    );
    let free_chain = reader.walk(
        header.free_frame,
        header.last_free_frame,
        "free",
        &mut diagnostics,
    );
    for &frame in &free_chain {
        if let Ok(head) = reader.frame(frame)
            && head.frame_type != frame_type::FREE
        {
            diagnostics.push(Diagnostic::at(
                frame as usize,
                format!("frame on the free chain has type {}", head.frame_type),
            ));
        }
    }

    let num_msg = header.num_msg as usize;
    let mut index = read_index(sqi);
    if index.len() > num_msg {
        index.truncate(num_msg);
    }
    let messages = if index.len() < num_msg {
        diagnostics.push(Diagnostic::new(format!(
            "index holds {} entries but the header counts {num_msg} messages; using the message chain",
            index.len()
        )));
        reader.messages_from_chain(&chain, &mut diagnostics)
    } else {
        if index.iter().map(|e| e.frame).ne(chain.iter().copied()) {
            diagnostics.push(Diagnostic::new("the index and the message chain disagree"));
        }
        reader.messages_from_index(&index, &mut diagnostics)
    };

    Ok(SquishBase {
        header,
        messages,
        free_frames: free_chain,
        diagnostics,
    })
}

struct Reader<'a> {
    sqd: &'a [u8],
    header: &'a SquishHeader,
}

impl Reader<'_> {
    fn frame(&self, offset: u32) -> Result<FrameHeader, String> {
        let start = offset as usize;
        if start < usize::from(self.header.len) {
            return Err(format!("frame offset {offset} is inside the base header"));
        }
        let raw = slice(self.sqd, start, usize::from(self.header.sz_sqhdr))
            .map_err(|_| format!("frame offset {offset} is outside the file"))?;
        let head = FrameHeader::parse(raw).map_err(|e| e.to_string())?;
        if head.id != FRAME_ID {
            return Err(format!("frame at {offset} has bad id {:#010x}", head.id));
        }
        Ok(head)
    }

    /// Follows `next_frame` links from `first`, stopping at 0, a bad frame or a cycle.
    fn walk(
        &self,
        first: u32,
        last: u32,
        name: &str,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Vec<u32> {
        let mut seen = BTreeSet::new();
        let mut frames = Vec::new();
        let (mut offset, mut prev) = (first, 0);
        while offset != 0 {
            if !seen.insert(offset) {
                diagnostics.push(Diagnostic::at(
                    offset as usize,
                    format!("{name} chain has a cycle"),
                ));
                break;
            }
            let head = match self.frame(offset) {
                Ok(head) => head,
                Err(message) => {
                    diagnostics.push(Diagnostic::at(
                        offset as usize,
                        format!("{name} chain: {message}"),
                    ));
                    break;
                }
            };
            if head.prev_frame != prev {
                diagnostics.push(Diagnostic::at(
                    offset as usize,
                    format!(
                        "{name} chain: prev_frame is {} but the previous frame is {prev}",
                        head.prev_frame
                    ),
                ));
            }
            frames.push(offset);
            prev = offset;
            offset = head.next_frame;
        }
        if prev != last {
            diagnostics.push(Diagnostic::new(format!(
                "{name} chain ends at {prev} but the header says {last}"
            )));
        }
        frames
    }

    fn message(&self, offset: u32) -> Result<(Xmsg, Vec<String>, Vec<u8>), String> {
        let head = self.frame(offset)?;
        match head.frame_type {
            frame_type::NORMAL => {}
            frame_type::FREE => return Err(format!("frame at {offset} is free")),
            frame_type::LZSS => return Err(format!("frame at {offset} is LZSS-compressed")),
            frame_type::UPDATE => return Err(format!("frame at {offset} was being updated")),
            other => return Err(format!("frame at {offset} has unknown type {other}")),
        }
        if head.msg_length > head.frame_length {
            return Err(format!(
                "frame at {offset}: msg_length {} exceeds frame_length {}",
                head.msg_length, head.frame_length
            ));
        }
        let msg_length = head.msg_length as usize;
        let clen = head.clen as usize;
        if msg_length < XMSG_LEN || clen > msg_length - XMSG_LEN {
            return Err(format!(
                "frame at {offset}: clen {clen} does not fit in msg_length {msg_length}"
            ));
        }
        let start = offset as usize + usize::from(self.header.sz_sqhdr);
        let payload = slice(self.sqd, start, msg_length)
            .map_err(|_| format!("frame at {offset}: payload runs past the end of the file"))?;
        let header = Xmsg::parse(payload).map_err(|e| e.to_string())?;
        let control = &payload[XMSG_LEN..XMSG_LEN + clen];
        let text = until_nul(&payload[XMSG_LEN + clen..]).to_vec();
        Ok((header, control_kludges(control), text))
    }

    fn messages_from_index(
        &self,
        index: &[IndexEntry],
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Vec<SquishMessage> {
        let mut messages = Vec::new();
        for (position, entry) in index.iter().enumerate() {
            let number = u32::try_from(position + 1).unwrap_or(u32::MAX);
            let (header, kludges, text) = match self.message(entry.frame) {
                Ok(decoded) => decoded,
                Err(message) => {
                    diagnostics.push(Diagnostic::new(format!("message {number}: {message}")));
                    continue;
                }
            };
            if let Some(umsgid) = header.umsgid
                && umsgid != entry.uid
            {
                diagnostics.push(Diagnostic::new(format!(
                    "message {number}: index UMSGID {} but XMSG says {umsgid}",
                    entry.uid
                )));
            }
            let expected = raw_to_hash(self.sqd, entry.frame, self.header.sz_sqhdr);
            if entry.to_hash & !RECEIVED_BIT != expected {
                diagnostics.push(Diagnostic::new(format!(
                    "message {number}: index To-hash {:#010x} does not match the addressee",
                    entry.to_hash
                )));
            }
            messages.push(SquishMessage {
                number,
                uid: entry.uid,
                frame: entry.frame,
                received: entry.to_hash & RECEIVED_BIT != 0,
                header,
                kludges,
                text,
            });
        }
        messages
    }

    fn messages_from_chain(
        &self,
        chain: &[u32],
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Vec<SquishMessage> {
        let mut messages = Vec::new();
        for (position, &frame) in chain.iter().enumerate() {
            let number = u32::try_from(position + 1).unwrap_or(u32::MAX);
            match self.message(frame) {
                Ok((header, kludges, text)) => messages.push(SquishMessage {
                    number,
                    uid: header.umsgid.unwrap_or(number),
                    frame,
                    received: false,
                    header,
                    kludges,
                    text,
                }),
                Err(message) => {
                    diagnostics.push(Diagnostic::new(format!("message {number}: {message}")));
                }
            }
        }
        messages
    }
}

fn raw_to_hash(sqd: &[u8], frame: u32, sz_sqhdr: u16) -> u32 {
    let to = frame as usize + usize::from(sz_sqhdr) + 40;
    raw_field(sqd, to, 36).map_or(0, max_hash)
}

/// The kludge-free text of a message, decoded from CP437.
pub fn text_string(message: &SquishMessage) -> String {
    crate::text::cp437(&message.text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_header_is_an_error() {
        assert!(read_squish(&[0; 100], &[]).is_err());
    }

    #[test]
    fn small_frame_header_size_is_an_error() {
        let mut sqd = vec![0; 256];
        sqd[0] = 0;
        sqd[1] = 1;
        sqd[130] = 20;
        assert!(matches!(
            read_squish(&sqd, &[]),
            Err(LegacyError::Format(_))
        ));
    }

    #[test]
    fn addresses_display_like_ftn() {
        let addr = NetAddr {
            zone: 1,
            net: 234,
            node: 56,
            point: 0,
        };
        assert_eq!(addr.to_string(), "1:234/56");
        assert_eq!(NetAddr { point: 7, ..addr }.to_string(), "1:234/56.7");
    }
}
