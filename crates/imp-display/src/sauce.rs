//! SAUCE 00 trailer and optional 64-byte comment records.

/// Metadata relevant to rendering character artwork.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sauce<'a> {
    /// Advertised column count for character artwork.
    pub width: Option<u16>,
    /// Use bright backgrounds instead of blinking text.
    pub ice: bool,
    /// NUL-terminated font name, excluding padding.
    pub font: &'a [u8],
    comments: &'a [u8],
}

impl<'a> Sauce<'a> {
    /// Return the original fixed-width comment lines.
    pub fn comments(self) -> impl Iterator<Item = &'a [u8; 64]> {
        self.comments.as_chunks::<64>().0.iter()
    }
}

/// Remove the SAUCE record, its optional comment block, and the preceding
/// DOS EOF marker. Files without a SAUCE 00 signature are returned unchanged.
pub fn split(input: &[u8]) -> (&[u8], Option<Sauce<'_>>) {
    let Some(offset) = input.len().checked_sub(128) else {
        return (input, None);
    };
    let (mut content, record) = input.split_at(offset);
    if !record.starts_with(b"SAUCE00") {
        return (input, None);
    }
    let count = usize::from(record[104]);
    let mut comments = &[][..];
    if count > 0
        && let Some(start) = content.len().checked_sub(5 + count * 64)
        && let Some(block) = content[start..].strip_prefix(b"COMNT")
    {
        comments = block;
        content = &content[..start];
    }
    let character_art = record[94] == 1 && matches!(record[95], 0..=2);
    let width = u16::from_le_bytes([record[96], record[97]]);
    let font = record[106..]
        .split(|&byte| byte == 0)
        .next()
        .unwrap_or(&[])
        .trim_ascii_end();
    (
        content.strip_suffix(b"\x1a").unwrap_or(content),
        Some(Sauce {
            width: (character_art && width > 0).then_some(width),
            ice: character_art && record[105] & 1 != 0,
            font: if character_art { font } else { &[] },
            comments,
        }),
    )
}
