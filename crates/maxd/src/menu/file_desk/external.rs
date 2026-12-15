use std::collections::HashSet;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{SyncSender, TrySendError, sync_channel},
};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use max_config::{ExternalProtocol, FileArea, FileAreaFlag, ProtocolType};
use max_display::language::{Param, StringId};
use max_paths::SysPath;
use max_store::users::User;
use max_xfer::{CallerLink, Direction, ExternalTransfer, LoggedFile, TransferReport, zmodem};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::{Notify, mpsc},
    time::{Instant, timeout, timeout_at},
};

use crate::login::{Login, LoginIo};
use crate::menu::ProgramEndedCall;

use super::{
    AvailableFile, Session, unavailable,
    upload::{MAX_UPLOAD_BYTES, MAX_UPLOAD_FILES, TRANSFER_LIMIT},
};

pub(super) struct Request<'a> {
    pub(super) protocol: i8,
    pub(super) direction: Direction,
    pub(super) area: &'a FileArea,
    pub(super) selected: Vec<AvailableFile>,
    pub(super) requested: &'a str,
}

impl Session<'_> {
    pub(super) async fn external_files<R, W>(
        &mut self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &mut User,
        request: Request<'_>,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let protocol = self
            .system
            .preferences
            .protocols
            .get(usize::try_from(request.protocol)?)
            .context("external protocol no longer exists")?;
        let started = Instant::now();
        let (report, staging) = match self.run_protocol(login, io, user, protocol, &request).await {
            Ok(result) => result,
            Err(error) if error.is::<ProgramEndedCall>() => return Err(error),
            Err(error) => {
                tracing::warn!(protocol = %protocol.name, %error, "external transfer failed");
                return io
                    .prompt(
                        &login.displays,
                        StringId::WriteTransferError,
                        &[],
                        b"\r\nThe file transfer did not complete.\r\n",
                    )
                    .await;
            }
        };
        let mut selected = request.selected;
        if !selected.is_empty() {
            let receipts = download_receipts(&selected, &report.files);
            let mut receipts = receipts.into_iter();
            selected.retain(|_| receipts.next() == Some(true));
        }
        if !selected.is_empty() {
            self.record_downloads(login, user, &selected, &protocol.name)
                .await?;
        }
        if let Some((upload, directory)) = staging {
            let received =
                collect_uploads(&self.system.paths, &upload, directory.path(), &report.files)
                    .await?;
            if !received.is_empty() {
                Box::pin(self.finish_uploads(
                    login,
                    io,
                    user,
                    request.area,
                    received,
                    started.elapsed(),
                ))
                .await?;
                return Ok(());
            }
        }
        if selected.is_empty() {
            tracing::info!(protocol = %protocol.name, "external protocol reported no eligible file receipts");
            return unavailable(login, io).await;
        }
        Ok(())
    }

    async fn run_protocol<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &User,
        protocol: &ExternalProtocol,
        request: &Request<'_>,
    ) -> Result<(TransferReport, Staging)>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let receive = request.direction == Direction::Upload
            || protocol.has_type(ProtocolType::Bidirectional);
        let deadline = io
            .mex
            .deadline
            .context("missing transfer deadline")?
            .min(Instant::now() + TRANSFER_LIMIT);
        // Legacy log/control paths can be identical even for different protocols or nodes.
        let serial = timeout_at(
            deadline,
            Arc::clone(&self.system.external_transfers).lock_owned(),
        )
        .await?;
        let paths = self.system.paths.clone();
        let (root, staging) = workspace(paths.clone(), request.area, receive).await?;
        let mut values = self.command_values(
            login,
            user,
            deadline.saturating_duration_since(Instant::now()),
        );
        values.upload_path.clear();
        if let Some((_, directory)) = &staging {
            values.upload_path = format!(
                "{}{}",
                directory.path().display(),
                std::path::MAIN_SEPARATOR
            );
        }
        let files = control_paths(request, &values.upload_path)?;
        values.first_file = files.first().cloned().unwrap_or_default();
        let idle = io.idle_timeout;
        let (id, fallback) = transfer_prompt(request.direction);
        let mut transfer = io
            .begin_transfer(
                &login.displays,
                "external",
                id,
                &[Param::Text(&protocol.name)],
                fallback,
            )
            .await?;
        let cancel = Cancel(Arc::default());
        let (send, mut inbound) = sync_channel(4);
        let input_space = Arc::new(Notify::new());
        let (output, mut outgoing) = mpsc::channel(4);
        let worker = tokio::task::spawn_blocking({
            let protocol = protocol.clone();
            let direction = request.direction;
            let stop = Arc::clone(&cancel.0);
            let keep_staging = staging.clone();
            let input_space = Arc::clone(&input_space);
            move || {
                let (_serial, _staging) = (serial, keep_staging);
                let transfer = ExternalTransfer {
                    protocol: &protocol,
                    direction,
                    files,
                    values,
                    paths: &paths,
                    work_dir: root,
                    time_limit: deadline.saturating_duration_since(Instant::now()),
                };
                transfer.run_cancellable(
                    CallerLink::Session {
                        input: &mut inbound,
                        input_space: &input_space,
                        output: &mut BoundedOutput(output),
                    },
                    &stop,
                )
            }
        });
        let report: Result<TransferReport> = async {
            timeout_at(
                deadline,
                relay(
                    &mut transfer.input,
                    &mut transfer.output,
                    send,
                    &input_space,
                    &mut outgoing,
                    idle,
                ),
            )
            .await
            .context("external transfer time limit")??;
            let report = worker.await??;
            review_report(protocol, &report)?;
            Ok(report)
        }
        .await;
        Ok((transfer.finish(report)?, staging))
    }
}

type Staging = Option<(String, Arc<tempfile::TempDir>)>;

fn transfer_prompt(direction: Direction) -> (StringId, &'static [u8]) {
    match direction {
        Direction::Upload => (StringId::FileUploadStart, b"\r\nStart a %s upload now.\r\n"),
        Direction::Download => (
            StringId::FileTransferStart,
            b"\r\nStart a %s download now.\r\n",
        ),
    }
}

fn review_report(protocol: &ExternalProtocol, report: &TransferReport) -> Result<()> {
    if report.caller_hung_up {
        return Err(ProgramEndedCall::Hangup.into());
    }
    if !report.output.is_empty() {
        tracing::debug!(protocol = %protocol.name, output = %report.output, "external protocol output");
    }
    ensure!(!report.timed_out, "external protocol timed out");
    ensure!(
        !protocol.has_type(ProtocolType::Errorlevel) || report.exit_code == Some(0),
        "external protocol exit code: {:?}",
        report.exit_code
    );
    Ok(())
}

async fn workspace(paths: SysPath, area: &FileArea, receive: bool) -> Result<(PathBuf, Staging)> {
    let upload = area
        .upload
        .clone()
        .filter(|_| !area.kind.flags.contains(&FileAreaFlag::Hidden));
    tokio::task::spawn_blocking(move || {
        let staging = if receive {
            let upload = upload.context("this protocol needs an upload-enabled area")?;
            let directory = tempfile::Builder::new()
                .prefix(".max-external-")
                .tempdir_in(paths.resolve_existing(&upload)?)?;
            Some((upload, Arc::new(directory)))
        } else {
            None
        };
        Ok((paths.resolve_existing(".")?, staging))
    })
    .await?
}

fn control_paths(request: &Request<'_>, upload: &str) -> Result<Vec<String>> {
    if request.direction == Direction::Download {
        return Ok(request
            .selected
            .iter()
            .map(|file| file.path.to_string_lossy().into_owned())
            .collect());
    }
    let name = request.requested.trim();
    ensure!(
        name.is_empty() || zmodem::safe_name(name),
        "invalid external upload name"
    );
    Ok(vec![format!("{upload}{name}")])
}

struct Cancel(Arc<AtomicBool>);

impl Drop for Cancel {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

struct BoundedOutput(mpsc::Sender<Vec<u8>>);

impl Write for BoundedOutput {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .blocking_send(buf.to_vec())
            .map_err(|_| io::ErrorKind::BrokenPipe)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

async fn relay(
    input: &mut (impl AsyncRead + Unpin),
    output: &mut (impl AsyncWrite + Unpin),
    send: SyncSender<Vec<u8>>,
    input_space: &Notify,
    outgoing: &mut mpsc::Receiver<Vec<u8>>,
    idle: Duration,
) -> Result<()> {
    let feed = async {
        let mut buffer = vec![0; 4096];
        loop {
            let count = timeout(idle, input.read(&mut buffer))
                .await
                .map_err(|_| ProgramEndedCall::Idle)?
                .map_err(|error| {
                    tracing::debug!(%error, "external transfer input closed");
                    ProgramEndedCall::Hangup
                })?;
            if count == 0 {
                return Err(ProgramEndedCall::Hangup);
            }
            let mut chunk = buffer[..count].to_vec();
            loop {
                match send.try_send(chunk) {
                    Ok(()) => break,
                    Err(TrySendError::Full(data)) => {
                        chunk = data;
                        input_space.notified().await;
                    }
                    Err(TrySendError::Disconnected(_)) => return Ok(()),
                }
            }
        }
    };
    let drain = async {
        while let Some(bytes) = outgoing.recv().await {
            output.write_all(&bytes).await?;
            output.flush().await?;
        }
        Ok::<_, io::Error>(())
    };
    tokio::pin!(drain);
    tokio::select! {
        biased;
        result = &mut drain => result?,
        result = feed => {
            result?;
            drain.await?;
        }
    }
    Ok(())
}

fn download_receipts(files: &[AvailableFile], log: &[LoggedFile]) -> Vec<bool> {
    let mut received = vec![false; files.len()];
    for entry in log
        .iter()
        .filter(|entry| entry.direction == Direction::Download)
    {
        let name = entry.name.replace('\\', "/");
        let mut candidates = files.iter().enumerate().filter(|(_, file)| {
            if name.contains(['/', ':']) {
                file.path
                    .to_string_lossy()
                    .replace('\\', "/")
                    .eq_ignore_ascii_case(&name)
            } else {
                file.name.eq_ignore_ascii_case(&name)
            }
        });
        match (candidates.next(), candidates.next()) {
            (Some((index, _)), None) => received[index] = true,
            _ => {
                tracing::warn!(file = %entry.name, "ignoring unmatched or ambiguous download receipt");
            }
        }
    }
    received
}

async fn collect_uploads(
    paths: &SysPath,
    area: &str,
    directory: &Path,
    log: &[LoggedFile],
) -> Result<Vec<(zmodem::StagedFile, Option<String>)>> {
    let mut result = Vec::new();
    let mut seen = HashSet::new();
    let mut remaining = MAX_UPLOAD_BYTES as u64;
    for entry in log
        .iter()
        .filter(|entry| entry.direction == Direction::Upload)
    {
        if result.len() >= MAX_UPLOAD_FILES {
            tracing::warn!("external transfer exceeded upload count limit");
            break;
        }
        if !zmodem::safe_name(&entry.name) {
            tracing::warn!(file = %entry.name, "ignoring invalid upload receipt");
            continue;
        }
        if !seen.insert(entry.name.to_ascii_lowercase()) {
            continue;
        }
        let path = directory.join(&entry.name);
        let size = match tokio::fs::symlink_metadata(&path).await {
            Ok(metadata) if metadata.is_file() && metadata.len() <= remaining => metadata.len(),
            Ok(_) => {
                tracing::warn!(file = %entry.name, "ignoring unsafe or oversized external upload");
                continue;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                tracing::warn!(file = %entry.name, "external upload receipt has no staged payload");
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        let mut bytes = Vec::new();
        tokio::fs::File::open(&path)
            .await?
            .take(size + 1)
            .read_to_end(&mut bytes)
            .await?;
        ensure!(
            bytes.len() as u64 == size,
            "staged external upload changed after receipt"
        );
        remaining -= size;
        let staged = zmodem::stage_received_to_area(
            zmodem::ReceivedFile {
                name: entry.name.clone(),
                bytes,
                modified: None,
            },
            paths,
            area,
        )
        .await?;
        result.push((staged, entry.description.clone()));
    }
    Ok(result)
}
