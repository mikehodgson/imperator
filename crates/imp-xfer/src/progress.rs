//! Wire byte counts for operator-facing transfer progress.

use std::{
    io,
    pin::Pin,
    task::{Context, Poll},
    time::{Duration, Instant},
};

use tokio::io::{AsyncBufRead, AsyncRead, AsyncWrite, ReadBuf};

/// Count bytes read or written without altering the underlying binary stream.
pub struct Meter<T> {
    inner: T,
    protocol: &'static str,
    lane: &'static str,
    bytes: u64,
    last: Instant,
}

impl<T> Meter<T> {
    /// Instrument input or output. The log lane distinguishes reads from writes.
    pub fn new(inner: T, protocol: &'static str, lane: &'static str) -> Self {
        Self {
            inner,
            protocol,
            lane,
            bytes: 0,
            last: Instant::now(),
        }
    }

    /// Bytes consumed from input or accepted by output since construction.
    #[must_use]
    pub const fn bytes(&self) -> u64 {
        self.bytes
    }

    fn advance(&mut self, count: usize) {
        if count == 0 {
            return;
        }
        self.bytes = self.bytes.saturating_add(count as u64);
        let now = Instant::now();
        if now.duration_since(self.last) >= Duration::from_secs(1) {
            tracing::info!(
                protocol = self.protocol,
                lane = self.lane,
                wire_bytes = self.bytes,
                "transfer progress"
            );
            self.last = now;
        }
    }
}

impl<T: AsyncRead + Unpin> AsyncRead for Meter<T> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let previous = buf.filled().len();
        let result = Pin::new(&mut self.inner).poll_read(cx, buf);
        self.advance(buf.filled().len() - previous);
        result
    }
}

impl<T: AsyncBufRead + Unpin> AsyncBufRead for Meter<T> {
    fn poll_fill_buf(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<&[u8]>> {
        Pin::new(&mut self.get_mut().inner).poll_fill_buf(cx)
    }

    fn consume(mut self: Pin<&mut Self>, amount: usize) {
        Pin::new(&mut self.inner).consume(amount);
        self.advance(amount);
    }
}

impl<T: AsyncWrite + Unpin> AsyncWrite for Meter<T> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let result = Pin::new(&mut self.inner).poll_write(cx, buf);
        if let Poll::Ready(Ok(amount)) = result {
            self.advance(amount);
        }
        result
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}
