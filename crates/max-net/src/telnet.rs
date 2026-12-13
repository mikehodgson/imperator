//! The Telnet transport (RFC 854 and the option RFCs).
//!
//! The server offers to echo and suppress go-ahead, asks for binary mode in
//! both directions, and asks the client for its window size (NAWS, RFC
//! 1073) and terminal type (TTYPE, RFC 1091). It waits a short time for the
//! answers; a client that does not negotiate at all (a raw TCP client) is
//! served anyway. IAC bytes are escaped in both directions, and outside
//! binary mode the end-of-line forms CR NUL and CR LF reach the session as
//! a single CR.

use std::net::SocketAddr;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::connection::{
    Connection, ConnectionInfo, Decoded, Decoder, Transport, control, spawn_pump,
};

/// Interpret as command.
pub const IAC: u8 = 255;
const DONT: u8 = 254;
const DO: u8 = 253;
const WONT: u8 = 252;
const WILL: u8 = 251;
const SB: u8 = 250;
const AYT: u8 = 246;
const SE: u8 = 240;

/// Telnet option numbers used by the server.
pub mod option {
    /// Binary transmission (RFC 856).
    pub const BINARY: u8 = 0;
    /// Echo (RFC 857).
    pub const ECHO: u8 = 1;
    /// Suppress go-ahead (RFC 858).
    pub const SGA: u8 = 3;
    /// Terminal type (RFC 1091).
    pub const TTYPE: u8 = 24;
    /// Negotiate about window size (RFC 1073).
    pub const NAWS: u8 = 31;
}

const TTYPE_IS: u8 = 0;
const TTYPE_SEND: u8 = 1;

/// Longest subnegotiation kept; the rest is ignored.
const MAX_SUBNEGOTIATION: usize = 256;

/// Longest terminal type kept.
const MAX_TERM_TYPE: usize = 40;

/// Options the server is willing to perform itself.
const LOCAL_OPTIONS: [u8; 3] = [option::BINARY, option::ECHO, option::SGA];

/// Options the server accepts from the client.
const REMOTE_OPTIONS: [u8; 4] = [option::BINARY, option::SGA, option::TTYPE, option::NAWS];

/// Default time to wait for a client's answers.
pub const DEFAULT_NEGOTIATION_TIMEOUT: Duration = Duration::from_secs(1);

/// Telnet settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelnetOptions {
    /// How long to wait for the client's answers before starting the
    /// session anyway.
    pub negotiation_timeout: Duration,
}

impl Default for TelnetOptions {
    fn default() -> Self {
        Self {
            negotiation_timeout: DEFAULT_NEGOTIATION_TIMEOUT,
        }
    }
}

/// Something the client told the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TelnetEvent {
    /// The window size as (rows, columns).
    WindowSize(u16, u16),
    /// The terminal type.
    TerminalType(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Data,
    Iac,
    Verb(u8),
    Subnegotiation,
    SubnegotiationIac,
}

#[derive(Debug, Clone, Copy, Default)]
struct OptionState {
    enabled: bool,
    pending: bool,
}

/// The Telnet protocol state machine, independent of any socket.
#[derive(Debug)]
#[allow(clippy::struct_excessive_bools)] // Independent protocol flags.
pub struct TelnetCodec {
    state: State,
    local: [OptionState; 256],
    remote: [OptionState; 256],
    subnegotiation: Vec<u8>,
    after_cr: bool,
    negotiated: bool,
    awaiting_term_type: bool,
    awaiting_window: bool,
}

impl Default for TelnetCodec {
    fn default() -> Self {
        Self::new()
    }
}

impl TelnetCodec {
    /// A codec with every option off.
    #[must_use]
    pub fn new() -> Self {
        Self {
            state: State::Data,
            local: [OptionState::default(); 256],
            remote: [OptionState::default(); 256],
            subnegotiation: Vec::new(),
            after_cr: false,
            negotiated: false,
            awaiting_term_type: false,
            awaiting_window: false,
        }
    }

    /// The server's opening requests.
    pub fn start(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        for code in [option::ECHO, option::SGA, option::BINARY] {
            self.local[usize::from(code)].pending = true;
            out.extend_from_slice(&[IAC, WILL, code]);
        }
        for code in [option::SGA, option::BINARY, option::NAWS, option::TTYPE] {
            self.remote[usize::from(code)].pending = true;
            out.extend_from_slice(&[IAC, DO, code]);
        }
        out
    }

    /// Whether the client has sent any Telnet command.
    #[must_use]
    pub const fn negotiated(&self) -> bool {
        self.negotiated
    }

    /// Whether every request has been answered, and the terminal type and
    /// window size have arrived if the client agreed to send them.
    #[must_use]
    pub fn settled(&self) -> bool {
        let pending = self
            .local
            .iter()
            .chain(self.remote.iter())
            .any(|option| option.pending);
        !pending && !self.awaiting_term_type && !self.awaiting_window
    }

    /// Whether the server performs `code`.
    #[must_use]
    pub fn local_enabled(&self, code: u8) -> bool {
        self.local[usize::from(code)].enabled
    }

    /// Whether the client performs `code`.
    #[must_use]
    pub fn remote_enabled(&self, code: u8) -> bool {
        self.remote[usize::from(code)].enabled
    }

    /// Decodes input from the client. Data goes to `data`, protocol
    /// replies to `replies`, and option results to `events`. Unless
    /// `binary` is set, CR NUL and CR LF become a single CR.
    pub fn decode(
        &mut self,
        input: &[u8],
        binary: bool,
        data: &mut Vec<u8>,
        replies: &mut Vec<u8>,
        events: &mut Vec<TelnetEvent>,
    ) {
        for &byte in input {
            match self.state {
                State::Data => {
                    if byte == IAC {
                        self.state = State::Iac;
                    } else {
                        self.data(byte, binary, data);
                    }
                }
                State::Iac => {
                    self.negotiated = true;
                    self.state = State::Data;
                    match byte {
                        IAC => self.data(IAC, binary, data),
                        WILL | WONT | DO | DONT => self.state = State::Verb(byte),
                        SB => {
                            self.subnegotiation.clear();
                            self.state = State::Subnegotiation;
                        }
                        AYT => replies.extend_from_slice(b"\r\n[Yes]\r\n"),
                        _ => {}
                    }
                }
                State::Verb(verb) => {
                    self.state = State::Data;
                    self.option(verb, byte, replies);
                }
                State::Subnegotiation => {
                    if byte == IAC {
                        self.state = State::SubnegotiationIac;
                    } else {
                        self.push_subnegotiation(byte);
                    }
                }
                State::SubnegotiationIac => match byte {
                    SE => {
                        self.state = State::Data;
                        self.subnegotiation_done(events);
                    }
                    IAC => {
                        self.push_subnegotiation(IAC);
                        self.state = State::Subnegotiation;
                    }
                    _ => self.state = State::Subnegotiation,
                },
            }
        }
    }

    fn data(&mut self, byte: u8, binary: bool, data: &mut Vec<u8>) {
        if binary {
            self.after_cr = false;
            data.push(byte);
            return;
        }
        let skip = self.after_cr && (byte == 0 || byte == b'\n');
        self.after_cr = byte == b'\r';
        if !skip {
            data.push(byte);
        }
    }

    fn push_subnegotiation(&mut self, byte: u8) {
        if self.subnegotiation.len() < MAX_SUBNEGOTIATION {
            self.subnegotiation.push(byte);
        }
    }

    fn option(&mut self, verb: u8, code: u8, replies: &mut Vec<u8>) {
        let index = usize::from(code);
        match verb {
            DO | DONT => {
                let wanted = verb == DO;
                let state = &mut self.local[index];
                let supported = LOCAL_OPTIONS.contains(&code);
                if wanted && !supported {
                    replies.extend_from_slice(&[IAC, WONT, code]);
                } else if state.enabled != wanted || state.pending {
                    let answer = !state.pending;
                    state.enabled = wanted;
                    state.pending = false;
                    if answer {
                        replies.extend_from_slice(&[IAC, if wanted { WILL } else { WONT }, code]);
                    }
                }
            }
            _ => {
                let wanted = verb == WILL;
                let supported = REMOTE_OPTIONS.contains(&code);
                if wanted && !supported {
                    replies.extend_from_slice(&[IAC, DONT, code]);
                    return;
                }
                let state = &mut self.remote[index];
                if state.enabled == wanted && !state.pending {
                    return;
                }
                let answer = !state.pending;
                state.enabled = wanted;
                state.pending = false;
                if answer {
                    replies.extend_from_slice(&[IAC, if wanted { DO } else { DONT }, code]);
                }
                match (code, wanted) {
                    (option::TTYPE, true) => {
                        replies.extend_from_slice(&[IAC, SB, option::TTYPE, TTYPE_SEND, IAC, SE]);
                        self.awaiting_term_type = true;
                    }
                    (option::TTYPE, false) => self.awaiting_term_type = false,
                    (option::NAWS, true) => self.awaiting_window = true,
                    (option::NAWS, false) => self.awaiting_window = false,
                    _ => {}
                }
            }
        }
    }

    fn subnegotiation_done(&mut self, events: &mut Vec<TelnetEvent>) {
        match self.subnegotiation.as_slice() {
            [option::NAWS, columns_high, columns_low, rows_high, rows_low] => {
                self.awaiting_window = false;
                let columns = u16::from_be_bytes([*columns_high, *columns_low]);
                let rows = u16::from_be_bytes([*rows_high, *rows_low]);
                if rows > 0 && columns > 0 {
                    events.push(TelnetEvent::WindowSize(rows, columns));
                }
            }
            [option::TTYPE, TTYPE_IS, name @ ..] => {
                self.awaiting_term_type = false;
                let name: String = name
                    .iter()
                    .filter(|byte| byte.is_ascii_graphic())
                    .take(MAX_TERM_TYPE)
                    .map(|&byte| char::from(byte))
                    .collect();
                if !name.is_empty() {
                    events.push(TelnetEvent::TerminalType(name));
                }
            }
            _ => {}
        }
    }
}

/// Escapes IAC bytes in session output.
pub fn encode(data: &[u8], out: &mut Vec<u8>) {
    for &byte in data {
        out.push(byte);
        if byte == IAC {
            out.push(IAC);
        }
    }
}

struct TelnetDecoder {
    codec: TelnetCodec,
    events: Vec<TelnetEvent>,
}

impl Decoder for TelnetDecoder {
    fn decode(&mut self, input: &[u8], binary: bool, out: &mut Decoded) {
        self.events.clear();
        self.codec.decode(
            input,
            binary,
            &mut out.data,
            &mut out.replies,
            &mut self.events,
        );
        for event in &self.events {
            if let TelnetEvent::WindowSize(rows, columns) = event {
                out.window = Some((*rows, *columns));
            }
        }
    }
}

/// Negotiates with a Telnet caller and starts the connection's pump.
///
/// # Errors
///
/// Returns an error if the socket fails during negotiation.
pub async fn accept(
    stream: TcpStream,
    peer: SocketAddr,
    options: &TelnetOptions,
) -> std::io::Result<Connection> {
    let _ = stream.set_nodelay(true);
    let (mut read, mut write) = stream.into_split();
    let mut codec = TelnetCodec::new();
    write.write_all(&codec.start()).await?;

    let mut info = ConnectionInfo::new(Transport::Telnet, peer);
    let mut window = None;
    let mut early = Vec::new();
    let mut replies = Vec::new();
    let mut events = Vec::new();
    let mut buffer = [0; 1024];
    let deadline = tokio::time::Instant::now() + options.negotiation_timeout;
    while !codec.settled() {
        let Ok(read) = tokio::time::timeout_at(deadline, read.read(&mut buffer)).await else {
            break;
        };
        let count = read?;
        if count == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        replies.clear();
        codec.decode(
            &buffer[..count],
            false,
            &mut early,
            &mut replies,
            &mut events,
        );
        write.write_all(&replies).await?;
    }
    for event in events {
        match event {
            TelnetEvent::WindowSize(rows, columns) => window = Some((rows, columns)),
            TelnetEvent::TerminalType(name) => info.term_type = Some(name),
        }
    }
    if !codec.negotiated() {
        tracing::debug!(%peer, "telnet client did not negotiate");
    }

    let (control, link) = control(window);
    let decoder = TelnetDecoder {
        codec,
        events: Vec::new(),
    };
    let stream = spawn_pump(read, write, early, decoder, encode, link);
    Ok(Connection {
        info,
        stream,
        control,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(codec: &mut TelnetCodec, input: &[u8]) -> (Vec<u8>, Vec<u8>, Vec<TelnetEvent>) {
        let (mut data, mut replies, mut events) = (Vec::new(), Vec::new(), Vec::new());
        codec.decode(input, false, &mut data, &mut replies, &mut events);
        (data, replies, events)
    }

    #[test]
    fn full_negotiation_settles() {
        let mut codec = TelnetCodec::new();
        let offers = codec.start();
        assert_eq!(
            offers,
            [
                IAC, WILL, 1, IAC, WILL, 3, IAC, WILL, 0, IAC, DO, 3, IAC, DO, 0, IAC, DO, 31, IAC,
                DO, 24
            ]
        );
        let answers = [
            IAC, DO, 1, IAC, DO, 3, IAC, DO, 0, IAC, WILL, 3, IAC, WILL, 0, IAC, WILL, 31, IAC,
            WILL, 24,
        ];
        let (data, replies, events) = decode(&mut codec, &answers);
        assert_eq!(data, Vec::new());
        // Acknowledgements need no reply; TTYPE agreement asks for the type.
        assert_eq!(replies, [IAC, SB, 24, TTYPE_SEND, IAC, SE]);
        assert_eq!(events, Vec::new());
        assert!(!codec.settled());

        let mut sub = vec![IAC, SB, 31, 0, 80, 0, 25, IAC, SE];
        sub.extend_from_slice(&[IAC, SB, 24, 0]);
        sub.extend_from_slice(b"ANSI-BBS");
        sub.extend_from_slice(&[IAC, SE]);
        let (_, replies, events) = decode(&mut codec, &sub);
        assert_eq!(replies, Vec::new());
        assert_eq!(
            events,
            [
                TelnetEvent::WindowSize(25, 80),
                TelnetEvent::TerminalType("ANSI-BBS".to_owned())
            ]
        );
        assert!(codec.settled());
        assert!(codec.local_enabled(option::ECHO));
        assert!(codec.remote_enabled(option::BINARY));
    }

    #[test]
    fn refusals_and_unsupported_options() {
        let mut codec = TelnetCodec::new();
        codec.start();
        let (_, replies, _) = decode(
            &mut codec,
            &[
                IAC, DONT, 1, IAC, DO, 3, IAC, DO, 0, IAC, WONT, 3, IAC, WONT, 0, IAC, WONT, 31,
                IAC, WONT, 24,
            ],
        );
        assert_eq!(replies, Vec::new());
        assert!(codec.settled());
        assert!(!codec.local_enabled(option::ECHO));

        // Unsupported requests are refused; a repeated request is ignored.
        let (_, replies, _) = decode(&mut codec, &[IAC, DO, 5, IAC, WILL, 32, IAC, DO, 3]);
        assert_eq!(replies, [IAC, WONT, 5, IAC, DONT, 32]);

        // A client-initiated change is answered.
        let (_, replies, _) = decode(&mut codec, &[IAC, WILL, 31]);
        assert_eq!(replies, [IAC, DO, 31]);
    }

    #[test]
    fn iac_escaping_and_line_ends() {
        let mut codec = TelnetCodec::new();
        let (data, _, _) = decode(&mut codec, b"a\xff\xffb\r\0c\r\nd\re");
        assert_eq!(data, b"a\xffb\rc\rd\re");
        assert!(codec.negotiated());

        // State carries across reads, including a CR at the end of one.
        let (data, _, _) = decode(&mut codec, b"x\r");
        assert_eq!(data, b"x\r");
        let (data, _, _) = decode(&mut codec, b"\ny\xff");
        assert_eq!(data, b"y");
        let (data, _, _) = decode(&mut codec, b"\xffz");
        assert_eq!(data, b"\xffz");

        let mut out = Vec::new();
        encode(b"a\xffb", &mut out);
        assert_eq!(out, b"a\xff\xffb");
    }

    #[test]
    fn binary_mode_passes_line_ends() {
        let mut codec = TelnetCodec::new();
        let (mut data, mut replies, mut events) = (Vec::new(), Vec::new(), Vec::new());
        codec.decode(
            b"\r\0\r\n\xff\xff",
            true,
            &mut data,
            &mut replies,
            &mut events,
        );
        assert_eq!(data, b"\r\0\r\n\xff");
    }

    #[test]
    fn subnegotiation_escapes_and_limits() {
        let mut codec = TelnetCodec::new();
        let (_, _, events) = decode(&mut codec, &[IAC, SB, 31, 0, IAC, IAC, 0, 24, IAC, SE]);
        assert_eq!(events, [TelnetEvent::WindowSize(24, 255)]);
        let mut long = vec![IAC, SB, 24, 0];
        long.extend(std::iter::repeat_n(b'x', 1000));
        long.extend_from_slice(&[IAC, SE, b'!']);
        let (data, _, events) = decode(&mut codec, &long);
        assert_eq!(data, b"!");
        assert_eq!(
            events,
            [TelnetEvent::TerminalType("x".repeat(MAX_TERM_TYPE))]
        );
        let (_, replies, _) = decode(&mut codec, &[IAC, AYT]);
        assert_eq!(replies, b"\r\n[Yes]\r\n");
    }
}
