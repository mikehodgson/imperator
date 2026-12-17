//! Bounds-checked little-endian field reads.

use imp_core::timestamp::DosStamp;

use crate::LegacyError;
use crate::text::cp437;

pub(crate) fn slice(data: &[u8], offset: usize, len: usize) -> Result<&[u8], LegacyError> {
    offset
        .checked_add(len)
        .and_then(|end| data.get(offset..end))
        .ok_or(LegacyError::Truncated {
            offset,
            len,
            available: data.len(),
        })
}

pub(crate) fn array<const N: usize>(data: &[u8], offset: usize) -> Result<[u8; N], LegacyError> {
    let mut out = [0; N];
    out.copy_from_slice(slice(data, offset, N)?);
    Ok(out)
}

pub(crate) fn u8_at(data: &[u8], offset: usize) -> Result<u8, LegacyError> {
    Ok(array::<1>(data, offset)?[0])
}

pub(crate) fn i8_at(data: &[u8], offset: usize) -> Result<i8, LegacyError> {
    Ok(i8::from_le_bytes(array(data, offset)?))
}

pub(crate) fn u16_at(data: &[u8], offset: usize) -> Result<u16, LegacyError> {
    Ok(u16::from_le_bytes(array(data, offset)?))
}

pub(crate) fn i16_at(data: &[u8], offset: usize) -> Result<i16, LegacyError> {
    Ok(i16::from_le_bytes(array(data, offset)?))
}

pub(crate) fn u32_at(data: &[u8], offset: usize) -> Result<u32, LegacyError> {
    Ok(u32::from_le_bytes(array(data, offset)?))
}

pub(crate) fn i32_at(data: &[u8], offset: usize) -> Result<i32, LegacyError> {
    Ok(i32::from_le_bytes(array(data, offset)?))
}

/// The bytes of a NUL-terminated string in a fixed-size field; the NUL may be absent when
/// the field is full.
pub(crate) fn raw_field(data: &[u8], offset: usize, len: usize) -> Result<&[u8], LegacyError> {
    Ok(until_nul(slice(data, offset, len)?))
}

/// A fixed-size CP437 string field.
pub(crate) fn str_field(data: &[u8], offset: usize, len: usize) -> Result<String, LegacyError> {
    Ok(cp437(raw_field(data, offset, len)?))
}

pub(crate) fn stamp_at(data: &[u8], offset: usize) -> Result<DosStamp, LegacyError> {
    Ok(DosStamp::from_bytes(array(data, offset)?))
}

pub(crate) fn until_nul(raw: &[u8]) -> &[u8] {
    raw.split(|&byte| byte == 0).next().unwrap_or(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_past_the_end_are_errors() {
        assert!(u32_at(&[1, 2, 3], 0).is_err());
        assert!(slice(&[0; 4], usize::MAX, 2).is_err());
        assert!(u16_at(&[0; 4], 3).is_err());
    }

    #[test]
    fn full_fields_have_no_nul() {
        assert_eq!(raw_field(b"abcd", 0, 4).ok(), Some(&b"abcd"[..]));
        assert_eq!(raw_field(b"ab\0d", 0, 4).ok(), Some(&b"ab"[..]));
    }
}
