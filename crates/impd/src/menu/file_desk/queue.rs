use std::ops::Range;

use anyhow::Result;
use imp_config::DisplayFileKeyword;
use imp_display::language::{Param, StringId};
use imp_store::{files::FileId, users::User};
use imp_term::Flow;
use tokio::io::{AsyncRead, AsyncWrite};

use crate::login::{Login, LoginIo};

use super::{Session, area, file_prompt, page, prompt_line, safe_line, unavailable};

const MAX_TAGS: usize = 100;
const ESTIMATE_BYTES_PER_SECOND: u64 = 3840;

pub(in crate::menu) struct DownloadTag {
    pub(in crate::menu) id: FileId,
    pub(in crate::menu) area: String,
    pub(in crate::menu) name: String,
}

impl Session<'_> {
    pub(super) async fn tag_downloads<R, W>(
        &mut self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &User,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        loop {
            let action = prompt_line(
                login,
                io,
                StringId::FileTagPrompt,
                &[],
                b"\r\nDownload queue: [A]dd [L]ist [D]elete [C]lear [Q]uit: ",
            )
            .await?;
            match action.to_ascii_lowercase().as_str() {
                "" | "q" => return Ok(()),
                "a" => self.add_download_tag(login, io, user).await?,
                "l" => self.list_download_tags(login, io, user).await?,
                "c" => self.downloads.clear(),
                "d" | "r" => {
                    let selection = prompt_line(
                        login,
                        io,
                        StringId::FileTagRemove,
                        &[],
                        b"\r\nRemove queue number or range (Enter cancels): ",
                    )
                    .await?;
                    if let Some(range) = tag_range(&selection, self.downloads.len()) {
                        self.downloads.drain(range);
                    } else if !selection.is_empty() {
                        unavailable(login, io).await?;
                    }
                }
                _ => unavailable(login, io).await?,
            }
        }
    }

    async fn add_download_tag<R, W>(
        &mut self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &User,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let Some(area) = self.current_file_area(user) else {
            return unavailable(login, io).await;
        };
        let name = file_prompt(login, io, user, DisplayFileKeyword::FilenameFormat).await?;
        if name.is_empty() {
            return Ok(());
        }
        let Some(file) = self
            .available_file(&login.database, user, area, &name)
            .await?
        else {
            return unavailable(login, io).await;
        };
        let (id, fallback): (_, &[u8]) = if self.downloads.iter().any(|tag| tag.id == file.id) {
            (
                StringId::FileTagDuplicate,
                b"\r\nAlready in the download queue.\r\n",
            )
        } else if self.downloads.len() == MAX_TAGS {
            (
                StringId::FileTagFull,
                b"\r\nThe download queue is full.\r\n",
            )
        } else {
            self.downloads.push(DownloadTag {
                id: file.id,
                area: area.name.clone(),
                name: file.name,
            });
            (
                StringId::FileTagged,
                b"\r\nAdded to the download queue.\r\n",
            )
        };
        io.prompt(&login.displays, id, &[], fallback).await
    }

    async fn list_download_tags<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &User,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let areas: Vec<_> = self
            .file_entries(user)
            .into_iter()
            .filter_map(area)
            .collect();
        let mut rows = Vec::new();
        let mut bytes = 0_u64;
        let offline =
            login
                .displays
                .plain_text(StringId::FileOffline, &[], b"offline", io.language)?;
        for (index, tag) in self.downloads.iter().enumerate() {
            let mut available = None;
            if let Some(area) = areas.iter().find(|area| area.name == tag.area) {
                available = self
                    .available_file(&login.database, user, area, &tag.name)
                    .await?;
            }
            if let Some(file) = available.filter(|file| file.id == tag.id) {
                rows.push(format!(
                    "{:>3}  {} / {}  {}\n",
                    index + 1,
                    safe_line(&tag.area),
                    safe_line(&file.name),
                    file.size,
                ));
                bytes = bytes.saturating_add(file.size);
            } else {
                rows.push(format!("{:>3}  {offline}\n", index + 1));
            }
        }
        if page(io, user, rows).await? == Flow::Continue {
            io.prompt(
                &login.displays,
                StringId::FileTagTotal,
                &[
                    Param::UInt(bytes),
                    Param::UInt(bytes.div_ceil(ESTIMATE_BYTES_PER_SECOND)),
                    Param::UInt(ESTIMATE_BYTES_PER_SECOND),
                ],
                b"\r\nQueue: %lu bytes, estimated %lu s at %lu bytes/s.\r\n",
            )
            .await?;
        }
        Ok(())
    }
}

fn tag_range(selection: &str, count: usize) -> Option<Range<usize>> {
    let (start, end) = selection.split_once('-').unwrap_or((selection, selection));
    let start = start.trim().parse::<usize>().ok()?.checked_sub(1)?;
    let end = end.trim().parse::<usize>().ok()?;
    (start < end && end <= count).then_some(start..end)
}
