//! AVATAR/0 and AVATAR/0+ parsing and translation.
//!
//! Display files and language strings embed AVATAR commands. The parser turns
//! a byte stream into [`AvatarOp`] values, and [`AvatarTranslator`] re-encodes
//! them for the caller's video mode. The command table is documented in
//! `docs/v3-reference/avatar.md`.

use crate::colour::{STYLE_OPERANDS, STYLE_SELECTOR, Style};
use crate::encoder::{Attribute, CursorDirection, TerminalEncoder, VideoMode};

const CTRL_L: u8 = 0x0c;
const CTRL_V: u8 = 0x16;
const CTRL_Y: u8 = 0x19;
const DLE: u8 = 0x10;

/// Longest pattern accepted by the `^V^Y` repeat-pattern command (Maximus limit).
pub const MAX_PATTERN_LEN: usize = 24;

/// One decoded AVATAR operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AvatarOp {
    /// A literal CP437 byte, including CR, LF, TAB, and BEL.
    Byte(u8),
    /// `^L`: clear the screen.
    ClearScreen,
    /// `^V^A attr`: set the video attribute.
    SetAttribute(Attribute),
    /// `^V~`: an Imperator extended style.
    SetStyle(Style),
    /// `^V^B`: turn on blink for the current attribute.
    Blink,
    /// `^V^C`..`^V^F`: move the cursor one cell.
    Move(CursorDirection),
    /// `^V^G`: clear to end of line.
    ClearToEol,
    /// `^V^H row col`: move the cursor to a 1-based position.
    Goto {
        /// 1-based row.
        row: u8,
        /// 1-based column.
        column: u8,
    },
    /// `^V^L attr rows cols`: clear a rectangle from the cursor.
    ClearArea {
        /// Attribute used for the cleared cells.
        attribute: Attribute,
        /// Number of rows (already adjusted; at least 1).
        rows: u16,
        /// Number of columns (already adjusted; at least 1).
        columns: u16,
    },
    /// `^V^M attr char rows cols`: fill a rectangle from the cursor.
    FillArea {
        /// Attribute used for the filled cells.
        attribute: Attribute,
        /// CP437 fill character.
        character: u8,
        /// Number of rows (already adjusted; at least 1).
        rows: u16,
        /// Number of columns (already adjusted; at least 1).
        columns: u16,
    },
    /// `^V^O`: clear to end of screen (a Maximus extension).
    ClearToEos,
}

impl AvatarOp {
    /// Re-encodes the operation as AVATAR bytes. Text bytes are returned as
    /// CP437; the caller converts them for UTF-8 sessions.
    #[must_use]
    pub fn avatar_bytes(self) -> Vec<u8> {
        match self {
            Self::Byte(byte) => vec![byte],
            Self::ClearScreen => vec![CTRL_L],
            Self::SetAttribute(attribute) => avatar_attribute(0x01, attribute, &[]),
            Self::SetStyle(style) => style.extension_bytes(),
            Self::Blink => vec![CTRL_V, 0x02],
            Self::Move(direction) => vec![
                CTRL_V,
                match direction {
                    CursorDirection::Up => 0x03,
                    CursorDirection::Down => 0x04,
                    CursorDirection::Left => 0x05,
                    CursorDirection::Right => 0x06,
                },
            ],
            Self::ClearToEol => vec![CTRL_V, 0x07],
            Self::Goto { row, column } => vec![CTRL_V, 0x08, row, column],
            Self::ClearArea {
                attribute,
                rows,
                columns,
            } => avatar_attribute(0x0c, attribute, &[count_byte(rows), count_byte(columns)]),
            Self::FillArea {
                attribute,
                character,
                rows,
                columns,
            } => avatar_attribute(
                0x0d,
                attribute,
                &[character, count_byte(rows), count_byte(columns)],
            ),
            Self::ClearToEos => vec![CTRL_V, 0x0f],
        }
    }
}

fn avatar_attribute(command: u8, attribute: Attribute, rest: &[u8]) -> Vec<u8> {
    let mut output = vec![CTRL_V, command];
    if attribute.dos_byte() == DLE {
        output.push(DLE);
    }
    output.push(attribute.dos_byte());
    output.extend_from_slice(rest);
    output
}

fn count_byte(count: u16) -> u8 {
    u8::try_from(count.saturating_sub(1)).unwrap_or(u8::MAX)
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum State {
    Ground,
    Command,
    Attribute {
        escaped: bool,
    },
    GotoRow,
    GotoColumn {
        row: u8,
    },
    Area {
        fill: bool,
        params: [u8; 4],
        have: usize,
    },
    Skip {
        remaining: u8,
    },
    RepeatChar,
    RepeatCount {
        character: u8,
    },
    PatternLength,
    Pattern {
        length: usize,
        bytes: Vec<u8>,
    },
    Style {
        bytes: [u8; STYLE_OPERANDS],
        index: usize,
    },
}

/// Incremental AVATAR/0+ parser.
///
/// Feed bytes with [`AvatarParser::feed`]; incomplete commands are held
/// across calls so display files can be streamed in chunks.
#[derive(Debug, Clone)]
pub struct AvatarParser {
    state: State,
    nested: bool,
}

impl Default for AvatarParser {
    fn default() -> Self {
        Self::new()
    }
}

impl AvatarParser {
    /// Creates a parser in the ground state.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            state: State::Ground,
            nested: false,
        }
    }

    /// Parses a complete buffer.
    #[must_use]
    pub fn parse(bytes: &[u8]) -> Vec<AvatarOp> {
        let mut parser = Self::new();
        let mut ops = Vec::with_capacity(bytes.len());
        parser.feed(bytes, &mut ops);
        ops
    }

    /// Returns whether the parser is part-way through a command.
    #[must_use]
    pub fn is_pending(&self) -> bool {
        self.state != State::Ground
    }

    /// Parses `bytes`, appending decoded operations to `ops`.
    pub fn feed(&mut self, bytes: &[u8], ops: &mut Vec<AvatarOp>) {
        for &byte in bytes {
            self.feed_byte(byte, ops);
        }
    }

    fn feed_byte(&mut self, byte: u8, ops: &mut Vec<AvatarOp>) {
        let state = std::mem::replace(&mut self.state, State::Ground);
        self.state = match state {
            State::Ground => match byte {
                CTRL_V => State::Command,
                CTRL_Y => State::RepeatChar,
                CTRL_L => {
                    ops.push(AvatarOp::ClearScreen);
                    State::Ground
                }
                _ => {
                    ops.push(AvatarOp::Byte(byte));
                    State::Ground
                }
            },
            State::Command => self.command(byte, ops),
            State::Attribute { escaped } => {
                if !escaped && byte == DLE {
                    State::Attribute { escaped: true }
                } else {
                    let value = if escaped { byte & 0x7f } else { byte };
                    ops.push(AvatarOp::SetAttribute(Attribute::from_dos(value)));
                    State::Ground
                }
            }
            State::GotoRow => State::GotoColumn { row: byte },
            State::GotoColumn { row } => {
                ops.push(AvatarOp::Goto { row, column: byte });
                State::Ground
            }
            State::Area {
                fill,
                mut params,
                have,
            } => {
                params[have] = byte;
                let needed = if fill { 4 } else { 3 };
                if have + 1 < needed {
                    State::Area {
                        fill,
                        params,
                        have: have + 1,
                    }
                } else {
                    ops.push(area_op(fill, params));
                    State::Ground
                }
            }
            State::Skip { remaining } => {
                if remaining > 1 {
                    State::Skip {
                        remaining: remaining - 1,
                    }
                } else {
                    State::Ground
                }
            }
            State::RepeatChar => State::RepeatCount { character: byte },
            State::RepeatCount { character } => {
                ops.extend(std::iter::repeat_n(
                    AvatarOp::Byte(character),
                    usize::from(byte),
                ));
                State::Ground
            }
            State::PatternLength => State::Pattern {
                length: usize::from(byte).min(MAX_PATTERN_LEN),
                bytes: Vec::new(),
            },
            State::Pattern { length, mut bytes } => {
                if bytes.len() < length {
                    bytes.push(byte);
                    State::Pattern { length, bytes }
                } else {
                    let mut inner = Self {
                        state: State::Ground,
                        nested: true,
                    };
                    for _ in 0..byte {
                        inner.feed(&bytes, ops);
                    }
                    State::Ground
                }
            }
            State::Style { mut bytes, index } => {
                bytes[index] = byte;
                if index + 1 == bytes.len() {
                    if let Some(style) = Style::from_extension(&bytes) {
                        ops.push(AvatarOp::SetStyle(style));
                    }
                    State::Ground
                } else {
                    State::Style {
                        bytes,
                        index: index + 1,
                    }
                }
            }
        };
    }

    fn command(&self, byte: u8, ops: &mut Vec<AvatarOp>) -> State {
        let mut emit = |op| {
            ops.push(op);
            State::Ground
        };
        match byte {
            0x01 => State::Attribute { escaped: false },
            0x02 => emit(AvatarOp::Blink),
            0x03 => emit(AvatarOp::Move(CursorDirection::Up)),
            0x04 => emit(AvatarOp::Move(CursorDirection::Down)),
            0x05 => emit(AvatarOp::Move(CursorDirection::Left)),
            0x06 => emit(AvatarOp::Move(CursorDirection::Right)),
            0x07 => emit(AvatarOp::ClearToEol),
            0x08 => State::GotoRow,
            // ^V^J and ^V^K scroll an area: count, top, left, bottom, right.
            0x0a | 0x0b => State::Skip { remaining: 5 },
            0x0c => State::Area {
                fill: false,
                params: [0; 4],
                have: 0,
            },
            0x0d => State::Area {
                fill: true,
                params: [0; 4],
                have: 0,
            },
            0x0f => emit(AvatarOp::ClearToEos),
            STYLE_SELECTOR => State::Style {
                bytes: [0; STYLE_OPERANDS],
                index: 0,
            },
            CTRL_Y if !self.nested => State::PatternLength,
            // ^V^I insert mode, ^V^N delete character, and unknown commands
            // are ignored.
            _ => State::Ground,
        }
    }
}

fn area_op(fill: bool, params: [u8; 4]) -> AvatarOp {
    let attribute = Attribute::from_dos(params[0]);
    if fill {
        AvatarOp::FillArea {
            attribute,
            character: params[1],
            rows: u16::from(params[2]) + 1,
            columns: u16::from(params[3]) + 1,
        }
    } else {
        AvatarOp::ClearArea {
            attribute,
            rows: u16::from(params[1]) + 1,
            columns: u16::from(params[2]) + 1,
        }
    }
}

/// Translates AVATAR display bytes for the caller's video mode and charset.
#[derive(Debug, Clone)]
pub struct AvatarTranslator {
    parser: AvatarParser,
    encoder: TerminalEncoder,
    last_byte: Option<u8>,
}

impl AvatarTranslator {
    /// Creates a translator that writes through `encoder`.
    #[must_use]
    pub const fn new(encoder: TerminalEncoder) -> Self {
        Self {
            parser: AvatarParser::new(),
            encoder,
            last_byte: None,
        }
    }

    /// Returns the encoder, including its current attribute state.
    #[must_use]
    pub const fn encoder(&self) -> &TerminalEncoder {
        &self.encoder
    }

    /// Access the output encoder to set ANSI art style and capabilities.
    pub const fn encoder_mut(&mut self) -> &mut TerminalEncoder {
        &mut self.encoder
    }

    /// Consumes the translator and returns its encoder.
    #[must_use]
    pub fn into_encoder(self) -> TerminalEncoder {
        self.encoder
    }

    /// Translates a chunk of AVATAR input into output bytes.
    pub fn translate(&mut self, input: &[u8]) -> Vec<u8> {
        let mut ops = Vec::new();
        self.parser.feed(input, &mut ops);
        let mut output = Vec::with_capacity(input.len());
        for op in ops {
            self.translate_op(op, &mut output);
        }
        output
    }

    /// Translates a single decoded operation.
    pub fn translate_op(&mut self, op: AvatarOp, output: &mut Vec<u8>) {
        let mode = self.encoder.mode();
        let previous = self.last_byte.take();
        match op {
            AvatarOp::Byte(b'\n') if previous != Some(b'\r') && mode != VideoMode::Avatar => {
                output.extend_from_slice(b"\r\n");
            }
            AvatarOp::Byte(byte) => {
                output.extend(self.encoder.encode_cp437(&[byte]));
                self.last_byte = Some(byte);
            }
            AvatarOp::ClearScreen => match mode {
                VideoMode::Tty => output.extend_from_slice(b"\r\n"),
                VideoMode::Ansi | VideoMode::Avatar => {
                    output.extend(self.encoder.clear_screen());
                }
            },
            AvatarOp::SetAttribute(attribute) => {
                output.extend(self.encoder.set_attribute(attribute));
            }
            AvatarOp::SetStyle(style) => output.extend(self.encoder.set_style(style)),
            AvatarOp::Blink => {
                let current = self.encoder.current_attribute().unwrap_or_default();
                if mode == VideoMode::Avatar {
                    output.extend(op.avatar_bytes());
                } else {
                    output.extend(self.encoder.set_attribute(current.with_blink()));
                }
            }
            AvatarOp::Move(direction) => {
                if mode == VideoMode::Tty && direction == CursorDirection::Right {
                    output.push(b' ');
                } else {
                    output.extend(self.encoder.cursor_move(direction, 1));
                }
            }
            AvatarOp::ClearToEol => output.extend(self.encoder.clear_to_eol()),
            AvatarOp::Goto { row, column } => match mode {
                VideoMode::Tty if column == 1 => output.extend_from_slice(b"\r\n"),
                VideoMode::Tty => {}
                VideoMode::Ansi => {
                    let row = u16::from(row.max(1));
                    let column = u16::from(column.max(1));
                    output.extend(
                        self.encoder
                            .cursor_position(row, column)
                            .unwrap_or_default(),
                    );
                }
                VideoMode::Avatar => output.extend(op.avatar_bytes()),
            },
            AvatarOp::ClearArea {
                attribute,
                rows,
                columns,
            } => self.area(attribute, b' ', rows, columns, op, output),
            AvatarOp::FillArea {
                attribute,
                character,
                rows,
                columns,
            } => self.area(attribute, character, rows, columns, op, output),
            AvatarOp::ClearToEos => output.extend(self.encoder.clear_to_eos()),
        }
    }

    fn area(
        &mut self,
        attribute: Attribute,
        character: u8,
        rows: u16,
        columns: u16,
        op: AvatarOp,
        output: &mut Vec<u8>,
    ) {
        match self.encoder.mode() {
            VideoMode::Tty => {}
            VideoMode::Avatar => {
                output.extend(op.avatar_bytes());
                let _ = self.encoder.set_attribute(attribute);
            }
            VideoMode::Ansi => {
                output.extend(self.encoder.set_attribute(attribute));
                output.extend(self.encoder.save_cursor());
                let line = self
                    .encoder
                    .encode_cp437(&vec![character; usize::from(columns)]);
                for row in 0..rows {
                    output.extend_from_slice(&line);
                    if row + 1 < rows {
                        output.extend(self.encoder.cursor_move(CursorDirection::Down, 1));
                        output.extend(self.encoder.cursor_move(CursorDirection::Left, columns));
                    }
                }
                output.extend(self.encoder.restore_cursor());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoder::OutputCharset;

    fn translate(mode: VideoMode, input: &[u8]) -> Vec<u8> {
        AvatarTranslator::new(TerminalEncoder::new(mode, OutputCharset::Cp437)).translate(input)
    }

    #[test]
    fn parses_every_command() {
        let input = [
            b'A', 0x0c, 0x16, 0x01, 0x1e, 0x16, 0x02, 0x16, 0x03, 0x16, 0x04, 0x16, 0x05, 0x16,
            0x06, 0x16, 0x07, 0x16, 0x08, 5, 10, 0x16, 0x0c, 0x07, 1, 3, 0x16, 0x0d, 0x1f, b'#', 0,
            1, 0x16, 0x0f,
        ];
        assert_eq!(
            AvatarParser::parse(&input),
            vec![
                AvatarOp::Byte(b'A'),
                AvatarOp::ClearScreen,
                AvatarOp::SetAttribute(Attribute::from_dos(0x1e)),
                AvatarOp::Blink,
                AvatarOp::Move(CursorDirection::Up),
                AvatarOp::Move(CursorDirection::Down),
                AvatarOp::Move(CursorDirection::Left),
                AvatarOp::Move(CursorDirection::Right),
                AvatarOp::ClearToEol,
                AvatarOp::Goto { row: 5, column: 10 },
                AvatarOp::ClearArea {
                    attribute: Attribute::from_dos(0x07),
                    rows: 2,
                    columns: 4,
                },
                AvatarOp::FillArea {
                    attribute: Attribute::from_dos(0x1f),
                    character: b'#',
                    rows: 1,
                    columns: 2,
                },
                AvatarOp::ClearToEos,
            ]
        );
    }

    #[test]
    fn dle_escapes_attribute_byte() {
        assert_eq!(
            AvatarParser::parse(&[0x16, 0x01, 0x10, 0x90]),
            vec![AvatarOp::SetAttribute(Attribute::from_dos(0x10))]
        );
        assert_eq!(
            AvatarOp::SetAttribute(Attribute::from_dos(0x10)).avatar_bytes(),
            [0x16, 0x01, 0x10, 0x10]
        );
    }

    #[test]
    fn expands_character_and_pattern_repeats() {
        assert_eq!(
            AvatarParser::parse(&[0x19, b'-', 3]),
            vec![AvatarOp::Byte(b'-'); 3]
        );
        let ops = AvatarParser::parse(&[0x16, 0x19, 2, 0x16, 0x07, 2]);
        assert_eq!(ops, vec![AvatarOp::ClearToEol; 2]);
        let ops = AvatarParser::parse(&[0x16, 0x19, 2, b'a', b'b', 3]);
        assert_eq!(ops.len(), 6);
    }

    #[test]
    fn nested_pattern_repeat_is_ignored() {
        let ops = AvatarParser::parse(&[0x16, 0x19, 3, 0x16, 0x19, b'x', 2]);
        assert_eq!(ops, vec![AvatarOp::Byte(b'x'), AvatarOp::Byte(b'x')]);
    }

    #[test]
    fn scroll_commands_consume_their_parameters() {
        assert_eq!(
            AvatarParser::parse(&[0x16, 0x0a, 1, 2, 3, 4, 5, b'z']),
            vec![AvatarOp::Byte(b'z')]
        );
    }

    #[test]
    fn commands_split_across_chunks() {
        let mut parser = AvatarParser::new();
        let mut ops = Vec::new();
        parser.feed(&[0x16, 0x08, 3], &mut ops);
        assert!(parser.is_pending());
        parser.feed(&[4], &mut ops);
        assert_eq!(ops, vec![AvatarOp::Goto { row: 3, column: 4 }]);
    }

    #[test]
    fn translates_to_ansi() {
        let input = b"\x16\x01\x1eHi\x16\x02\x16\x08\x05\x0a\x16\x07\x0c\x16\x03\n";
        assert_eq!(
            translate(VideoMode::Ansi, input),
            b"\x1b[93;44;25mHi\x1b[5m\x1b[5;10H\x1b[K\x1b[2J\x1b[H\x1b[A\r\n".to_vec()
        );
    }

    #[test]
    fn translates_area_fill_to_ansi() {
        let input = [0x16, 0x0d, 0x07, b'*', 1, 2];
        assert_eq!(
            translate(VideoMode::Ansi, &input),
            b"\x1b[37;40;25m\x1b[s***\x1b[B\x1b[3D***\x1b[u".to_vec()
        );
    }

    #[test]
    fn translates_to_tty() {
        let input = b"\x16\x01\x1eA\x16\x06B\x16\x08\x02\x01C\x0c";
        assert_eq!(translate(VideoMode::Tty, input), b"A B\r\nC\r\n".to_vec());
    }

    #[test]
    fn avatar_output_round_trips_and_converts_charset() {
        let input = b"\x16\x01\x1e\x82\x16\x08\x01\x02";
        assert_eq!(translate(VideoMode::Avatar, input), input.to_vec());
        let utf8 =
            AvatarTranslator::new(TerminalEncoder::new(VideoMode::Avatar, OutputCharset::Utf8))
                .translate(b"\x82");
        assert_eq!(utf8, "é".as_bytes());
    }

    #[test]
    fn translates_fixture_display_file() {
        let fixture: &[u8] = b"\x0c\x16\x01\x0fWelcome\x16\x01\x07\r\n\x19\xc4\x0a\r\n";
        let output = translate(VideoMode::Ansi, fixture);
        let mut expected = b"\x1b[2J\x1b[H\x1b[97;40;25mWelcome\x1b[37m\r\n".to_vec();
        expected.extend([0xc4; 10]);
        expected.extend_from_slice(b"\r\n");
        assert_eq!(output, expected);
    }
}
