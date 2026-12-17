//! RIPscrip-safe output.
//!
//! RIPscrip commands travel inside ordinary text. A RIP line starts with
//! `!|` at the beginning of a line, or with `^A|` or `^B|` anywhere, and
//! runs to the end of the line; a backslash before CR or LF continues it
//! on the next line. [`RipFilter`] splits output into plain text and RIP
//! lines, so the pager can send RIP lines unchanged and leave them out of
//! its line and column counts. It also reports the commands that change
//! the text layout: the text window (`|w`), reset (`|*`), erase text
//! window (`|e`), and home (`|H`).
//!
//! See `docs/v3-reference/rip.md`.

/// A RIP command that affects text output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RipEvent {
    /// `|w`: the text window, in 0-based inclusive character cells.
    TextWindow {
        /// Left column.
        x0: u16,
        /// Top row.
        y0: u16,
        /// Right column.
        x1: u16,
        /// Bottom row.
        y1: u16,
        /// Text wraps at the right edge.
        wrap: bool,
        /// The font size code.
        font: u16,
    },
    /// `|*`: reset the windows, colours, and text window.
    Reset,
    /// `|e`: clear the text window.
    EraseWindow,
    /// `|H`: home the text cursor.
    Home,
}

/// A piece of output split by [`RipFilter`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RipSegment {
    /// Ordinary text.
    Text(String),
    /// A complete RIP line, including its line ending.
    Command(String),
    /// A layout command found in the preceding RIP line.
    Event(RipEvent),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Text,
    LeadIn(char),
    Rip { escape: bool },
    RipContinued,
    RipCarriageReturn,
}

/// Splits output into text and RIP lines. State carries across calls, so
/// a RIP line may arrive in pieces.
#[derive(Debug, Clone)]
pub struct RipFilter {
    mode: Mode,
    line_start: bool,
    text: String,
    rip: String,
    command: Option<String>,
    events: Vec<RipEvent>,
}

impl Default for RipFilter {
    fn default() -> Self {
        Self::new()
    }
}

impl RipFilter {
    /// Creates a filter positioned at the start of a line.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            mode: Mode::Text,
            line_start: true,
            text: String::new(),
            rip: String::new(),
            command: None,
            events: Vec::new(),
        }
    }

    /// Splits `input`. A possible RIP lead-in at the end is held until the
    /// next call or [`RipFilter::finish`].
    pub fn feed(&mut self, input: &str, segments: &mut Vec<RipSegment>) {
        for character in input.chars() {
            self.step(character, segments);
        }
        self.flush_text(segments);
    }

    /// Releases a held lead-in as text and ends an unterminated RIP line.
    pub fn finish(&mut self, segments: &mut Vec<RipSegment>) {
        match self.mode {
            Mode::Text => {}
            Mode::LeadIn(lead) => {
                self.text.push(lead);
                self.line_start = false;
                self.mode = Mode::Text;
            }
            Mode::Rip { .. } | Mode::RipContinued | Mode::RipCarriageReturn => {
                self.end_rip_line(segments);
            }
        }
        self.flush_text(segments);
    }

    fn step(&mut self, character: char, segments: &mut Vec<RipSegment>) {
        match self.mode {
            Mode::Text => self.text_char(character),
            Mode::LeadIn(lead) => {
                if character == '|' {
                    self.flush_text(segments);
                    self.rip.push(lead);
                    self.rip.push('|');
                    self.command = Some(String::new());
                    self.mode = Mode::Rip { escape: false };
                } else {
                    self.text.push(lead);
                    self.line_start = false;
                    self.mode = Mode::Text;
                    self.text_char(character);
                }
            }
            Mode::Rip { escape: true } => {
                self.rip.push(character);
                if !matches!(character, '\r' | '\n')
                    && let Some(command) = &mut self.command
                {
                    command.push(character);
                }
                self.mode = if character == '\r' {
                    Mode::RipContinued
                } else {
                    Mode::Rip { escape: false }
                };
            }
            Mode::RipContinued => {
                self.mode = Mode::Rip { escape: false };
                if character == '\n' {
                    self.rip.push(character);
                } else {
                    self.step(character, segments);
                }
            }
            Mode::Rip { escape: false } => match character {
                '\\' => {
                    self.rip.push(character);
                    self.mode = Mode::Rip { escape: true };
                }
                '|' => {
                    self.end_command();
                    self.rip.push(character);
                    self.command = Some(String::new());
                }
                '\r' => {
                    self.rip.push(character);
                    self.mode = Mode::RipCarriageReturn;
                }
                '\n' => {
                    self.rip.push(character);
                    self.end_rip_line(segments);
                }
                _ => {
                    self.rip.push(character);
                    if let Some(command) = &mut self.command {
                        command.push(character);
                    }
                }
            },
            Mode::RipCarriageReturn => {
                if character == '\n' {
                    self.rip.push(character);
                    self.end_rip_line(segments);
                } else {
                    self.end_rip_line(segments);
                    self.text_char(character);
                }
            }
        }
    }

    fn text_char(&mut self, character: char) {
        if (character == '!' && self.line_start) || matches!(character, '\u{1}' | '\u{2}') {
            self.mode = Mode::LeadIn(character);
            return;
        }
        self.text.push(character);
        self.line_start = matches!(character, '\r' | '\n' | '\u{c}');
    }

    fn flush_text(&mut self, segments: &mut Vec<RipSegment>) {
        if !self.text.is_empty() {
            segments.push(RipSegment::Text(std::mem::take(&mut self.text)));
        }
    }

    fn end_command(&mut self) {
        let Some(command) = self.command.take() else {
            return;
        };
        let mut chars = command.chars();
        let event = match chars.next() {
            Some('w') => parse_text_window(chars.as_str()),
            Some('*') => Some(RipEvent::Reset),
            Some('e') => Some(RipEvent::EraseWindow),
            Some('H') => Some(RipEvent::Home),
            _ => None,
        };
        self.events.extend(event);
    }

    fn end_rip_line(&mut self, segments: &mut Vec<RipSegment>) {
        self.end_command();
        segments.push(RipSegment::Command(std::mem::take(&mut self.rip)));
        segments.extend(self.events.drain(..).map(RipSegment::Event));
        self.mode = Mode::Text;
        self.line_start = true;
    }
}

/// Decodes a RIPscrip MegaNum: base-36 digits `0`–`9` then `A`–`Z`, most
/// significant first.
#[must_use]
pub fn meganum(digits: &str) -> Option<u16> {
    let mut value: u16 = 0;
    for digit in digits.chars() {
        let digit = u16::try_from(digit.to_digit(36)?).ok()?;
        value = value.checked_mul(36)?.checked_add(digit)?;
    }
    Some(value)
}

fn parse_text_window(arguments: &str) -> Option<RipEvent> {
    let arguments = arguments.get(..10)?;
    if !arguments.is_ascii() {
        return None;
    }
    let x0 = meganum(&arguments[0..2])?;
    let y0 = meganum(&arguments[2..4])?;
    let x1 = meganum(&arguments[4..6])?;
    let y1 = meganum(&arguments[6..8])?;
    let wrap = meganum(&arguments[8..9])? != 0;
    let font = meganum(&arguments[9..10])?;
    if x1 < x0 || y1 < y0 {
        return None;
    }
    Some(RipEvent::TextWindow {
        x0,
        y0,
        x1,
        y1,
        wrap,
        font,
    })
}

/// Sent when a caller leaves RIP mode or logs off: resets the RIP windows
/// and returns the terminal to a full-screen text window.
pub const RIP_RESET: &str = "\r!|*\r\n";

/// Remove RIP command lines from a byte stream, preserving all other bytes.
pub fn strip(bytes: &[u8]) -> Vec<u8> {
    let mut filter = RipFilter::new();
    strip_chunk(&mut filter, bytes, true)
}

/// Remove RIP commands while keeping state across literal display chunks.
/// Set `finish` on the last chunk to release a pending text character.
pub fn strip_chunk(filter: &mut RipFilter, bytes: &[u8], finish: bool) -> Vec<u8> {
    // A one-to-one byte mapping preserves both CP437 and UTF-8 bytes.
    let text: String = bytes.iter().copied().map(char::from).collect();
    let mut segments = Vec::new();
    filter.feed(&text, &mut segments);
    if finish {
        filter.finish(&mut segments);
    }
    let mut output = Vec::new();
    for segment in segments {
        if let RipSegment::Text(text) = segment {
            output.extend(
                text.chars()
                    .map(|character| u32::from(character).to_le_bytes()[0]),
            );
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(chunks: &[&str]) -> Vec<RipSegment> {
        let mut filter = RipFilter::new();
        let mut segments = Vec::new();
        for chunk in chunks {
            filter.feed(chunk, &mut segments);
        }
        filter.finish(&mut segments);
        segments
    }

    fn text(value: &str) -> RipSegment {
        RipSegment::Text(value.to_owned())
    }

    fn command(value: &str) -> RipSegment {
        RipSegment::Command(value.to_owned())
    }

    #[test]
    fn meganums_are_base_36() {
        assert_eq!(meganum("00"), Some(0));
        assert_eq!(meganum("0Z"), Some(35));
        assert_eq!(meganum("10"), Some(36));
        assert_eq!(meganum("27"), Some(79));
        assert_eq!(meganum("17"), Some(43));
        assert_eq!(meganum("HR"), Some(639));
        assert_eq!(meganum("hr"), Some(639));
        assert_eq!(meganum("1!"), None);
        assert_eq!(parse_text_window("00\u{e9}0Z0310"), None);
        assert_eq!(parse_text_window("1000000010"), None);
    }

    #[test]
    fn splits_rip_lines_from_text() {
        assert_eq!(
            split(&["Hello\r\n!|w0000271710|*\nWorld! !| not rip"]),
            vec![
                text("Hello\r\n"),
                command("!|w0000271710|*\n"),
                RipSegment::Event(RipEvent::TextWindow {
                    x0: 0,
                    y0: 0,
                    x1: 79,
                    y1: 43,
                    wrap: true,
                    font: 0,
                }),
                RipSegment::Event(RipEvent::Reset),
                text("World! !| not rip"),
            ]
        );
    }

    #[test]
    fn control_lead_ins_work_mid_line() {
        assert_eq!(
            split(&["Menu\u{1}|e|H\r\nNext\u{2}x"]),
            vec![
                text("Menu"),
                command("\u{1}|e|H\r\n"),
                RipSegment::Event(RipEvent::EraseWindow),
                RipSegment::Event(RipEvent::Home),
                text("Next\u{2}x"),
            ]
        );
    }

    #[test]
    fn backslash_continues_and_escapes() {
        assert_eq!(
            split(&["!|T Hi \\| there\\\r\n more|#\r\nAfter"]),
            vec![command("!|T Hi \\| there\\\r\n more|#\r\n"), text("After"),]
        );
    }

    #[test]
    fn state_carries_across_calls() {
        assert_eq!(
            split(&["Line\n!", "|w00000Z0", "310\n", "!"]),
            vec![
                text("Line\n"),
                command("!|w00000Z0310\n"),
                RipSegment::Event(RipEvent::TextWindow {
                    x0: 0,
                    y0: 0,
                    x1: 35,
                    y1: 3,
                    wrap: true,
                    font: 0,
                }),
                text("!"),
            ]
        );
    }

    #[test]
    fn carriage_return_alone_ends_a_rip_line() {
        assert_eq!(
            split(&["!|*\rText"]),
            vec![
                command("!|*\r"),
                RipSegment::Event(RipEvent::Reset),
                text("Text"),
            ]
        );
    }
}
