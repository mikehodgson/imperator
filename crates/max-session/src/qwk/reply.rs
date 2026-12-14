use std::io::{Cursor, Read as _};

use max_core::charset::{Charset, ControlMode};

use super::{Error, LINE_END, MAX_CONFERENCES, MAX_PACKET_BYTES, RECORD, valid_id};

/// Untrusted fields from one REP record, before applying BBS posting policy.
#[derive(Debug, PartialEq, Eq)]
pub struct Reply {
    /// Per-caller conference number.
    pub conference: u16,
    /// Original UID if this message is a reply.
    pub parent: Option<u32>,
    /// Intended recipient.
    pub to: String,
    /// Message subject.
    pub subject: String,
    /// CR-separated body.
    pub body: String,
    /// Whether the reader requested private mail.
    pub private: bool,
}

/// Reads the one BBS reply member from a ZIP without extracting any files.
///
/// The outer result validates the complete archive and record framing. Individual record
/// errors are returned in order so that other records in a valid packet can still be posted.
///
/// # Errors
///
/// Returns an error on oversized, corrupt, truncated or misaddressed reply packets.
pub fn replies(bytes: &[u8], id: &str) -> Result<Vec<Result<Reply, Error>>, Error> {
    if !valid_id(id) {
        return Err(Error::Field("BBS ID"));
    }
    if bytes.len() > MAX_PACKET_BYTES {
        return Err(Error::Size);
    }
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes))?;
    let filename = format!("{id}.MSG");
    let mut index = None;
    for entry in 0..zip.len() {
        if zip
            .by_index_raw(entry)?
            .name_raw()
            .eq_ignore_ascii_case(filename.as_bytes())
            && index.replace(entry).is_some()
        {
            return Err(Error::Field("duplicate REP member"));
        }
    }
    let member = zip.by_index(index.ok_or(Error::Field("missing REP member"))?)?;
    if member.size() > MAX_PACKET_BYTES as u64 {
        return Err(Error::Size);
    }
    let mut data = Vec::new();
    member
        .take(MAX_PACKET_BYTES as u64 + 1)
        .read_to_end(&mut data)?;
    if data.len() > MAX_PACKET_BYTES {
        return Err(Error::Size);
    }
    decode(&data, id)
}

fn decode(data: &[u8], id: &str) -> Result<Vec<Result<Reply, Error>>, Error> {
    if data.len() <= RECORD || !data.len().is_multiple_of(RECORD) {
        return Err(Error::Field("REP record length"));
    }
    let identity = data[..RECORD]
        .split(|byte| matches!(byte, b' ' | 0))
        .next()
        .ok_or(Error::Field("REP BBS ID"))?;
    if !identity.eq_ignore_ascii_case(id.as_bytes()) {
        return Err(Error::Field("REP BBS ID"));
    }
    let mut records = Vec::new();
    let mut rest = &data[RECORD..];
    while !rest.is_empty() {
        let blocks = decimal::<usize>(&rest[116..122]).ok_or(Error::Field("REP block count"))?;
        if blocks == 0 || blocks > rest.len() / RECORD {
            return Err(Error::Field("REP block count"));
        }
        let (record, next) = rest.split_at(blocks * RECORD);
        records.push(reply(record));
        rest = next;
    }
    Ok(records)
}

fn reply(record: &[u8]) -> Result<Reply, Error> {
    let binary = u16::from_le_bytes([record[123], record[124]]);
    let conference = if matches!(binary, 0 | 0x2020) {
        decimal(&record[1..8]).ok_or(Error::Field("REP conference"))?
    } else {
        binary
    };
    if !(1..=MAX_CONFERENCES).contains(&conference) {
        return Err(Error::Field("REP conference"));
    }
    let parent_text = &record[108..116];
    let parent = if parent_text.iter().all(|&byte| byte == b' ') {
        None
    } else {
        match decimal(parent_text).ok_or(Error::Field("REP parent UID"))? {
            0 => None,
            n => Some(n),
        }
    };
    if !matches!(record[122], 0xe1 | b' ' | 0) {
        return Err(Error::Field("REP record is not active"));
    }
    let private = match record[0] {
        b'*' | b'+' => true,
        b' ' | b'-' => false,
        _ => return Err(Error::Field("REP message status")),
    };
    let to = text(&record[21..46])?.trim().to_owned();
    let subject = text(&record[71..96])?.trim().to_owned();
    if to.is_empty()
        || subject.is_empty()
        || to.chars().chain(subject.chars()).any(char::is_control)
    {
        return Err(Error::Field("REP recipient or subject"));
    }
    let end = record
        .iter()
        .rposition(|&byte| byte != b' ')
        .map_or(RECORD, |end| (end + 1).max(RECORD));
    let mut body = record[RECORD..end].to_vec();
    for byte in &mut body {
        match *byte {
            LINE_END => *byte = b'\r',
            b'\t' => *byte = b' ',
            0..=31 | 127 => return Err(Error::Field("REP body control character")),
            _ => {}
        }
    }
    Ok(Reply {
        conference,
        parent,
        to,
        subject,
        body: text(&body)?,
        private,
    })
}

fn text(bytes: &[u8]) -> Result<String, Error> {
    Ok(Charset::Cp437.decode(bytes, ControlMode::Text)?)
}

fn decimal<T: std::str::FromStr>(bytes: &[u8]) -> Option<T> {
    let field = std::str::from_utf8(bytes).ok()?.trim_matches(' ');
    if field.is_empty() || !field.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    field.parse().ok()
}
