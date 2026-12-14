//! Standard QWK packet records and ZIP packaging.

use std::{collections::BTreeMap, io, io::Write as _};

use jiff::civil::DateTime;
use max_core::charset::{Charset, ControlMode};
use max_store::messages::{Attributes, Message};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

const RECORD: usize = 128;
const LINE_END: u8 = 0xe3;
/// Maximum archive size accepted by the offline packet workflow.
pub const MAX_PACKET_BYTES: usize = 8 * 1024 * 1024;
pub use max_store::qwk::MAX_CONFERENCES;
pub mod packing;
mod reply;
pub use reply::{Reply, replies};

/// Packet creation or decoding failed.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Invalid BBS, conference, or message fields.
    #[error("invalid QWK packet field: {0}")]
    Field(&'static str),
    /// Packet size exceeded the bounded scratch space.
    #[error("offline packet is too large")]
    Size,
    /// Archive error.
    #[error("offline packet archive: {0}")]
    Archive(#[from] zip::result::ZipError),
    /// I/O error.
    #[error("offline packet I/O: {0}")]
    Io(#[from] io::Error),
    /// Character conversion failed.
    #[error("offline packet text: {0}")]
    Text(#[from] max_core::charset::CharsetError),
}

/// Current BBS and caller information written into CONTROL.DAT.
pub struct Control<'a> {
    /// Stable packet identity (one to eight ASCII letters, digits, or underscores).
    pub id: &'a str,
    /// System title.
    pub bbs: &'a str,
    /// Location.
    pub city: &'a str,
    /// Modem or contact number, if configured.
    pub phone: &'a str,
    /// Operator name.
    pub sysop: &'a str,
    /// Caller name.
    pub caller: &'a str,
    /// Packet creation date and time.
    pub created: DateTime,
}

/// Stable QWK conference and messages to include.
pub struct Conference<'a> {
    /// Per-caller conference number used to route replies.
    pub number: u16,
    /// Configured area tag.
    pub name: &'a str,
    /// Selected messages and whether each belongs in PERSONAL.NDX.
    pub messages: &'a [(Message, bool)],
}

/// Named packet members, before archiving.
pub type Files = BTreeMap<String, Vec<u8>>;

/// Checks that an ID can also be used as a packet basename.
#[must_use]
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 8
        && id
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == b'_')
}

/// Builds a packet from ordered messages and optional display files.
///
/// # Errors
///
/// Returns [`Error`] on invalid packet fields or when either limit is exceeded.
pub fn build(
    control: &Control<'_>,
    conferences: &[Conference<'_>],
    extras: Files,
    max_messages: u16,
) -> Result<Files, Error> {
    if !valid_id(control.id) {
        return Err(Error::Field("BBS ID"));
    }
    if conferences.is_empty() || conferences.len() > usize::from(MAX_CONFERENCES) {
        return Err(Error::Field("conference count"));
    }
    if max_messages != 0
        && conferences
            .iter()
            .map(|area| area.messages.len())
            .sum::<usize>()
            > usize::from(max_messages)
    {
        return Err(Error::Field("Max Messages"));
    }
    let mut files = extras;
    if files.keys().any(|name| !valid_extra(name)) {
        return Err(Error::Field("display filename"));
    }
    files.insert(
        "CONTROL.DAT".into(),
        control_file(control, conferences, &files),
    );
    let mut data = vec![b' '; RECORD];
    field(&mut data, "Produced by Maximus v4");
    let mut personal = Vec::new();
    for area in conferences {
        let name = format!("{:03}.NDX", area.number);
        if !(1..=MAX_CONFERENCES).contains(&area.number) || files.contains_key(&name) {
            return Err(Error::Field("conference number"));
        }
        let mut index = Vec::new();
        for (message, is_personal) in area.messages {
            let record = u32::try_from(data.len() / RECORD + 1).map_err(|_| Error::Size)?;
            let power = record.ilog2();
            let mantissa = record << (23 - power);
            let [lo, mid, hi, _] = mantissa.to_le_bytes();
            let exponent = u8::try_from(power + 129).map_err(|_| Error::Size)?;
            let conference =
                u8::try_from(area.number).map_err(|_| Error::Field("conference number"))?;
            let entry = [lo, mid, hi & 0x7f, exponent, conference];
            index.extend_from_slice(&entry);
            if *is_personal {
                personal.extend_from_slice(&entry);
            }
            append_message(&mut data, area.number, message)?;
        }
        files.insert(name, index);
    }
    files.insert("MESSAGES.DAT".into(), data);
    if !personal.is_empty() {
        files.insert("PERSONAL.NDX".into(), personal);
    }
    if files.values().map(Vec::len).sum::<usize>() > MAX_PACKET_BYTES {
        return Err(Error::Size);
    }
    Ok(files)
}

/// Identifies display members that can be copied into an offline packet.
#[must_use]
pub fn valid_extra(name: &str) -> bool {
    matches!(name, "HELLO" | "NEWS" | "GOODBYE" | "DOOR.ID")
        || name.strip_prefix("BLT-").is_some_and(|suffix| {
            !suffix.is_empty()
                && suffix.len() <= 4
                && suffix.bytes().all(|byte| byte.is_ascii_digit())
        })
}

fn control_file(control: &Control<'_>, areas: &[Conference<'_>], extras: &Files) -> Vec<u8> {
    let mut output = Vec::new();
    let mut line = |value: &str| {
        output.extend(cp437(value, false));
        output.extend_from_slice(b"\r\n");
    };
    for value in [
        control.bbs,
        control.city,
        control.phone,
        control.sysop,
        &format!("0 ,{}", control.id),
        &control.created.strftime("%m-%d-%Y,%H:%M:%S").to_string(),
        control.caller,
        "",
        "0",
        "0",
        &(areas.len() - 1).to_string(),
    ] {
        line(value);
    }
    for area in areas {
        line(&area.number.to_string());
        line(area.name);
    }
    for name in ["HELLO", "NEWS", "GOODBYE"] {
        line(if extras.contains_key(name) { name } else { "" });
    }
    output
}

fn cp437(text: &str, body: bool) -> impl Iterator<Item = u8> + '_ {
    text.chars().map(move |ch| {
        if body && ch == '\r' {
            return LINE_END;
        }
        if ch == '\t' || ch.is_control() {
            return b' ';
        }
        // Some CP437 glyphs (notably pi) occupy reserved protocol bytes.
        if ch.is_ascii() {
            return ch as u8;
        }
        Charset::Cp437
            .encode(ch.encode_utf8(&mut [0; 4]), ControlMode::Text)
            .ok()
            .and_then(|bytes| bytes.first().copied())
            .filter(|&byte| !body || byte != LINE_END)
            .unwrap_or(b'?')
    })
}

fn field(bytes: &mut [u8], text: &str) {
    for (dst, src) in bytes.iter_mut().zip(cp437(text, false)) {
        *dst = src;
    }
}

fn number(bytes: &mut [u8], value: u32) -> Result<(), Error> {
    let number = value.to_string();
    if number.len() > bytes.len() {
        return Err(Error::Field("decimal width"));
    }
    field(bytes, &number);
    Ok(())
}

fn append_message(data: &mut Vec<u8>, conference: u16, msg: &Message) -> Result<(), Error> {
    let message = &msg.data;
    if message.body.len() > MAX_PACKET_BYTES {
        return Err(Error::Size);
    }
    let text = message.body.replace("\r\n", "\r").replace('\n', "\r");
    let body: Vec<_> = cp437(&text, true).collect();
    let blocks = 1 + body.len().div_ceil(RECORD);
    let end = data.len() + blocks * RECORD;
    if end > MAX_PACKET_BYTES {
        return Err(Error::Size);
    }
    let mut header = [b' '; RECORD];
    header[0] = match (
        message.attributes.contains(Attributes::PRIVATE),
        message.attributes.contains(Attributes::RECEIVED),
    ) {
        (false, false) => b' ',
        (false, true) => b'-',
        (true, false) => b'*',
        (true, true) => b'+',
    };
    number(&mut header[1..8], msg.uid)?;
    if let Some(date) = message.written_at.or(message.arrived_at) {
        field(&mut header[8..16], &date.strftime("%m-%d-%y").to_string());
        field(&mut header[16..21], &date.strftime("%H:%M").to_string());
    } else {
        header[8..21].copy_from_slice(b"01-01-8000:00");
    }
    field(&mut header[21..46], &message.to_name);
    field(&mut header[46..71], &message.from_name);
    field(&mut header[71..96], &message.subject);
    number(&mut header[108..116], message.reply_to_uid.unwrap_or(0))?;
    number(
        &mut header[116..122],
        u32::try_from(blocks).map_err(|_| Error::Size)?,
    )?;
    header[122] = 0xe1;
    header[123..125].copy_from_slice(&conference.to_le_bytes());
    data.extend_from_slice(&header);
    data.extend(body);
    data.resize(end, b' ');
    Ok(())
}

/// Packages QWK members as a deflated ZIP.
///
/// # Errors
///
/// Returns an error if compression fails or the archive exceeds the size limit.
pub fn archive(files: &Files) -> Result<Vec<u8>, Error> {
    let mut zip = ZipWriter::new(io::Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, bytes) in files {
        zip.start_file(name, options)?;
        zip.write_all(bytes)?;
    }
    let bytes = zip.finish()?.into_inner();
    if bytes.len() > MAX_PACKET_BYTES {
        return Err(Error::Size);
    }
    Ok(bytes)
}
