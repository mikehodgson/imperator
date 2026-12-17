use std::{
    io::{self, Read as _},
    path::{Path, PathBuf},
    pin::Pin,
    task::{Context, Poll},
    time::Duration,
};

use anyhow::{Context as _, Result, ensure};
use imp_config::{AccessFlag, ArchiverCommand, FileArea, FileAreaFlag};
use imp_core::charset::{Charset, ControlMode};
use imp_display::language::{Param, StringId};
use imp_paths::SysPath;
use imp_store::{
    files::{self, EntryData, FileData},
    users::{self, User},
};
use imp_xfer::{Direction, xmodem, ymodem, zmodem};
use jiff::ZonedDateTime;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    process::Command,
    time::{Instant, timeout},
};

use crate::login::{Login, LoginIo};

use super::{super::Session as MenuSession, prompt_line, safe_line, unavailable};

pub(in crate::menu) const MAX_UPLOAD_BYTES: usize = 64 * 1024 * 1024;
pub(super) const MAX_UPLOAD_FILES: usize = 32;
pub(in crate::menu) const MAX_DIZ_BYTES: u64 = 16 * 1024;
const MAX_DESCRIPTION_LINES: usize = 32;
pub(in crate::menu) const TRANSFER_LIMIT: Duration = Duration::from_secs(120);

pub(in crate::menu) enum UploadOutcome {
    Published,
    Unavailable,
    Quarantined,
}

struct UploadDetails {
    description: Option<Vec<String>>,
    reward_percent: u16,
    elapsed: Duration,
}

impl MenuSession<'_> {
    pub(super) async fn upload_files<R, W>(
        &mut self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &mut User,
        area: &FileArea,
        argument: &str,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let Some(upload) = area.upload.as_deref() else {
            return unavailable(login, io).await;
        };
        if area.kind.flags.contains(&FileAreaFlag::Hidden) {
            return unavailable(login, io).await;
        }
        if !self
            .system
            .access_classes
            .iter()
            .any(|class| class.level <= user.priv_level)
        {
            return unavailable(login, io).await;
        }
        let Some(protocol) = self
            .file_protocol(login, io, user, Direction::Upload)
            .await?
        else {
            return unavailable(login, io).await;
        };
        if protocol >= 0 {
            return Box::pin(self.external_files(
                login,
                io,
                user,
                super::external::Request {
                    protocol,
                    direction: Direction::Upload,
                    area,
                    selected: Vec::new(),
                    requested: argument,
                },
            ))
            .await;
        }
        let started = Instant::now();
        let received = self
            .receive_upload(login, io, upload, argument, protocol)
            .await?;
        let Some(received) = received else {
            return unavailable(login, io).await;
        };
        self.finish_uploads(
            login,
            io,
            user,
            area,
            received.into_iter().map(|file| (file, None)).collect(),
            started.elapsed(),
        )
        .await
    }

    pub(super) async fn finish_uploads<R, W>(
        &mut self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &mut User,
        area: &FileArea,
        received: Vec<(zmodem::StagedFile, Option<String>)>,
        elapsed: Duration,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let mut uploaded = 0usize;
        let mut reward_elapsed = elapsed;
        for (staged, description) in received {
            match self
                .system
                .publish_upload(login, user, area, staged, reward_elapsed, async || {
                    if let Some(lines) = description.as_deref().and_then(clean_description) {
                        Ok(Some(lines))
                    } else {
                        upload_description_prompt(login, io).await.map(Some)
                    }
                })
                .await?
            {
                UploadOutcome::Published => {
                    uploaded += 1;
                    reward_elapsed = Duration::ZERO;
                }
                UploadOutcome::Quarantined => {
                    io.prompt(
                        &login.displays,
                        StringId::FileUploadRejected,
                        &[],
                        b"\r\nThe upload could not be verified and was quarantined.\r\n",
                    )
                    .await?;
                }
                UploadOutcome::Unavailable => {}
            }
        }
        if uploaded == 0 {
            return unavailable(login, io).await;
        }
        io.prompt(
            &login.displays,
            StringId::FileUploadComplete,
            &[Param::UInt(uploaded as u64)],
            b"\r\nUploaded %lu file(s).\r\n",
        )
        .await
    }

    async fn receive_upload<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        upload: &str,
        argument: &str,
        protocol: i8,
    ) -> Result<Option<Vec<zmodem::StagedFile>>>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let paths = self.system.paths.clone();
        let staged = match protocol {
            -2 | -4 => {
                let name = if argument.trim().is_empty() {
                    io.prompt(
                        &login.displays,
                        StringId::FileUploadName,
                        &[],
                        b"\r\nFilename to upload: ",
                    )
                    .await?;
                    io.line(imp_term::Echo::Normal).await?.trim().to_owned()
                } else {
                    argument.trim().to_owned()
                };
                if !zmodem::safe_name(&name) {
                    return Ok(None);
                }
                receive_xmodem(login, io, &paths, upload, name, protocol).await?
            }
            -3 | -7 => receive_ymodem(login, io, &paths, upload, protocol).await?,
            -6 => receive_zmodem(login, io, &paths, upload).await?,
            _ => return Ok(None),
        };
        if staged.is_empty() {
            return Ok(None);
        }
        Ok(Some(staged))
    }
}

impl super::super::Menus {
    pub(in crate::menu) async fn publish_upload(
        &self,
        login: &Login,
        user: &mut User,
        area: &FileArea,
        staged: zmodem::StagedFile,
        transfer_elapsed: Duration,
        fallback_description: impl AsyncFnOnce() -> Result<Option<Vec<String>>>,
    ) -> Result<UploadOutcome> {
        let Some(class) = self.file_access_class(user) else {
            return Ok(UploadOutcome::Unavailable);
        };
        let reward_percent = class.upload_reward_percent;
        if !class.access_flags.contains(AccessFlag::UploadAny)
            && ["BBS", "GBS", "RBS"].iter().any(|extension| {
                Path::new(&staged.name)
                    .extension()
                    .is_some_and(|value| value.eq_ignore_ascii_case(extension))
            })
        {
            return Ok(UploadOutcome::Unavailable);
        }
        if upload_duplicate(&login.database, &staged.name).await? {
            return Ok(UploadOutcome::Unavailable);
        }
        let description = match self.upload_description(&staged).await {
            Ok(Some(description)) => Some(description),
            Ok(None) => fallback_description().await?,
            Err(error) => {
                tracing::warn!(%error, "could not extract upload description");
                fallback_description().await?
            }
        };
        if let Some(command) = &self.upload_scan_command
            && let Err(error) = run_upload_check(&self.paths, command, &staged).await
        {
            let quarantine = staged.quarantine();
            tracing::warn!(%error, path = %quarantine.display(), "upload scan failed; file quarantined");
            return Ok(UploadOutcome::Quarantined);
        }
        let published = self
            .insert_uploaded_file(
                login,
                user,
                area,
                &staged,
                UploadDetails {
                    description,
                    reward_percent,
                    elapsed: transfer_elapsed,
                },
            )
            .await?;
        Ok(if published {
            UploadOutcome::Published
        } else {
            UploadOutcome::Unavailable
        })
    }

    async fn upload_description(&self, staged: &zmodem::StagedFile) -> Result<Option<Vec<String>>> {
        if Path::new(&staged.name)
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("zip"))
        {
            let path = staged.path().to_path_buf();
            return tokio::task::spawn_blocking(move || read_zip_description(&path))
                .await
                .context("ZIP description worker failed")?;
        }
        let Some(extension) = Path::new(&staged.name)
            .extension()
            .and_then(|value| value.to_str())
        else {
            return Ok(None);
        };
        let Some(archiver) = self.preferences.archivers.iter().find(|archiver| {
            archiver.extension.as_deref().is_some_and(|value| {
                value
                    .trim_start_matches('.')
                    .eq_ignore_ascii_case(extension)
            })
        }) else {
            return Ok(None);
        };
        extract_external_description(&self.paths, archiver, staged).await
    }

    async fn insert_uploaded_file(
        &self,
        login: &Login,
        user: &mut User,
        area: &FileArea,
        staged: &zmodem::StagedFile,
        details: UploadDetails,
    ) -> Result<bool> {
        let upload = area.upload.as_deref().context("missing upload directory")?;
        let destination = install_upload(&self.paths, upload, staged).await?;
        let size = staged.size;
        let name = staged.name.clone();
        let area_tag = area.name.clone();
        let uploader = user.name.clone();
        let snapshot = user.clone();
        let pending = details.description.is_none();
        let file = FileData {
            name: name.clone(),
            size: Some(size),
            upload_date: Some(ZonedDateTime::now().datetime()),
            uploader: Some(uploader),
            path: area.upload.clone().filter(|upload| {
                area.download
                    .as_deref()
                    .is_none_or(|download| !download.eq_ignore_ascii_case(upload))
            }),
            description: details
                .description
                .unwrap_or_else(|| vec![files::PENDING_DESCRIPTION.into()]),
            ..FileData::default()
        };
        let account_id = user.id;
        let kilobytes =
            u32::try_from(size.div_ceil(1024).min(u64::from(u32::MAX))).unwrap_or(u32::MAX);
        let reward = upload_reward_minutes(details.elapsed, details.reward_percent);
        let result = login
            .database
            .write_async(move |db| {
                if files::locate(db, &name)?
                    .iter()
                    .any(|located| located.entry.data.as_file().is_some())
                {
                    return Ok(None);
                }
                let Some(area) = files::area_by_tag(db, &area_tag)? else {
                    return Ok(None);
                };
                let mut account = users::get_active(db, account_id)?;
                if !super::super::message_actions::same_access(&account, &snapshot)
                    || account.file_area != snapshot.file_area
                {
                    return Ok(None);
                }
                let entry = files::append(db, area.id, &EntryData::File(file))?;
                if pending {
                    files::mark_description_pending(db, entry.id, account_id)?;
                }
                account.stats.kb_uploaded = account.stats.kb_uploaded.saturating_add(kilobytes);
                account.stats.files_uploaded = account.stats.files_uploaded.saturating_add(1);
                account.stats.minutes_added_today =
                    account.stats.minutes_added_today.saturating_add(reward);
                users::update(db, &account)?;
                Ok(Some(account))
            })
            .await;
        let result = match result {
            Ok(result) => result,
            Err(error) => {
                tokio::fs::remove_file(&destination).await?;
                return Err(error.into());
            }
        };
        let Some(updated) = result else {
            tokio::fs::remove_file(destination).await?;
            return Ok(false);
        };
        *user = updated;
        let filename = safe_line(&staged.name);
        login
            .log(
                StringId::LogFileUpload,
                &[
                    Param::Text(&filename),
                    Param::UInt(kilobytes.into()),
                    Param::Text(&user.name),
                ],
                b"+File upload %s (%lu KB) by %s",
            )
            .await?;
        tracing::info!(
            user = user.id,
            filename = %staged.name,
            size,
            "file upload completed"
        );
        Ok(true)
    }
}

async fn install_upload(
    paths: &SysPath,
    upload: &str,
    staged: &zmodem::StagedFile,
) -> Result<PathBuf> {
    let paths = paths.clone();
    let upload = upload.to_owned();
    let source = staged.path().to_path_buf();
    let name = staged.name.clone();
    tokio::task::spawn_blocking(move || {
        let upload_path = paths.resolve_existing(&upload)?;
        let destination =
            paths.resolve(&format!("{}\\{name}", upload.trim_end_matches(['\\', '/'])))?;
        ensure!(destination.parent() == Some(upload_path.as_path()));
        copy_new_file(&source, &destination)?;
        Ok(destination)
    })
    .await?
}

async fn receive_xmodem<R, W>(
    login: &Login,
    io: &mut LoginIo<R, W>,
    paths: &SysPath,
    upload: &str,
    name: String,
    protocol: i8,
) -> Result<Vec<zmodem::StagedFile>>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let mode = if protocol == -4 {
        xmodem::Mode::OneK
    } else {
        xmodem::Mode::Checksum
    };
    let mut transfer = io
        .begin_transfer(
            &login.displays,
            "xmodem",
            StringId::FileUploadStart,
            &[Param::Text("Xmodem")],
            b"\r\nStart a %s upload now.\r\n",
        )
        .await?;
    let mut sink = UploadBuffer::default();
    let result = xmodem::receive(
        &mut transfer.input,
        &mut transfer.output,
        &mut sink,
        mode,
        u64::try_from(MAX_UPLOAD_BYTES)?,
        TRANSFER_LIMIT,
    )
    .await
    .map_err(anyhow::Error::from)
    .and_then(|size| {
        let size = usize::try_from(size).context("Xmodem byte count is too large")?;
        sink.0.truncate(size);
        Ok(zmodem::ReceivedFile {
            name,
            modified: None,
            bytes: sink.0,
        })
    });
    let received = transfer.finish(result)?;
    Ok(vec![
        zmodem::stage_received_to_area(received, paths, upload).await?,
    ])
}

async fn receive_ymodem<R, W>(
    login: &Login,
    io: &mut LoginIo<R, W>,
    paths: &SysPath,
    upload: &str,
    protocol: i8,
) -> Result<Vec<zmodem::StagedFile>>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let mode = if protocol == -7 {
        ymodem::Mode::Streaming
    } else {
        ymodem::Mode::Batch
    };
    let mut transfer = io
        .begin_transfer(
            &login.displays,
            "ymodem",
            StringId::FileUploadStart,
            &[Param::Text("Ymodem")],
            b"\r\nStart a %s upload now.\r\n",
        )
        .await?;
    let result = ymodem::receive(
        &mut transfer.input,
        &mut transfer.output,
        mode,
        MAX_UPLOAD_FILES,
        u64::try_from(MAX_UPLOAD_BYTES)?,
        TRANSFER_LIMIT,
    )
    .await
    .map(|files| {
        files
            .into_iter()
            .map(|file| zmodem::ReceivedFile {
                name: file.name,
                modified: file.modified.and_then(|seconds| seconds.try_into().ok()),
                bytes: file.bytes,
            })
            .collect::<Vec<_>>()
    })
    .map_err(anyhow::Error::from);
    let received = transfer.finish(result)?;
    let mut staged = Vec::with_capacity(received.len());
    for file in received {
        staged.push(zmodem::stage_received_to_area(file, paths, upload).await?);
    }
    Ok(staged)
}

async fn receive_zmodem<R, W>(
    login: &Login,
    io: &mut LoginIo<R, W>,
    paths: &SysPath,
    upload: &str,
) -> Result<Vec<zmodem::StagedFile>>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let mut transfer = io
        .begin_transfer(
            &login.displays,
            "zmodem",
            StringId::FileUploadStart,
            &[Param::Text("Zmodem")],
            b"\r\nStart a %s upload now.\r\n",
        )
        .await?;
    let result = zmodem::receive_to_area(
        &mut transfer.input,
        &mut transfer.output,
        paths,
        upload,
        MAX_UPLOAD_BYTES,
        TRANSFER_LIMIT,
        None,
    )
    .await
    .map(|file| vec![file])
    .map_err(anyhow::Error::from);
    transfer.finish(result)
}

async fn upload_duplicate(database: &imp_store::Database, name: &str) -> Result<bool> {
    let name = name.to_owned();
    Ok(database
        .read_async(move |db| {
            Ok(files::locate(db, &name)?
                .iter()
                .any(|located| located.entry.data.as_file().is_some()))
        })
        .await?)
}

async fn run_upload_check(
    paths: &SysPath,
    command: &str,
    staged: &zmodem::StagedFile,
) -> Result<()> {
    let mut args = command_arguments(command)?.into_iter();
    let executable = args.next().context("empty upload-check command")?;
    let executable_path = paths
        .resolve_existing(&executable)
        .context("invalid upload-check executable")?
        .to_string_lossy()
        .into_owned();
    let mut process = Command::new(executable_path);
    process.args(args).arg(staged.path()).kill_on_drop(true);
    let mut child = {
        let _launch = imp_core::process::spawn_guard()?;
        process.spawn()?
    };
    let status = timeout(TRANSFER_LIMIT, child.wait())
        .await
        .context("upload-check command timed out")??;
    ensure!(status.success(), "upload-check command returned {status}");
    Ok(())
}

async fn extract_external_description(
    paths: &SysPath,
    archiver: &imp_config::Archiver,
    staged: &zmodem::StagedFile,
) -> Result<Option<Vec<String>>> {
    let Some(command) = archiver.format_command(ArchiverCommand::Extract, "payload", "FILE_ID.DIZ")
    else {
        return Ok(None);
    };
    let mut args = command_arguments(&command)?.into_iter();
    let Some(executable) = args.next() else {
        return Ok(None);
    };
    let directory = staged
        .path()
        .parent()
        .context("staged upload has no parent directory")?;
    let executable = if executable.contains(['/', '\\']) {
        paths
            .resolve_existing(&executable)?
            .to_string_lossy()
            .into_owned()
    } else {
        executable
    };
    let mut process = Command::new(executable);
    process.args(args).current_dir(directory).kill_on_drop(true);
    let mut child = {
        let _launch = imp_core::process::spawn_guard()?;
        process.spawn()?
    };
    let status = timeout(TRANSFER_LIMIT, child.wait()).await??;
    if !status.success() {
        return Ok(None);
    }
    let candidate = directory.join("FILE_ID.DIZ");
    let candidate = paths.resolve_existing(&candidate.to_string_lossy())?;
    ensure!(candidate.parent() == Some(directory));
    tokio::task::spawn_blocking(move || read_description_file(&candidate))
        .await
        .context("description worker failed")?
}

fn read_zip_description(path: &Path) -> Result<Option<Vec<String>>> {
    let file = std::fs::File::open(path)?;
    let mut archive = zip::ZipArchive::new(file)?;
    for index in 0..archive.len() {
        let member = archive.by_index(index)?;
        if !member
            .name()?
            .rsplit(['/', '\\'])
            .next()
            .is_some_and(|name| name.eq_ignore_ascii_case("FILE_ID.DIZ"))
        {
            continue;
        }
        if member.size() > MAX_DIZ_BYTES {
            return Ok(None);
        }
        let mut bytes = Vec::new();
        member.take(MAX_DIZ_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_DIZ_BYTES {
            return Ok(None);
        }
        return Ok(description_lines(&bytes));
    }
    Ok(None)
}

async fn upload_description_prompt<R, W>(
    login: &Login,
    io: &mut LoginIo<R, W>,
) -> Result<Vec<String>>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let value = prompt_line(
        login,
        io,
        StringId::FileUploadDescription,
        &[],
        b"\r\nFile description: ",
    )
    .await?;
    Ok(if value.is_empty() {
        Vec::new()
    } else {
        vec![safe_line(&value)]
    })
}

fn read_description_file(path: &Path) -> Result<Option<Vec<String>>> {
    let metadata = std::fs::metadata(path)?;
    if !metadata.is_file() || metadata.len() > MAX_DIZ_BYTES {
        return Ok(None);
    }
    let bytes = std::fs::read(path)?;
    Ok(description_lines(&bytes))
}

fn description_lines(bytes: &[u8]) -> Option<Vec<String>> {
    let text = Charset::Cp437.decode(bytes, ControlMode::Text).ok()?;
    clean_description(&text)
}

pub(in crate::menu) fn clean_description(text: &str) -> Option<Vec<String>> {
    let lines: Vec<_> = text
        .lines()
        .take(MAX_DESCRIPTION_LINES)
        .map(|line| safe_line(line.trim()))
        .filter(|line| !line.is_empty())
        .collect();
    (!lines.is_empty()).then_some(lines)
}

fn copy_new_file(source: &Path, destination: &Path) -> io::Result<()> {
    let mut output = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)?;
    let result = (|| {
        let mut input = std::fs::File::open(source)?;
        io::copy(&mut input, &mut output)?;
        output.sync_all()
    })();
    if result.is_err() {
        drop(output);
        let _ = std::fs::remove_file(destination);
    }
    result
}

fn command_arguments(command: &str) -> Result<Vec<String>> {
    let mut arguments = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    for character in command.chars() {
        match (quote, character) {
            (Some(open), close) if open == close => quote = None,
            (None, '\'' | '"') => quote = Some(character),
            (None, value) if value.is_whitespace() => {
                if !current.is_empty() {
                    arguments.push(std::mem::take(&mut current));
                }
            }
            (Some(_) | None, value) => current.push(value),
        }
    }
    ensure!(quote.is_none(), "unterminated quote in configured command");
    if !current.is_empty() {
        arguments.push(current);
    }
    Ok(arguments)
}

fn upload_reward_minutes(elapsed: Duration, reward_percent: u16) -> u32 {
    u32::try_from(elapsed.as_secs().saturating_mul(u64::from(reward_percent)) / 6000)
        .unwrap_or(u32::MAX)
}

#[derive(Default)]
struct UploadBuffer(Vec<u8>);

impl AsyncWrite for UploadBuffer {
    fn poll_write(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.get_mut().0.extend_from_slice(bytes);
        Poll::Ready(Ok(bytes.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::time::Duration;

    use super::{command_arguments, copy_new_file, upload_reward_minutes};

    #[test]
    fn configured_commands_keep_quoted_arguments_together() {
        assert_eq!(
            command_arguments(r#""Scanner Tools/checker" --scan 'file name.zip'"#).unwrap(),
            ["Scanner Tools/checker", "--scan", "file name.zip"]
        );
    }

    #[test]
    fn failed_exclusive_copy_does_not_delete_an_existing_file() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source");
        let destination = directory.path().join("destination");
        std::fs::write(&source, b"new").unwrap();
        std::fs::write(&destination, b"existing").unwrap();

        assert!(copy_new_file(&source, &destination).is_err());
        assert_eq!(std::fs::read(destination).unwrap(), b"existing");
    }

    #[test]
    fn upload_reward_converts_transfer_time_to_credited_minutes() {
        assert_eq!(upload_reward_minutes(Duration::from_secs(120), 50), 1);
        assert_eq!(upload_reward_minutes(Duration::from_secs(120), 0), 0);
    }
}
