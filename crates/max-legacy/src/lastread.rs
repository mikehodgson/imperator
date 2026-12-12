//! Per-area last-read files (`docs/v3-reference/user-file.md#last-read-pointers`).
//!
//! Every message area has its own last-read file, holding one entry per user slot. A user's
//! entry is at `lastread_ptr × entry size`. A missing file, or a slot past the end, means
//! "nothing read" (0).

/// The last-read file of a `*.MSG` area for `lastread_ptr`.
///
/// Slot 0 uses the legacy single-user file `LASTREAD`; every other slot uses `LASTREAD.BBS`.
/// Both live in the area directory, and both hold `u16` message numbers.
pub const fn sdm_lastread_file(lastread_ptr: u16) -> &'static str {
    if lastread_ptr == 0 {
        "LASTREAD"
    } else {
        "LASTREAD.BBS"
    }
}

/// Decodes a Squish `.SQL` file: one `u32` UMSGID per slot. A trailing partial entry is ignored.
pub fn read_squish_lastread(data: &[u8]) -> Vec<u32> {
    data.as_chunks::<4>()
        .0
        .iter()
        .map(|&entry| u32::from_le_bytes(entry))
        .collect()
}

/// Decodes a `*.MSG` `LASTREAD.BBS` or `LASTREAD` file: one `u16` message number per slot.
/// A trailing partial entry is ignored.
pub fn read_sdm_lastread(data: &[u8]) -> Vec<u16> {
    data.as_chunks::<2>()
        .0
        .iter()
        .map(|&entry| u16::from_le_bytes(entry))
        .collect()
}

/// The entry for `slot`, or 0 when the file is too short to hold it.
pub fn entry<T: Copy + Default>(entries: &[T], slot: u16) -> T {
    entries.get(usize::from(slot)).copied().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_past_the_end_read_as_zero() {
        let entries = read_squish_lastread(&[7, 0, 0, 0, 3, 0, 0, 0, 9]);
        assert_eq!(entries, [7, 3]);
        assert_eq!(entry(&entries, 1), 3);
        assert_eq!(entry(&entries, 2), 0);
        assert_eq!(read_sdm_lastread(&[5, 0, 1]), [5]);
    }

    #[test]
    fn slot_zero_uses_the_single_user_file() {
        assert_eq!(sdm_lastread_file(0), "LASTREAD");
        assert_eq!(sdm_lastread_file(1), "LASTREAD.BBS");
    }
}
