//! `*.MSG` (SDM / Opus) message areas (see `docs/v3-reference/sdm.md`).

use std::fs;
use std::path::{Path, PathBuf};

use max_core::timestamp::DosStamp;

use crate::lastread::{entry, read_sdm_lastread};
use crate::read::{i16_at, raw_field, slice, stamp_at, str_field, u16_at, until_nul};
use crate::text::split_kludges;
use crate::{Diagnostic, LegacyError};

/// The size of a `*.MSG` header.
pub const SDM_HEADER_LEN: usize = 190;
/// The `from` value of the high-water marker in `1.MSG`.
pub const HWM_NAME: &[u8] = b"-=|\xffSquishMail\xff|=-";

/// A `*.MSG` header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SdmHeader {
    /// Sender.
    pub from: String,
    /// Addressee.
    pub to: String,
    /// Subject.
    pub subject: String,
    /// FTS-0001 ASCII date; informational.
    pub date: String,
    /// Times read (legacy).
    pub times: u16,
    /// Destination node.
    pub dest_node: i16,
    /// Origin node.
    pub orig_node: i16,
    /// Cost.
    pub cost: u16,
    /// Origin net.
    pub orig_net: i16,
    /// Destination net.
    pub dest_net: i16,
    /// When the message was written.
    pub date_written: DosStamp,
    /// When the message arrived.
    pub date_arrived: DosStamp,
    /// Message number this replies to, or 0.
    pub reply: u16,
    /// Low 16 attribute bits.
    pub attr: u16,
    /// Message number of the next reply in the thread, or 0.
    pub up: u16,
}

impl SdmHeader {
    /// Decodes a 190-byte header.
    ///
    /// # Errors
    ///
    /// Returns [`LegacyError::Truncated`] when `data` is shorter than [`SDM_HEADER_LEN`].
    pub fn parse(data: &[u8]) -> Result<Self, LegacyError> {
        let h = slice(data, 0, SDM_HEADER_LEN)?;
        Ok(Self {
            from: str_field(h, 0, 36)?,
            to: str_field(h, 36, 36)?,
            subject: str_field(h, 72, 72)?,
            date: str_field(h, 144, 20)?,
            times: u16_at(h, 164)?,
            dest_node: i16_at(h, 166)?,
            orig_node: i16_at(h, 168)?,
            cost: u16_at(h, 170)?,
            orig_net: i16_at(h, 172)?,
            dest_net: i16_at(h, 174)?,
            date_written: stamp_at(h, 176)?,
            date_arrived: stamp_at(h, 180)?,
            reply: u16_at(h, 184)?,
            attr: u16_at(h, 186)?,
            up: u16_at(h, 188)?,
        })
    }
}

/// A message file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SdmMessage {
    /// The number from the file name.
    pub number: u32,
    /// The header.
    pub header: SdmHeader,
    /// SOH kludge lines from anywhere in the body, without the SOH.
    pub kludges: Vec<String>,
    /// The remaining text: CP437, lines ending in CR, LF after CR removed.
    pub text: Vec<u8>,
}

impl SdmMessage {
    /// Decodes the contents of `<number>.MSG`.
    ///
    /// # Errors
    ///
    /// Returns [`LegacyError::Truncated`] when the file is shorter than a header.
    pub fn parse(number: u32, data: &[u8]) -> Result<Self, LegacyError> {
        let header = SdmHeader::parse(data)?;
        let (kludges, text) = split_kludges(until_nul(&data[SDM_HEADER_LEN..]));
        Ok(Self {
            number,
            header,
            kludges,
            text,
        })
    }
}

/// Whether a message file is the high-water marker.
pub fn is_high_water_marker(data: &[u8]) -> bool {
    raw_field(data, 0, 36).is_ok_and(|from| from == HWM_NAME)
}

/// A decoded `*.MSG` area.
#[derive(Debug, Clone, Default)]
pub struct SdmArea {
    /// Messages in number order, without the high-water marker.
    pub messages: Vec<SdmMessage>,
    /// The high-water mark from `1.MSG`, or 0.
    pub high_water: u16,
    /// `LASTREAD.BBS`: one message number per user slot.
    pub last_read: Vec<u16>,
    /// The legacy single-user `LASTREAD` file, when present.
    pub legacy_last_read: Option<u16>,
    /// Unreadable or truncated message files.
    pub diagnostics: Vec<Diagnostic>,
}

impl SdmArea {
    /// The last-read message number for a user's `lastread_ptr` slot.
    ///
    /// Slot 0 uses the legacy `LASTREAD` file when the area has one, and otherwise the first
    /// `LASTREAD.BBS` entry. Slots past the end of the file read as 0.
    pub fn last_read(&self, slot: u16) -> u16 {
        match self.legacy_last_read {
            Some(value) if slot == 0 => value,
            _ => entry(&self.last_read, slot),
        }
    }
}

/// The number in a `<n>.MSG` file name, matched case-insensitively.
pub fn message_number(file_name: &str) -> Option<u32> {
    let (stem, ext) = file_name.rsplit_once('.')?;
    if !ext.eq_ignore_ascii_case("msg")
        || stem.is_empty()
        || !stem.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    stem.parse().ok().filter(|&n| n != 0)
}

/// Reads every `<n>.MSG` file and the last-read files in an area directory.
///
/// Numbering gaps are kept. A file that cannot be read or is shorter than a header is reported
/// and skipped.
///
/// # Errors
///
/// Returns [`LegacyError::Io`] when the directory cannot be listed.
pub fn read_sdm_area(dir: &Path) -> Result<SdmArea, LegacyError> {
    let io = |path: &Path| {
        let path = path.to_path_buf();
        move |source| LegacyError::Io { path, source }
    };
    let mut files: Vec<(u32, PathBuf)> = Vec::new();
    let mut lastread_bbs = None;
    let mut lastread = None;
    for item in fs::read_dir(dir).map_err(io(dir))? {
        let item = item.map_err(io(dir))?;
        let name = item.file_name().to_string_lossy().into_owned();
        if let Some(number) = message_number(&name) {
            files.push((number, item.path()));
        } else if name.eq_ignore_ascii_case("LASTREAD.BBS") {
            lastread_bbs = Some(item.path());
        } else if name.eq_ignore_ascii_case("LASTREAD") {
            lastread = Some(item.path());
        }
    }
    files.sort();

    let mut area = SdmArea::default();
    for (number, path) in files {
        let data = match fs::read(&path) {
            Ok(data) => data,
            Err(err) => {
                area.diagnostics
                    .push(Diagnostic::new(format!("{}: {err}", path.display())));
                continue;
            }
        };
        if number == 1 && is_high_water_marker(&data) {
            area.high_water = u16_at(&data, 184).unwrap_or(0);
            continue;
        }
        match SdmMessage::parse(number, &data) {
            Ok(message) => area.messages.push(message),
            Err(err) => area
                .diagnostics
                .push(Diagnostic::new(format!("{}: {err}", path.display()))),
        }
    }
    if let Some(path) = lastread_bbs {
        area.last_read = read_sdm_lastread(&fs::read(&path).map_err(io(&path))?);
    }
    if let Some(path) = lastread {
        let values = read_sdm_lastread(&fs::read(&path).map_err(io(&path))?);
        area.legacy_last_read = Some(entry(&values, 0));
    }
    Ok(area)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_file_names() {
        assert_eq!(message_number("12.MSG"), Some(12));
        assert_eq!(message_number("7.msg"), Some(7));
        assert_eq!(message_number("0.MSG"), None);
        assert_eq!(message_number("x1.MSG"), None);
        assert_eq!(message_number("LASTREAD.BBS"), None);
        assert_eq!(message_number(".MSG"), None);
    }

    #[test]
    fn short_message_is_an_error() {
        assert!(SdmMessage::parse(2, &[0; 100]).is_err());
    }
}
