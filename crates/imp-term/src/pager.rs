//! The More pager and per-user screen settings.
//!
//! [`Pager`] counts output lines the way Maximus does: the count starts at 1 and
//! the caller is asked "More [Y,n,=]?" once it reaches the screen length.
//! [`PagedOutput`] applies the pager, tab expansion, and the clear-screen
//! setting to text written to a [`Terminal`]. For RIP callers it also keeps
//! RIP command lines out of the counts and applies RIP text windows.

use tokio::io::{AsyncRead, AsyncWrite};

use crate::encoder::{Terminal, TerminalError, VideoMode};
use crate::input::{Key, KeyReader};
use crate::line::{LineOptions, LineOutcome, read_line};
use crate::rip::{RIP_RESET, RipEvent, RipFilter, RipSegment};

/// The default More prompt; normally supplied by the language file.
pub const DEFAULT_MORE_PROMPT: &str = "More [Y,n,=]? ";

/// Per-user screen settings.
// These mirror independent Maximus user flags, so separate bools are clearer than
// a bit set or state enum.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenSettings {
    /// Screen length in rows.
    pub length: u16,
    /// Screen width in columns.
    pub width: u16,
    /// Pause with a More prompt when the screen fills.
    pub more: bool,
    /// The terminal handles TAB itself; otherwise tabs are expanded.
    pub tabs: bool,
    /// Clear-screen requests are honoured; otherwise CR LF is sent.
    pub clear_screen: bool,
    /// Prompts take a single key instead of a line.
    pub hotkeys: bool,
    /// The More prompt text.
    pub more_prompt: String,
    /// The caller uses RIPscrip: RIP lines are sent unchanged and never
    /// counted, and RIP text windows change the screen size.
    pub rip: bool,
}

impl Default for ScreenSettings {
    fn default() -> Self {
        Self {
            length: 24,
            width: 80,
            more: true,
            tabs: false,
            clear_screen: true,
            hotkeys: true,
            more_prompt: DEFAULT_MORE_PROMPT.to_owned(),
            rip: false,
        }
    }
}

/// The caller's answer to a More prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoreAnswer {
    /// Show another page (Y or Enter).
    Continue,
    /// Stop the listing (N).
    Stop,
    /// Stop prompting for the rest of the listing (=).
    NonStop,
}

impl MoreAnswer {
    /// Interprets a key, returning `None` for keys that are not answers.
    #[must_use]
    pub fn from_char(character: char) -> Option<Self> {
        match character.to_ascii_lowercase() {
            'y' | '\r' | '\n' => Some(Self::Continue),
            'n' => Some(Self::Stop),
            '=' => Some(Self::NonStop),
            _ => None,
        }
    }
}

/// Whether output should continue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    /// Keep going.
    Continue,
    /// The caller answered N; the listing should stop.
    Stop,
}

/// Line counter that decides when to show the More prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pager {
    length: u16,
    enabled: bool,
    nonstop: bool,
    line: u16,
}

impl Pager {
    /// Creates a pager for a screen of `length` rows.
    #[must_use]
    pub const fn new(length: u16, enabled: bool) -> Self {
        Self {
            length,
            enabled,
            nonstop: false,
            line: 1,
        }
    }

    /// The current display line (1-based).
    #[must_use]
    pub const fn line(&self) -> u16 {
        self.line
    }

    /// Changes the screen length, for example when a RIP text window is set.
    pub const fn set_length(&mut self, length: u16) {
        self.length = length;
    }

    /// The screen length.
    #[must_use]
    pub const fn length(&self) -> u16 {
        self.length
    }

    /// Whether the listing is running without prompts.
    #[must_use]
    pub const fn is_nonstop(&self) -> bool {
        self.nonstop
    }

    /// Starts a new listing: the line count resets and non-stop is cleared.
    pub const fn reset(&mut self) {
        self.line = 1;
        self.nonstop = false;
    }

    /// Records a completed line and returns whether to prompt now.
    pub fn line_completed(&mut self) -> bool {
        self.line = self.line.saturating_add(1);
        if self.line >= self.length && self.enabled {
            if self.nonstop {
                self.line = 1;
                return false;
            }
            return true;
        }
        false
    }

    /// Applies the caller's answer and returns whether to continue.
    pub const fn answer(&mut self, answer: MoreAnswer) -> Flow {
        self.line = 1;
        match answer {
            MoreAnswer::Continue => Flow::Continue,
            MoreAnswer::NonStop => {
                self.nonstop = true;
                Flow::Continue
            }
            MoreAnswer::Stop => Flow::Stop,
        }
    }
}

/// Writes text to a terminal with paging, tab expansion, and the
/// clear-screen setting applied.
pub struct PagedOutput<'a, R, W> {
    terminal: &'a mut Terminal<W>,
    keys: &'a mut KeyReader<R>,
    settings: ScreenSettings,
    pager: Pager,
    column: u16,
    width: u16,
    wrap: bool,
    rip: Option<RipFilter>,
}

impl<'a, R, W> PagedOutput<'a, R, W>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    /// Starts a paged listing.
    pub fn new(
        terminal: &'a mut Terminal<W>,
        keys: &'a mut KeyReader<R>,
        settings: ScreenSettings,
    ) -> Self {
        let pager = Pager::new(settings.length, settings.more);
        let width = settings.width;
        let rip = settings.rip.then(RipFilter::new);
        Self {
            terminal,
            keys,
            settings,
            pager,
            column: 1,
            width,
            wrap: true,
            rip,
        }
    }

    /// The usable screen width, which a RIP text window can narrow.
    #[must_use]
    pub const fn width(&self) -> u16 {
        self.width
    }

    /// The pager state.
    #[must_use]
    pub const fn pager(&self) -> &Pager {
        &self.pager
    }

    /// The pager state, mutably.
    pub const fn pager_mut(&mut self) -> &mut Pager {
        &mut self.pager
    }

    /// Clears the screen, or sends CR LF if the user has turned clearing off.
    ///
    /// # Errors
    ///
    /// Returns an error if output fails.
    pub async fn clear_screen(&mut self) -> Result<(), TerminalError> {
        if self.settings.clear_screen && self.terminal.encoder().mode() != VideoMode::Tty {
            self.terminal.clear_screen().await?;
            self.pager.line = 1;
            self.column = 1;
            Ok(())
        } else {
            self.terminal.write_bytes(b"\r\n").await?;
            self.newline_counted().await.map(|_| ())
        }
    }

    /// Writes text, pausing at each full screen. For RIP callers, RIP
    /// lines are sent unchanged and do not count towards the screen.
    ///
    /// # Errors
    ///
    /// Returns an error if the caller disconnects or output fails.
    pub async fn write(&mut self, text: &str) -> Result<Flow, TerminalError> {
        let Some(filter) = &mut self.rip else {
            return self.write_text(text).await;
        };
        let mut segments = Vec::new();
        filter.feed(text, &mut segments);
        self.write_segments(segments).await
    }

    /// Changes the output attribute without advancing the paging position.
    ///
    /// # Errors
    ///
    /// Returns an error if output fails.
    pub async fn set_attribute(
        &mut self,
        attribute: crate::Attribute,
    ) -> Result<(), TerminalError> {
        let bytes = self.terminal.encoder_mut().set_attribute(attribute);
        self.terminal.write_bytes(&bytes).await
    }

    /// Sends anything held back by the RIP filter, such as a `!` at the end
    /// of the last write.
    ///
    /// # Errors
    ///
    /// Returns an error if the caller disconnects or output fails.
    pub async fn finish(&mut self) -> Result<Flow, TerminalError> {
        let Some(filter) = &mut self.rip else {
            return Ok(Flow::Continue);
        };
        let mut segments = Vec::new();
        filter.finish(&mut segments);
        self.write_segments(segments).await
    }

    /// Resets the caller's RIP windows (when leaving RIP mode or logging
    /// off) and returns to the full screen.
    ///
    /// # Errors
    ///
    /// Returns an error if output fails.
    pub async fn rip_reset(&mut self) -> Result<(), TerminalError> {
        if self.rip.is_some() {
            self.finish().await?;
            self.terminal.write_bytes(RIP_RESET.as_bytes()).await?;
            self.terminal.flush().await?;
            self.apply_rip_event(RipEvent::Reset);
        }
        Ok(())
    }

    async fn write_segments(&mut self, segments: Vec<RipSegment>) -> Result<Flow, TerminalError> {
        for segment in segments {
            match segment {
                RipSegment::Text(text) => {
                    if self.write_text(&text).await? == Flow::Stop {
                        return Ok(Flow::Stop);
                    }
                }
                RipSegment::Command(command) => {
                    let mut bytes = Vec::with_capacity(command.len() + 1);
                    let mut previous = '\0';
                    for character in command.chars() {
                        if character == '\n' && previous != '\r' {
                            bytes.push(b'\r');
                        }
                        let mut buffer = [0; 4];
                        bytes.extend_from_slice(character.encode_utf8(&mut buffer).as_bytes());
                        previous = character;
                    }
                    self.terminal.write_bytes(&bytes).await?;
                }
                RipSegment::Event(event) => self.apply_rip_event(event),
            }
        }
        self.terminal.flush().await?;
        Ok(Flow::Continue)
    }

    fn apply_rip_event(&mut self, event: RipEvent) {
        match event {
            RipEvent::TextWindow {
                x0,
                y0,
                x1,
                y1,
                wrap,
                ..
            } => {
                let width = x1 - x0 + 1;
                let length = y1 - y0 + 1;
                if width != self.width || length != self.pager.length() {
                    self.home();
                }
                self.width = width;
                self.pager.set_length(length);
                self.wrap = wrap;
            }
            RipEvent::Reset => {
                self.width = self.settings.width;
                self.pager.set_length(self.settings.length);
                self.wrap = true;
                self.terminal.encoder_mut().reset_attribute();
                self.home();
            }
            RipEvent::EraseWindow => {
                self.terminal.encoder_mut().reset_attribute();
                self.home();
            }
            RipEvent::Home => self.home(),
        }
    }

    const fn home(&mut self) {
        self.pager.line = 1;
        self.column = 1;
    }

    async fn write_text(&mut self, text: &str) -> Result<Flow, TerminalError> {
        let mut pending = String::new();
        for character in text.chars() {
            match character {
                '\n' => {
                    pending.push_str("\r\n");
                    self.terminal.write_text(&pending).await?;
                    pending.clear();
                    self.column = 1;
                    if self.newline_counted().await? == Flow::Stop {
                        return Ok(Flow::Stop);
                    }
                }
                '\r' => {
                    pending.push('\r');
                    self.column = 1;
                }
                '\t' if !self.settings.tabs => {
                    let spaces = 8 - ((self.column - 1) % 8);
                    for _ in 0..spaces {
                        pending.push(' ');
                    }
                    self.column += spaces;
                }
                _ => {
                    pending.push(character);
                    if !character.is_control() {
                        self.column += 1;
                        if self.column > self.width && !self.wrap {
                            self.column = self.width;
                        } else if self.column > self.width {
                            self.column = 1;
                            self.terminal.write_text(&pending).await?;
                            pending.clear();
                            if self.newline_counted().await? == Flow::Stop {
                                return Ok(Flow::Stop);
                            }
                        }
                    }
                }
            }
        }
        if !pending.is_empty() {
            self.terminal.write_text(&pending).await?;
        }
        self.terminal.flush().await?;
        Ok(Flow::Continue)
    }

    async fn newline_counted(&mut self) -> Result<Flow, TerminalError> {
        if self.pager.line_completed() {
            let answer = self.ask_more().await?;
            return Ok(self.pager.answer(answer));
        }
        Ok(Flow::Continue)
    }

    async fn ask_more(&mut self) -> Result<MoreAnswer, TerminalError> {
        let prompt = self.settings.more_prompt.clone();
        let erase = self.terminal.encoder().clear_to_eol();
        self.terminal.write_bytes(&erase).await?;
        self.terminal.write_text(&prompt).await?;
        self.terminal.flush().await?;
        let answer = loop {
            let character = if self.settings.hotkeys {
                match self.keys.read_key().await? {
                    Key::Char(character) => character,
                    Key::Enter => '\r',
                    _ => continue,
                }
            } else {
                let mut options = LineOptions::new(3);
                options.newline = false;
                match read_line(self.keys, self.terminal, options).await? {
                    LineOutcome::Done(line) => line.chars().next().unwrap_or('\r'),
                    _ => continue,
                }
            };
            if let Some(answer) = MoreAnswer::from_char(character) {
                break answer;
            }
        };
        self.erase_prompt(&prompt).await?;
        Ok(answer)
    }

    async fn erase_prompt(&mut self, prompt: &str) -> Result<(), TerminalError> {
        if self.terminal.encoder().mode() == VideoMode::Tty {
            let width = prompt.chars().count() + 4;
            let blank = format!("\r{}\r", " ".repeat(width));
            self.terminal.write_text(&blank).await?;
        } else {
            let erase = self.terminal.encoder().clear_to_eol();
            self.terminal.write_bytes(b"\r").await?;
            self.terminal.write_bytes(&erase).await?;
        }
        self.terminal.flush().await
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;
    use std::time::Duration;

    use super::*;
    use crate::encoder::OutputCharset;
    use crate::harness::SessionHarness;
    use crate::input::KeyDecoder;

    #[test]
    fn pager_prompts_at_screen_length() {
        let mut pager = Pager::new(4, true);
        assert!(!pager.line_completed());
        assert!(!pager.line_completed());
        assert!(pager.line_completed());
        assert_eq!(pager.answer(MoreAnswer::Continue), Flow::Continue);
        assert_eq!(pager.line(), 1);
        assert_eq!(MoreAnswer::from_char('Y'), Some(MoreAnswer::Continue));
        assert_eq!(MoreAnswer::from_char('\r'), Some(MoreAnswer::Continue));
        assert_eq!(MoreAnswer::from_char('N'), Some(MoreAnswer::Stop));
        assert_eq!(MoreAnswer::from_char('='), Some(MoreAnswer::NonStop));
        assert_eq!(MoreAnswer::from_char('x'), None);
        let mut disabled = Pager::new(2, false);
        assert!(!disabled.line_completed());
        assert!(!disabled.line_completed());
    }

    fn listing() -> String {
        (1..=12).fold(String::new(), |mut text, line| {
            let _ = writeln!(text, "Line {line}");
            text
        })
    }

    async fn run_listing(
        mode: VideoMode,
        settings: ScreenSettings,
        text: String,
        replies: &[&[u8]],
    ) -> (SessionHarness, Flow) {
        let (mut harness, bbs) = SessionHarness::with_size(6, 40, OutputCharset::Utf8);
        let (read, write) = tokio::io::split(bbs);
        let server = tokio::spawn(async move {
            let mut terminal = Terminal::new(write, mode, OutputCharset::Utf8);
            let mut keys = KeyReader::new(read, KeyDecoder::new(OutputCharset::Utf8));
            let mut output = PagedOutput::new(&mut terminal, &mut keys, settings);
            let flow = output.write(&text).await.unwrap();
            terminal.write_text("END").await.unwrap();
            terminal.flush().await.unwrap();
            flow
        });
        for reply in replies {
            harness.expect("More [Y,n,=]?").await.unwrap();
            harness.send(reply).await.unwrap();
            harness.drain(Duration::from_millis(30)).await.unwrap();
        }
        harness.expect("END").await.unwrap();
        let flow = server.await.unwrap();
        (harness, flow)
    }

    fn settings(length: u16) -> ScreenSettings {
        ScreenSettings {
            length,
            ..ScreenSettings::default()
        }
    }

    #[tokio::test]
    async fn yes_and_enter_show_the_next_page() {
        let (harness, flow) =
            run_listing(VideoMode::Ansi, settings(6), listing(), &[b"y", b"\r"]).await;
        assert_eq!(flow, Flow::Continue);
        assert!(harness.screen().text().contains("Line 12"));
        insta::assert_snapshot!(harness.screen().text());
    }

    #[tokio::test]
    async fn no_stops_the_listing() {
        let (harness, flow) = run_listing(VideoMode::Ansi, settings(6), listing(), &[b"n"]).await;
        assert_eq!(flow, Flow::Stop);
        let text = harness.screen().text();
        assert!(text.contains("Line 5"));
        assert!(!text.contains("Line 6"));
        assert!(!text.contains("More"));
    }

    #[tokio::test]
    async fn equals_runs_nonstop() {
        let (harness, flow) = run_listing(VideoMode::Ansi, settings(6), listing(), &[b"="]).await;
        assert_eq!(flow, Flow::Continue);
        let raw = String::from_utf8_lossy(harness.screen().raw()).into_owned();
        assert_eq!(raw.matches("More [Y,n,=]?").count(), 1);
        assert!(harness.screen().text().contains("Line 12"));
    }

    #[tokio::test]
    async fn invalid_keys_are_ignored_and_line_mode_works() {
        let mut line_mode = settings(6);
        line_mode.hotkeys = false;
        let (harness, flow) =
            run_listing(VideoMode::Ansi, line_mode, listing(), &[b"x\x08n\r"]).await;
        assert_eq!(flow, Flow::Stop);
        assert!(!harness.screen().text().contains("Line 6"));
    }

    #[tokio::test]
    async fn tty_prompt_is_blanked_with_spaces() {
        let (harness, _) = run_listing(VideoMode::Tty, settings(6), listing(), &[b"="]).await;
        let raw = String::from_utf8_lossy(harness.screen().raw()).into_owned();
        let blank = format!("More [Y,n,=]? \r{}\r", " ".repeat(18));
        assert!(raw.contains(&blank));
        assert!(!raw.contains('\x1b'));
    }

    #[tokio::test]
    async fn expands_tabs_and_counts_wrapped_lines() {
        let text = format!("a\tb\n{}\n", "x".repeat(100));
        let mut no_more = settings(6);
        no_more.more = false;
        let (harness, flow) = run_listing(VideoMode::Ansi, no_more, text, &[]).await;
        assert_eq!(flow, Flow::Continue);
        assert_eq!(harness.screen().row_text(0), "a       b");
        let raw = harness.screen().raw();
        assert!(!raw.contains(&b'\t'));
    }

    #[tokio::test]
    async fn clear_screen_setting_is_honoured() {
        for (enabled, expected) in [(true, &b"\x1b[2J"[..]), (false, &b"\r\n"[..])] {
            let (mut harness, bbs) = SessionHarness::new(OutputCharset::Utf8);
            let (read, write) = tokio::io::split(bbs);
            let mut terminal = Terminal::new(write, VideoMode::Ansi, OutputCharset::Utf8);
            let mut keys = KeyReader::new(read, KeyDecoder::new(OutputCharset::Utf8));
            let settings = ScreenSettings {
                clear_screen: enabled,
                ..ScreenSettings::default()
            };
            PagedOutput::new(&mut terminal, &mut keys, settings)
                .clear_screen()
                .await
                .unwrap();
            terminal.flush().await.unwrap();
            harness.drain(Duration::from_millis(20)).await.unwrap();
            assert!(harness.screen().raw().starts_with(expected));
        }
    }

    fn rip_settings(length: u16) -> ScreenSettings {
        ScreenSettings {
            rip: true,
            ..settings(length)
        }
    }

    #[tokio::test]
    async fn long_rip_lines_are_never_wrapped_or_paged() {
        let rip_line = format!("!|{}\n", "L0000HR9Q".repeat(40));
        let text = format!(
            "Line 1\n{}Line 2\n{}Line 3\nLine 4\n",
            rip_line.repeat(5),
            rip_line
        );
        let (harness, flow) = run_listing(VideoMode::Ansi, rip_settings(6), text, &[]).await;
        assert_eq!(flow, Flow::Continue);
        let raw = String::from_utf8_lossy(harness.screen().raw()).into_owned();
        assert!(!raw.contains("More"));
        assert!(raw.contains(&rip_line.replace('\n', "\r\n")));
    }

    #[tokio::test]
    async fn rip_text_window_changes_the_pager_length() {
        let text = format!("!|w00000Z0310\n{}", listing());
        let (harness, flow) = run_listing(VideoMode::Ansi, rip_settings(6), text, &[b"n"]).await;
        assert_eq!(flow, Flow::Stop);
        let raw = String::from_utf8_lossy(harness.screen().raw()).into_owned();
        assert!(raw.contains("Line 3\r\n"));
        assert!(!raw.contains("Line 4"));
    }

    #[tokio::test]
    async fn non_rip_sessions_are_unchanged() {
        let text = "!|w00000Z0310\nLine 1\n\u{1}|e\n".to_owned();
        let mut no_more = settings(6);
        no_more.more = false;
        let (harness, _) = run_listing(VideoMode::Ansi, no_more, text, &[]).await;
        assert_eq!(
            harness.screen().raw(),
            b"!|w00000Z0310\r\nLine 1\r\n\x01|e\r\nEND"
        );

        // Without RIP, a long RIP-looking line is ordinary text: it wraps
        // and is paged.
        let text = format!("!|{}\nafter\n", "x".repeat(300));
        let (_, flow) = run_listing(VideoMode::Ansi, settings(6), text, &[b"n"]).await;
        assert_eq!(flow, Flow::Stop);
    }

    #[tokio::test]
    async fn rip_reset_restores_the_full_screen() {
        let (mut harness, bbs) = SessionHarness::with_size(6, 40, OutputCharset::Utf8);
        let (read, write) = tokio::io::split(bbs);
        let mut terminal = Terminal::new(write, VideoMode::Ansi, OutputCharset::Utf8);
        let mut keys = KeyReader::new(read, KeyDecoder::new(OutputCharset::Utf8));
        let mut output = PagedOutput::new(&mut terminal, &mut keys, rip_settings(10));
        output.write("!|w00000Z0310\n").await.unwrap();
        assert_eq!((output.width(), output.pager().length()), (36, 4));
        output.rip_reset().await.unwrap();
        assert_eq!((output.width(), output.pager().length()), (80, 10));
        harness.drain(Duration::from_millis(20)).await.unwrap();
        assert!(harness.screen().raw().ends_with(b"\r!|*\r\n"));
    }
}
