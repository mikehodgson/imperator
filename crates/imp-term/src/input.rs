//! Keyboard input decoding.
//!
//! [`KeyDecoder`] turns the raw bytes sent by a terminal into [`Key`] values.
//! It understands the ANSI/VT sequences sent by PuTTY, xterm, Windows Terminal,
//! SyncTERM, and NetRunner, swallows the LF or NUL that telnet clients send
//! after CR, and assembles UTF-8 or CP437 characters. [`KeyReader`] adds the
//! escape timeout on top of an asynchronous byte source.

use std::time::Duration;

use imp_core::charset::{Charset, ControlMode};
use tokio::io::{AsyncRead, AsyncReadExt, BufReader};

use crate::encoder::{OutputCharset, TerminalError};

/// Longest CSI parameter string accepted before a sequence is discarded.
const MAX_SEQUENCE_LEN: usize = 16;

/// A decoded key press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// A printable character.
    Char(char),
    /// Enter or Return.
    Enter,
    /// Backspace (delete the character before the cursor).
    Backspace,
    /// Delete (delete the character under the cursor).
    Delete,
    /// Tab.
    Tab,
    /// Shift-Tab.
    BackTab,
    /// A lone Escape key.
    Escape,
    /// Cursor up.
    Up,
    /// Cursor down.
    Down,
    /// Cursor left.
    Left,
    /// Cursor right.
    Right,
    /// Home.
    Home,
    /// End.
    End,
    /// Insert.
    Insert,
    /// Page Up.
    PageUp,
    /// Page Down.
    PageDown,
    /// Function key F1–F12.
    Function(u8),
    /// Any other control byte (for example `0x03` for Ctrl-C).
    Control(u8),
    /// Start of a bracketed paste.
    PasteStart,
    /// End of a bracketed paste.
    PasteEnd,
}

/// What the terminal means when it sends DEL (`0x7f`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DelKey {
    /// DEL is the backspace key (PuTTY, xterm, most Unix terminals).
    #[default]
    Backspace,
    /// DEL is the delete key (SyncTERM, `NetRunner`, and other CP437 clients).
    Delete,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum State {
    Ground,
    Escape,
    Csi(Vec<u8>),
    CsiBracket,
    Ss3,
    Discard,
    Utf8 { needed: usize, bytes: Vec<u8> },
}

/// Incremental key decoder.
#[derive(Debug, Clone)]
pub struct KeyDecoder {
    charset: OutputCharset,
    del_key: DelKey,
    state: State,
    after_cr: bool,
}

impl KeyDecoder {
    /// Creates a decoder for the session charset.
    #[must_use]
    pub const fn new(charset: OutputCharset) -> Self {
        Self {
            charset,
            del_key: DelKey::Backspace,
            state: State::Ground,
            after_cr: false,
        }
    }

    /// Selects how DEL (`0x7f`) is interpreted.
    #[must_use]
    pub const fn with_del_key(mut self, del_key: DelKey) -> Self {
        self.del_key = del_key;
        self
    }

    /// Returns whether a partial sequence is waiting for more bytes.
    ///
    /// When this is true after a read, the caller should wait for the escape
    /// timeout and then call [`KeyDecoder::timeout`].
    #[must_use]
    pub fn is_pending(&self) -> bool {
        self.state != State::Ground
    }

    /// Resolves a partial sequence after the escape timeout.
    pub fn timeout(&mut self, keys: &mut Vec<Key>) {
        match std::mem::replace(&mut self.state, State::Ground) {
            State::Ground | State::Discard | State::Utf8 { .. } => {}
            State::Escape => keys.push(Key::Escape),
            State::Csi(_) | State::CsiBracket => {
                keys.push(Key::Escape);
                keys.push(Key::Char('['));
            }
            State::Ss3 => {
                keys.push(Key::Escape);
                keys.push(Key::Char('O'));
            }
        }
    }

    /// Decodes `bytes`, appending complete keys to `keys`.
    pub fn feed(&mut self, bytes: &[u8], keys: &mut Vec<Key>) {
        for &byte in bytes {
            self.feed_byte(byte, keys);
        }
    }

    fn feed_byte(&mut self, byte: u8, keys: &mut Vec<Key>) {
        let after_cr = std::mem::take(&mut self.after_cr);
        match std::mem::replace(&mut self.state, State::Ground) {
            State::Ground => self.ground(byte, after_cr, keys),
            State::Escape => match byte {
                b'[' => self.state = State::Csi(Vec::new()),
                b'O' => self.state = State::Ss3,
                0x1b => {
                    keys.push(Key::Escape);
                    self.state = State::Escape;
                }
                _ => {
                    keys.push(Key::Escape);
                    self.ground(byte, false, keys);
                }
            },
            State::Csi(mut params) => match byte {
                b'[' if params.is_empty() => self.state = State::CsiBracket,
                0x20..=0x3f if params.len() < MAX_SEQUENCE_LEN => {
                    params.push(byte);
                    self.state = State::Csi(params);
                }
                0x20..=0x3f => self.state = State::Discard,
                0x40..=0x7e => keys.extend(csi_key(&params, byte)),
                _ => {}
            },
            State::Discard => {
                if !(0x40..=0x7e).contains(&byte) {
                    self.state = State::Discard;
                }
            }
            State::CsiBracket => {
                if let b'A'..=b'E' = byte {
                    keys.push(Key::Function(byte - b'A' + 1));
                }
            }
            State::Ss3 => keys.extend(match byte {
                b'P'..=b'S' => Some(Key::Function(byte - b'P' + 1)),
                b'M' => Some(Key::Enter),
                _ => cursor_key(byte),
            }),
            State::Utf8 { needed, mut bytes } => {
                if byte & 0xc0 == 0x80 {
                    bytes.push(byte);
                    if bytes.len() == needed {
                        if let Some(character) = std::str::from_utf8(&bytes)
                            .ok()
                            .and_then(|s| s.chars().next())
                        {
                            keys.push(Key::Char(character));
                        }
                    } else {
                        self.state = State::Utf8 { needed, bytes };
                    }
                } else {
                    self.ground(byte, false, keys);
                }
            }
        }
    }

    fn ground(&mut self, byte: u8, after_cr: bool, keys: &mut Vec<Key>) {
        match byte {
            0x1b => self.state = State::Escape,
            b'\r' => {
                keys.push(Key::Enter);
                self.after_cr = true;
            }
            b'\n' | 0x00 if after_cr => {}
            b'\n' => keys.push(Key::Enter),
            0x00 => {}
            0x08 => keys.push(Key::Backspace),
            0x7f => keys.push(match self.del_key {
                DelKey::Backspace => Key::Backspace,
                DelKey::Delete => Key::Delete,
            }),
            b'\t' => keys.push(Key::Tab),
            0x01..=0x1f => keys.push(Key::Control(byte)),
            0x20..=0x7e => keys.push(Key::Char(char::from(byte))),
            0x80..=0xff => match self.charset {
                OutputCharset::Cp437 => {
                    if let Some(character) = Charset::Cp437
                        .decode(&[byte], ControlMode::Text)
                        .ok()
                        .and_then(|s| s.chars().next())
                    {
                        keys.push(Key::Char(character));
                    }
                }
                OutputCharset::Utf8 => {
                    let needed = match byte {
                        0xc2..=0xdf => 2,
                        0xe0..=0xef => 3,
                        0xf0..=0xf4 => 4,
                        _ => return,
                    };
                    self.state = State::Utf8 {
                        needed,
                        bytes: vec![byte],
                    };
                }
            },
        }
    }
}

fn cursor_key(byte: u8) -> Option<Key> {
    match byte {
        b'A' => Some(Key::Up),
        b'B' => Some(Key::Down),
        b'C' => Some(Key::Right),
        b'D' => Some(Key::Left),
        b'H' => Some(Key::Home),
        b'F' => Some(Key::End),
        _ => None,
    }
}

fn csi_key(params: &[u8], final_byte: u8) -> Option<Key> {
    // Private-marker sequences (for example device reports) are not keys.
    if params
        .first()
        .is_some_and(|byte| matches!(byte, b'<' | b'=' | b'>' | b'?'))
    {
        return None;
    }
    let first = std::str::from_utf8(params)
        .ok()
        .and_then(|text| text.split(';').next())
        .and_then(|text| text.parse::<u16>().ok());
    match final_byte {
        b'~' => match first? {
            1 | 7 => Some(Key::Home),
            2 => Some(Key::Insert),
            3 => Some(Key::Delete),
            4 | 8 => Some(Key::End),
            5 => Some(Key::PageUp),
            6 => Some(Key::PageDown),
            code @ 11..=15 => function_key(code - 10),
            code @ 17..=21 => function_key(code - 11),
            code @ 23..=24 => function_key(code - 12),
            200 => Some(Key::PasteStart),
            201 => Some(Key::PasteEnd),
            _ => None,
        },
        // ANSI-BBS terminals (SyncTERM, NetRunner) send `ESC[K` for End and
        // `ESC[@` for Insert, and `ESC[V`/`ESC[U` for Page Up/Down.
        b'K' => Some(Key::End),
        b'@' => Some(Key::Insert),
        b'V' => Some(Key::PageUp),
        b'U' => Some(Key::PageDown),
        b'Z' => Some(Key::BackTab),
        b'P'..=b'S' if first.is_none_or(|value| value == 1) => {
            Some(Key::Function(final_byte - b'P' + 1))
        }
        _ => cursor_key(final_byte),
    }
}

fn function_key(number: u16) -> Option<Key> {
    u8::try_from(number).ok().map(Key::Function)
}

/// Reads keys from an asynchronous byte source with an escape timeout.
pub struct KeyReader<R> {
    source: BufReader<R>,
    decoder: KeyDecoder,
    queue: std::collections::VecDeque<Key>,
    escape_timeout: Duration,
}

/// Default time to wait for the rest of an escape sequence.
pub const DEFAULT_ESCAPE_TIMEOUT: Duration = Duration::from_millis(300);

impl<R> KeyReader<R>
where
    R: AsyncRead + Unpin,
{
    /// Creates a reader using `decoder` and the default escape timeout.
    #[must_use]
    pub fn new(source: R, decoder: KeyDecoder) -> Self {
        Self {
            source: BufReader::with_capacity(256, source),
            decoder,
            queue: std::collections::VecDeque::new(),
            escape_timeout: DEFAULT_ESCAPE_TIMEOUT,
        }
    }

    /// Changes the escape timeout.
    #[must_use]
    pub const fn with_escape_timeout(mut self, timeout: Duration) -> Self {
        self.escape_timeout = timeout;
        self
    }

    /// Queues keys to be returned before any further input is read.
    pub fn push_front(&mut self, keys: impl IntoIterator<Item = Key>) {
        let mut keys: Vec<Key> = keys.into_iter().collect();
        while let Some(key) = keys.pop() {
            self.queue.push_front(key);
        }
    }

    /// Changes decoding for subsequent input after a completed line.
    pub const fn set_charset(&mut self, charset: OutputCharset) {
        self.decoder.charset = charset;
    }

    /// Borrows the undecoded stream for a binary operation. Pending decoded
    /// keystrokes are discarded; unread bytes stay buffered across the borrow.
    pub fn raw_input(&mut self) -> &mut BufReader<R> {
        self.queue.clear();
        self.decoder.state = State::Ground;
        self.decoder.after_cr = false;
        &mut self.source
    }

    /// Returns the next key.
    ///
    /// # Errors
    ///
    /// Returns [`TerminalError::Disconnected`] at end of input, or an I/O
    /// error from the source.
    pub async fn read_key(&mut self) -> Result<Key, TerminalError> {
        let mut byte = [0];
        loop {
            if let Some(key) = self.queue.pop_front() {
                return Ok(key);
            }
            let read = if self.decoder.is_pending() {
                let waited =
                    tokio::time::timeout(self.escape_timeout, self.source.read(&mut byte)).await;
                if let Ok(result) = waited {
                    result?
                } else {
                    let mut keys = Vec::new();
                    self.decoder.timeout(&mut keys);
                    self.queue.extend(keys);
                    continue;
                }
            } else {
                self.source.read(&mut byte).await?
            };
            if read == 0 {
                let mut keys = Vec::new();
                self.decoder.timeout(&mut keys);
                if keys.is_empty() {
                    return Err(TerminalError::Disconnected);
                }
                self.queue.extend(keys);
                continue;
            }
            let mut keys = Vec::new();
            self.decoder.feed_byte(byte[0], &mut keys);
            self.queue.extend(keys);
        }
    }

    /// Returns the underlying byte source, discarding buffered input.
    pub fn into_inner(self) -> R {
        self.source.into_inner()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn raw_input_can_take_over_after_the_command_key() {
        let mut reader =
            KeyReader::new(&b"u\x00\xffnext"[..], KeyDecoder::new(OutputCharset::Utf8));
        assert_eq!(reader.read_key().await.unwrap(), Key::Char('u'));
        let mut protocol = [0; 2];
        reader.raw_input().read_exact(&mut protocol).await.unwrap();
        assert_eq!(protocol, [0, 255]);
        assert_eq!(reader.read_key().await.unwrap(), Key::Char('n'));
    }

    fn decode(bytes: &[u8]) -> Vec<Key> {
        let mut decoder = KeyDecoder::new(OutputCharset::Utf8);
        let mut keys = Vec::new();
        decoder.feed(bytes, &mut keys);
        decoder.timeout(&mut keys);
        keys
    }

    #[test]
    fn decodes_putty_sequences() {
        assert_eq!(
            decode(b"\x1b[A\x1b[B\x1b[C\x1b[D\x1b[1~\x1b[4~\x1b[2~\x1b[3~\x1b[5~\x1b[6~"),
            vec![
                Key::Up,
                Key::Down,
                Key::Right,
                Key::Left,
                Key::Home,
                Key::End,
                Key::Insert,
                Key::Delete,
                Key::PageUp,
                Key::PageDown,
            ]
        );
        assert_eq!(
            decode(b"\x1b[11~\x1b[15~\x1b[17~\x1b[24~\x1b[[A\x1b[[E\x7f"),
            vec![
                Key::Function(1),
                Key::Function(5),
                Key::Function(6),
                Key::Function(12),
                Key::Function(1),
                Key::Function(5),
                Key::Backspace,
            ]
        );
    }

    #[test]
    fn decodes_xterm_sequences() {
        assert_eq!(
            decode(b"\x1bOA\x1bOH\x1bOF\x1bOP\x1bOS\x1b[H\x1b[F\x1b[1;5C\x1b[1;2P\x1b[Z"),
            vec![
                Key::Up,
                Key::Home,
                Key::End,
                Key::Function(1),
                Key::Function(4),
                Key::Home,
                Key::End,
                Key::Right,
                Key::Function(1),
                Key::BackTab,
            ]
        );
    }

    #[test]
    fn decodes_syncterm_and_netrunner_sequences() {
        let mut decoder = KeyDecoder::new(OutputCharset::Cp437).with_del_key(DelKey::Delete);
        let mut keys = Vec::new();
        decoder.feed(b"\x1b[H\x1b[K\x1b[@\x1b[V\x1b[U\x7f\x08\x82", &mut keys);
        assert_eq!(
            keys,
            vec![
                Key::Home,
                Key::End,
                Key::Insert,
                Key::PageUp,
                Key::PageDown,
                Key::Delete,
                Key::Backspace,
                Key::Char('é'),
            ]
        );
    }

    #[test]
    fn swallows_lf_or_nul_after_cr() {
        assert_eq!(
            decode(b"a\r\nb\r\0c\nd\r\r"),
            vec![
                Key::Char('a'),
                Key::Enter,
                Key::Char('b'),
                Key::Enter,
                Key::Char('c'),
                Key::Enter,
                Key::Char('d'),
                Key::Enter,
                Key::Enter,
            ]
        );
    }

    #[test]
    fn lone_escape_resolves_on_timeout() {
        let mut decoder = KeyDecoder::new(OutputCharset::Utf8);
        let mut keys = Vec::new();
        decoder.feed(b"\x1b", &mut keys);
        assert!(decoder.is_pending());
        assert_eq!(keys, Vec::<Key>::new());
        decoder.timeout(&mut keys);
        assert_eq!(keys, vec![Key::Escape]);
        assert_eq!(decode(b"\x1bx"), vec![Key::Escape, Key::Char('x')]);
    }

    #[test]
    fn decodes_utf8_controls_paste_and_ignores_reports() {
        assert_eq!(
            decode("é€\x03\x1b[200~x\x1b[201~\x1b[?1;2c\x1b[12;40R".as_bytes()),
            vec![
                Key::Char('é'),
                Key::Char('€'),
                Key::Control(3),
                Key::PasteStart,
                Key::Char('x'),
                Key::PasteEnd,
            ]
        );
    }

    #[test]
    fn overlong_sequences_are_discarded() {
        let mut input = b"\x1b[".to_vec();
        input.extend([b'1'; 64]);
        input.extend_from_slice(b"~z");
        assert_eq!(decode(&input), vec![Key::Char('z')]);
    }

    #[tokio::test]
    async fn reader_applies_escape_timeout() {
        let (mut client, server) = tokio::io::duplex(64);
        let mut reader = KeyReader::new(server, KeyDecoder::new(OutputCharset::Utf8))
            .with_escape_timeout(Duration::from_millis(20));
        tokio::io::AsyncWriteExt::write_all(&mut client, b"\x1b")
            .await
            .unwrap();
        assert_eq!(reader.read_key().await.unwrap(), Key::Escape);
        tokio::io::AsyncWriteExt::write_all(&mut client, b"\x1b[A")
            .await
            .unwrap();
        assert_eq!(reader.read_key().await.unwrap(), Key::Up);
        drop(client);
        assert!(matches!(
            reader.read_key().await,
            Err(TerminalError::Disconnected)
        ));
    }
}
