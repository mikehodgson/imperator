//! Session test harness: an in-memory connection with a virtual terminal.
//!
//! Available in unit tests and to other crates through the `test-harness`
//! feature. [`SessionHarness::new`] returns the harness (the "caller") and a
//! [`DuplexStream`] for the code under test (the "BBS"). The harness renders
//! everything the BBS writes into a [`VirtualScreen`], so tests can wait for
//! text with [`SessionHarness::expect`], send keys with
//! [`SessionHarness::send`], and snapshot the screen with insta.

use std::fmt::Write as _;
use std::time::Duration;

use imp_core::charset::{Charset, ControlMode};
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};

use crate::encoder::OutputCharset;

/// A colour as rendered by the virtual terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CellColour {
    /// The terminal's default colour.
    #[default]
    Default,
    /// A palette index: 0–7 normal, 8–15 bright, 16–255 extended.
    Indexed(u8),
    /// A 24-bit colour.
    Rgb(u8, u8, u8),
}

/// One character cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    /// The character shown.
    pub character: char,
    /// Foreground colour.
    pub foreground: CellColour,
    /// Background colour.
    pub background: CellColour,
    /// Bold (bright) intensity.
    pub bold: bool,
    /// Blink.
    pub blink: bool,
}

impl Default for Cell {
    fn default() -> Self {
        Self {
            character: ' ',
            foreground: CellColour::Default,
            background: CellColour::Default,
            bold: false,
            blink: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParseState {
    Ground,
    Escape,
    Csi,
    Osc,
    OscEscape,
}

/// A minimal ANSI/VT terminal used to check rendered output.
///
/// It supports printable text with auto-wrap and scrolling, CR, LF, BS, TAB,
/// form feed, cursor positioning and movement, erase in display and line,
/// save and restore cursor, and SGR including 256-colour and 24-bit colour.
/// OSC strings are consumed and ignored. Other sequences are ignored.
#[derive(Debug, Clone)]
pub struct VirtualScreen {
    rows: usize,
    columns: usize,
    cells: Vec<Vec<Cell>>,
    row: usize,
    column: usize,
    saved: (usize, usize),
    pen: Cell,
    charset: OutputCharset,
    state: ParseState,
    params: Vec<u8>,
    utf8: Vec<u8>,
    raw: Vec<u8>,
}

impl VirtualScreen {
    /// Creates a blank screen.
    #[must_use]
    pub fn new(rows: usize, columns: usize, charset: OutputCharset) -> Self {
        Self {
            rows,
            columns,
            cells: vec![vec![Cell::default(); columns]; rows],
            row: 0,
            column: 0,
            saved: (0, 0),
            pen: Cell::default(),
            charset,
            state: ParseState::Ground,
            params: Vec::new(),
            utf8: Vec::new(),
            raw: Vec::new(),
        }
    }

    /// Every byte received so far.
    #[must_use]
    pub fn raw(&self) -> &[u8] {
        &self.raw
    }

    /// The 0-based cursor position as (row, column).
    #[must_use]
    pub const fn cursor(&self) -> (usize, usize) {
        (self.row, self.column)
    }

    /// Returns a cell (0-based).
    #[must_use]
    pub fn cell(&self, row: usize, column: usize) -> Option<&Cell> {
        self.cells.get(row).and_then(|line| line.get(column))
    }

    /// Returns one row with trailing spaces removed.
    #[must_use]
    pub fn row_text(&self, row: usize) -> String {
        self.cells.get(row).map_or_else(String::new, |line| {
            line.iter()
                .map(|cell| cell.character)
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
    }

    /// Returns the screen text, trimming trailing spaces and blank rows.
    #[must_use]
    pub fn text(&self) -> String {
        let mut lines: Vec<String> = (0..self.rows).map(|row| self.row_text(row)).collect();
        while lines.last().is_some_and(String::is_empty) {
            lines.pop();
        }
        lines.join("\n")
    }

    /// Returns a stable textual dump of text and colours for snapshots.
    #[must_use]
    pub fn snapshot(&self) -> String {
        let mut output = self.text();
        output.push_str("\n--- attributes ---\n");
        for (row, line) in self.cells.iter().enumerate() {
            let mut previous: Option<(CellColour, CellColour, bool, bool)> = None;
            for (column, &cell) in line.iter().enumerate() {
                let key = (cell.foreground, cell.background, cell.bold, cell.blink);
                if previous != Some(key) && (cell.character != ' ' || previous.is_some()) {
                    let _ = writeln!(
                        output,
                        "{:>2},{:>2}: fg={:?} bg={:?}{}{}",
                        row + 1,
                        column + 1,
                        cell.foreground,
                        cell.background,
                        if cell.bold { " bold" } else { "" },
                        if cell.blink { " blink" } else { "" },
                    );
                    previous = Some(key);
                }
            }
        }
        output
    }

    /// Renders received bytes.
    pub fn feed(&mut self, bytes: &[u8]) {
        self.raw.extend_from_slice(bytes);
        for &byte in bytes {
            self.feed_byte(byte);
        }
    }

    fn feed_byte(&mut self, byte: u8) {
        match self.state {
            ParseState::Ground => self.ground(byte),
            ParseState::Escape => match byte {
                b'[' => {
                    self.params.clear();
                    self.state = ParseState::Csi;
                }
                b']' => self.state = ParseState::Osc,
                b'7' => {
                    self.saved = (self.row, self.column);
                    self.state = ParseState::Ground;
                }
                b'8' => {
                    (self.row, self.column) = self.saved;
                    self.state = ParseState::Ground;
                }
                _ => self.state = ParseState::Ground,
            },
            ParseState::Csi => {
                if (0x40..=0x7e).contains(&byte) {
                    self.state = ParseState::Ground;
                    let params = std::mem::take(&mut self.params);
                    self.csi(&params, byte);
                } else if self.params.len() < 64 {
                    self.params.push(byte);
                }
            }
            ParseState::Osc => match byte {
                0x07 => self.state = ParseState::Ground,
                0x1b => self.state = ParseState::OscEscape,
                _ => {}
            },
            ParseState::OscEscape => {
                self.state = if byte == b'\\' {
                    ParseState::Ground
                } else {
                    ParseState::Osc
                };
            }
        }
    }

    fn ground(&mut self, byte: u8) {
        match byte {
            0x1b => self.state = ParseState::Escape,
            b'\r' => self.column = 0,
            b'\n' => self.line_feed(),
            0x08 => self.column = self.column.saturating_sub(1),
            b'\t' => self.column = ((self.column / 8) + 1).min(self.columns / 8) * 8,
            0x0c => self.erase_display(2),
            0x00..=0x1f => {}
            _ => match self.charset {
                OutputCharset::Cp437 => {
                    if let Some(character) = Charset::Cp437
                        .decode(&[byte], ControlMode::Text)
                        .ok()
                        .and_then(|text| text.chars().next())
                    {
                        self.put(character);
                    }
                }
                OutputCharset::Utf8 => {
                    self.utf8.push(byte);
                    match std::str::from_utf8(&self.utf8) {
                        Ok(text) => {
                            let characters: Vec<char> = text.chars().collect();
                            self.utf8.clear();
                            for character in characters {
                                self.put(character);
                            }
                        }
                        Err(error) if error.error_len().is_some() || self.utf8.len() >= 4 => {
                            self.utf8.clear();
                            self.put('\u{fffd}');
                        }
                        Err(_) => {}
                    }
                }
            },
        }
    }

    fn put(&mut self, character: char) {
        if self.column >= self.columns {
            self.column = 0;
            self.line_feed();
        }
        self.cells[self.row][self.column] = Cell {
            character,
            ..self.pen
        };
        self.column += 1;
    }

    fn line_feed(&mut self) {
        if self.row + 1 >= self.rows {
            self.cells.remove(0);
            self.cells.push(vec![Cell::default(); self.columns]);
        } else {
            self.row += 1;
        }
    }

    fn blank(&self) -> Cell {
        Cell {
            character: ' ',
            ..self.pen
        }
    }

    fn erase_display(&mut self, mode: u16) {
        let blank = self.blank();
        match mode {
            0 => {
                self.erase_line(0);
                for line in &mut self.cells[self.row + 1..] {
                    line.fill(blank);
                }
            }
            1 => {
                self.erase_line(1);
                for line in &mut self.cells[..self.row] {
                    line.fill(blank);
                }
            }
            _ => {
                for line in &mut self.cells {
                    line.fill(blank);
                }
            }
        }
    }

    fn erase_line(&mut self, mode: u16) {
        let blank = self.blank();
        let column = self.column.min(self.columns);
        let line = &mut self.cells[self.row];
        match mode {
            0 => line[column..].fill(blank),
            1 => line[..(column + 1).min(self.columns)].fill(blank),
            _ => line.fill(blank),
        }
    }

    fn csi(&mut self, params: &[u8], final_byte: u8) {
        if params
            .first()
            .is_some_and(|byte| matches!(byte, b'?' | b'<' | b'=' | b'>' | b'!'))
        {
            return;
        }
        let values: Vec<u16> = std::str::from_utf8(params)
            .unwrap_or("")
            .split(';')
            .map(|value| value.parse().unwrap_or(0))
            .collect();
        let first = values.first().copied().unwrap_or(0);
        let count = usize::from(first.max(1));
        match final_byte {
            b'H' | b'f' => {
                let row = usize::from(first.max(1));
                let column = usize::from(values.get(1).copied().unwrap_or(1).max(1));
                self.row = (row - 1).min(self.rows - 1);
                self.column = (column - 1).min(self.columns - 1);
            }
            b'A' => self.row = self.row.saturating_sub(count),
            b'B' => self.row = (self.row + count).min(self.rows - 1),
            b'C' => self.column = (self.column + count).min(self.columns - 1),
            b'D' => self.column = self.column.min(self.columns).saturating_sub(count),
            b'J' => self.erase_display(first),
            b'K' => self.erase_line(first),
            b's' => self.saved = (self.row, self.column),
            b'u' => (self.row, self.column) = self.saved,
            b'm' => self.sgr(&values),
            _ => {}
        }
    }

    fn sgr(&mut self, values: &[u16]) {
        let mut index = 0;
        while index < values.len() {
            let value = values[index];
            match value {
                0 => {
                    self.pen = Cell::default();
                }
                1 => self.pen.bold = true,
                5 => self.pen.blink = true,
                22 => self.pen.bold = false,
                25 => self.pen.blink = false,
                30..=37 => self.pen.foreground = CellColour::Indexed(low_byte(value - 30)),
                39 => self.pen.foreground = CellColour::Default,
                40..=47 => self.pen.background = CellColour::Indexed(low_byte(value - 40)),
                49 => self.pen.background = CellColour::Default,
                90..=97 => self.pen.foreground = CellColour::Indexed(low_byte(value - 90 + 8)),
                100..=107 => {
                    self.pen.background = CellColour::Indexed(low_byte(value - 100 + 8));
                }
                38 | 48 => {
                    let (colour, used) = extended_colour(&values[index + 1..]);
                    if let Some(colour) = colour {
                        if value == 38 {
                            self.pen.foreground = colour;
                        } else {
                            self.pen.background = colour;
                        }
                    }
                    index += used;
                }
                _ => {}
            }
            index += 1;
        }
    }
}

fn low_byte(value: u16) -> u8 {
    u8::try_from(value).unwrap_or(u8::MAX)
}

fn extended_colour(rest: &[u16]) -> (Option<CellColour>, usize) {
    match rest {
        [5, index, ..] => (Some(CellColour::Indexed(low_byte(*index))), 2),
        [2, red, green, blue, ..] => (
            Some(CellColour::Rgb(
                low_byte(*red),
                low_byte(*green),
                low_byte(*blue),
            )),
            4,
        ),
        _ => (None, rest.len()),
    }
}

/// Errors from [`SessionHarness::expect`].
#[derive(Debug, thiserror::Error)]
pub enum HarnessError {
    /// The expected text did not appear in time.
    #[error("timed out waiting for {expected:?}; screen was:\n{screen}")]
    Timeout {
        /// The text that was expected.
        expected: String,
        /// The screen at the time of the timeout.
        screen: String,
    },
    /// The connection failed.
    #[error("harness I/O failed: {0}")]
    Io(#[from] std::io::Error),
}

/// The caller's side of an in-memory session.
pub struct SessionHarness {
    stream: DuplexStream,
    screen: VirtualScreen,
    timeout: Duration,
}

impl SessionHarness {
    /// Creates a harness with an 80×24 screen and returns the BBS side.
    #[must_use]
    pub fn new(charset: OutputCharset) -> (Self, DuplexStream) {
        Self::with_size(24, 80, charset)
    }

    /// Creates a harness with a custom screen size.
    #[must_use]
    pub fn with_size(rows: usize, columns: usize, charset: OutputCharset) -> (Self, DuplexStream) {
        let (caller, bbs) = tokio::io::duplex(64 * 1024);
        (
            Self {
                stream: caller,
                screen: VirtualScreen::new(rows, columns, charset),
                timeout: Duration::from_secs(5),
            },
            bbs,
        )
    }

    /// Changes how long [`SessionHarness::expect`] waits.
    #[must_use]
    pub const fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// The rendered screen.
    #[must_use]
    pub const fn screen(&self) -> &VirtualScreen {
        &self.screen
    }

    /// Sends bytes as if typed by the caller.
    ///
    /// # Errors
    ///
    /// Returns an error if the BBS side has been dropped.
    pub async fn send(&mut self, bytes: impl AsRef<[u8]>) -> Result<(), HarnessError> {
        self.stream.write_all(bytes.as_ref()).await?;
        Ok(())
    }

    /// Reads output until the screen text contains `expected`.
    ///
    /// # Errors
    ///
    /// Returns [`HarnessError::Timeout`] if the text does not appear in time.
    pub async fn expect(&mut self, expected: &str) -> Result<(), HarnessError> {
        let deadline = tokio::time::Instant::now() + self.timeout;
        let mut buffer = [0_u8; 4096];
        loop {
            if self.screen.text().contains(expected) {
                return Ok(());
            }
            match tokio::time::timeout_at(deadline, self.stream.read(&mut buffer)).await {
                Ok(Ok(read)) if read > 0 => self.screen.feed(&buffer[..read]),
                Ok(Ok(_)) | Err(_) => {
                    return Err(HarnessError::Timeout {
                        expected: expected.to_owned(),
                        screen: self.screen.text(),
                    });
                }
                Ok(Err(error)) => return Err(error.into()),
            }
        }
    }

    /// Reads whatever output arrives within `quiet` of the last byte.
    ///
    /// # Errors
    ///
    /// Returns an error if reading fails.
    pub async fn drain(&mut self, quiet: Duration) -> Result<(), HarnessError> {
        let mut buffer = [0_u8; 4096];
        while let Ok(result) = tokio::time::timeout(quiet, self.stream.read(&mut buffer)).await {
            let read = result?;
            if read == 0 {
                break;
            }
            self.screen.feed(&buffer[..read]);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoder::{Attribute, Terminal, VideoMode};

    #[test]
    fn renders_ansi_art_text_and_colours() {
        let mut screen = VirtualScreen::new(5, 20, OutputCharset::Cp437);
        screen.feed(b"\x1b[2J\x1b[H\x1b[1;33;44mHello\x1b[0m \xdb\xdb\r\n\x1b[3;5H\x1b[38;5;196mX");
        screen.feed(b"\x1b[48;2;1;2;3mY\x1b[2;1H\x1b[KZ");
        assert_eq!(screen.row_text(0), "Hello ██");
        assert_eq!(screen.row_text(1), "Z");
        assert_eq!(screen.row_text(2), "    XY");
        let hello = screen.cell(0, 0).unwrap();
        assert_eq!(hello.foreground, CellColour::Indexed(3));
        assert_eq!(hello.background, CellColour::Indexed(4));
        assert!(hello.bold);
        assert_eq!(
            screen.cell(2, 4).unwrap().foreground,
            CellColour::Indexed(196)
        );
        assert_eq!(
            screen.cell(2, 5).unwrap().background,
            CellColour::Rgb(1, 2, 3)
        );
        insta::assert_snapshot!(screen.snapshot());
    }

    #[test]
    fn wraps_and_scrolls() {
        let mut screen = VirtualScreen::new(2, 4, OutputCharset::Utf8);
        screen.feed("abcdefghij".as_bytes());
        assert_eq!(screen.text(), "efgh\nij");
    }

    #[tokio::test]
    async fn expect_and_send_drive_a_session() {
        let (mut harness, bbs) = SessionHarness::new(OutputCharset::Utf8);
        let (bbs_read, bbs_write) = tokio::io::split(bbs);
        let server = tokio::spawn(async move {
            let mut terminal = Terminal::new(bbs_write, VideoMode::Ansi, OutputCharset::Utf8);
            let mut keys = crate::input::KeyReader::new(
                bbs_read,
                crate::input::KeyDecoder::new(OutputCharset::Utf8),
            );
            terminal
                .set_attribute(Attribute::from_dos(0x0e))
                .await
                .unwrap();
            terminal.write_text("Name: ").await.unwrap();
            terminal.flush().await.unwrap();
            let line =
                crate::line::read_line(&mut keys, &mut terminal, crate::line::LineOptions::new(20))
                    .await
                    .unwrap();
            terminal.write_text(&format!("Hi {line:?}")).await.unwrap();
            terminal.flush().await.unwrap();
        });
        harness.expect("Name:").await.unwrap();
        harness.send(b"Bob\r").await.unwrap();
        harness.expect("Hi").await.unwrap();
        server.await.unwrap();
        harness.drain(Duration::from_millis(20)).await.unwrap();
        assert_eq!(harness.screen().row_text(0), "Name: Bob");
        assert_eq!(
            harness.screen().cell(0, 0).unwrap().foreground,
            CellColour::Indexed(11)
        );
        insta::assert_snapshot!(harness.screen().text());
    }
}
