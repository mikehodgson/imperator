//! Reader for compiled Maximus language tables (`.ltf`).

use std::path::Path;

use imp_core::charset::{Charset, ControlMode};

use crate::language::{MAX_HEAP_STRINGS, StringHeap, StringTable};

const HEADER_LEN: usize = 44;
const LANGUAGE_NAME_LEN: usize = 32;
const HEAP_RECORD_LEN: usize = 14;

/// A failure while reading a compiled language file.
#[derive(Debug, thiserror::Error)]
pub enum LtfError {
    /// The file could not be read.
    #[error("cannot read language file `{path}`: {source}")]
    Io {
        /// Native path of the file.
        path: String,
        /// Underlying I/O error.
        #[source]
        source: std::io::Error,
    },
    /// The file ends before a structure it describes.
    #[error("language file is truncated: {0}")]
    Truncated(&'static str),
    /// A structure holds an impossible value.
    #[error("language file is corrupt: {0}")]
    Corrupt(String),
}

/// Global information from the `.ltf` header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LtfSummary {
    /// Largest pointer table among heaps 2 and later, in bytes.
    pub max_pointer_bytes: u16,
    /// Largest heap among heaps 2 and later, in bytes.
    pub max_heap_bytes: u16,
    /// Primary strings in non-user heaps (`n_lang_ptrs`).
    pub file_pointers: u16,
    /// Primary strings in user heaps.
    pub user_pointers: u16,
}

/// A compiled language file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LtfFile {
    /// The decoded string table.
    pub table: StringTable,
    /// Header totals.
    pub summary: LtfSummary,
}

impl LtfFile {
    /// Reads and decodes a `.ltf` file from a native path.
    ///
    /// Callers should obtain the path from [`imp_paths::SysPath`].
    ///
    /// # Errors
    ///
    /// Returns [`LtfError`] when the file cannot be read or is malformed.
    pub fn load(path: &Path) -> Result<Self, LtfError> {
        let bytes = std::fs::read(path).map_err(|source| LtfError::Io {
            path: path.display().to_string(),
            source,
        })?;
        Self::parse(&bytes)
    }

    /// Decodes an in-memory `.ltf` image. Every offset is checked against the buffer.
    ///
    /// # Errors
    ///
    /// Returns [`LtfError`] for truncated or inconsistent data.
    pub fn parse(bytes: &[u8]) -> Result<Self, LtfError> {
        let header = bytes
            .get(..HEADER_LEN)
            .ok_or(LtfError::Truncated("header"))?;
        let name = &header[..LANGUAGE_NAME_LEN];
        let name_end = name
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(name.len());
        let language = cp437(&name[..name_end]);
        let heap_count = usize::from(header[32]);
        let summary = LtfSummary {
            max_pointer_bytes: u16_at(header, 34),
            max_heap_bytes: u16_at(header, 36),
            file_pointers: u16_at(header, 38),
            user_pointers: u16_at(header, 40),
        };
        let names_len = usize::from(u16_at(header, 42));
        let names = bytes
            .get(HEADER_LEN..HEADER_LEN + names_len)
            .ok_or(LtfError::Truncated("heap names"))?;
        let records_start = HEADER_LEN + names_len;
        let records = bytes
            .get(records_start..records_start + heap_count * HEAP_RECORD_LEN)
            .ok_or(LtfError::Truncated("heap directory"))?;
        let heaps = records
            .as_chunks::<HEAP_RECORD_LEN>()
            .0
            .iter()
            .map(|record| read_heap(bytes, names, record))
            .collect::<Result<_, _>>()?;
        Ok(Self {
            table: StringTable { language, heaps },
            summary,
        })
    }
}

fn read_heap(
    bytes: &[u8],
    names: &[u8],
    record: &[u8; HEAP_RECORD_LEN],
) -> Result<StringHeap, LtfError> {
    let start = i32::from_le_bytes([record[0], record[1], record[2], record[3]]);
    let start = usize::try_from(start)
        .map_err(|_| LtfError::Corrupt(format!("heap offset {start} is too large")))?;
    let name_offset = usize::from(u16_at(record, 4));
    let first_number = u16_at(record, 6);
    let primaries = usize::from(u16_at(record, 8));
    let alternates = usize::from(u16_at(record, 10));
    let data_len = usize::from(u16_at(record, 12));
    if primaries > MAX_HEAP_STRINGS || alternates > MAX_HEAP_STRINGS {
        return Err(LtfError::Corrupt(format!(
            "heap at offset {start} declares {primaries} strings and {alternates} alternates"
        )));
    }
    let name = names
        .get(name_offset..)
        .and_then(|rest| {
            rest.iter()
                .position(|&byte| byte == 0)
                .map(|end| &rest[..end])
        })
        .ok_or_else(|| LtfError::Corrupt(format!("heap name offset {name_offset} is invalid")))?;
    let pointers_len = (primaries + alternates) * 2;
    let pointers = bytes
        .get(start..start + pointers_len)
        .ok_or(LtfError::Truncated("heap pointer table"))?;
    let data_start = start + pointers_len;
    let data = bytes
        .get(data_start..data_start + data_len)
        .ok_or(LtfError::Truncated("heap strings"))?;
    let mut strings = pointers
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pointer| heap_string(data, usize::from(u16::from_le_bytes(*pointer))))
        .collect::<Result<Vec<_>, _>>()?;
    let alternate_strings = strings.split_off(primaries);
    Ok(StringHeap {
        name: cp437(name),
        first_number,
        strings,
        alternates: alternate_strings,
    })
}

fn heap_string(data: &[u8], offset: usize) -> Result<Vec<u8>, LtfError> {
    let rest = data
        .get(offset..)
        .ok_or_else(|| LtfError::Corrupt(format!("string offset {offset} is past the heap")))?;
    let end = rest
        .iter()
        .position(|&byte| byte == 0)
        .ok_or_else(|| LtfError::Corrupt(format!("string at offset {offset} is unterminated")))?;
    Ok(rest[..end].to_vec())
}

fn u16_at(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn cp437(bytes: &[u8]) -> String {
    Charset::Cp437
        .decode(bytes, ControlMode::Text)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::{LtfError, LtfFile};

    fn image() -> Vec<u8> {
        let mut bytes = vec![0; 44];
        bytes[..4].copy_from_slice(b"test");
        bytes[32] = 1;
        bytes[38] = 1;
        bytes[42] = 2;
        bytes.extend_from_slice(b"h\0");
        let start = u32::try_from(bytes.len() + 14).unwrap_or_default();
        bytes.extend_from_slice(&start.to_le_bytes());
        bytes.extend_from_slice(&[0, 0, 0, 0, 1, 0, 1, 0, 6, 0]);
        bytes.extend_from_slice(&[0, 0, 3, 0]);
        bytes.extend_from_slice(b"ab\0rp\0");
        bytes
    }

    #[test]
    fn reads_a_minimal_image() -> Result<(), LtfError> {
        let file = LtfFile::parse(&image())?;
        assert_eq!(file.table.language, "test");
        assert_eq!(file.table.string(0), Some(&b"ab"[..]));
        assert_eq!(file.table.alternate(0), Some(&b"rp"[..]));
        assert_eq!(file.summary.file_pointers, 1);
        Ok(())
    }

    #[test]
    fn rejects_truncated_and_corrupt_images() {
        let bytes = image();
        for len in 0..bytes.len() {
            assert!(
                LtfFile::parse(&bytes[..len]).is_err(),
                "prefix of {len} bytes"
            );
        }
        let mut bad_offset = bytes.clone();
        let pointer = bad_offset.len() - 10;
        bad_offset[pointer] = 0x40;
        assert!(LtfFile::parse(&bad_offset).is_err());
        let mut unterminated = bytes;
        let last = unterminated.len() - 1;
        unterminated[last] = b'x';
        assert!(LtfFile::parse(&unterminated).is_err());
    }
}
