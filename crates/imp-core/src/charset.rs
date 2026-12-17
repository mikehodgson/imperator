//! CP437/CP850 and FTN `CHRS` conversion helpers.

use std::str::FromStr;

/// CP437 control-byte handling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlMode {
    /// Preserve C0 controls as U+0000 through U+001F and DEL as U+007F.
    Text,
    /// Use the IBM PC display glyphs for C0 controls and DEL.
    Glyph,
}

/// Character encodings identified by FTN `CHRS` kludges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Charset {
    /// IBM PC code page 437.
    Cp437,
    /// IBM PC code page 850.
    Cp850,
    /// ISO-8859-1 (Latin-1).
    Latin1,
    /// UTF-8.
    Utf8,
}

/// An unsupported `CHRS` value or unrepresentable character.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CharsetError {
    /// The announced charset is not supported.
    #[error("unsupported FTN CHRS charset `{0}`")]
    Unsupported(String),
    /// Input bytes are not valid UTF-8.
    #[error("invalid UTF-8 text")]
    InvalidUtf8,
    /// A Unicode scalar cannot be represented in the selected single-byte charset.
    #[error("character U+{0:04X} is not representable in {1:?}")]
    Unrepresentable(u32, Charset),
}

const CP437_HIGH: &str = "\
ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢\
╖╕╣║╗╝╜╛┐└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀αßΓπΣσµτΦΘΩδ∞φε∩\
≡±≥≤⌠⌡÷≈°∙·√ⁿ²■ ";

const CP850_HIGH: &str = "\
ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜø£Ø×ƒáíóúñÑªº¿®¬½¼¡«»░▒▓│┤ÁÂÀ©\
╣║╗╝¢¥┐└┴┬├─┼ãÃ╚╔╩╦╠═╬¤ðÐÊËÈıÍÎÏ┘┌█▄¦Ì▀ÓßÔÒõÕµþÞÚÛÙýÝ¯´\
\u{AD}±‗¾¶§÷¸°¨·¹³²■ ";

const CP437_CONTROL_GLYPHS: [char; 32] = [
    '\0', '☺', '☻', '♥', '♦', '♣', '♠', '•', '◘', '○', '◙', '♂', '♀', '♪', '♫', '☼', '►', '◄', '↕',
    '‼', '¶', '§', '▬', '↨', '↑', '↓', '→', '←', '∟', '↔', '▲', '▼',
];

impl FromStr for Charset {
    type Err = CharsetError;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        let input = name.trim().strip_prefix('\x01').unwrap_or(name.trim());
        let value = input
            .get(..5)
            .filter(|prefix| prefix.eq_ignore_ascii_case("CHRS:"))
            .map_or(input, |_| &input[5..]);
        let token = value
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_ascii_uppercase();
        match token.as_str() {
            "CP437" | "IBM437" | "IBMPC" | "PC8" => Ok(Self::Cp437),
            "CP850" | "IBM850" => Ok(Self::Cp850),
            "LATIN-1" | "LATIN1" | "ISO-8859-1" => Ok(Self::Latin1),
            "UTF-8" | "UTF8" => Ok(Self::Utf8),
            _ => Err(CharsetError::Unsupported(name.to_owned())),
        }
    }
}

impl Charset {
    /// Decodes bytes into UTF-8, applying the requested CP437 control display mode.
    ///
    /// # Errors
    ///
    /// Returns [`CharsetError::InvalidUtf8`] for malformed UTF-8 input.
    pub fn decode(self, bytes: &[u8], mode: ControlMode) -> Result<String, CharsetError> {
        if self == Self::Utf8 {
            return std::str::from_utf8(bytes)
                .map(str::to_owned)
                .map_err(|_| CharsetError::InvalidUtf8);
        }
        let mut output = String::with_capacity(bytes.len());
        for &byte in bytes {
            output.push(decode_byte(self, byte, mode));
        }
        Ok(output)
    }

    /// Encodes UTF-8 text to this charset without lossy replacement.
    ///
    /// # Errors
    ///
    /// Returns [`CharsetError::Unrepresentable`] when a character is absent from the selected
    /// single-byte charset.
    pub fn encode(self, text: &str, mode: ControlMode) -> Result<Vec<u8>, CharsetError> {
        if self == Self::Utf8 {
            return Ok(text.as_bytes().to_vec());
        }
        text.chars()
            .map(|character| encode_char(self, character, mode))
            .collect()
    }
}

fn decode_byte(charset: Charset, byte: u8, mode: ControlMode) -> char {
    if byte < 0x20 {
        return match (charset, mode) {
            (Charset::Cp437, ControlMode::Glyph) => CP437_CONTROL_GLYPHS[usize::from(byte)],
            _ => char::from(byte),
        };
    }
    if byte == 0x7f {
        return match (charset, mode) {
            (Charset::Cp437, ControlMode::Glyph) => '⌂',
            _ => '\u{7f}',
        };
    }
    match charset {
        Charset::Cp437 => decode_high_or_ascii(CP437_HIGH, byte),
        Charset::Cp850 => decode_high_or_ascii(CP850_HIGH, byte),
        Charset::Latin1 => char::from(byte),
        Charset::Utf8 => unreachable!("UTF-8 is decoded as a whole string"),
    }
}

fn decode_high_or_ascii(table: &str, byte: u8) -> char {
    if byte < 0x80 {
        char::from(byte)
    } else {
        table
            .chars()
            .nth(usize::from(byte - 0x80))
            .unwrap_or('\u{fffd}')
    }
}

fn encode_char(charset: Charset, character: char, mode: ControlMode) -> Result<u8, CharsetError> {
    let direct = u32::from(character);
    if direct < 0x20 {
        return u8::try_from(direct).map_err(|_| CharsetError::Unrepresentable(direct, charset));
    }
    if direct == 0x7f {
        return Ok(0x7f);
    }
    if matches!(mode, ControlMode::Glyph) && charset == Charset::Cp437 {
        if let Some(index) = CP437_CONTROL_GLYPHS
            .iter()
            .position(|&glyph| glyph == character)
        {
            return u8::try_from(index).map_err(|_| CharsetError::Unrepresentable(direct, charset));
        }
        if character == '⌂' {
            return Ok(0x7f);
        }
    }
    let byte = match charset {
        Charset::Cp437 => encode_high_or_ascii(CP437_HIGH, character),
        Charset::Cp850 => encode_high_or_ascii(CP850_HIGH, character),
        Charset::Latin1 if direct <= 0xff => u8::try_from(direct).ok(),
        Charset::Latin1 | Charset::Utf8 => None,
    };
    byte.ok_or(CharsetError::Unrepresentable(direct, charset))
}

fn encode_high_or_ascii(table: &str, character: char) -> Option<u8> {
    if character.is_ascii() {
        return u8::try_from(u32::from(character)).ok();
    }
    table
        .chars()
        .position(|candidate| candidate == character)
        .and_then(|index| u8::try_from(index).ok())
        .map(|index| index + 0x80)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_cp437_byte_round_trips_in_text_mode() {
        let bytes: Vec<_> = (u8::MIN..=u8::MAX).collect();
        let decoded = Charset::Cp437.decode(&bytes, ControlMode::Text).unwrap();
        assert_eq!(
            Charset::Cp437.encode(&decoded, ControlMode::Text).unwrap(),
            bytes
        );
    }

    #[test]
    fn every_cp437_byte_round_trips_in_glyph_mode() {
        let bytes: Vec<_> = (u8::MIN..=u8::MAX).collect();
        let decoded = Charset::Cp437.decode(&bytes, ControlMode::Glyph).unwrap();
        assert_eq!(
            Charset::Cp437.encode(&decoded, ControlMode::Glyph).unwrap(),
            bytes
        );
    }

    #[test]
    fn parses_chrs_variants_and_rejects_unknown_names() {
        assert_eq!("CHRS: CP437 2".parse(), Ok(Charset::Cp437));
        assert_eq!("\u{0001}CHRS: cp850 2".parse(), Ok(Charset::Cp850));
        assert_eq!("chrs: LATIN-1 2".parse(), Ok(Charset::Latin1));
        assert_eq!("UTF8".parse(), Ok(Charset::Utf8));
        assert!("KOI8-R".parse::<Charset>().is_err());
    }

    #[test]
    fn maps_codepage_reference_glyphs() {
        assert_eq!(
            Charset::Cp437
                .decode(&[0x01, 0x7f, 0x80, 0xff], ControlMode::Glyph)
                .unwrap(),
            "☺⌂Ç\u{00a0}"
        );
        assert_eq!(
            Charset::Cp850
                .decode(&[0xd5, 0xf0], ControlMode::Text)
                .unwrap(),
            "ı\u{00ad}"
        );
    }

    #[test]
    fn converts_common_single_byte_charsets_without_loss() {
        let text = "café";
        assert_eq!(
            Charset::Cp850
                .decode(
                    &Charset::Cp850.encode(text, ControlMode::Text).unwrap(),
                    ControlMode::Text
                )
                .unwrap(),
            text
        );
        assert_eq!(
            Charset::Latin1
                .decode(
                    &Charset::Latin1.encode(text, ControlMode::Text).unwrap(),
                    ControlMode::Text
                )
                .unwrap(),
            text
        );
        assert!(Charset::Cp437.encode("漢", ControlMode::Text).is_err());
    }

    #[test]
    fn every_cp850_byte_round_trips_in_both_modes() {
        let bytes: Vec<_> = (u8::MIN..=u8::MAX).collect();
        for mode in [ControlMode::Text, ControlMode::Glyph] {
            let decoded = Charset::Cp850.decode(&bytes, mode).unwrap();
            assert_eq!(Charset::Cp850.encode(&decoded, mode).unwrap(), bytes);
        }
    }

    #[test]
    fn utf8_is_validated() {
        assert_eq!(
            Charset::Utf8
                .decode("café".as_bytes(), ControlMode::Text)
                .unwrap(),
            "café"
        );
        assert!(Charset::Utf8.decode(&[0xff], ControlMode::Text).is_err());
    }
}
