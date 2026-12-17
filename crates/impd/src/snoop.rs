use std::{
    io,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
    task::{Context, Poll},
};

use imp_admin::SnoopData;
use imp_net::Control;
use imp_term::{Key, OutputCharset, VideoMode};
use tokio::{io::AsyncWrite, sync::broadcast};

const CAPACITY: usize = 64;
const MAX_CHUNK: usize = 1024;
const UTF8: u8 = 1;
const AVATAR: u8 = 2;

pub(crate) type Receiver = broadcast::Receiver<Arc<SnoopData>>;

pub(crate) struct Tap {
    frames: broadcast::Sender<Arc<SnoopData>>,
    format: AtomicU8,
}

impl Default for Tap {
    fn default() -> Self {
        Self {
            frames: broadcast::channel(CAPACITY).0,
            format: AtomicU8::default(),
        }
    }
}

impl Tap {
    pub(crate) fn subscribe(&self) -> Receiver {
        self.frames.subscribe()
    }

    pub(crate) fn format(&self, charset: OutputCharset, video: VideoMode) {
        self.format.store(
            (u8::from(charset == OutputCharset::Utf8) * UTF8)
                | (u8::from(video == VideoMode::Avatar) * AVATAR),
            Ordering::Relaxed,
        );
    }

    fn output(&self, bytes: &[u8]) {
        if self.frames.receiver_count() == 0 {
            return;
        }
        let format = self.format.load(Ordering::Relaxed);
        for bytes in bytes.chunks(MAX_CHUNK) {
            let _ = self.frames.send(Arc::new(SnoopData::Output {
                bytes: bytes.to_vec(),
                utf8: format & UTF8 != 0,
                avatar: format & AVATAR != 0,
            }));
        }
    }

    pub(crate) fn key(&self, key: Key) {
        if self.frames.receiver_count() != 0 {
            let label = match key {
                Key::Char(ch) if !ch.is_control() => ch.to_string(),
                _ => format!("<{key:?}>"),
            };
            let _ = self.frames.send(Arc::new(SnoopData::Key { label }));
        }
    }
}

pub(crate) struct Writer<W> {
    pub(crate) inner: W,
    pub(crate) tap: Arc<Tap>,
    pub(crate) control: Control,
}

impl<W: AsyncWrite + Unpin> AsyncWrite for Writer<W> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        let result = Pin::new(&mut self.inner).poll_write(cx, bytes);
        if let Poll::Ready(Ok(count)) = result
            && !self.control.is_binary()
        {
            self.tap.output(&bytes[..count]);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flooded_viewer_drops_old_frames_instead_of_waiting() {
        let tap = Tap::default();
        let mut stalled = tap.subscribe();
        for _ in 0..(CAPACITY + 4) {
            tap.output(b"session output");
        }
        assert!(matches!(
            stalled.try_recv(),
            Err(broadcast::error::TryRecvError::Lagged(4))
        ));
    }
}
