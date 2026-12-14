use std::{io, time::Duration};

use tokio::{
    io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _},
    time::{self, Instant},
};

pub(crate) const SOH: u8 = 0x01;
pub(crate) const STX: u8 = 0x02;
pub(crate) const EOT: u8 = 0x04;
pub(crate) const ACK: u8 = 0x06;
pub(crate) const NAK: u8 = 0x15;
pub(crate) const CAN: u8 = 0x18;
pub(crate) const CRC: u8 = b'C';
pub(crate) const RETRIES: usize = 10;

const REPLY_TIME: Duration = Duration::from_secs(3);

/// A block transfer could not complete.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Connection closed or a source, sink or stream failed.
    #[error("block transfer I/O: {0}")]
    Io(#[from] io::Error),
    /// The peer sent two consecutive CAN bytes.
    #[error("peer cancelled block transfer")]
    Cancelled,
    /// The complete transfer exceeded its deadline.
    #[error("block transfer timed out")]
    Timeout,
    /// The peer did not respond successfully after bounded retries.
    #[error("block transfer retry limit reached")]
    Retries,
    /// The receiver's configured size limit was reached.
    #[error("block transfer exceeds the receive limit")]
    Limit,
    /// The peer reported invalid or inconsistent file metadata.
    #[error("invalid block transfer file metadata")]
    Metadata,
    /// A streaming transfer received a bad or out-of-sequence packet.
    #[error("invalid streaming block")]
    Streaming,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Check {
    Sum,
    Crc,
}

impl Check {
    const fn len(self) -> usize {
        match self {
            Self::Sum => 1,
            Self::Crc => 2,
        }
    }

    fn stamp(self, data: &[u8]) -> [u8; 2] {
        match self {
            Self::Sum => [data.iter().copied().fold(0, u8::wrapping_add), 0],
            Self::Crc => data
                .iter()
                .fold(0_u16, |mut crc, byte| {
                    crc ^= u16::from(*byte) << 8;
                    for _ in 0..8 {
                        crc = (crc << 1) ^ if crc & 0x8000 == 0 { 0 } else { 0x1021 };
                    }
                    crc
                })
                .to_be_bytes(),
        }
    }
}

pub(crate) struct Packet {
    pub number: u8,
    pub data: Vec<u8>,
}

pub(crate) enum Delivery {
    Acknowledged,
    StreamingHeader,
    StreamingData,
}

pub(crate) struct Link<R, W> {
    input: R,
    output: W,
    can: bool,
}

impl<R: AsyncRead + Unpin, W: AsyncWrite + Unpin> Link<R, W> {
    pub(crate) const fn new(input: R, output: W) -> Self {
        Self {
            input,
            output,
            can: false,
        }
    }

    pub(crate) async fn write(&mut self, data: &[u8]) -> Result<(), Error> {
        self.output.write_all(data).await?;
        self.output.flush().await?;
        Ok(())
    }

    pub(crate) async fn reply(&mut self, accepted: &[u8]) -> Result<Option<u8>, Error> {
        let deadline = Instant::now() + REPLY_TIME;
        loop {
            let Ok(byte) = time::timeout_at(deadline, self.input.read_u8()).await else {
                return Ok(None);
            };
            let byte = byte?;
            if byte == CAN && self.can {
                return Err(Error::Cancelled);
            }
            self.can = byte == CAN;
            if accepted.contains(&byte) {
                return Ok(Some(byte));
            }
        }
    }

    pub(crate) async fn packet(
        &mut self,
        marker: u8,
        check: Check,
    ) -> Result<Option<Packet>, Error> {
        let size = if marker == STX { 1024 } else { 128 };
        let mut frame = vec![0; 2 + size + check.len()];
        let Ok(result) = time::timeout(REPLY_TIME, self.input.read_exact(&mut frame)).await else {
            return Ok(None);
        };
        result?;
        let number = frame[0];
        let data = &frame[2..2 + size];
        let stamp = check.stamp(data);
        Ok(
            (number == !frame[1] && frame[2 + size..] == stamp[..check.len()]).then(|| Packet {
                number,
                data: data.to_vec(),
            }),
        )
    }

    pub(crate) async fn send_packet(
        &mut self,
        number: u8,
        data: &[u8],
        check: Check,
        delivery: Delivery,
    ) -> Result<(), Error> {
        let mut frame = Vec::with_capacity(data.len() + 5);
        frame.extend([if data.len() == 1024 { STX } else { SOH }, number, !number]);
        frame.extend(data);
        frame.extend(&check.stamp(data)[..check.len()]);
        match delivery {
            Delivery::Acknowledged => self.acknowledged(&frame).await,
            Delivery::StreamingHeader => self.write(&frame).await,
            Delivery::StreamingData => self.write_streaming(&frame).await,
        }
    }

    async fn write_streaming(&mut self, frame: &[u8]) -> Result<(), Error> {
        let write = async {
            self.output.write_all(frame).await?;
            self.output.flush().await
        };
        let watch = async {
            loop {
                let byte = self.input.read_u8().await?;
                if byte == CAN && self.can {
                    return Err(Error::Cancelled);
                }
                self.can = byte == CAN;
            }
        };
        tokio::select! {
            biased;
            result = watch => result,
            result = write => Ok(result?),
        }
    }

    pub(crate) async fn acknowledged(&mut self, bytes: &[u8]) -> Result<(), Error> {
        for _ in 0..RETRIES {
            self.write(bytes).await?;
            if self.reply(&[ACK, NAK]).await? == Some(ACK) {
                return Ok(());
            }
        }
        Err(Error::Retries)
    }

    pub(crate) async fn finish<T>(
        &mut self,
        result: Result<Result<T, Error>, time::error::Elapsed>,
    ) -> Result<T, Error> {
        let result = result.unwrap_or(Err(Error::Timeout));
        if result.is_err() && !matches!(result, Err(Error::Cancelled | Error::Io(_))) {
            let _ = time::timeout(Duration::from_millis(250), self.write(&[CAN; 8])).await;
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::Check;

    #[test]
    fn xmodem_crc_matches_the_standard_check_vector() {
        assert_eq!(Check::Crc.stamp(b"123456789"), [0x31, 0xc3]);
    }
}
