//! Maximus local file-attachment database (`Attach Base`).

use crate::read::{str_field, u32_at};
use crate::{Diagnostic, LegacyError};

/// The size of a fixed local-attachment record.
pub const LFA_RECORD_LEN: usize = 276;
const RECIPIENT: usize = 4;
const AREA: usize = 40;
const UID: usize = 104;
const SENDER: usize = 108;
const FILENAME: usize = 144;
const ATTRIBUTES: usize = 264;

/// `LFA` record flags.
pub mod flags {
    /// The filename field contains a fully-qualified path.
    pub const FILE_PATH: u32 = 0x0000_1000;
    /// The area's `AttachPath` was used.
    pub const AREA_OVERRIDE: u32 = 0x0000_2000;
}

/// A live record in the local attachment database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentRecord {
    /// One-based data-file block number.
    pub block: u32,
    /// Attachment identifier.
    pub id: u32,
    /// Message recipient.
    pub recipient: String,
    /// Message-area name.
    pub area: String,
    /// Message UID.
    pub uid: u32,
    /// Sender name.
    pub sender: String,
    /// Filename or qualified path as stored in the index.
    pub filename: String,
    /// LFA status and path flags.
    pub attributes: u32,
}

/// A decoded local attachment database and any non-fatal record diagnostics.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AttachmentDatabase {
    /// Live records, in data-file block order.
    pub records: Vec<AttachmentRecord>,
    /// Invalid free-list references or a truncated trailing block.
    pub diagnostics: Vec<Diagnostic>,
}

/// Reads the fixed-record `.db` data file for `Attach Base`.
///
/// The B-tree `.iNN` files are not needed for sequential read-only import. The first record-sized
/// block is a header; its first little-endian word starts the linked list of deleted blocks.
///
/// # Errors
///
/// Returns [`LegacyError::Truncated`] when the file does not contain a complete header.
pub fn read_attachment_database(data: &[u8]) -> Result<AttachmentDatabase, LegacyError> {
    if data.len() < LFA_RECORD_LEN {
        return Err(LegacyError::Truncated {
            offset: 0,
            len: LFA_RECORD_LEN,
            available: data.len(),
        });
    }
    let free_head = u32_at(data, 0)?;
    let blocks = data.len() / LFA_RECORD_LEN;
    let mut free = std::collections::HashSet::new();
    let mut diagnostics = Vec::new();
    let mut current = free_head;
    while current != 0 {
        if current as usize >= blocks {
            diagnostics.push(Diagnostic::new(format!(
                "free-list block {current} is outside the data file"
            )));
            break;
        }
        if !free.insert(current as usize) {
            diagnostics.push(Diagnostic::new(format!(
                "free-list contains a cycle at block {current}"
            )));
            break;
        }
        let offset = current as usize * LFA_RECORD_LEN;
        current = u32_at(data, offset)?;
    }
    let mut records = Vec::new();
    for block in 1..blocks {
        if free.contains(&block) {
            continue;
        }
        let offset = block * LFA_RECORD_LEN;
        let record = &data[offset..offset + LFA_RECORD_LEN];
        records.push(AttachmentRecord {
            block: u32::try_from(block)
                .map_err(|_| LegacyError::Format("LFA data file has too many blocks".into()))?,
            id: u32_at(record, 0)?,
            recipient: str_field(record, RECIPIENT, 36)?,
            area: str_field(record, AREA, 64)?,
            uid: u32_at(record, UID)?,
            sender: str_field(record, SENDER, 36)?,
            filename: str_field(record, FILENAME, 120)?,
            attributes: u32_at(record, ATTRIBUTES)?,
        });
    }
    if !data.len().is_multiple_of(LFA_RECORD_LEN) {
        diagnostics.push(Diagnostic::new(format!(
            "trailing {} bytes do not form a complete data block",
            data.len() % LFA_RECORD_LEN
        )));
    }
    Ok(AttachmentDatabase {
        records,
        diagnostics,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(
        id: u32,
        recipient: &str,
        area: &str,
        uid: u32,
        filename: &str,
        attributes: u32,
    ) -> [u8; LFA_RECORD_LEN] {
        let mut raw = [0; LFA_RECORD_LEN];
        raw[..4].copy_from_slice(&id.to_le_bytes());
        raw[RECIPIENT..RECIPIENT + recipient.len()].copy_from_slice(recipient.as_bytes());
        raw[AREA..AREA + area.len()].copy_from_slice(area.as_bytes());
        raw[UID..UID + 4].copy_from_slice(&uid.to_le_bytes());
        raw[FILENAME..FILENAME + filename.len()].copy_from_slice(filename.as_bytes());
        raw[ATTRIBUTES..ATTRIBUTES + 4].copy_from_slice(&attributes.to_le_bytes());
        raw
    }

    #[test]
    fn decodes_live_records_and_excludes_deleted_blocks() {
        let mut data = vec![0; LFA_RECORD_LEN * 3];
        data[..4].copy_from_slice(&2u32.to_le_bytes());
        data[LFA_RECORD_LEN..LFA_RECORD_LEN * 2].copy_from_slice(&record(
            7,
            "Cora Bradley",
            "MUF",
            41,
            "notes.zip",
            flags::AREA_OVERRIDE,
        ));
        data[LFA_RECORD_LEN * 2..LFA_RECORD_LEN * 2 + 4].copy_from_slice(&0u32.to_le_bytes());

        let decoded = read_attachment_database(&data).unwrap();
        assert_eq!(decoded.records.len(), 1);
        assert_eq!(decoded.records[0].block, 1);
        assert_eq!(decoded.records[0].recipient, "Cora Bradley");
        assert_eq!(decoded.records[0].area, "MUF");
        assert_eq!(decoded.records[0].uid, 41);
        assert_eq!(decoded.records[0].filename, "notes.zip");
        assert_eq!(decoded.records[0].attributes, flags::AREA_OVERRIDE);
        assert_eq!(decoded.diagnostics, Vec::new());
    }

    #[test]
    fn reports_bad_free_lists_and_partial_tails() {
        let mut data = vec![0; LFA_RECORD_LEN + 3];
        data[..4].copy_from_slice(&4u32.to_le_bytes());
        let decoded = read_attachment_database(&data).unwrap();
        assert_eq!(decoded.diagnostics.len(), 2);
        assert!(
            decoded.diagnostics[0]
                .message
                .contains("outside the data file")
        );
        assert!(decoded.diagnostics[1].message.contains("trailing 3 bytes"));
        assert!(read_attachment_database(&[0; 3]).is_err());
    }
}
