//! Bounds-checked readers and layout checks for the Maximus binary files described in
//! `docs/v3-reference/`. Every check returns an error instead of panicking on bad data.

use anyhow::{Result, anyhow, ensure};
use imp_core::charset::{Charset, ControlMode};
use imp_core::timestamp::DosStamp;
use jiff::civil::DateTime;

/// Size of one `USER.BBS` record.
pub const USER_LEN: usize = 460;
/// Size of one `CALLERS.BBS` record.
pub const CALLER_LEN: usize = 128;
const STATS_LEN: usize = 67;
const FRAME_ID: u32 = 0xAFAE_4453;
const FRAME_HEADER_LEN: usize = 28;
const XMSG_LEN: usize = 238;
const ATTR_UID_VALID: u32 = 0x0002_0000;

/// Reads `N` bytes at `offset`.
pub fn array<const N: usize>(data: &[u8], offset: usize) -> Result<[u8; N]> {
    slice(data, offset, N)?
        .try_into()
        .map_err(|_| anyhow!("{N}-byte read at offset {offset}"))
}

/// Reads `len` bytes at `offset`.
pub fn slice(data: &[u8], offset: usize, len: usize) -> Result<&[u8]> {
    offset
        .checked_add(len)
        .and_then(|end| data.get(offset..end))
        .ok_or_else(|| {
            anyhow!(
                "{len}-byte read at offset {offset} is past the end of {} bytes",
                data.len()
            )
        })
}

/// Reads a little-endian `u16`.
pub fn u16_at(data: &[u8], offset: usize) -> Result<u16> {
    Ok(u16::from_le_bytes(array(data, offset)?))
}

/// Reads a little-endian `u32`.
pub fn u32_at(data: &[u8], offset: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(array(data, offset)?))
}

/// Reads a little-endian `u32` used as a size or file offset.
pub fn usize_at(data: &[u8], offset: usize) -> Result<usize> {
    Ok(usize::try_from(u32_at(data, offset)?)?)
}

/// A NUL-terminated string in a fixed-size field; the NUL may be absent when the field is full.
pub fn field(data: &[u8], offset: usize, len: usize) -> Result<&[u8]> {
    let raw = slice(data, offset, len)?;
    Ok(raw.split(|&byte| byte == 0).next().unwrap_or(raw))
}

/// A NUL-terminated string starting at `offset`, which must contain the NUL.
pub fn cstring(data: &[u8], offset: usize) -> Result<&[u8]> {
    let tail = data
        .get(offset..)
        .ok_or_else(|| anyhow!("string offset {offset} is past the end"))?;
    let end = tail
        .iter()
        .position(|&byte| byte == 0)
        .ok_or_else(|| anyhow!("string at offset {offset} has no NUL"))?;
    Ok(&tail[..end])
}

/// Decodes CP437 text.
pub fn decode(raw: &[u8]) -> Result<String> {
    Ok(Charset::Cp437.decode(raw, ControlMode::Text)?)
}

/// Decodes a DOS stamp and checks that Imperator's `DosStamp` re-encodes the same bytes.
pub fn stamp_at(data: &[u8], offset: usize) -> Result<DateTime> {
    let bytes = array(data, offset)?;
    let datetime = DosStamp::from_bytes(bytes)
        .to_datetime()
        .ok_or_else(|| anyhow!("invalid DOS stamp at offset {offset}"))?;
    let encoded = DosStamp::from_datetime(&datetime)
        .ok_or_else(|| anyhow!("DOS stamp at offset {offset} cannot be re-encoded"))?
        .to_bytes();
    ensure!(
        encoded == bytes,
        "DOS stamp at offset {offset} does not round-trip"
    );
    Ok(datetime)
}

/// Like [`stamp_at`], but an all-zero stamp means "never set".
pub fn optional_stamp_at(data: &[u8], offset: usize) -> Result<Option<DateTime>> {
    if array::<4>(data, offset)? == [0; 4] {
        Ok(None)
    } else {
        stamp_at(data, offset).map(Some)
    }
}

/// The Maximus 3.02 name hash, as described in `docs/v3-reference/user-file.md`.
pub fn max_hash(name: &[u8]) -> u32 {
    let mut acc: u32 = 0;
    for &byte in name {
        acc = (acc << 4).wrapping_add(u32::from(byte.to_ascii_lowercase()));
        let top = acc & 0xF000_0000;
        if top != 0 {
            acc |= top >> 24;
            acc |= top;
        }
    }
    acc & 0x7FFF_FFFF
}

/// One `USER.BBS` record.
#[derive(Debug)]
pub struct UserRecord {
    /// Record number, which is also the last-read slot.
    pub slot: usize,
    /// Name, decoded from CP437.
    pub name: String,
    /// Alias, decoded from CP437.
    pub alias: String,
    /// Privilege level.
    pub privilege: u16,
    /// Key flags.
    pub keys: u32,
    /// First call, if recorded.
    pub first_call: Option<DateTime>,
    /// The deleted flag.
    pub deleted: bool,
}

/// Checks `USER.BBS` against `USER.IDX` and decodes every record.
pub fn check_users(users: &[u8], index: &[u8]) -> Result<Vec<UserRecord>> {
    ensure!(
        users.len().is_multiple_of(USER_LEN),
        "USER.BBS is {} bytes, not a multiple of {USER_LEN}",
        users.len()
    );
    ensure!(
        index.len() == users.len() / USER_LEN * 8,
        "USER.IDX has {} bytes for {} records",
        index.len(),
        users.len() / USER_LEN
    );
    users
        .as_chunks::<USER_LEN>()
        .0
        .iter()
        .enumerate()
        .map(|(slot, record)| {
            ensure!(
                array::<1>(record, 161)? == [23],
                "record {slot}: struct_len"
            );
            ensure!(
                usize::from(u16_at(record, 108)?) == slot,
                "record {slot}: lastread_ptr"
            );
            let name = field(record, 0, 36)?;
            let alias = field(record, 72, 21)?;
            ensure!(
                u32_at(index, slot * 8)? == max_hash(name),
                "record {slot}: name hash"
            );
            ensure!(
                u32_at(index, slot * 8 + 4)? == max_hash(alias),
                "record {slot}: alias hash"
            );
            Ok(UserRecord {
                slot,
                name: decode(name)?,
                alias: decode(alias)?,
                privilege: u16_at(record, 404)?,
                keys: u32_at(record, 196)?,
                first_call: optional_stamp_at(record, 240)?,
                deleted: u16_at(record, 164)? & 0x0001 != 0,
            })
        })
        .collect()
}

struct Frame {
    next: usize,
    prev: usize,
    length: usize,
    msg_length: usize,
    clen: usize,
    kind: u16,
}

fn frame(sqd: &[u8], offset: usize) -> Result<Frame> {
    ensure!(
        u32_at(sqd, offset)? == FRAME_ID,
        "bad frame id at offset {offset}"
    );
    let frame = Frame {
        next: usize_at(sqd, offset + 4)?,
        prev: usize_at(sqd, offset + 8)?,
        length: usize_at(sqd, offset + 12)?,
        msg_length: usize_at(sqd, offset + 16)?,
        clen: usize_at(sqd, offset + 20)?,
        kind: u16_at(sqd, offset + 24)?,
    };
    ensure!(
        frame.msg_length <= frame.length,
        "frame at {offset}: msg_length exceeds frame_length"
    );
    slice(sqd, offset + FRAME_HEADER_LEN, frame.length)?;
    Ok(frame)
}

/// One message in a Squish base.
#[derive(Debug)]
pub struct SquishMessage {
    /// The UMSGID.
    pub uid: u32,
    /// The XMSG attribute bits.
    pub attr: u32,
    /// Sender.
    pub from: String,
    /// Addressee.
    pub to: String,
    /// Subject.
    pub subject: String,
    /// Date written, if set.
    pub written: Option<DateTime>,
    /// UMSGID of the parent, or 0.
    pub reply_to: u32,
    /// UMSGIDs of the replies.
    pub replies: Vec<u32>,
    /// Control-information bytes.
    pub control_len: usize,
    /// Message-text bytes.
    pub body_len: usize,
}

impl SquishMessage {
    /// Whether the private attribute is set.
    pub const fn is_private(&self) -> bool {
        self.attr & 0x0001 != 0
    }
}

/// A decoded Squish base.
#[derive(Debug)]
pub struct SquishBase {
    /// The header's `max_msg` retention limit.
    pub max_msg: u32,
    /// The next UMSGID to assign.
    pub next_uid: u32,
    /// Live messages in chain order.
    pub messages: Vec<SquishMessage>,
    /// Frames on the free chain.
    pub free_frames: usize,
    /// Last-read UMSGIDs, indexed by user slot.
    pub last_read: Vec<u32>,
}

impl SquishBase {
    /// The message with `uid`, if present.
    pub fn message(&self, uid: u32) -> Option<&SquishMessage> {
        self.messages.iter().find(|message| message.uid == uid)
    }
}

/// Checks a Squish `.SQD`/`.SQI`/`.SQL` set against `docs/v3-reference/squish.md`.
pub fn check_squish(sqd: &[u8], sqi: &[u8], sql: &[u8]) -> Result<SquishBase> {
    ensure!(u16_at(sqd, 0)? == 256, "base header length");
    ensure!(
        usize::from(u16_at(sqd, 130)?) == FRAME_HEADER_LEN,
        "frame header length"
    );
    let count = usize_at(sqd, 4)?;
    ensure!(usize_at(sqd, 8)? == count, "high_msg differs from num_msg");
    ensure!(
        usize_at(sqd, 120)? == sqd.len(),
        "end_frame is not the file length"
    );
    ensure!(sqi.len() == count * 12, "index size for {count} messages");
    let next_uid = u32_at(sqd, 20)?;

    let mut offset = usize_at(sqd, 104)?;
    let mut previous = 0;
    let mut messages: Vec<SquishMessage> = Vec::with_capacity(count);
    for entry in sqi.as_chunks::<12>().0 {
        ensure!(offset != 0, "message chain is shorter than the index");
        ensure!(usize_at(entry, 0)? == offset, "index frame offset");
        let header = frame(sqd, offset)?;
        ensure!(header.kind == 0, "frame at {offset}: type {}", header.kind);
        ensure!(header.prev == previous, "frame at {offset}: prev_frame");
        ensure!(
            header.msg_length >= XMSG_LEN + header.clen,
            "frame at {offset}: too short for XMSG and control information"
        );
        let payload = slice(sqd, offset + FRAME_HEADER_LEN, header.msg_length)?;
        let attr = u32_at(payload, 0)?;
        ensure!(
            attr & ATTR_UID_VALID != 0,
            "frame at {offset}: UID not valid"
        );
        let uid = u32_at(payload, 214)?;
        ensure!(u32_at(entry, 4)? == uid, "index UID for #{uid}");
        ensure!(
            uid < next_uid,
            "#{uid} is not below the next UID {next_uid}"
        );
        if let Some(last) = messages.last() {
            ensure!(uid > last.uid, "UIDs out of order at #{uid}");
        }
        let to = field(payload, 40, 36)?;
        ensure!(
            u32_at(entry, 8)? & 0x7FFF_FFFF == max_hash(to),
            "index To hash for #{uid}"
        );
        if header.clen > 0 {
            ensure!(
                slice(payload, XMSG_LEN, header.clen)?.first() == Some(&0x01),
                "#{uid}: control information does not start with SOH"
            );
        }
        let replies = (0..9)
            .map(|i| u32_at(payload, 178 + i * 4))
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .filter(|&reply| reply != 0)
            .collect();
        messages.push(SquishMessage {
            uid,
            attr,
            from: decode(field(payload, 4, 36)?)?,
            to: decode(to)?,
            subject: decode(field(payload, 76, 72)?)?,
            written: optional_stamp_at(payload, 164)?,
            reply_to: u32_at(payload, 174)?,
            replies,
            control_len: header.clen,
            body_len: header.msg_length - XMSG_LEN - header.clen,
        });
        previous = offset;
        offset = header.next;
    }
    ensure!(offset == 0, "message chain is longer than the index");
    ensure!(usize_at(sqd, 108)? == previous, "last_frame");
    let free_frames = walk_free_chain(sqd)?;

    ensure!(sql.len().is_multiple_of(4), ".SQL is {} bytes", sql.len());
    let last_read = sql
        .as_chunks::<4>()
        .0
        .iter()
        .map(|entry| u32_at(entry, 0))
        .collect::<Result<Vec<_>>>()?;
    for (slot, &uid) in last_read.iter().enumerate() {
        ensure!(uid < next_uid, ".SQL slot {slot} points past the next UID");
    }
    Ok(SquishBase {
        max_msg: u32_at(sqd, 124)?,
        next_uid,
        messages,
        free_frames,
        last_read,
    })
}

/// Walks the free-frame chain and returns its length.
fn walk_free_chain(sqd: &[u8]) -> Result<usize> {
    let mut offset = usize_at(sqd, 112)?;
    let mut last = 0;
    let mut free_frames = 0;
    while offset != 0 {
        ensure!(
            free_frames <= sqd.len() / FRAME_HEADER_LEN,
            "free chain loops"
        );
        let header = frame(sqd, offset)?;
        ensure!(
            header.kind == 1,
            "free frame at {offset}: type {}",
            header.kind
        );
        free_frames += 1;
        last = offset;
        offset = header.next;
    }
    ensure!(usize_at(sqd, 116)? == last, "last_free_frame");
    Ok(free_frames)
}

/// One `CALLERS.BBS` record.
#[derive(Debug)]
pub struct CallRecord {
    /// Caller name.
    pub name: String,
    /// Login time.
    pub login: DateTime,
    /// Logoff time.
    pub logoff: DateTime,
    /// Node number.
    pub task: u16,
    /// Call flags.
    pub flags: u16,
    /// Privilege at logon.
    pub logon_priv: u16,
    /// Privilege at logoff.
    pub logoff_priv: u16,
    /// The user's call count, including this call.
    pub calls: u16,
    /// Messages posted.
    pub posted: u16,
}

/// Decodes `CALLERS.BBS` per `docs/v3-reference/callers-stats.md`.
pub fn check_callers(data: &[u8]) -> Result<Vec<CallRecord>> {
    ensure!(
        data.len().is_multiple_of(CALLER_LEN),
        "CALLERS.BBS is {} bytes",
        data.len()
    );
    data.as_chunks::<CALLER_LEN>()
        .0
        .iter()
        .enumerate()
        .map(|(n, record)| {
            let login = stamp_at(record, 72)?;
            let logoff = stamp_at(record, 76)?;
            ensure!(login <= logoff, "call {n}: logoff before login");
            ensure!(
                slice(record, 114, 14)?.iter().all(|&byte| byte == 0),
                "call {n}: reserved bytes"
            );
            Ok(CallRecord {
                name: decode(field(record, 0, 36)?)?,
                login,
                logoff,
                task: u16_at(record, 80)?,
                flags: u16_at(record, 82)?,
                logon_priv: u16_at(record, 84)?,
                logoff_priv: u16_at(record, 86)?,
                calls: u16_at(record, 104)?,
                posted: u16_at(record, 108)?,
            })
        })
        .collect()
}

/// A `BBSTATnn.BBS` file.
#[derive(Debug)]
pub struct Stats {
    /// Total callers.
    pub num_callers: u32,
    /// Messages written.
    pub msgs_written: u32,
    /// Callers today.
    pub today_callers: i16,
    /// The day `today_callers` applies to.
    pub date: Option<DateTime>,
    /// The last caller.
    pub last_user: String,
}

/// Decodes `BBSTATnn.BBS` per `docs/v3-reference/callers-stats.md`.
pub fn check_stats(data: &[u8]) -> Result<Stats> {
    ensure!(data.len() == STATS_LEN, "BBSTAT is {} bytes", data.len());
    ensure!(array::<1>(data, 0)? == [1], "BBSTAT version");
    Ok(Stats {
        num_callers: u32_at(data, 1)?,
        msgs_written: u32_at(data, 9)?,
        today_callers: i16::from_le_bytes(array(data, 25)?),
        date: optional_stamp_at(data, 27)?,
        last_user: decode(field(data, 31, 36)?)?,
    })
}

/// Offsets at which a `LASTUSnn.BBS` copy differs from its `USER.BBS` record.
pub fn record_differences(copy: &[u8], user: &[u8]) -> Result<Vec<usize>> {
    ensure!(
        copy.len() == USER_LEN && user.len() == USER_LEN,
        "user record copies must be {USER_LEN} bytes"
    );
    Ok((0..USER_LEN).filter(|&i| copy[i] != user[i]).collect())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn fixture(rel: &str) -> Result<Vec<u8>> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/v3/synthetic");
        Ok(std::fs::read(root.join(rel))?)
    }

    #[test]
    fn hash_matches_hand_computed_values() {
        assert_eq!(max_hash(b""), 0);
        assert_eq!(max_hash(b"ab"), 0x672);
        assert_eq!(max_hash(b"AB"), max_hash(b"ab"));
    }

    #[test]
    fn reads_past_the_end_are_errors() {
        assert!(u32_at(&[1, 2, 3], 0).is_err());
        assert!(slice(&[0; 4], usize::MAX, 2).is_err());
        assert!(cstring(b"abc", 0).is_err());
    }

    #[test]
    fn synthetic_users_decode() -> Result<()> {
        let users = check_users(&fixture("users/USER.BBS")?, &fixture("users/USER.IDX")?)?;
        assert_eq!(users.len(), 5);
        assert_eq!(users[0].name, "Sysop Mike");
        assert_eq!(users[0].privilege, 100);
        assert!(users[2].deleted);
        assert_eq!(users[3].name, "Jürgen Müller");
        Ok(())
    }

    #[test]
    fn truncated_user_file_is_rejected() -> Result<()> {
        let truncated = fixture("users-truncated/USER.BBS")?;
        assert!(check_users(&truncated, &[0; 16]).is_err());
        Ok(())
    }

    #[test]
    fn synthetic_squish_base_walks() -> Result<()> {
        let base = check_squish(
            &fixture("squish/SYNTH.SQD")?,
            &fixture("squish/SYNTH.SQI")?,
            &fixture("squish/SYNTH.SQL")?,
        )?;
        let uids: Vec<u32> = base.messages.iter().map(|m| m.uid).collect();
        assert_eq!(uids, [1, 3, 5, 6, 7]);
        assert_eq!(base.free_frames, 2);
        assert_eq!(base.last_read, [7, 3, 0, 5]);
        assert_eq!(base.message(3).map(|m| m.reply_to), Some(1));
        assert!(base.message(5).is_some_and(|m| m.body_len > 65_536));
        Ok(())
    }

    #[test]
    fn empty_and_corrupt_squish_bases() -> Result<()> {
        let empty = check_squish(
            &fixture("squish-empty/EMPTY.SQD")?,
            &fixture("squish-empty/EMPTY.SQI")?,
            &[],
        )?;
        assert!(empty.messages.is_empty());
        assert!(
            check_squish(
                &fixture("squish-corrupt/BADID.SQD")?,
                &fixture("squish-corrupt/BADID.SQI")?,
                &[],
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn synthetic_callers_stats_and_lastus() -> Result<()> {
        let calls = check_callers(&fixture("callers/CALLERS.BBS")?)?;
        assert_eq!(calls.len(), 3);
        assert_eq!(calls[0].name, "Sysop Mike");
        assert_eq!(calls[0].flags, 0x8000);

        let stats = check_stats(&fixture("callers/bbstat01.bbs")?)?;
        assert_eq!(stats.num_callers, 4242);
        assert_eq!(stats.last_user, "Alice Example");

        let users = fixture("users/USER.BBS")?;
        let lastus = fixture("callers/lastus01.bbs")?;
        assert_eq!(
            record_differences(&lastus, slice(&users, USER_LEN, USER_LEN)?)?,
            Vec::<usize>::new()
        );
        Ok(())
    }
}
