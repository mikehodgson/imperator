use std::{
    collections::VecDeque,
    io::SeekFrom,
    path::{Path, PathBuf},
};

use tokio::{
    fs::File,
    io::{AsyncReadExt as _, AsyncSeekExt as _, AsyncWriteExt as _},
    net::tcp::{OwnedReadHalf, OwnedWriteHalf},
    time::timeout,
};

use super::{
    Error, FileId, MAX_FILE, SessionReport, decode_name,
    spool::{self, Item, Queue},
    wire::{self, Frame, Reader},
};

const MAX_RECEIVED: u64 = 256 * 1024 * 1024;
const MAX_FILES: u32 = 1024;

struct Outgoing {
    item: Item,
    file: File,
    remaining: u64,
}

impl Outgoing {
    async fn open(item: Item) -> Result<Self, Error> {
        let file = File::open(&item.path).await?;
        item.check_file(&file.metadata().await?)?;
        Ok(Self {
            remaining: item.id.size,
            item,
            file,
        })
    }

    async fn data(&mut self) -> Result<Vec<u8>, Error> {
        let count = usize::try_from(self.remaining.min(wire::CHUNK as u64))
            .map_err(|_| Error::Protocol("invalid frame length"))?;
        let mut bytes = vec![0; count];
        self.file.read_exact(&mut bytes).await?;
        self.remaining -= count as u64;
        wire::frame(None, &bytes)
    }

    async fn seek(&mut self, offset: u64) -> Result<(), Error> {
        if offset > self.item.id.size {
            return Err(Error::Protocol("requested offset exceeds file length"));
        }
        self.file.seek(SeekFrom::Start(offset)).await?;
        self.remaining = self.item.id.size - offset;
        Ok(())
    }
}

struct Incoming {
    id: FileId,
    remaining: u64,
    file: File,
    stage: tempfile::TempPath,
    target: PathBuf,
}

#[derive(Default)]
enum Receive {
    #[default]
    Idle,
    Restart(FileId),
    Discard,
    File(Incoming),
}

struct Exchange<'a> {
    queue: Option<Queue>,
    inbox: &'a Path,
    tx: Option<Outgoing>,
    rx: Receive,
    replies: VecDeque<Vec<u8>>,
    sent_eob: bool,
    got_eob: bool,
    active: bool,
    received: u64,
    offers: u32,
    report: &'a mut SessionReport,
}

impl Exchange<'_> {
    async fn next_write(&mut self) -> Result<Option<WriteFrame>, Error> {
        let next = if let Some(reply) = self.replies.pop_front() {
            WriteFrame::new(reply, false)
        } else if let Some(tx) = &mut self.tx {
            if tx.remaining == 0 {
                return Ok(None);
            }
            WriteFrame::new(tx.data().await?, true)
        } else if self.sent_eob {
            return Ok(None);
        } else if let Some(item) = self
            .queue
            .as_mut()
            .and_then(|queue| queue.items.pop_front())
        {
            let tx = Outgoing::open(item).await?;
            let message = wire::frame(
                Some(wire::FILE),
                format!("{} 0", tx.item.id.args()).as_bytes(),
            )?;
            self.active = true;
            self.tx = Some(tx);
            WriteFrame::new(message, false)
        } else {
            self.sent_eob = true;
            WriteFrame::new(wire::frame(Some(wire::EOB), b"")?, false)
        };
        Ok(Some(next))
    }

    fn reply(&mut self, opcode: u8, value: &str) -> Result<(), Error> {
        if self.replies.len() == 32 {
            return Err(Error::Protocol("too many pending replies"));
        }
        self.replies
            .push_back(wire::frame(Some(opcode), value.as_bytes())?);
        Ok(())
    }

    async fn on_frame(
        &mut self,
        frame: Frame,
        pending: &mut Option<WriteFrame>,
    ) -> Result<(), Error> {
        let (opcode, bytes) = match frame {
            Frame::Data(bytes) => return self.data(&bytes).await,
            Frame::Command(opcode, bytes) => (opcode, bytes),
        };
        match opcode {
            wire::ERR | wire::BSY => return Err(Error::Rejected(opcode)),
            wire::NUL => self.active = true,
            wire::EOB => {
                if matches!(self.rx, Receive::File(_) | Receive::Restart(_)) || self.got_eob {
                    return Err(Error::Protocol("unexpected end of batch"));
                }
                self.rx = Receive::Idle;
                self.got_eob = true;
            }
            wire::FILE if !self.got_eob => {
                self.active = true;
                self.offer(wire::text(&bytes)?).await?;
            }
            wire::GOT | wire::SKIP | wire::GET => {
                self.active = true;
                self.ack(opcode, wire::text(&bytes)?, pending).await?;
            }
            opcode if opcode > wire::SKIP => {}
            _ => return Err(Error::Protocol("unexpected transfer command")),
        }
        Ok(())
    }

    async fn offer(&mut self, text: &str) -> Result<(), Error> {
        let (id, mut fields) = FileId::parse(text)?;
        let offset = fields
            .next()
            .ok_or(Error::Protocol("missing file offset"))?;
        let restarting = matches!(&self.rx, Receive::Restart(old) if old == &id);
        self.rx = Receive::Idle;
        self.offers += 1;
        if self.offers > MAX_FILES {
            return Err(Error::Protocol("too many inbound file offers"));
        }
        let name = decode_name(&id.name);
        if id.size > MAX_FILE
            || self.received + id.size > MAX_RECEIVED
            || name.is_none()
            || fields.next().is_some()
        {
            self.rx = Receive::Discard;
            tracing::warn!("binkp declined a nonportable, unsupported, or oversized file offer");
            return self.reply(wire::SKIP, &id.args());
        }
        let name = name.ok_or(Error::Protocol("invalid filename"))?;
        if offset == "-1"
            || offset
                .parse::<u64>()
                .is_ok_and(|offset| offset > 0 && offset <= id.size)
        {
            if restarting {
                return Err(Error::Protocol("peer did not honor requested restart"));
            }
            self.reply(wire::GET, &format!("{} 0", id.args()))?;
            self.rx = Receive::Restart(id);
            return Ok(());
        }
        if offset.parse::<u64>() != Ok(0) {
            return Err(Error::Protocol("invalid file offset"));
        }
        self.received += id.size;
        let (stage, file) = spool::staging(self.inbox.to_owned()).await?;
        let remaining = id.size;
        self.rx = Receive::File(Incoming {
            id,
            remaining,
            stage,
            file,
            target: self.inbox.join(name.to_ascii_lowercase()),
        });
        if remaining == 0 {
            self.finish().await?;
        }
        Ok(())
    }

    async fn data(&mut self, bytes: &[u8]) -> Result<(), Error> {
        match &mut self.rx {
            Receive::File(rx) if bytes.len() as u64 <= rx.remaining => {
                rx.file.write_all(bytes).await?;
                rx.remaining -= bytes.len() as u64;
                if rx.remaining == 0 {
                    self.finish().await?;
                }
                Ok(())
            }
            Receive::Restart(_) | Receive::Discard => Ok(()),
            _ => Err(Error::Protocol("unexpected file data")),
        }
    }

    async fn finish(&mut self) -> Result<(), Error> {
        let Receive::File(rx) = std::mem::take(&mut self.rx) else {
            return Err(Error::Protocol("no inbound file to publish"));
        };
        rx.file.sync_all().await?;
        drop(rx.file);
        let target = rx.target.clone();
        if spool::publish(rx.stage, rx.target, rx.id.size).await? {
            self.report.received_files += 1;
            self.report.received_bytes += rx.id.size;
            self.reply(wire::GOT, &rx.id.args())
        } else {
            tracing::warn!(path = %target.display(), "binkp inbound name collision; delivery deferred");
            self.reply(wire::SKIP, &rx.id.args())
        }
    }

    async fn ack(
        &mut self,
        opcode: u8,
        text: &str,
        pending: &mut Option<WriteFrame>,
    ) -> Result<(), Error> {
        let (id, mut fields) = FileId::parse(text)?;
        let tx = self
            .tx
            .as_mut()
            .filter(|tx| tx.item.id == id)
            .ok_or(Error::Protocol(
                "acknowledgement does not match current file",
            ))?;
        if pending
            .as_ref()
            .is_some_and(|frame| frame.data && frame.offset == 0)
        {
            *pending = None;
        }
        if opcode == wire::GET {
            let offset = fields
                .next()
                .and_then(|value| value.parse().ok())
                .ok_or(Error::Protocol("invalid GET offset"))?;
            tx.seek(offset).await?;
            return self.reply(wire::FILE, &format!("{} {offset}", id.args()));
        }
        let tx = self
            .tx
            .take()
            .ok_or(Error::Protocol("no current outbound file"))?;
        drop(tx.file);
        if opcode == wire::GOT {
            self.report.sent_files += 1;
            self.report.sent_bytes += tx.item.id.size;
            let queue = self
                .queue
                .take()
                .ok_or(Error::Protocol("no open outbound queue"))?;
            self.queue =
                Some(tokio::task::spawn_blocking(move || queue.acknowledge(tx.item)).await??);
        } else {
            tracing::warn!(path = %tx.item.path.display(), "binkp peer skipped file; retained");
        }
        Ok(())
    }
}

struct WriteFrame {
    bytes: Vec<u8>,
    offset: usize,
    data: bool,
}

impl WriteFrame {
    fn new(bytes: Vec<u8>, data: bool) -> Self {
        Self {
            bytes,
            offset: 0,
            data,
        }
    }

    async fn write(&mut self, output: &mut OwnedWriteHalf) -> Result<bool, Error> {
        let count = output.write(&self.bytes[self.offset..]).await?;
        if count == 0 {
            return Err(std::io::Error::from(std::io::ErrorKind::WriteZero).into());
        }
        self.offset += count;
        Ok(self.offset == self.bytes.len())
    }
}

pub(super) async fn exchange(
    mut reader: Reader,
    mut input: OwnedReadHalf,
    output: &mut OwnedWriteHalf,
    queue: Queue,
    inbox: &Path,
    multiple: bool,
    report: &mut SessionReport,
) -> Result<(), Error> {
    let mut state = Exchange {
        queue: Some(queue),
        inbox,
        tx: None,
        rx: Receive::Idle,
        replies: VecDeque::new(),
        sent_eob: false,
        got_eob: false,
        active: false,
        received: 0,
        offers: 0,
        report,
    };
    let mut pending = None;
    loop {
        if pending.is_none() {
            if state.sent_eob && state.got_eob && state.replies.is_empty() {
                if !multiple || !state.active {
                    break;
                }
                (state.sent_eob, state.got_eob, state.active) = (false, false, false);
            }
            pending = timeout(wire::IDLE, state.next_write()).await??;
        }
        timeout(wire::IDLE, async {
            if let Some(frame) = &mut pending {
                tokio::select! {
                    result = frame.write(output) => {
                        if result? {
                            pending = None;
                        }
                    }
                    frame = reader.next(&mut input) => state.on_frame(frame?, &mut pending).await?,
                }
            } else {
                state
                    .on_frame(reader.next(&mut input).await?, &mut pending)
                    .await?;
            }
            Ok::<(), Error>(())
        })
        .await??;
    }
    let queue = state
        .queue
        .take()
        .ok_or(Error::Protocol("no open outbound queue"))?;
    tokio::task::spawn_blocking(move || queue.release()).await?
}
