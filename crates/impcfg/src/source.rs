//! Byte-level edits that leave the rest of a control file untouched.

use std::ops::Range;

use anyhow::{Result, ensure};
use imp_config::Token;
use imp_core::charset::{Charset, ControlMode};

use crate::ctl::charset;

/// Replacement bytes for a span of one control file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Patch {
    pub(crate) span: Range<usize>,
    pub(crate) text: Vec<u8>,
}

fn bom(bytes: &[u8]) -> usize {
    if charset(bytes) == Charset::Utf8 {
        3
    } else {
        0
    }
}

/// Byte range of a physical line, including its line ending.
pub(crate) fn line(bytes: &[u8], number: usize) -> Option<Range<usize>> {
    let mut start = bom(bytes);
    for _ in 1..number {
        start += bytes[start..].iter().position(|&byte| byte == b'\n')? + 1;
    }
    if start > bytes.len() {
        return None;
    }
    let end = bytes[start..]
        .iter()
        .position(|&byte| byte == b'\n')
        .map_or(bytes.len(), |at| start + at + 1);
    Some(start..end)
}

/// Byte range of a token, including any surrounding quotes.
pub(crate) fn token(bytes: &[u8], token: &Token) -> Option<Range<usize>> {
    let range = line(bytes, token.location.line)?;
    let raw = &bytes[range.clone()];
    let lo = token.location.column - 1;
    let hi = lo + token.text.chars().count() + 2 * usize::from(token.quoted);
    if bom(bytes) == 0 {
        return (hi <= raw.len()).then_some(range.start + lo..range.start + hi);
    }
    let text = std::str::from_utf8(raw).ok()?;
    let at = |column| {
        text.char_indices()
            .map(|(index, _)| index)
            .chain([text.len()])
            .nth(column)
    };
    Some(range.start + at(lo)?..range.start + at(hi)?)
}

pub(crate) fn newline(bytes: &[u8]) -> &'static [u8] {
    if bytes.windows(2).any(|pair| pair == b"\r\n") {
        b"\r\n"
    } else {
        b"\n"
    }
}

/// Leading whitespace of a line.
pub(crate) fn indent(bytes: &[u8], number: usize) -> Vec<u8> {
    line(bytes, number).map_or_else(Vec::new, |range| {
        bytes[range]
            .iter()
            .take_while(|byte| matches!(byte, b' ' | b'\t'))
            .copied()
            .collect()
    })
}

/// Encodes text in the file's own character set.
pub(crate) fn encode(bytes: &[u8], text: &str) -> Result<Vec<u8>> {
    charset(bytes)
        .encode(text, ControlMode::Text)
        .map_err(|_| anyhow::anyhow!("This value cannot be stored in the file's character set"))
}

/// Writes one value as a control-file argument, quoting it when needed.
pub(crate) fn argument(value: &str) -> Result<String> {
    ensure!(
        !value.contains('"') && !value.chars().any(char::is_control),
        "Values cannot contain quotes or control characters"
    );
    Ok(
        if value.is_empty() || value.contains(char::is_whitespace) || value.contains(';') {
            format!("\"{value}\"")
        } else {
            value.to_owned()
        },
    )
}

/// Splits typed text into values and whether each was double-quoted; a
/// quoted value may contain spaces.
pub(crate) fn split(value: &str) -> Result<Vec<(String, bool)>> {
    let mut words = Vec::new();
    let mut rest = value.trim_start();
    while !rest.is_empty() {
        let (word, quoted, tail) = if let Some(quoted) = rest.strip_prefix('"') {
            let end = quoted
                .find('"')
                .ok_or_else(|| anyhow::anyhow!("Close the quoted value"))?;
            (&quoted[..end], true, &quoted[end + 1..])
        } else {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            (&rest[..end], false, &rest[end..])
        };
        words.push((word.to_owned(), quoted));
        rest = tail.trim_start();
    }
    Ok(words)
}

/// Writes space-separated values; a double-quoted value may contain spaces.
pub(crate) fn words(value: &str) -> Result<String> {
    let words = split(value)?
        .iter()
        .map(|(word, _)| argument(word))
        .collect::<Result<Vec<_>>>()?;
    ensure!(!words.is_empty(), "A value is required");
    Ok(words.join(" "))
}

/// Like [`words`], but keeps the quotes as typed, for lines where quoting
/// is significant, such as a menu option's description and key poke.
pub(crate) fn quoted_words(value: &str) -> Result<String> {
    let words = split(value)?
        .iter()
        .map(|(word, quoted)| {
            if *quoted {
                ensure!(
                    !word.contains('"') && !word.chars().any(char::is_control),
                    "Values cannot contain quotes or control characters"
                );
                Ok(format!("\"{word}\""))
            } else {
                argument(word)
            }
        })
        .collect::<Result<Vec<_>>>()?;
    ensure!(!words.is_empty(), "A value is required");
    Ok(words.join(" "))
}

/// Applies patches to a copy of the bytes; patches must not overlap.
pub(crate) fn apply(bytes: &[u8], patches: &[Patch]) -> Vec<u8> {
    let mut sorted: Vec<&Patch> = patches.iter().collect();
    sorted.sort_by_key(|patch| std::cmp::Reverse(patch.span.start));
    let mut out = bytes.to_vec();
    for patch in sorted {
        out.splice(patch.span.clone(), patch.text.iter().copied());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_lines_and_quoted_tokens_in_both_encodings() {
        let cp437 = b"System\r\n  Name \"Caf\x82 Board\" ; x\r\nEnd System";
        let quoted = Token {
            text: "Caf\u{e9} Board".into(),
            quoted: true,
            location: imp_config::SourceLocation {
                file: "max.ctl".into(),
                line: 2,
                column: 8,
            },
        };
        assert_eq!(line(cp437, 2), Some(8..33));
        assert_eq!(
            token(cp437, &quoted).map(|r| &cp437[r]),
            Some(&b"\"Caf\x82 Board\""[..])
        );
        let utf8 = "\u{feff}System\n  Name \"Café Board\" ; x\n".as_bytes();
        assert_eq!(
            token(utf8, &quoted).map(|r| &utf8[r]),
            Some("\"Café Board\"".as_bytes())
        );
        assert_eq!(newline(cp437), b"\r\n");
        assert_eq!(indent(cp437, 2), b"  ");
        assert_eq!(argument("Two words").ok().as_deref(), Some("\"Two words\""));
        assert!(argument("bad\"quote").is_err());
        assert_eq!(
            words(r#"sz  "C:\Program Files\x" %F"#).ok().as_deref(),
            Some(r#"sz "C:\Program Files\x" %F"#)
        );
        assert!(words("\"open").is_err());
    }
}
