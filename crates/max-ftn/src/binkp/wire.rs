use std::{io, time::Duration};

use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};

use super::Error;

pub(super) const NUL: u8 = 0;
pub(super) const ADR: u8 = 1;
pub(super) const PWD: u8 = 2;
pub(super) const FILE: u8 = 3;
pub(super) const OK: u8 = 4;
pub(super) const EOB: u8 = 5;
pub(super) const GOT: u8 = 6;
pub(super) const ERR: u8 = 7;
pub(super) const BSY: u8 = 8;
pub(super) const GET: u8 = 9;
pub(super) const SKIP: u8 = 10;
pub(super) const IDLE: Duration = Duration::from_secs(120);
pub(super) const CHUNK: usize = 8192;

pub(super) enum Frame {
    Command(u8, Vec<u8>),
    Data(Vec<u8>),
}

#[derive(Default)]
pub(super) struct Reader {
    buffer: Vec<u8>,
}

impl Reader {
    // Only the cancellable read touches the socket; partial frames stay in self.
    pub(super) async fn next(
        &mut self,
        input: &mut (impl AsyncRead + Unpin),
    ) -> Result<Frame, Error> {
        loop {
            if let [hi, lo, ..] = self.buffer[..] {
                let header = u16::from_be_bytes([hi, lo]);
                let length = usize::from(header & 0x7fff);
                if self.buffer.len() >= length + 2 {
                    let mut bytes: Vec<_> = self.buffer.drain(..length + 2).skip(2).collect();
                    return if header & 0x8000 == 0 {
                        Ok(Frame::Data(bytes))
                    } else if bytes.is_empty() {
                        Err(Error::Protocol("empty command frame"))
                    } else {
                        Ok(Frame::Command(bytes.remove(0), bytes))
                    };
                }
            }
            let mut chunk = [0; CHUNK];
            let count = input.read(&mut chunk).await?;
            if count == 0 {
                return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into());
            }
            self.buffer.extend_from_slice(&chunk[..count]);
        }
    }
}

pub(super) fn frame(opcode: Option<u8>, bytes: &[u8]) -> Result<Vec<u8>, Error> {
    let length = u16::try_from(bytes.len() + usize::from(opcode.is_some()))
        .ok()
        .filter(|length| *length <= 0x7fff)
        .ok_or(Error::Protocol("oversized frame"))?;
    let header = length | if opcode.is_some() { 0x8000 } else { 0 };
    let mut frame = Vec::with_capacity(usize::from(length) + 2);
    frame.extend_from_slice(&header.to_be_bytes());
    frame.extend(opcode);
    frame.extend_from_slice(bytes);
    Ok(frame)
}

pub(super) async fn command(
    output: &mut (impl AsyncWrite + Unpin),
    opcode: u8,
    value: &str,
) -> Result<(), Error> {
    output
        .write_all(&frame(Some(opcode), value.as_bytes())?)
        .await?;
    Ok(())
}

pub(super) fn text(bytes: &[u8]) -> Result<&str, Error> {
    std::str::from_utf8(bytes).map_err(|_| Error::Protocol("non-UTF-8 command arguments"))
}
