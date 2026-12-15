//! Minimal Telnet data framing for bridged external programs.
//!
//! Only the data path matters here: `IAC IAC` carries a literal `0xFF`, and every other
//! command (`IAC <cmd>`, option negotiation, and `IAC SB ... IAC SE` subnegotiation) is
//! dropped. Option negotiation itself belongs to the session layer.

/// Telnet "interpret as command" byte.
pub const IAC: u8 = 0xff;
const SE: u8 = 240;
const SB: u8 = 250;
const WILL: u8 = 251;
const DONT: u8 = 254;

/// Appends `data` to `out`, doubling every `0xFF` so it survives a Telnet stream.
pub fn escape(data: &[u8], out: &mut Vec<u8>) {
    for &byte in data {
        out.push(byte);
        if byte == IAC {
            out.push(IAC);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum State {
    #[default]
    Data,
    Command,
    Option,
    Subnegotiation,
    SubnegotiationCommand,
}

/// Strips Telnet commands from a byte stream, keeping state across reads.
#[derive(Debug, Clone, Default)]
pub struct TelnetDecoder {
    state: State,
}

impl TelnetDecoder {
    /// Creates a decoder in the data state.
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends the data bytes in `input` to `out`.
    pub fn decode(&mut self, input: &[u8], out: &mut Vec<u8>) {
        for &byte in input {
            self.state = match (self.state, byte) {
                (State::Data, IAC) => State::Command,
                (State::Data, _) => {
                    out.push(byte);
                    State::Data
                }
                (State::Command, IAC) => {
                    out.push(IAC);
                    State::Data
                }
                (State::Command, SB) => State::Subnegotiation,
                (State::Command, WILL..=DONT) => State::Option,
                (State::Command | State::Option, _) | (State::SubnegotiationCommand, SE) => {
                    State::Data
                }
                (State::Subnegotiation, IAC) => State::SubnegotiationCommand,
                (State::Subnegotiation | State::SubnegotiationCommand, _) => State::Subnegotiation,
            };
        }
    }
}

/// How bytes are framed on one side of a bridge.
#[derive(Debug, Clone, Default)]
pub struct Framing {
    decoder: Option<TelnetDecoder>,
}

impl Framing {
    /// Selects Telnet framing or plain bytes.
    pub fn new(telnet: bool) -> Self {
        Self {
            decoder: telnet.then(TelnetDecoder::new),
        }
    }

    /// Whether this side speaks Telnet.
    pub fn is_telnet(&self) -> bool {
        self.decoder.is_some()
    }

    /// Converts bytes read from this side into plain data.
    pub fn read(&mut self, input: &[u8], out: &mut Vec<u8>) {
        match &mut self.decoder {
            Some(decoder) => decoder.decode(input, out),
            None => out.extend_from_slice(input),
        }
    }

    /// Converts plain data into bytes to write to this side.
    pub fn write(&self, data: &[u8], out: &mut Vec<u8>) {
        if self.is_telnet() {
            escape(data, out);
        } else {
            out.extend_from_slice(data);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{TelnetDecoder, escape};

    #[test]
    fn escapes_and_decodes_across_chunk_boundaries() {
        let data: Vec<u8> = (0..=255).collect();
        let mut framed = vec![
            0xff, 251, 0, 0xff, 250, 24, 1, 0xff, 0xff, 0xff, 240, 0xff, 241,
        ];
        escape(&data, &mut framed);
        framed.extend_from_slice(&[0xff, 253, 3, b'!']);
        for split in 0..framed.len() {
            let mut decoder = TelnetDecoder::new();
            let mut out = Vec::new();
            decoder.decode(&framed[..split], &mut out);
            decoder.decode(&framed[split..], &mut out);
            assert_eq!(out[..256], data[..], "split at {split}");
            assert_eq!(out[256..], *b"!", "split at {split}");
        }
    }
}
