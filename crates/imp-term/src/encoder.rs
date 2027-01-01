//! Output encoding for TTY, ANSI, and AVATAR callers.

use std::io;

use imp_core::charset::{Charset, CharsetError, ControlMode};
use tokio::io::{AsyncWrite, AsyncWriteExt};

use crate::colour::{Colour, ColourDepth, Style};

/// Output protocol selected for a terminal session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoMode {
    /// Plain text; video and cursor operations are suppressed.
    Tty,
    /// ANSI escape sequences.
    Ansi,
    /// AVATAR/0 control sequences.
    Avatar,
}

/// Character encoding used for display text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputCharset {
    /// IBM PC code page 437.
    Cp437,
    /// UTF-8.
    Utf8,
}

impl OutputCharset {
    fn charset(self) -> Charset {
        match self {
            Self::Cp437 => Charset::Cp437,
            Self::Utf8 => Charset::Utf8,
        }
    }
}

/// The DOS video attribute byte used by Maximus.
///
/// The low nibble selects one of 16 foreground colours, bits 4–6 select one of
/// eight background colours, and bit 7 enables blink.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attribute(u8);

impl Attribute {
    /// Creates an attribute from its Maximus-compatible DOS byte.
    #[must_use]
    pub const fn from_dos(value: u8) -> Self {
        Self(value)
    }

    /// Returns the low-nibble foreground colour.
    #[must_use]
    pub const fn foreground(self) -> u8 {
        self.0 & 0x07
    }

    /// Returns whether the foreground colour is bright.
    #[must_use]
    pub const fn bright(self) -> bool {
        self.0 & 0x08 != 0
    }

    /// Returns the background colour.
    #[must_use]
    pub const fn background(self) -> u8 {
        (self.0 >> 4) & 0x07
    }

    /// Returns whether blinking is enabled.
    #[must_use]
    pub const fn blink(self) -> bool {
        self.0 & 0x80 != 0
    }

    /// Returns the raw DOS attribute byte.
    #[must_use]
    pub const fn dos_byte(self) -> u8 {
        self.0
    }

    /// Returns this attribute with the blink bit set.
    #[must_use]
    pub const fn with_blink(self) -> Self {
        Self(self.0 | 0x80)
    }
}

impl Default for Attribute {
    fn default() -> Self {
        Self::from_dos(0x07)
    }
}

/// Direction of a relative cursor movement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorDirection {
    /// Towards row 1.
    Up,
    /// Towards the last row.
    Down,
    /// Towards column 1.
    Left,
    /// Towards the last column.
    Right,
}

/// Errors produced while encoding or writing terminal output.
#[derive(Debug, thiserror::Error)]
pub enum TerminalError {
    /// The output sink failed.
    #[error("terminal output failed: {0}")]
    Io(#[from] io::Error),
    /// Text cannot be represented in the selected output charset.
    #[error(transparent)]
    Charset(#[from] CharsetError),
    /// Cursor positions are 1-based and cannot be zero.
    #[error("cursor positions are 1-based")]
    InvalidCursorPosition,
    /// AVATAR cursor coordinates are limited to one byte.
    #[error("AVATAR cursor position exceeds 255")]
    AvatarCursorOutOfRange,
    /// The remote side closed the connection.
    #[error("the caller disconnected")]
    Disconnected,
}

/// Encodes terminal operations without owning an output sink.
#[derive(Debug, Clone)]
pub struct TerminalEncoder {
    mode: VideoMode,
    charset: OutputCharset,
    depth: ColourDepth,
    ice_colour: bool,
    current_attribute: Option<Attribute>,
    ansi_state: Option<AnsiState>,
}

/// The SGR parameters last sent for each part of a style.
#[derive(Debug, Clone, PartialEq, Eq)]
struct AnsiState {
    foreground: Vec<u32>,
    background: Vec<u32>,
    blink: bool,
}

impl TerminalEncoder {
    /// Creates an encoder for the selected video mode and text charset.
    #[must_use]
    pub const fn new(mode: VideoMode, charset: OutputCharset) -> Self {
        Self {
            mode,
            charset,
            depth: ColourDepth::Classic16,
            ice_colour: false,
            current_attribute: None,
            ansi_state: None,
        }
    }

    /// Sets the colour depth and iCE colour mode (bright backgrounds shown
    /// instead of blinking text).
    #[must_use]
    pub const fn with_colour(mut self, depth: ColourDepth, ice_colour: bool) -> Self {
        self.depth = depth;
        self.ice_colour = ice_colour;
        self
    }

    /// Changes the colour depth and iCE colour mode.
    pub const fn set_colour(&mut self, depth: ColourDepth, ice_colour: bool) {
        self.depth = depth;
        self.ice_colour = ice_colour;
    }

    /// Returns the session colour depth.
    #[must_use]
    pub const fn colour_depth(&self) -> ColourDepth {
        self.depth
    }

    /// Returns whether iCE colour mode is on.
    #[must_use]
    pub const fn ice_colour(&self) -> bool {
        self.ice_colour
    }

    /// Encodes UTF-8 display text in the configured output charset.
    ///
    /// # Errors
    ///
    /// Returns an error if the text cannot be represented in CP437.
    pub fn encode_text(&self, text: &str) -> Result<Vec<u8>, TerminalError> {
        Ok(self.charset.charset().encode(text, ControlMode::Text)?)
    }

    /// Encodes a change to a classic DOS attribute.
    #[must_use]
    pub fn set_attribute(&mut self, attribute: Attribute) -> Vec<u8> {
        self.set_style(Style::from(attribute))
    }

    /// Encodes a style change, mapping each colour to the nearest one the
    /// session's colour depth can show. AVATAR and classic-depth ANSI use
    /// the DOS attribute; only the changed SGR parameters are sent.
    #[must_use]
    pub fn set_style(&mut self, style: Style) -> Vec<u8> {
        let attribute = style.to_attribute(self.ice_colour);
        let output = match self.mode {
            VideoMode::Tty => Vec::new(),
            VideoMode::Ansi => {
                let state = self.ansi_state_for(style, attribute);
                let output = encode_ansi_state(self.ansi_state.as_ref(), &state);
                self.ansi_state = Some(state);
                output
            }
            VideoMode::Avatar if attribute.dos_byte() == 0x10 => vec![0x16, 0x01, 0x10, 0x10],
            VideoMode::Avatar => vec![0x16, 0x01, attribute.dos_byte()],
        };
        self.current_attribute = Some(attribute);
        output
    }

    /// Encodes a clear-screen operation.
    #[must_use]
    pub fn clear_screen(&self) -> Vec<u8> {
        match self.mode {
            VideoMode::Tty => Vec::new(),
            VideoMode::Ansi => b"\x1b[2J\x1b[H".to_vec(),
            VideoMode::Avatar => vec![0x0c],
        }
    }

    /// Encodes a 1-based cursor position.
    ///
    /// # Errors
    ///
    /// Returns an error if either coordinate is zero or an AVATAR coordinate
    /// exceeds 255.
    pub fn cursor_position(&self, row: u16, column: u16) -> Result<Vec<u8>, TerminalError> {
        if row == 0 || column == 0 {
            return Err(TerminalError::InvalidCursorPosition);
        }
        match self.mode {
            VideoMode::Tty => Ok(Vec::new()),
            VideoMode::Ansi => Ok(format!("\x1b[{row};{column}H").into_bytes()),
            VideoMode::Avatar => {
                let row = u8::try_from(row).map_err(|_| TerminalError::AvatarCursorOutOfRange)?;
                let column =
                    u8::try_from(column).map_err(|_| TerminalError::AvatarCursorOutOfRange)?;
                Ok(vec![0x16, 0x08, row, column])
            }
        }
    }

    /// Returns the selected video mode.
    #[must_use]
    pub const fn mode(&self) -> VideoMode {
        self.mode
    }

    /// Returns the selected output charset.
    #[must_use]
    pub const fn charset(&self) -> OutputCharset {
        self.charset
    }

    /// Returns the last attribute sent, if any.
    #[must_use]
    pub const fn current_attribute(&self) -> Option<Attribute> {
        self.current_attribute
    }

    /// Forgets the last attribute so the next change is sent in full.
    pub fn reset_attribute(&mut self) {
        self.current_attribute = None;
        self.ansi_state = None;
    }

    /// Encodes CP437 display bytes (for example from a display file) in the
    /// configured output charset. Control bytes pass through unchanged.
    #[must_use]
    pub fn encode_cp437(&self, bytes: &[u8]) -> Vec<u8> {
        match self.charset {
            OutputCharset::Cp437 => bytes.to_vec(),
            OutputCharset::Utf8 => Charset::Cp437
                .decode(bytes, ControlMode::Text)
                .map_or_default(String::into_bytes),
        }
    }

    /// Encodes a relative cursor movement of `count` cells.
    ///
    /// TTY output is empty. AVATAR repeats the one-cell command.
    #[must_use]
    pub fn cursor_move(&self, direction: CursorDirection, count: u16) -> Vec<u8> {
        if count == 0 {
            return Vec::new();
        }
        match self.mode {
            VideoMode::Tty => Vec::new(),
            VideoMode::Ansi => {
                let letter = match direction {
                    CursorDirection::Up => 'A',
                    CursorDirection::Down => 'B',
                    CursorDirection::Right => 'C',
                    CursorDirection::Left => 'D',
                };
                if count == 1 {
                    format!("\x1b[{letter}").into_bytes()
                } else {
                    format!("\x1b[{count}{letter}").into_bytes()
                }
            }
            VideoMode::Avatar => {
                let command = match direction {
                    CursorDirection::Up => 0x03,
                    CursorDirection::Down => 0x04,
                    CursorDirection::Left => 0x05,
                    CursorDirection::Right => 0x06,
                };
                [0x16, command].repeat(usize::from(count))
            }
        }
    }

    /// Encodes clear-to-end-of-line.
    #[must_use]
    pub fn clear_to_eol(&self) -> Vec<u8> {
        match self.mode {
            VideoMode::Tty => Vec::new(),
            VideoMode::Ansi => b"\x1b[K".to_vec(),
            VideoMode::Avatar => vec![0x16, 0x07],
        }
    }

    /// Encodes clear-to-end-of-screen. AVATAR/0 has no such command, so
    /// AVATAR output clears only the rest of the current line.
    #[must_use]
    pub fn clear_to_eos(&self) -> Vec<u8> {
        match self.mode {
            VideoMode::Tty => Vec::new(),
            VideoMode::Ansi => b"\x1b[J".to_vec(),
            VideoMode::Avatar => vec![0x16, 0x07],
        }
    }

    /// Encodes save-cursor (ANSI only).
    #[must_use]
    pub fn save_cursor(&self) -> Vec<u8> {
        match self.mode {
            VideoMode::Ansi => b"\x1b[s".to_vec(),
            VideoMode::Tty | VideoMode::Avatar => Vec::new(),
        }
    }

    /// Encodes restore-cursor (ANSI only).
    #[must_use]
    pub fn restore_cursor(&self) -> Vec<u8> {
        match self.mode {
            VideoMode::Ansi => b"\x1b[u".to_vec(),
            VideoMode::Tty | VideoMode::Avatar => Vec::new(),
        }
    }

    fn ansi_state_for(&self, style: Style, attribute: Attribute) -> AnsiState {
        if self.depth == ColourDepth::Classic16 {
            return AnsiState {
                foreground: vec![ansi_foreground(attribute)],
                background: vec![ansi_background(attribute)],
                blink: attribute.blink(),
            };
        }
        AnsiState {
            foreground: self.extended_parameters(style.foreground, 30, 38),
            background: self.extended_parameters(style.background, 40, 48),
            blink: style.blink,
        }
    }

    fn extended_parameters(&self, colour: Colour, base: u32, extended: u32) -> Vec<u32> {
        match colour {
            Colour::Classic(_) => {
                let ansi = u32::from(colour.to_indexed());
                if ansi < 8 {
                    vec![base + ansi]
                } else {
                    vec![base + 60 + ansi - 8]
                }
            }
            Colour::Indexed(index) => vec![extended, 5, u32::from(index)],
            Colour::Rgb(rgb) if self.depth == ColourDepth::TrueColor => vec![
                extended,
                2,
                u32::from(rgb.r),
                u32::from(rgb.g),
                u32::from(rgb.b),
            ],
            Colour::Rgb(_) => vec![extended, 5, u32::from(colour.to_indexed())],
        }
    }
}

fn encode_ansi_state(previous: Option<&AnsiState>, state: &AnsiState) -> Vec<u8> {
    let blink = if state.blink { 5 } else { 25 };
    let mut parameters = Vec::with_capacity(8);
    match previous {
        None => {
            parameters.extend_from_slice(&state.foreground);
            parameters.extend_from_slice(&state.background);
            parameters.push(blink);
        }
        Some(previous) => {
            if previous.foreground != state.foreground {
                parameters.extend_from_slice(&state.foreground);
            }
            if previous.background != state.background {
                parameters.extend_from_slice(&state.background);
            }
            if previous.blink != state.blink {
                parameters.push(blink);
            }
        }
    }
    sgr(&parameters)
}

fn ansi_foreground(attribute: Attribute) -> u32 {
    const ANSI_BASE: [u32; 8] = [30, 34, 32, 36, 31, 35, 33, 37];
    ANSI_BASE[usize::from(attribute.foreground())] + if attribute.bright() { 60 } else { 0 }
}

fn ansi_background(attribute: Attribute) -> u32 {
    const ANSI_BASE: [u32; 8] = [40, 44, 42, 46, 41, 45, 43, 47];
    ANSI_BASE[usize::from(attribute.background())]
}

fn sgr(parameters: &[u32]) -> Vec<u8> {
    if parameters.is_empty() {
        return Vec::new();
    }
    let mut output = b"\x1b[".to_vec();
    for (index, parameter) in parameters.iter().enumerate() {
        if index > 0 {
            output.push(b';');
        }
        output.extend_from_slice(parameter.to_string().as_bytes());
    }
    output.extend_from_slice(b"m");
    output
}

/// Writes encoded terminal operations to an asynchronous byte sink.
pub struct Terminal<W> {
    sink: W,
    encoder: TerminalEncoder,
}

impl<W> Terminal<W>
where
    W: AsyncWrite + Unpin,
{
    /// Creates a terminal writer for the supplied sink.
    #[must_use]
    pub const fn new(sink: W, mode: VideoMode, charset: OutputCharset) -> Self {
        Self {
            sink,
            encoder: TerminalEncoder::new(mode, charset),
        }
    }

    /// Writes UTF-8 display text in the configured output charset.
    ///
    /// # Errors
    ///
    /// Returns an error if text conversion or the output sink fails.
    pub async fn write_text(&mut self, text: &str) -> Result<(), TerminalError> {
        let bytes = self.encoder.encode_text(text)?;
        self.sink.write_all(&bytes).await?;
        Ok(())
    }

    /// Writes pre-encoded bytes unchanged.
    ///
    /// # Errors
    ///
    /// Returns an error if the output sink fails.
    pub async fn write_bytes(&mut self, bytes: &[u8]) -> Result<(), TerminalError> {
        self.sink.write_all(bytes).await?;
        Ok(())
    }

    /// Returns the encoder used by this terminal.
    #[must_use]
    pub const fn encoder(&self) -> &TerminalEncoder {
        &self.encoder
    }

    /// Returns the encoder mutably, for example to send extended operations.
    pub const fn encoder_mut(&mut self) -> &mut TerminalEncoder {
        &mut self.encoder
    }

    /// Writes a style change.
    ///
    /// # Errors
    ///
    /// Returns an error if the output sink fails.
    pub async fn set_style(&mut self, style: Style) -> Result<(), TerminalError> {
        let output = self.encoder.set_style(style);
        self.write_bytes(&output).await
    }

    /// Writes a classic attribute change.
    ///
    /// # Errors
    ///
    /// Returns an error if writing to the sink fails.
    pub async fn set_attribute(&mut self, attribute: Attribute) -> Result<(), TerminalError> {
        let bytes = self.encoder.set_attribute(attribute);
        self.sink.write_all(&bytes).await?;
        Ok(())
    }

    /// Clears the screen when supported by the selected video mode.
    ///
    /// # Errors
    ///
    /// Returns an error if the output sink fails.
    pub async fn clear_screen(&mut self) -> Result<(), TerminalError> {
        let bytes = self.encoder.clear_screen();
        self.sink.write_all(&bytes).await?;
        Ok(())
    }

    /// Moves to a 1-based cursor position when supported by the selected mode.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid position or a failed output write.
    pub async fn cursor_position(&mut self, row: u16, column: u16) -> Result<(), TerminalError> {
        let bytes = self.encoder.cursor_position(row, column)?;
        self.sink.write_all(&bytes).await?;
        Ok(())
    }

    /// Flushes the sink.
    ///
    /// # Errors
    ///
    /// Returns an error if flushing the output sink fails.
    pub async fn flush(&mut self) -> Result<(), TerminalError> {
        self.sink.flush().await?;
        Ok(())
    }

    /// Returns the underlying output sink.
    #[must_use]
    pub fn into_inner(self) -> W {
        self.sink
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncReadExt;

    #[test]
    fn golden_text_output_covers_every_mode_and_charset() {
        let cases = [
            (VideoMode::Tty, OutputCharset::Cp437, vec![b'A', 0x82]),
            (VideoMode::Tty, OutputCharset::Utf8, vec![b'A', 0xc3, 0xa9]),
            (VideoMode::Ansi, OutputCharset::Cp437, vec![b'A', 0x82]),
            (VideoMode::Ansi, OutputCharset::Utf8, vec![b'A', 0xc3, 0xa9]),
            (VideoMode::Avatar, OutputCharset::Cp437, vec![b'A', 0x82]),
            (
                VideoMode::Avatar,
                OutputCharset::Utf8,
                vec![b'A', 0xc3, 0xa9],
            ),
        ];

        for (mode, charset, expected) in cases {
            let encoder = TerminalEncoder::new(mode, charset);
            assert_eq!(encoder.encode_text("Aé").unwrap(), expected);
        }
    }

    #[test]
    fn golden_video_operations_cover_every_mode_and_charset() {
        for charset in [OutputCharset::Cp437, OutputCharset::Utf8] {
            let mut tty = TerminalEncoder::new(VideoMode::Tty, charset);
            assert_eq!(
                tty.set_attribute(Attribute::from_dos(0x1e)),
                Vec::<u8>::new()
            );
            assert_eq!(tty.clear_screen(), Vec::<u8>::new());
            assert_eq!(tty.cursor_position(2, 3).unwrap(), Vec::<u8>::new());

            let mut ansi = TerminalEncoder::new(VideoMode::Ansi, charset);
            assert_eq!(
                ansi.set_attribute(Attribute::from_dos(0x1e)),
                b"\x1b[93;44;25m"
            );
            assert_eq!(ansi.clear_screen(), b"\x1b[2J\x1b[H");
            assert_eq!(ansi.cursor_position(2, 3).unwrap(), b"\x1b[2;3H");

            let mut avatar = TerminalEncoder::new(VideoMode::Avatar, charset);
            assert_eq!(
                avatar.set_attribute(Attribute::from_dos(0x1e)),
                [0x16, 0x01, 0x1e]
            );
            assert_eq!(avatar.clear_screen(), [0x0c]);
            assert_eq!(avatar.cursor_position(2, 3).unwrap(), [0x16, 0x08, 2, 3]);
        }
    }

    #[test]
    fn ansi_attribute_changes_emit_only_changed_parameters() {
        let mut encoder = TerminalEncoder::new(VideoMode::Ansi, OutputCharset::Utf8);
        assert_eq!(
            encoder.set_attribute(Attribute::from_dos(0x04)),
            b"\x1b[31;40;25m"
        );
        assert_eq!(
            encoder.set_attribute(Attribute::from_dos(0x9c)),
            b"\x1b[91;44;5m"
        );
        assert_eq!(
            encoder.set_attribute(Attribute::from_dos(0x1c)),
            b"\x1b[25m"
        );
        assert_eq!(
            encoder.set_attribute(Attribute::from_dos(0x1c)),
            Vec::<u8>::new()
        );
    }

    #[test]
    fn golden_extended_colour_covers_every_depth_mode_and_charset() {
        use std::fmt::Write as _;

        use crate::colour::Rgb;

        let styles = [
            Style::from(Attribute::from_dos(0x1e)),
            Style::new(Colour::Indexed(208), Colour::Classic(0)),
            Style::new(
                Colour::Rgb(Rgb::new(255, 128, 0)),
                Colour::Rgb(Rgb::new(0, 0, 95)),
            ),
            Style::new(Colour::Classic(15), Colour::Classic(12)),
            Style {
                foreground: Colour::Indexed(250),
                background: Colour::Indexed(17),
                blink: true,
            },
        ];
        let mut report = String::new();
        for mode in [VideoMode::Tty, VideoMode::Ansi, VideoMode::Avatar] {
            for depth in [
                ColourDepth::Classic16,
                ColourDepth::Indexed256,
                ColourDepth::TrueColor,
            ] {
                for ice in [false, true] {
                    for charset in [OutputCharset::Cp437, OutputCharset::Utf8] {
                        let mut encoder =
                            TerminalEncoder::new(mode, charset).with_colour(depth, ice);
                        let mut bytes = Vec::new();
                        for style in styles {
                            bytes.extend(encoder.set_style(style));
                            bytes.extend(encoder.encode_text("\u{2588}").unwrap());
                        }
                        let _ = writeln!(
                            report,
                            "{mode:?} {depth:?} ice={ice} {charset:?}: {}",
                            bytes.escape_ascii()
                        );
                    }
                }
            }
        }
        insta::assert_snapshot!(report);
    }

    #[test]
    fn classic_attributes_are_identical_at_every_depth() {
        for depth in [ColourDepth::Indexed256, ColourDepth::TrueColor] {
            for first in 0..=255 {
                let mut classic = TerminalEncoder::new(VideoMode::Ansi, OutputCharset::Cp437);
                let mut extended = classic.clone().with_colour(depth, false);
                let first = Attribute::from_dos(first);
                assert_eq!(classic.set_attribute(first), extended.set_attribute(first));
                for second in 0..=255 {
                    let second = Attribute::from_dos(second);
                    let mut classic = classic.clone();
                    let mut extended = extended.clone();
                    assert_eq!(
                        classic.set_attribute(second),
                        extended.set_attribute(second),
                        "{depth:?} {first:?} -> {second:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn rejects_invalid_cursor_positions() {
        let ansi = TerminalEncoder::new(VideoMode::Ansi, OutputCharset::Utf8);
        assert!(matches!(
            ansi.cursor_position(0, 1),
            Err(TerminalError::InvalidCursorPosition)
        ));
        let avatar = TerminalEncoder::new(VideoMode::Avatar, OutputCharset::Utf8);
        assert!(matches!(
            avatar.cursor_position(256, 1),
            Err(TerminalError::AvatarCursorOutOfRange)
        ));
    }

    #[tokio::test]
    async fn terminal_writes_encoded_bytes_to_async_sink() {
        let (writer, mut reader) = tokio::io::duplex(16);
        let mut terminal = Terminal::new(writer, VideoMode::Ansi, OutputCharset::Cp437);
        terminal.write_text("café").await.unwrap();
        terminal
            .set_attribute(Attribute::from_dos(0x04))
            .await
            .unwrap();
        drop(terminal.into_inner());

        let mut output = Vec::new();
        reader.read_to_end(&mut output).await.unwrap();
        assert_eq!(output, b"caf\x82\x1b[31;40;25m");
    }
}
