use std::{fs, io::Read as _, path::Path, process::Stdio, time::Duration};

use anyhow::{Context as _, Result, ensure};
use imp_config::{
    Archiver, ArchiverCommand, DisplayFileKeyword, FileArea, FileAreaFlag, MenuCommand,
};
use imp_core::charset::{Charset, ControlMode};
use imp_display::language::StringId;
use imp_store::users::User;
use imp_term::Flow;
use tokio::{
    io::{AsyncRead, AsyncReadExt as _, AsyncWrite},
    process::Command,
    time::timeout,
};

use crate::login::{Login, LoginIo};

use super::{
    Session, Titles, area, file_prompt, has_flag, listing, matches, matches_mask, page,
    prompt_line, safe_line, unavailable,
};

const MAX_ARCHIVE: u64 = 64 * 1024 * 1024;
const MAX_TEXT: u64 = 1024 * 1024;
const MAX_OUTPUT: u64 = 128 * 1024;

impl Session<'_> {
    pub(super) async fn locate_files<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        active: &User,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let query = loop {
            let query = prompt_line(
                login,
                io,
                StringId::FileLocatePrompt,
                &[],
                b"\r\nSearch by filename mask or description (Enter exits): ",
            )
            .await?;
            if query != "?" {
                break query;
            }
            io.show(login, DisplayFileKeyword::LocateHelp, Some(active))
                .await;
        };
        if query.is_empty() {
            return Ok(());
        }
        let wildcard = query.contains(['*', '?']);
        let needle = query.to_lowercase();
        let mut lines = Vec::new();
        let mut total = 0;
        for area in self
            .file_entries(active)
            .into_iter()
            .filter_map(area)
            .filter(|area| {
                !has_flag(area, FileAreaFlag::Hidden) && !has_flag(area, FileAreaFlag::NoIndex)
            })
        {
            let mut entries = listing(&login.database, &area.name).await?;
            entries.retain(|entry| {
                entry.data.as_file().is_some_and(|file| {
                    if wildcard {
                        matches_mask(&file.name, &query)
                    } else {
                        file.name.to_lowercase().contains(&needle)
                            || file
                                .description
                                .iter()
                                .any(|description| description.to_lowercase().contains(&needle))
                    }
                })
            });
            let (count, rows) = self.file_rows(
                login,
                io,
                active,
                area,
                entries,
                Titles {
                    comments: false,
                    since: None,
                },
            )?;
            if count != 0 {
                lines.push(format!("\n{}\n", safe_line(&area.name)));
                lines.extend(rows);
                total += count;
            }
        }
        if page(io, active, lines).await? == Flow::Continue {
            matches(login, io, total).await?;
        }
        Ok(())
    }

    pub(super) async fn view_file<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &User,
        area: &FileArea,
        command: MenuCommand,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let only_archive = command == MenuCommand::FileContents;
        let help = if only_archive {
            DisplayFileKeyword::ContentsHelp
        } else {
            DisplayFileKeyword::FilenameFormat
        };
        let name = file_prompt(login, io, user, help).await?;
        if name.is_empty() {
            return Ok(());
        }
        let Some(file) = self
            .available_file(&login.database, user, area, &name)
            .await?
        else {
            return unavailable(login, io).await;
        };
        let archivers = self.system.preferences.archivers.clone();
        let preview =
            tokio::task::spawn_blocking(move || inspect(&file.path, &archivers, only_archive))
                .await??;
        match preview {
            Preview::Archive(rows) => {
                let count = rows.len();
                if page(io, user, rows).await? == Flow::Continue {
                    matches(login, io, count).await?;
                }
            }
            Preview::Text(rows) => {
                page(io, user, rows).await?;
            }
            Preview::External { scratch, line } => {
                let paths = self.system.paths.clone();
                let root =
                    tokio::task::spawn_blocking(move || paths.resolve_existing(".")).await??;
                page(io, user, external_view(scratch, &line, &root).await?).await?;
            }
            Preview::Binary => {
                io.prompt(
                    &login.displays,
                    StringId::FileBinary,
                    &[],
                    b"\r\nBinary files cannot be displayed as text.\r\n",
                )
                .await?;
            }
            Preview::Unavailable => unavailable(login, io).await?,
        }
        Ok(())
    }
}

enum Preview {
    Archive(Vec<String>),
    External {
        scratch: tempfile::TempDir,
        line: String,
    },
    Text(Vec<String>),
    Binary,
    Unavailable,
}

fn inspect(path: &Path, archivers: &[Archiver], only_archive: bool) -> Result<Preview> {
    let file = fs::File::open(path)?;
    let size = file.metadata()?.len();
    let ext = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default();
    let mut sample = Vec::new();
    (&file).take(MAX_TEXT + 1).read_to_end(&mut sample)?;
    if ext.eq_ignore_ascii_case("zip")
        || sample.starts_with(b"PK\x03\x04")
        || sample.starts_with(b"PK\x05\x06")
    {
        ensure!(size <= MAX_ARCHIVE, "ZIP exceeds the listing size limit");
        return Ok(Preview::Archive(zip_rows(file)?));
    }
    if let Some(preview) = external_archive(path, ext, sample.as_slice(), size, archivers)? {
        return Ok(preview);
    }
    if only_archive {
        return Ok(Preview::Unavailable);
    }
    let text = sample.strip_suffix(b"\x1a").unwrap_or(&sample);
    if sample.len() as u64 > MAX_TEXT
        || [b"MZ".as_slice(), b"GIF87a", b"GIF89a", b"\x1a", b"%PDF-"]
            .iter()
            .any(|prefix| text.starts_with(prefix))
        || text
            .iter()
            .any(|&byte| byte.is_ascii_control() && !matches!(byte, b'\r' | b'\n' | b'\t'))
    {
        return Ok(Preview::Binary);
    }
    Ok(Preview::Text(plain_rows(text)?))
}

fn zip_rows(mut file: fs::File) -> Result<Vec<String>> {
    use std::io::{Seek as _, SeekFrom};
    file.seek(SeekFrom::Start(0))?;
    let mut archive = zip::ZipArchive::new(file).context("read ZIP central directory")?;
    ensure!(archive.len() <= 4096, "archive has too many members");
    (0..archive.len())
        .map(|index| {
            let file = archive.by_index_raw(index)?;
            Ok(format!(
                "{:>10}  {}\n",
                file.size(),
                safe_line(&file.name()?)
            ))
        })
        .collect()
}

fn external_archive(
    path: &Path,
    ext: &str,
    sample: &[u8],
    size: u64,
    archivers: &[Archiver],
) -> Result<Option<Preview>> {
    let candidates = archivers.iter().filter(|archiver| archiver.view.is_some());
    let extension = candidates.clone().find(|archiver| {
        archiver
            .extension
            .as_deref()
            .is_some_and(|suffix| suffix.eq_ignore_ascii_case(ext))
    });
    if size > MAX_ARCHIVE {
        ensure!(
            extension.is_none(),
            "archive exceeds the listing size limit"
        );
        return Ok(None);
    }
    let mut bytes = None;
    let mut matched = None;
    for archiver in candidates.filter(|archiver| archiver.signature.is_some()) {
        let data = if size <= sample.len() as u64 {
            sample
        } else {
            if bytes.is_none() {
                let mut complete = Vec::new();
                fs::File::open(path)?
                    .take(MAX_ARCHIVE + 1)
                    .read_to_end(&mut complete)?;
                ensure!(
                    complete.len() as u64 <= MAX_ARCHIVE,
                    "archive exceeds the listing size limit"
                );
                bytes = Some(complete);
            }
            bytes.as_deref().unwrap_or_default()
        };
        if archiver
            .signature
            .as_ref()
            .is_some_and(|signature| signature.matches(data))
        {
            matched = Some(archiver);
            break;
        }
    }
    let Some(archiver) = matched.or(extension.filter(|archiver| archiver.signature.is_none()))
    else {
        return Ok(None);
    };
    let scratch = tempfile::tempdir()?;
    let ext = archiver
        .extension
        .as_deref()
        .filter(|suffix| {
            !suffix.is_empty()
                && suffix.len() <= 8
                && suffix.bytes().all(|ch| ch.is_ascii_alphanumeric())
        })
        .unwrap_or("DAT");
    let name = format!("ARCHIVE.{ext}");
    let line = archiver
        .format_command(ArchiverCommand::View, &name, "")
        .context("missing View command")?;
    let mut input = fs::File::open(path)?.take(MAX_ARCHIVE + 1);
    let mut output = fs::File::create(scratch.path().join(name))?;
    let copied = std::io::copy(&mut input, &mut output)?;
    ensure!(
        copied <= MAX_ARCHIVE,
        "archive exceeds the listing size limit"
    );
    Ok(Some(Preview::External { scratch, line }))
}

async fn external_view(
    scratch: tempfile::TempDir,
    line: &str,
    system_root: &Path,
) -> Result<Vec<String>> {
    let command = imp_xfer::command_line(line, system_root).context("invalid View command")?;
    let mut child = {
        let _launch = imp_core::process::spawn_guard()?;
        Command::from(command)
            .current_dir(scratch.path())
            .kill_on_drop(true)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?
    };
    let mut stdout = child
        .stdout
        .take()
        .context("archive viewer has no output pipe")?;
    let mut data = Vec::new();
    timeout(Duration::from_secs(30), async {
        (&mut stdout)
            .take(MAX_OUTPUT + 1)
            .read_to_end(&mut data)
            .await?;
        ensure!(
            data.len() as u64 <= MAX_OUTPUT,
            "archive listing exceeds the output limit"
        );
        let status = child.wait().await?;
        ensure!(status.success(), "archive viewer exited with {status}");
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context("archive viewer timed out")??;
    plain_rows(&data)
}

fn plain_rows(bytes: &[u8]) -> Result<Vec<String>> {
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => std::borrow::Cow::Borrowed(text),
        Err(_) => Charset::Cp437.decode(bytes, ControlMode::Text)?.into(),
    };
    Ok(text
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .lines()
        .map(|line| format!("{}\n", safe_line(&line.replace('\t', "    "))))
        .collect())
}
