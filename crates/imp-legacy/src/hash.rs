//! The Maximus name hash (`docs/v3-reference/user-file.md#hash-function`).

use imp_core::charset::{Charset, ControlMode};

/// Hashes a byte string the way `USER.IDX` and the Squish `.SQI` To-hash do.
///
/// Only ASCII letters are folded to lower case. Bytes of 0x80 and above are added as unsigned
/// values; Maximus's user index used a signed `char` there, so a lookup that misses must fall back
/// to a linear scan.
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

/// Hashes decoded text by encoding it back to CP437 first.
///
/// Characters with no CP437 form fall back to their UTF-8 bytes; no Maximus file can hold such a
/// name, so the hash only needs to be stable.
pub fn max_hash_str(name: &str) -> u32 {
    match Charset::Cp437.encode(name, ControlMode::Text) {
        Ok(bytes) => max_hash(&bytes),
        Err(_) => max_hash(name.as_bytes()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_hand_computed_values() {
        assert_eq!(max_hash(b""), 0);
        // ('a' << 4) + 'b' = 0x672.
        assert_eq!(max_hash(b"ab"), 0x672);
        assert_eq!(max_hash(b"AB"), max_hash(b"ab"));
    }

    #[test]
    fn decoded_text_hashes_like_its_cp437_bytes() {
        assert_eq!(
            max_hash_str("J\u{fc}rgen M\u{fc}ller"),
            max_hash(b"J\x81rgen M\x81ller")
        );
    }
}
