//! Compiled display stream, as described in `docs/v3-reference/mecca-tokens.md`.

use super::LegacyError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
/// The byte prefix that selects a command family.
pub enum Family {
    /// Data and caller substitutions (`06`).
    Data,
    /// File and questionnaire control (`0f`).
    Flow,
    /// Privileges and access expressions (`10`).
    Access,
    /// Terminal control (`16`).
    Avatar,
    /// Maximus-specific commands (`17`).
    Maximus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// One operation or contiguous literal span from a display.
pub enum Token<'a> {
    /// Literal CP437 and terminal bytes.
    Text(&'a [u8]),
    /// Pause for Enter.
    Pause,
    /// Enable or disable testing for abort.
    AbortCheck(bool),
    /// Prompt immediately for More.
    More,
    /// Enable or disable automatic paging.
    AutoMore(bool),
    /// Clear the screen.
    Clear,
    /// Repeat a literal byte.
    Repeat {
        /// Byte to repeat.
        byte: u8,
        /// Unsigned repeat count.
        count: u8,
    },
    /// DOS end-of-file marker.
    End,
    /// A recognized command with its operands.
    Command {
        /// Prefix family.
        family: Family,
        /// Selector immediately after the prefix.
        code: u8,
        /// Fixed binary operands, in wire order.
        fixed: &'a [u8],
        /// Variable-length operand, with repeat encoding expanded.
        argument: Vec<u8>,
    },
    /// An unrecognized selector whose operands cannot be inferred.
    Unknown {
        /// Prefix family.
        family: Family,
        /// Unrecognized selector byte.
        code: u8,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// A decoded operation and its range in the original file.
pub struct Item<'a> {
    /// Inclusive starting offset.
    pub offset: usize,
    /// Exclusive ending offset.
    pub end: usize,
    /// Decoded operation.
    pub token: Token<'a>,
}

/// A forward reader with physical byte offsets. An error stops iteration.
pub struct Decoder<'a> {
    input: &'a [u8],
    pos: usize,
}

impl<'a> Decoder<'a> {
    /// Read a compiled display without performing any of its operations.
    pub fn new(input: &'a [u8]) -> Self {
        Self { input, pos: 0 }
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8], LegacyError> {
        let start = self.pos;
        let end = start.saturating_add(len);
        let bytes = self.input.get(start..end).ok_or(LegacyError::Truncated {
            offset: start,
            len,
            available: self.input.len(),
        })?;
        self.pos = end;
        Ok(bytes)
    }

    fn argument(&mut self, form: Argument) -> Result<Vec<u8>, LegacyError> {
        let mut bytes = Vec::new();
        if form == Argument::None {
            return Ok(bytes);
        }
        while let Some(&next) = self.input.get(self.pos) {
            self.pos += 1;
            if next == 0x19 {
                let pair = self.take(2)?;
                bytes.extend(std::iter::repeat_n(pair[0], usize::from(pair[1])));
                if form == Argument::Word && pair[0] <= b' ' {
                    break;
                }
            } else if (form == Argument::Word && next <= b' ') || next == b'\n' {
                if next == b'\r' && self.input.get(self.pos) == Some(&b'\n') {
                    self.pos += 1;
                }
                break;
            } else {
                bytes.push(next);
            }
        }
        bytes.truncate(bytes.trim_ascii_end().len());
        Ok(bytes)
    }

    fn command(&mut self, family: Family) -> Result<Token<'a>, LegacyError> {
        let code = self.take(1)?[0];
        let first = self.input.get(self.pos).copied();
        let Some((n, form)) = shape(family, code, first) else {
            return Ok(Token::Unknown { family, code });
        };
        Ok(Token::Command {
            family,
            code,
            fixed: self.take(n)?,
            argument: self.argument(form)?,
        })
    }

    fn read(&mut self) -> Result<Token<'a>, LegacyError> {
        let start = self.pos;
        let byte = self.take(1)?[0];
        if matches!(byte, 1 | 2) && self.input.get(self.pos) == Some(&b'|') {
            self.pos += 1;
            return Ok(Token::Text(&self.input[start..self.pos]));
        }
        Ok(match byte {
            1 => Token::Pause,
            2 => Token::AbortCheck(false),
            3 => Token::AbortCheck(true),
            4 => Token::More,
            5 => Token::AutoMore(true),
            0x0b => Token::AutoMore(false),
            0x0c => Token::Clear,
            6 => self.command(Family::Data)?,
            0x0f => self.command(Family::Flow)?,
            0x10 => self.command(Family::Access)?,
            0x16 => self.command(Family::Avatar)?,
            0x17 => self.command(Family::Maximus)?,
            0x19 => {
                let pair = self.take(2)?;
                Token::Repeat {
                    byte: pair[0],
                    count: pair[1],
                }
            }
            0x1a => Token::End,
            _ => {
                let start = self.pos - 1;
                while let Some(0 | 7..=10 | 13..=14 | 17..=21 | 24 | 27..=255) =
                    self.input.get(self.pos)
                {
                    self.pos += 1;
                }
                Token::Text(&self.input[start..self.pos])
            }
        })
    }
}

impl<'a> Iterator for Decoder<'a> {
    type Item = Result<Item<'a>, LegacyError>;

    fn next(&mut self) -> Option<Self::Item> {
        let offset = self.pos;
        if offset == self.input.len() {
            return None;
        }
        Some(match self.read() {
            Ok(token) => Ok(Item {
                offset,
                end: self.pos,
                token,
            }),
            Err(error) => {
                self.pos = self.input.len();
                Err(error)
            }
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Argument {
    None,
    Word,
    Line,
}

#[allow(clippy::match_same_arms)] // Keep each wire family together.
fn shape(family: Family, code: u8, first: Option<u8>) -> Option<(usize, Argument)> {
    use Argument::{Line, None as Bare, Word};
    use Family::{Access, Avatar, Data, Flow, Maximus};
    Some(match (family, code) {
        (Data, 1..=7 | 11..=12 | 14..=18 | 20..=25) => (0, Bare),
        (Flow, b'D' | b'F' | b'M' | b'N' | b'O' | b'o' | b'R' | b'S' | b'V') => (0, Word),
        (Flow, b'C') => (0, Line),
        (Flow, b'U') => (1, Bare),
        (Flow, b'E' | b'G' | b'H' | b'I' | b'L' | b'P' | b'Q' | b'T' | b'^' | b'e') => (0, Bare),
        (Access, b'a' | b'f') => (0, Word),
        (Access, b'L' | b'B' | b'Q' | b'X' | b'F') => (1, Bare),
        (Access, _) => (0, Bare),
        (Avatar, 1) => (if first == Some(0x10) { 2 } else { 1 }, Bare),
        (Avatar, 8) => (2, Bare),
        (Avatar, 10 | 11) => (5, Bare),
        (Avatar, 12) => (3, Bare),
        (Avatar, 13) => (4, Bare),
        (Avatar, 0x19) => (2 + usize::from(first.unwrap_or_default()), Bare),
        (Avatar, 0x7e) => (14, Bare),
        (Avatar, 2..=7 | 9 | 14..=15) => (0, Bare),
        (Maximus, 1 | 3..=5 | 7 | 11 | 16 | 18) => (0, Bare),
        (Maximus, 2 | 6 | 14 | b'c' | b'H' | b'I' | b'l' | b'p' | b's' | b'T' | b'y') => (1, Bare),
        (Maximus, 13) => (
            if matches!(first, Some(b'B' | b'n' | b'i' | b'a')) {
                2
            } else {
                1
            },
            Bare,
        ),
        (Maximus, b'8' | b'^' | b'd' | b'G' | b'h' | b'm' | b'q' | b'Q' | b'S') => (0, Bare),
        (Maximus, b'C' | b'E' | b'F' | b'K' | b'O' | b'w') => (0, Bare),
        (
            Maximus,
            b'b' | b'B' | b'D' | b'e' | b'f' | b'i' | b'J' | b'L' | b'M' | b'R' | b'U' | b'u'
            | b'x' | b'Y' | b'Z' | b'z',
        ) => (0, Word),
        (Maximus, b'a' | b'A' | b'n' | b'P' | b'V' | b'v' | b'W') => (0, Line),
        (Maximus, b'g') => (2, Bare),
        (Maximus, b't') => (3, Bare),
        (Maximus, b'j') => (
            1,
            match first {
                Some(b'D') => Line,
                Some(b'O' | b'A') => Word,
                _ => Bare,
            },
        ),
        (Maximus, b'k') => (1, Word),
        (Maximus, b'r') => (2, Line),
        (Maximus, b'X') => (1, Line),
        _ => return None,
    })
}
