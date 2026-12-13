//! The RLogin transport (RFC 1282).
//!
//! The client opens with `\0client-user\0server-user\0terminal/speed\0`.
//! The server answers with a single `\0`, then sends the urgent byte 0x80
//! to ask for window-size messages. From then on the client may send
//! `FF FF 's' 's'` followed by rows, columns, x pixels, and y pixels (each
//! a big-endian 16-bit number) in the data stream; these are removed and
//! reported as window changes.
//!
//! The user names are passed to the session as [`RemoteUser::RLogin`].
//! Whether they are trusted (`RLogin AutoLogin`) is decided there.

use std::net::SocketAddr;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::connection::{
    Connection, ConnectionInfo, Decoded, Decoder, RemoteUser, Transport, control, encode_plain,
    spawn_pump,
};

/// Longest accepted handshake field.
pub const MAX_FIELD: usize = 256;

/// Longest terminal type kept.
const MAX_TERM_TYPE: usize = 40;

const WINDOW_MAGIC: [u8; 4] = [0xFF, 0xFF, b's', b's'];
const WINDOW_MESSAGE: usize = 12;

/// The urgent byte that asks the client for window-size messages.
const URGENT_WINDOW: u8 = 0x80;

/// RLogin settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RloginOptions {
    /// How long the client has to send its handshake.
    pub handshake_timeout: Duration,
    /// How long to wait for the first window-size message before starting
    /// the session without one.
    pub window_wait: Duration,
}

impl Default for RloginOptions {
    fn default() -> Self {
        Self {
            handshake_timeout: Duration::from_secs(10),
            window_wait: Duration::from_millis(250),
        }
    }
}

/// The client's handshake.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handshake {
    /// The user name on the client machine.
    pub client_user: String,
    /// The user name requested on this system.
    pub server_user: String,
    /// The terminal type, without the speed.
    pub term_type: Option<String>,
}

/// Parses a complete handshake: the leading `\0` and the three
/// `\0`-terminated fields. Returns the handshake and the number of bytes
/// used, or `Ok(None)` if more input is needed.
///
/// # Errors
///
/// Returns an error if the handshake is malformed or a field is too long.
pub fn parse_handshake(input: &[u8]) -> std::io::Result<Option<(Handshake, usize)>> {
    let invalid = |message: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, message);
    let Some((&first, rest)) = input.split_first() else {
        return Ok(None);
    };
    if first != 0 {
        return Err(invalid("rlogin handshake does not start with NUL"));
    }
    let mut fields = Vec::with_capacity(3);
    let mut start = 0;
    for (index, &byte) in rest.iter().enumerate() {
        if byte == 0 {
            fields.push(&rest[start..index]);
            start = index + 1;
            if fields.len() == 3 {
                let [client, server, terminal] = [fields[0], fields[1], fields[2]];
                let terminal = clean(terminal.split(|&b| b == b'/').next().unwrap_or_default());
                let handshake = Handshake {
                    client_user: clean(client),
                    server_user: clean(server),
                    term_type: (!terminal.is_empty())
                        .then(|| terminal.chars().take(MAX_TERM_TYPE).collect()),
                };
                return Ok(Some((handshake, 1 + start)));
            }
        } else if index - start >= MAX_FIELD {
            return Err(invalid("rlogin handshake field too long"));
        }
    }
    Ok(None)
}

/// Keeps printable characters of a handshake field.
fn clean(field: &[u8]) -> String {
    String::from_utf8_lossy(field)
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Removes window-size messages from client data.
#[derive(Debug, Default)]
pub struct RloginDecoder {
    pending: Vec<u8>,
}

impl RloginDecoder {
    /// Decodes client data. Outside binary mode, window-size messages are
    /// removed and the last one is returned. In binary mode (file
    /// transfers) everything is data.
    pub fn decode(&mut self, input: &[u8], binary: bool, data: &mut Vec<u8>) -> Option<(u16, u16)> {
        let mut window = None;
        for &byte in input {
            if binary {
                data.append(&mut self.pending);
                data.push(byte);
                continue;
            }
            self.pending.push(byte);
            loop {
                let checked = self.pending.len().min(WINDOW_MAGIC.len());
                if self.pending[..checked] == WINDOW_MAGIC[..checked] {
                    break;
                }
                data.push(self.pending.remove(0));
                if self.pending.is_empty() {
                    break;
                }
            }
            if self.pending.len() == WINDOW_MESSAGE {
                let rows = u16::from_be_bytes([self.pending[4], self.pending[5]]);
                let columns = u16::from_be_bytes([self.pending[6], self.pending[7]]);
                self.pending.clear();
                if rows > 0 && columns > 0 {
                    window = Some((rows, columns));
                }
            }
        }
        window
    }
}

impl Decoder for RloginDecoder {
    fn decode(&mut self, input: &[u8], binary: bool, out: &mut Decoded) {
        if let Some(window) = Self::decode(self, input, binary, &mut out.data) {
            out.window = Some(window);
        }
    }
}

/// Reads an RLogin client's handshake and starts the connection's pump.
///
/// # Errors
///
/// Returns an error if the socket fails, the handshake is malformed, or
/// the client does not send it in time.
pub async fn accept(
    mut stream: TcpStream,
    peer: SocketAddr,
    options: &RloginOptions,
) -> std::io::Result<Connection> {
    let _ = stream.set_nodelay(true);
    let mut input = Vec::new();
    let mut buffer = [0; 1024];
    let deadline = tokio::time::Instant::now() + options.handshake_timeout;
    let (handshake, used) = loop {
        if let Some(parsed) = parse_handshake(&input)? {
            break parsed;
        }
        let count = tokio::time::timeout_at(deadline, stream.read(&mut buffer))
            .await
            .map_err(|_| std::io::Error::from(std::io::ErrorKind::TimedOut))??;
        if count == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        input.extend_from_slice(&buffer[..count]);
    };
    stream.write_all(&[0]).await?;
    if let Err(error) = socket2::SockRef::from(&stream).send_out_of_band(&[URGENT_WINDOW]) {
        tracing::debug!(%peer, %error, "cannot ask rlogin client for window size");
    }

    let mut decoder = RloginDecoder::default();
    let mut early = Vec::new();
    let mut window = decoder.decode(&input[used..], false, &mut early);
    let deadline = tokio::time::Instant::now() + options.window_wait;
    while window.is_none() {
        let Ok(read) = tokio::time::timeout_at(deadline, stream.read(&mut buffer)).await else {
            break;
        };
        let count = read?;
        if count == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        window = decoder.decode(&buffer[..count], false, &mut early);
    }

    let mut info = ConnectionInfo::new(Transport::RLogin, peer);
    info.term_type = handshake.term_type;
    info.remote_user = Some(RemoteUser::RLogin {
        client_user: handshake.client_user,
        server_user: handshake.server_user,
    });
    let (control, link) = control(window);
    let (read, write) = stream.into_split();
    let stream = spawn_pump(read, write, early, decoder, encode_plain, link);
    Ok(Connection {
        info,
        stream,
        control,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handshake_parsing() {
        assert_eq!(parse_handshake(b"").unwrap(), None);
        assert_eq!(parse_handshake(b"\0bob\0Bob\0ansi").unwrap(), None);
        let (handshake, used) = parse_handshake(b"\0bob\0Bob Smith\0ansi-bbs/38400\0rest")
            .unwrap()
            .unwrap();
        assert_eq!(used, 30);
        assert_eq!(
            handshake,
            Handshake {
                client_user: "bob".to_owned(),
                server_user: "Bob Smith".to_owned(),
                term_type: Some("ansi-bbs".to_owned()),
            }
        );
        let (handshake, _) = parse_handshake(b"\0\0\0\0").unwrap().unwrap();
        assert_eq!(handshake.term_type, None);
        assert!(parse_handshake(b"x").is_err());
        let mut long = vec![0];
        long.extend(std::iter::repeat_n(b'a', MAX_FIELD + 1));
        assert!(parse_handshake(&long).is_err());
    }

    #[test]
    fn window_messages_are_removed() {
        let mut decoder = RloginDecoder::default();
        let mut data = Vec::new();
        let message = [0xFF, 0xFF, b's', b's', 0, 25, 0, 80, 0, 0, 0, 0];
        let mut input = b"ab".to_vec();
        input.extend_from_slice(&message[..6]);
        assert_eq!(decoder.decode(&input, false, &mut data), None);
        let mut input = message[6..].to_vec();
        input.extend_from_slice(b"\xFF\xFFx\xFFsy");
        assert_eq!(decoder.decode(&input, false, &mut data), Some((25, 80)));
        assert_eq!(data, b"ab\xFF\xFFx\xFFsy");

        // Binary mode keeps everything.
        data.clear();
        assert_eq!(decoder.decode(&message, true, &mut data), None);
        assert_eq!(data, message);
    }
}
