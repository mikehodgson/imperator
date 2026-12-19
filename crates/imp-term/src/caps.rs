//! Terminal capability detection.
//!
//! At connect time the session sends a burst of probes and reads the
//! replies for a short, shared time. Replies are removed from the input
//! stream, and everything else the caller typed is handed back for the key
//! decoder. The probes are, in order:
//!
//! 1. a cursor-position report (CPR) after moving to the far corner, which
//!    reports the screen size and shows that the terminal speaks ANSI;
//! 2. a second CPR after printing one UTF-8 character at column 1: the
//!    cursor lands on column 2 only when the terminal decodes UTF-8;
//! 3. the RIPscrip query `ESC [ !`, answered with `RIPSCRIP` and a
//!    six-digit version;
//! 4. the CTerm device-attribute query `CSI < c`;
//! 5. the secondary device attributes `CSI > c` (DA2);
//! 6. the terminal name and version, XTVERSION (`CSI > 0 q`);
//! 7. the primary device attributes `CSI c` (DA1).
//!
//! Terminals answer in order, and nearly every terminal that answers
//! anything answers DA1. DA1 therefore goes last, and its reply ends the
//! wait early. A terminal that answers nothing costs exactly the timeout.

use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::{Instant, timeout_at};

use crate::colour::ColourDepth;
use crate::encoder::{TerminalError, VideoMode};

/// The default time to wait for probe replies.
pub const DEFAULT_PROBE_TIMEOUT: Duration = Duration::from_millis(1000);

const ESC: u8 = 0x1b;
const MAX_CSI: usize = 64;
const MAX_DCS: usize = 256;
const RIP_PREFIX: &[u8] = b"RIPSCRIP";
const RIP_REPLY_LEN: usize = 14;
const CTERM_ID: [u32; 5] = [67, 84, 101, 114, 109];

/// A reply to one of the capability probes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeReply {
    /// `CSI row ; column R`.
    CursorPosition {
        /// 1-based row.
        row: u16,
        /// 1-based column.
        column: u16,
    },
    /// DA1, `CSI ? ... c`.
    PrimaryAttributes(Vec<u32>),
    /// DA1 from a CTerm terminal, `CSI = 67;84;101;114;109; version c`.
    /// Holds the version numbers.
    CtermIdentity(Vec<u32>),
    /// DA2, `CSI > ... c`.
    SecondaryAttributes(Vec<u32>),
    /// The CTerm feature list, `CSI < 0 ; ... c`.
    CtermFeatures(Vec<u32>),
    /// XTVERSION, `DCS > | text ST`.
    TerminalVersion(String),
    /// The RIPscrip query reply; holds the six version digits.
    Rip(String),
}

impl ProbeReply {
    const fn is_primary_attributes(&self) -> bool {
        matches!(self, Self::PrimaryAttributes(_) | Self::CtermIdentity(_))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Ground,
    Escape,
    Csi,
    Dcs,
    DcsEscape,
    Rip,
}

/// Separates probe replies from other input.
#[derive(Debug, Clone)]
pub struct ReplyParser {
    state: State,
    buffer: Vec<u8>,
}

impl Default for ReplyParser {
    fn default() -> Self {
        Self::new()
    }
}

impl ReplyParser {
    /// Creates an idle parser.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            state: State::Ground,
            buffer: Vec::new(),
        }
    }

    /// Returns true while a possible reply is only partly received.
    #[must_use]
    pub fn is_pending(&self) -> bool {
        self.state != State::Ground
    }

    /// Feeds received bytes. Complete replies go to `replies`; every other
    /// byte goes to `other`, in order.
    pub fn feed(&mut self, bytes: &[u8], replies: &mut Vec<ProbeReply>, other: &mut Vec<u8>) {
        for &byte in bytes {
            self.step(byte, replies, other);
        }
    }

    /// Gives up on a partial reply and returns its bytes as other input.
    pub fn finish(&mut self, other: &mut Vec<u8>) {
        other.append(&mut self.buffer);
        self.state = State::Ground;
    }

    fn step(&mut self, byte: u8, replies: &mut Vec<ProbeReply>, other: &mut Vec<u8>) {
        match self.state {
            State::Ground => self.start(byte, other),
            State::Escape => match byte {
                b'[' => {
                    self.buffer.push(byte);
                    self.state = State::Csi;
                }
                b'P' => {
                    self.buffer.push(byte);
                    self.state = State::Dcs;
                }
                _ => self.abandon(byte, other),
            },
            State::Csi => {
                if byte == ESC {
                    self.abandon(byte, other);
                    return;
                }
                self.buffer.push(byte);
                if (0x40..=0x7e).contains(&byte) {
                    let sequence = std::mem::take(&mut self.buffer);
                    self.state = State::Ground;
                    match classify_csi(&sequence) {
                        Some(reply) => replies.push(reply),
                        None => other.extend_from_slice(&sequence),
                    }
                } else if self.buffer.len() > MAX_CSI {
                    self.finish(other);
                }
            }
            State::Dcs => {
                self.buffer.push(byte);
                if byte == ESC {
                    self.state = State::DcsEscape;
                } else if self.buffer.len() > MAX_DCS {
                    self.finish(other);
                }
            }
            State::DcsEscape => {
                self.buffer.push(byte);
                if byte == b'\\' {
                    let sequence = std::mem::take(&mut self.buffer);
                    self.state = State::Ground;
                    match classify_dcs(&sequence) {
                        Some(reply) => replies.push(reply),
                        None => other.extend_from_slice(&sequence),
                    }
                } else {
                    self.state = State::Dcs;
                }
            }
            State::Rip => {
                let position = self.buffer.len();
                let expected = if position < RIP_PREFIX.len() {
                    byte == RIP_PREFIX[position]
                } else {
                    byte.is_ascii_digit()
                };
                if !expected {
                    self.abandon(byte, other);
                    return;
                }
                self.buffer.push(byte);
                if self.buffer.len() == RIP_REPLY_LEN {
                    let version = String::from_utf8_lossy(&self.buffer[RIP_PREFIX.len()..]);
                    replies.push(ProbeReply::Rip(version.into_owned()));
                    self.buffer.clear();
                    self.state = State::Ground;
                }
            }
        }
    }

    fn start(&mut self, byte: u8, other: &mut Vec<u8>) {
        match byte {
            ESC => {
                self.buffer.push(byte);
                self.state = State::Escape;
            }
            b'R' => {
                self.buffer.push(byte);
                self.state = State::Rip;
            }
            _ => other.push(byte),
        }
    }

    /// The bytes so far are not a reply: pass them on and start again
    /// with `byte`.
    fn abandon(&mut self, byte: u8, other: &mut Vec<u8>) {
        self.finish(other);
        self.start(byte, other);
    }
}

fn parse_parameters(text: &[u8]) -> Option<Vec<u32>> {
    if text.is_empty() {
        return Some(Vec::new());
    }
    text.split(|&byte| byte == b';')
        .map(|part| {
            if part.is_empty() {
                Some(0)
            } else if part.iter().all(u8::is_ascii_digit) {
                std::str::from_utf8(part).ok()?.parse().ok()
            } else {
                None
            }
        })
        .collect()
}

fn classify_csi(sequence: &[u8]) -> Option<ProbeReply> {
    let (&last, body) = sequence.get(2..)?.split_last()?;
    let (marker, text) = match body.first() {
        Some(&marker @ (b'<' | b'=' | b'>' | b'?')) => (Some(marker), &body[1..]),
        _ => (None, body),
    };
    let parameters = parse_parameters(text)?;
    match (marker, last) {
        (None, b'R') => match parameters[..] {
            [row, column] => Some(ProbeReply::CursorPosition {
                row: u16::try_from(row).ok()?,
                column: u16::try_from(column).ok()?,
            }),
            _ => None,
        },
        (Some(b'?'), b'c') => Some(ProbeReply::PrimaryAttributes(parameters)),
        (Some(b'='), b'c') if parameters.starts_with(&CTERM_ID) => Some(ProbeReply::CtermIdentity(
            parameters[CTERM_ID.len()..].to_vec(),
        )),
        (Some(b'>'), b'c') => Some(ProbeReply::SecondaryAttributes(parameters)),
        (Some(b'<'), b'c') => Some(ProbeReply::CtermFeatures(parameters)),
        _ => None,
    }
}

fn classify_dcs(sequence: &[u8]) -> Option<ProbeReply> {
    let body = sequence.get(2..sequence.len().checked_sub(2)?)?;
    let name = body.strip_prefix(b">|")?;
    Some(ProbeReply::TerminalVersion(
        String::from_utf8_lossy(name).into_owned(),
    ))
}

/// What the transport already knows when the session starts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConnectInfo {
    /// The Telnet TTYPE or SSH `TERM` value.
    pub term_type: Option<String>,
    /// The SSH `COLORTERM` value.
    pub colorterm: Option<String>,
    /// The window size from Telnet NAWS or the SSH pty request, as
    /// (rows, columns).
    pub window_size: Option<(u16, u16)>,
}

/// Which probes to send and how long to wait.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeOptions {
    /// The longest time to wait for replies.
    pub timeout: Duration,
    /// Send the UTF-8 test.
    pub utf8: bool,
    /// Send the RIPscrip query.
    pub rip: bool,
}

impl Default for ProbeOptions {
    fn default() -> Self {
        Self {
            timeout: DEFAULT_PROBE_TIMEOUT,
            utf8: true,
            rip: true,
        }
    }
}

impl ProbeOptions {
    /// The probe bytes to send, in order.
    #[must_use]
    pub fn probe_bytes(&self) -> Vec<u8> {
        let mut bytes = b"\x1b[s\x1b[999;999H\x1b[6n\x1b[u".to_vec();
        if self.utf8 {
            bytes.extend_from_slice("\r\u{2500}\x1b[6n\r\x1b[K".as_bytes());
        }
        if self.rip {
            bytes.extend_from_slice(b"\x1b[!");
        }
        bytes.extend_from_slice(b"\x1b[<c\x1b[>c\x1b[>0q");
        if self.rip {
            // Some ANSI clients display the unrecognized RIP query.
            bytes.extend_from_slice(b"\r\x1b[K");
        }
        bytes.extend_from_slice(b"\x1b[c");
        bytes
    }
}

/// The detected capabilities of a session's terminal. These are the
/// defaults offered to the user, who can change them.
// Each flag is an independent terminal feature.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Capabilities {
    /// The terminal understands ANSI escape sequences.
    pub ansi: bool,
    /// The caller explicitly selected AVATAR output.
    pub avatar: bool,
    /// The RIPscrip version digits (for example `015400` for 1.54).
    pub rip: Option<String>,
    /// Whether the terminal decodes UTF-8, when the probe could tell.
    pub utf8: Option<bool>,
    /// The screen size as (rows, columns).
    pub screen_size: Option<(u16, u16)>,
    /// The richest colour depth the terminal reports.
    pub colour_depth: ColourDepth,
    /// iCE colour (bright backgrounds instead of blinking) can be enabled.
    pub ice_colour: bool,
    /// SyncTERM/CTerm font selection (`CSI Ps1 ; Ps2 SP D`).
    pub font_selection: bool,
    /// The window title can be set (`OSC 0` / `OSC 2`).
    pub window_title: bool,
    /// `OSC 8` hyperlinks are shown.
    pub hyperlinks: bool,
    /// Bracketed paste (`CSI ? 2004 h`) is supported.
    pub bracketed_paste: bool,
    /// ANSI music is played rather than shown as text.
    pub ansi_music: bool,
    /// The terminal's name, from XTVERSION or the CTerm version.
    pub name: Option<String>,
}

const MODERN_TERMINALS: [&str; 10] = [
    "xterm", "wezterm", "kitty", "foot", "iterm", "vte", "konsole", "mintty", "ghostty", "contour",
];

const HYPERLINK_TERMINALS: [&str; 9] = [
    "wezterm", "kitty", "foot", "iterm", "vte", "konsole", "mintty", "ghostty", "contour",
];

impl Capabilities {
    /// Builds a capability set from connection details and probe replies.
    #[must_use]
    pub fn from_replies(info: &ConnectInfo, replies: &[ProbeReply]) -> Self {
        let mut caps = Self {
            screen_size: info.window_size,
            ..Self::default()
        };
        caps.apply_term_type(info);

        let mut positions = 0;
        let mut cterm = false;
        let mut secondary = false;
        for reply in replies {
            match reply {
                ProbeReply::CursorPosition { row, column } => {
                    caps.ansi = true;
                    positions += 1;
                    if positions == 1 {
                        caps.screen_size.get_or_insert((*row, *column));
                    } else if positions == 2 {
                        caps.utf8 = Some(*column == 2);
                    }
                }
                ProbeReply::PrimaryAttributes(_) => caps.ansi = true,
                ProbeReply::CtermIdentity(version) => {
                    cterm = true;
                    caps.ansi = true;
                    caps.ansi_music = true;
                    let version = version
                        .iter()
                        .map(u32::to_string)
                        .collect::<Vec<_>>()
                        .join(".");
                    caps.name = Some(format!("CTerm {version}"));
                }
                ProbeReply::CtermFeatures(features) => {
                    for feature in features.iter().skip(1) {
                        match feature {
                            2 => caps.ice_colour = true,
                            5 => caps.font_selection = true,
                            6 => caps.colour_depth = ColourDepth::TrueColor,
                            _ => {}
                        }
                    }
                }
                ProbeReply::SecondaryAttributes(_) => secondary = true,
                ProbeReply::TerminalVersion(name) => {
                    let lower = name.to_ascii_lowercase();
                    if MODERN_TERMINALS.iter().any(|known| lower.contains(known)) {
                        caps.colour_depth = ColourDepth::TrueColor;
                        caps.window_title = true;
                        caps.bracketed_paste = true;
                    }
                    if HYPERLINK_TERMINALS
                        .iter()
                        .any(|known| lower.contains(known))
                    {
                        caps.hyperlinks = true;
                    }
                    caps.name = Some(name.clone());
                }
                ProbeReply::Rip(version) => {
                    caps.ansi = true;
                    caps.rip = Some(version.clone());
                }
            }
        }
        if secondary && !cterm {
            caps.colour_depth = caps.colour_depth.max(ColourDepth::Indexed256);
            caps.window_title = true;
            caps.bracketed_paste = true;
        }
        caps
    }

    fn apply_term_type(&mut self, info: &ConnectInfo) {
        if let Some(term) = &info.term_type {
            let term = term.to_ascii_lowercase();
            self.ansi = !matches!(term.as_str(), "" | "dumb" | "unknown" | "tty");
            if ["truecolor", "24bit", "direct"]
                .iter()
                .any(|hint| term.contains(hint))
            {
                self.colour_depth = ColourDepth::TrueColor;
            } else if term.contains("256col") {
                self.colour_depth = ColourDepth::Indexed256;
            }
            if ["xterm", "putty", "screen", "tmux", "rxvt"]
                .iter()
                .any(|family| term.starts_with(family))
            {
                self.window_title = true;
                self.bracketed_paste = true;
            }
        }
        if let Some(colorterm) = &info.colorterm {
            let colorterm = colorterm.to_ascii_lowercase();
            if colorterm == "truecolor" || colorterm == "24bit" {
                self.colour_depth = ColourDepth::TrueColor;
            }
        }
    }

    /// The video mode to offer the user.
    #[must_use]
    pub const fn video_mode(&self) -> VideoMode {
        if self.avatar {
            VideoMode::Avatar
        } else if self.ansi {
            VideoMode::Ansi
        } else {
            VideoMode::Tty
        }
    }
}

/// The result of capability detection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detection {
    /// The detected capabilities.
    pub capabilities: Capabilities,
    /// The probe replies received, in order.
    pub replies: Vec<ProbeReply>,
    /// Everything else received while probing, for the key decoder.
    pub other_input: Vec<u8>,
}

/// Sends the capability probes and collects replies until DA1 arrives or
/// the timeout passes.
///
/// # Errors
///
/// Returns an error if writing fails or the caller disconnects.
pub async fn detect<R, W>(
    reader: &mut R,
    writer: &mut W,
    info: &ConnectInfo,
    options: &ProbeOptions,
) -> Result<Detection, TerminalError>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    writer.write_all(&options.probe_bytes()).await?;
    writer.flush().await?;

    let deadline = Instant::now() + options.timeout;
    let mut parser = ReplyParser::new();
    let mut replies = Vec::new();
    let mut other_input = Vec::new();
    let mut buffer = [0u8; 256];
    while !replies.iter().any(ProbeReply::is_primary_attributes) {
        let Ok(read) = timeout_at(deadline, reader.read(&mut buffer)).await else {
            break;
        };
        let count = read?;
        if count == 0 {
            return Err(TerminalError::Disconnected);
        }
        parser.feed(&buffer[..count], &mut replies, &mut other_input);
    }
    parser.finish(&mut other_input);
    Ok(Detection {
        capabilities: Capabilities::from_replies(info, &replies),
        replies,
        other_input,
    })
}

#[cfg(test)]
mod tests {
    use tokio::io::AsyncWriteExt;

    use super::*;
    use crate::encoder::OutputCharset;
    use crate::input::{Key, KeyDecoder};

    fn term(term_type: &str) -> ConnectInfo {
        ConnectInfo {
            term_type: Some(term_type.to_owned()),
            ..ConnectInfo::default()
        }
    }

    async fn run(info: &ConnectInfo, answer: &[u8]) -> Detection {
        let (mut server, mut client) = tokio::io::duplex(4096);
        client.write_all(answer).await.unwrap();
        let (mut reader, mut writer) = tokio::io::split(&mut server);
        detect(&mut reader, &mut writer, info, &ProbeOptions::default())
            .await
            .unwrap()
    }

    // Representative replies for each terminal, built from the terminals'
    // published documentation and typical answers. Replace them with live
    // captures when the transports (M3-E02) can record real sessions.
    #[tokio::test(start_paused = true)]
    async fn terminal_profiles_produce_expected_capabilities() {
        let syncterm = run(
            &term("syncterm"),
            b"\x1b[25;80R\x1b[1;4R\x1b[<0;1;2;3;4;5;6;7c\x1b[=67;84;101;114;109;1;316c",
        )
        .await;
        let caps = &syncterm.capabilities;
        assert_eq!(caps.screen_size, Some((25, 80)));
        assert_eq!(caps.utf8, Some(false));
        assert_eq!(caps.colour_depth, ColourDepth::TrueColor);
        assert!(caps.ansi && caps.ice_colour && caps.font_selection && caps.ansi_music);
        assert!(!caps.window_title && !caps.hyperlinks && !caps.bracketed_paste);
        assert_eq!(caps.name.as_deref(), Some("CTerm 1.316"));

        let netrunner = run(&term("ansi"), b"\x1b[25;80R\x1b[1;4R").await;
        let caps = &netrunner.capabilities;
        assert_eq!(caps.video_mode(), VideoMode::Ansi);
        assert_eq!(caps.colour_depth, ColourDepth::Classic16);
        assert_eq!(caps.utf8, Some(false));
        assert!(!caps.window_title && !caps.ice_colour && caps.rip.is_none());

        let putty = run(
            &term("xterm"),
            b"\x1b[24;80R\x1b[1;2R\x1b[>0;136;0c\x1b[?6c",
        )
        .await;
        let caps = &putty.capabilities;
        assert_eq!(caps.utf8, Some(true));
        assert_eq!(caps.colour_depth, ColourDepth::Indexed256);
        assert!(caps.window_title && caps.bracketed_paste && !caps.hyperlinks);

        let xterm = run(
            &term("xterm-256color"),
            b"\x1b[50;132R\x1b[1;2R\x1b[>41;390;0c\x1bP>|XTerm(390)\x1b\\\x1b[?64;1;2;6;9;15;18;21;22c",
        )
        .await;
        let caps = &xterm.capabilities;
        assert_eq!(caps.screen_size, Some((50, 132)));
        assert_eq!(caps.colour_depth, ColourDepth::TrueColor);
        assert_eq!(caps.name.as_deref(), Some("XTerm(390)"));
        assert!(caps.window_title && caps.bracketed_paste && !caps.hyperlinks);

        let windows_terminal = run(
            &term("xterm-256color"),
            b"\x1b[30;120R\x1b[1;2R\x1b[>0;10;1c\x1b[?61;6;7;14;21;22;23;24;28;32;42c",
        )
        .await;
        let caps = &windows_terminal.capabilities;
        assert_eq!(caps.colour_depth, ColourDepth::Indexed256);
        assert_eq!(caps.utf8, Some(true));
        assert!(caps.window_title && caps.bracketed_paste);

        let rip = run(
            &ConnectInfo::default(),
            b"\x1b[25;80R\x1b[1;4RRIPSCRIP015400",
        )
        .await;
        let caps = &rip.capabilities;
        assert_eq!(caps.rip.as_deref(), Some("015400"));
        assert_eq!(caps.video_mode(), VideoMode::Ansi);

        for detection in [syncterm, netrunner, putty, xterm, windows_terminal, rip] {
            assert_eq!(detection.other_input, Vec::<u8>::new());
        }
    }

    #[tokio::test(start_paused = true)]
    async fn silent_terminals_cost_exactly_the_timeout() {
        let (mut server, _client) = tokio::io::duplex(4096);
        let (mut reader, mut writer) = tokio::io::split(&mut server);
        let options = ProbeOptions {
            timeout: Duration::from_millis(250),
            ..ProbeOptions::default()
        };
        let started = Instant::now();
        let detection = detect(&mut reader, &mut writer, &term("dumb"), &options)
            .await
            .unwrap();
        assert_eq!(started.elapsed(), Duration::from_millis(250));
        assert_eq!(detection.capabilities.video_mode(), VideoMode::Tty);
        assert_eq!(detection.replies, Vec::new());
    }

    #[tokio::test(start_paused = true)]
    async fn primary_attributes_end_the_wait() {
        let started = Instant::now();
        let detection = run(&ConnectInfo::default(), b"\x1b[?1;0c").await;
        assert_eq!(started.elapsed(), Duration::ZERO);
        assert!(detection.capabilities.ansi);
    }

    #[test]
    fn colorterm_and_window_size_come_from_the_transport() {
        let info = ConnectInfo {
            term_type: Some("xterm".to_owned()),
            colorterm: Some("truecolor".to_owned()),
            window_size: Some((40, 100)),
        };
        let caps = Capabilities::from_replies(
            &info,
            &[ProbeReply::CursorPosition {
                row: 24,
                column: 80,
            }],
        );
        assert_eq!(caps.colour_depth, ColourDepth::TrueColor);
        assert_eq!(caps.screen_size, Some((40, 100)));
    }

    #[tokio::test(start_paused = true)]
    async fn replies_never_reach_line_input() {
        // The caller types while the probes are answered, and the replies
        // arrive split across reads.
        let (mut server, mut client) = tokio::io::duplex(4096);
        let typing = tokio::spawn(async move {
            for chunk in [
                &b"h\x1b[25"[..],
                b";80Ri\x1b[1;4RR",
                b"IPSCRIP0154",
                b"00\x1b[A\x1bP>|Term\x1b",
                b"\\\r\x1b[?1;0c",
            ] {
                client.write_all(chunk).await.unwrap();
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            client
        });
        let (mut reader, mut writer) = tokio::io::split(&mut server);
        let detection = detect(
            &mut reader,
            &mut writer,
            &ConnectInfo::default(),
            &ProbeOptions::default(),
        )
        .await
        .unwrap();
        drop(typing.await.unwrap());
        assert_eq!(detection.replies.len(), 5);

        let mut decoder = KeyDecoder::new(OutputCharset::Cp437);
        let mut keys = Vec::new();
        decoder.feed(&detection.other_input, &mut keys);
        assert_eq!(
            keys,
            vec![Key::Char('h'), Key::Char('i'), Key::Up, Key::Enter]
        );
    }

    #[test]
    fn false_starts_are_passed_through() {
        let mut parser = ReplyParser::new();
        let mut replies = Vec::new();
        let mut other = Vec::new();
        parser.feed(b"RIPx R\x1b[2~\x1bOP\x1b[=1c", &mut replies, &mut other);
        parser.finish(&mut other);
        assert_eq!(replies, Vec::new());
        assert_eq!(other, b"RIPx R\x1b[2~\x1bOP\x1b[=1c");
    }

    #[test]
    fn probe_bytes_end_with_primary_attributes() {
        let bytes = ProbeOptions::default().probe_bytes();
        assert!(bytes.starts_with(b"\x1b[s\x1b[999;999H\x1b[6n\x1b[u"));
        assert!(bytes.ends_with(b"\x1b[c"));
        let plain = ProbeOptions {
            utf8: false,
            rip: false,
            ..ProbeOptions::default()
        }
        .probe_bytes();
        assert!(!plain.windows(3).any(|window| window == b"\x1b[!"));
    }
}
