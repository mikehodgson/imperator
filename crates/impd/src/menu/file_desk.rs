mod external;
mod operations;
mod upload;
pub(super) use upload::{
    MAX_DIZ_BYTES, MAX_UPLOAD_BYTES, TRANSFER_LIMIT as UPLOAD_TIME_LIMIT, UploadOutcome,
    clean_description,
};

use std::time::Duration;
use std::{fmt::Write as _, fs, path::PathBuf};

use anyhow::{Result, bail, ensure};
use imp_config::{
    AccessClass, AccessFlag, AreaEntry, DisplayFileKeyword, FileArea, FileAreaFlag, MaxCtlSettings,
    MenuCommand, MenuHotkey, SessionKeyword,
};
use imp_core::access::AccessContext;
use imp_display::language::{Param, StringId};
use imp_paths::{PathError, SysPath};
use imp_store::{
    Database,
    callers::CallerFlags,
    files::{self, Entry, EntryData, FileData, FileFlags, FileId},
    users::{self, User},
};
use imp_term::{Echo, Flow, PagedOutput, Terminal};
use imp_xfer::{Direction, xmodem, ymodem, zmodem};
use jiff::{
    Timestamp, ZonedDateTime,
    civil::{Date, DateTime},
};
use tokio::io::{AsyncRead, AsyncWrite};

use crate::login::{Login, LoginIo};

use super::{
    Session, access_context,
    change::saved,
    message_areas::{Admission, area_password},
    message_reader::{safe_line, screen_settings},
};

type AreaEntryRef<'a> = &'a AreaEntry<FileArea>;

pub(super) struct AvailableFile {
    id: FileId,
    pub(super) name: String,
    pub(super) path: PathBuf,
    pub(super) size: u64,
    free_bytes: bool,
}

#[derive(Clone, Copy)]
struct Titles {
    comments: bool,
    since: Option<DateTime>,
}

pub(super) struct FileDateStyle {
    automatic: bool,
    format: &'static str,
}

impl FileDateStyle {
    pub(super) fn load(settings: &MaxCtlSettings) -> Self {
        let date = settings
            .session
            .iter()
            .rev()
            .find(|entry| entry.keyword == SessionKeyword::FileDate);
        let mode = date
            .and_then(|entry| entry.arguments.first())
            .map(|token| token.text.to_ascii_lowercase());
        let format = date
            .and_then(|entry| entry.arguments.get(1))
            .map_or(mode.as_deref(), |token| Some(token.text.as_str()));
        Self {
            automatic: mode.as_deref() == Some("automatic"),
            format: match format {
                Some("dd-mm-yy") => "%d-%m-%y",
                Some("yy-mm-dd") => "%y-%m-%d",
                Some("yymmdd") => "%y%m%d",
                Some("mm/dd/yy") => "%m/%d/%y",
                _ => "%m-%d-%y",
            },
        }
    }
}

impl<'a> Session<'a> {
    pub(super) async fn file_desk<R, W>(
        &mut self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &mut User,
        command: MenuCommand,
        hotkey: Option<MenuHotkey>,
        argument: &str,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let id = user.id;
        let mut active = login
            .database
            .read_async(move |db| users::get_active(db, id))
            .await?;
        let result = match command {
            MenuCommand::FileArea => self.select_file_area(login, io, &mut active, hotkey).await,
            MenuCommand::FileNewFiles => self.new_files(login, io, &mut active).await,
            MenuCommand::FileLocate => self.locate_files(login, io, &active).await,
            MenuCommand::FileTag => self.tag_downloads(login, io, &active).await,
            _ => {
                self.current_file_command(login, io, &mut active, command, argument)
                    .await
            }
        };
        user.file_area = active.file_area;
        user.new_files_since = active.new_files_since;
        user.stats = active.stats;
        if let Err(error) = result {
            if error.is::<super::ProgramEndedCall>() {
                return Err(error);
            }
            tracing::warn!(node = self.node, %error, command = command.keyword(), "file desk command failed");
            return io
                .prompt(
                    &login.displays,
                    StringId::FileReadError,
                    &[],
                    b"\r\nThe file listing or view could not be read.\r\n",
                )
                .await;
        }
        Ok(())
    }

    pub(super) fn file_entries(&self, user: &User) -> Vec<AreaEntryRef<'a>> {
        self.file_candidates(user)
            .into_iter()
            .filter(|entry| area(entry).is_none_or(|area| self.can_visit_file_area(area, user)))
            .collect()
    }

    fn file_candidates(&self, user: &User) -> Vec<AreaEntryRef<'a>> {
        fn collect<'a>(
            entries: &'a [AreaEntry<FileArea>],
            access: &imp_core::access::AccessEvaluator,
            user: &AccessContext,
            out: &mut Vec<AreaEntryRef<'a>>,
        ) {
            for entry in entries {
                let acs = match entry {
                    AreaEntry::Area(area) => area.access.as_deref(),
                    AreaEntry::Division(group) => Some(group.access.as_str()),
                };
                if allowed(access, user, acs) {
                    out.push(entry);
                    if let AreaEntry::Division(group) = entry {
                        collect(&group.children, access, user, out);
                    }
                }
            }
        }
        let mut entries = Vec::new();
        collect(
            &self.system.file_areas,
            &self.system.access,
            &access_context(user),
            &mut entries,
        );
        entries
    }

    fn can_visit_file_area(&self, area: &FileArea, user: &User) -> bool {
        let Some(gate) = area.barricades.first() else {
            return true;
        };
        self.admitted_file_area.as_ref().is_some_and(|(name, _)| {
            name.eq_ignore_ascii_case(&area.name) && name.eq_ignore_ascii_case(&user.file_area)
        }) || matches!(self.system.barricades.check(&gate.file, user, None), Admission::Granted(grant)
            if self.system.grant(&mut access_context(user), grant))
    }

    pub(super) fn current_file_area(&self, user: &User) -> Option<&FileArea> {
        let mut areas = self.file_entries(user).into_iter().filter_map(area);
        if user.file_area.is_empty() {
            areas.find(|area| !has_flag(area, FileAreaFlag::Hidden) && area.barricades.is_empty())
        } else {
            areas.find(|area| area.name.eq_ignore_ascii_case(&user.file_area))
        }
    }

    async fn select_file_area<R, W>(
        &mut self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &mut User,
        hotkey: Option<MenuHotkey>,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let available = self.file_candidates(user);
        let mut division = "";
        let mut input = match hotkey {
            Some(MenuHotkey::Char(']')) => "+",
            Some(MenuHotkey::Char('[')) => "-",
            _ => "",
        }
        .to_owned();
        let selected = loop {
            let rows: Vec<_> = available
                .iter()
                .copied()
                .filter(|entry| {
                    let (parent, _) = relative(entry);
                    parent.eq_ignore_ascii_case(division)
                        && !area(entry).is_some_and(|area| has_flag(area, FileAreaFlag::Hidden))
                })
                .collect();
            if input.is_empty() {
                let flow = if let Some(format) = &self.system.file_area_format {
                    page_area_rows(io, user, formatted_area_rows(&rows, division, format)).await?
                } else {
                    page(io, user, area_rows(&rows)).await?
                };
                if flow == Flow::Stop {
                    return Ok(());
                }
                input = prompt_line(
                    login,
                    io,
                    StringId::FileAreaPrompt,
                    &[],
                    b"\r\nFile area name or number, .. for parent, Enter to exit: ",
                )
                .await?;
            }
            match input.as_str() {
                "" => return Ok(()),
                ".." => division = division.rsplit_once('.').map_or("", |(parent, _)| parent),
                "+" | "]" | "-" | "[" => {
                    let permitted: Vec<_> = available
                        .iter()
                        .copied()
                        .filter(|entry| {
                            area(entry).is_none_or(|area| self.can_visit_file_area(area, user))
                        })
                        .collect();
                    break adjacent(&permitted, user, matches!(input.as_str(), "-" | "["));
                }
                _ => {
                    let qualified = if division.is_empty() {
                        input.clone()
                    } else {
                        format!("{division}.{input}")
                    };
                    let found = input
                        .parse::<usize>()
                        .ok()
                        .and_then(|n| n.checked_sub(1))
                        .and_then(|n| rows.get(n).copied())
                        .or_else(|| {
                            available
                                .iter()
                                .copied()
                                .find(|entry| tag(entry).eq_ignore_ascii_case(&qualified))
                        })
                        .or_else(|| {
                            available
                                .iter()
                                .copied()
                                .find(|entry| tag(entry).eq_ignore_ascii_case(&input))
                        });
                    if let Some(AreaEntry::Division(group)) = found {
                        division = &group.qualified_name;
                        if !group.display_file.is_empty() {
                            super::show_file(login, io, user, &group.display_file).await?;
                        }
                    } else {
                        break found.and_then(area);
                    }
                }
            }
            input.clear();
        };
        self.enter_file_area(login, io, user, selected).await
    }

    async fn enter_file_area<R, W>(
        &mut self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &mut User,
        selected: Option<&FileArea>,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let Some(selected) = selected else {
            return unavailable(login, io).await;
        };
        let grant = if let Some(gate) = selected.barricades.first() {
            let mut admission = self.system.barricades.check(&gate.file, user, None);
            if matches!(admission, Admission::Password) {
                let password = area_password(login, io).await?;
                admission = self
                    .system
                    .barricades
                    .check(&gate.file, user, Some(password.trim()));
            }
            let Admission::Granted(grant) = admission else {
                return unavailable(login, io).await;
            };
            if !self.system.grant(&mut access_context(user), grant) {
                return unavailable(login, io).await;
            }
            Some((selected.name.clone(), grant.to_owned()))
        } else {
            None
        };
        let name = selected.name.clone();
        let id = user.id;
        let stored = name.clone();
        login
            .database
            .write_async(move |db| {
                let mut account = users::get_active(db, id)?;
                account.file_area = stored;
                users::update(db, &account)
            })
            .await?;
        user.file_area = name;
        self.admitted_file_area = grant;
        saved(&login.displays, io).await
    }

    async fn current_file_command<R, W>(
        &mut self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &mut User,
        command: MenuCommand,
        argument: &str,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        match command {
            MenuCommand::FileKill => {
                return self.file_kill(login, io, user, argument).await;
            }
            MenuCommand::FileHurl => {
                return self.file_hurl(login, io, user, argument).await;
            }
            MenuCommand::FileOverride => {
                return self.file_override(login, io, user, argument).await;
            }
            _ => {}
        }
        let Some(area) = self.current_file_area(user).cloned() else {
            return unavailable(login, io).await;
        };
        match command {
            MenuCommand::FileTitles => {
                let entries = listing(&login.database, &area.name).await?;
                let (_, rows) = self.file_rows(
                    login,
                    io,
                    user,
                    &area,
                    entries,
                    Titles {
                        comments: true,
                        since: user.last_call_at,
                    },
                )?;
                page(io, user, rows).await?;
            }
            MenuCommand::FileRaw => self.raw_files(login, io, user, &area).await?,
            MenuCommand::FileContents | MenuCommand::FileView => {
                self.view_file(login, io, user, &area, command).await?;
            }
            MenuCommand::FileDownload => {
                self.download_files(login, io, user, &area, argument)
                    .await?;
            }
            MenuCommand::FileUpload => {
                self.upload_files(login, io, user, &area, argument).await?;
            }
            _ => bail!("not a current-file-area command"),
        }
        Ok(())
    }

    async fn download_files<R, W>(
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
        let Some(selected) = self
            .resolve_download_selection(login, io, user, area, argument)
            .await?
        else {
            return unavailable(login, io).await;
        };
        let Some(protocol) = self
            .file_protocol(login, io, user, Direction::Download)
            .await?
        else {
            return unavailable(login, io).await;
        };
        if !self.allow_downloads(user, &selected) {
            return unavailable(login, io).await;
        }
        if protocol >= 0 {
            return Box::pin(self.external_files(
                login,
                io,
                user,
                external::Request {
                    protocol,
                    direction: Direction::Download,
                    area,
                    selected,
                    requested: "",
                },
            ))
            .await;
        }
        let Some(protocol_name) = transfer_protocol_name(protocol) else {
            return unavailable(login, io).await;
        };
        if matches!(protocol, -2 | -4) && selected.len() != 1 {
            return unavailable(login, io).await;
        }
        let receipts = match transfer_files(login, io, &selected, protocol, protocol_name).await {
            Ok(receipts) => receipts,
            Err(error) => {
                tracing::warn!(user = user.id, %error, "file download did not complete");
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
        let delivered: Vec<_> = selected
            .into_iter()
            .zip(receipts)
            .filter_map(|(file, received)| received.then_some(file))
            .collect();
        if delivered.is_empty() {
            tracing::info!(user = user.id, "client skipped all offered files");
            return Ok(());
        }
        self.record_downloads(login, user, &delivered, protocol_name)
            .await
    }

    async fn resolve_download_selection<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &User,
        area: &FileArea,
        argument: &str,
    ) -> Result<Option<Vec<AvailableFile>>>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let request = if argument.trim().is_empty() {
            file_prompt(login, io, user, DisplayFileKeyword::FilenameFormat).await?
        } else {
            argument.trim().to_owned()
        };
        let selected = if request.eq_ignore_ascii_case("queue") {
            let areas: Vec<_> = self
                .file_entries(user)
                .into_iter()
                .filter_map(|entry| match entry {
                    AreaEntry::Area(area) => Some(area.clone()),
                    AreaEntry::Division(_) => None,
                })
                .collect();
            let mut selected = Vec::new();
            for tag in &self.downloads {
                let Some(area) = areas.iter().find(|area| area.name == tag.area) else {
                    continue;
                };
                if let Some(file) = self
                    .available_file(&login.database, user, area, &tag.name)
                    .await?
                    .filter(|file| file.id == tag.id)
                {
                    selected.push(file);
                }
            }
            selected
        } else if request.is_empty() {
            Vec::new()
        } else {
            let mut selected = Vec::new();
            for name in request.split_whitespace() {
                let Some(file) = self
                    .available_file(&login.database, user, area, name)
                    .await?
                else {
                    return Ok(None);
                };
                if !selected
                    .iter()
                    .any(|entry: &AvailableFile| entry.id == file.id)
                {
                    selected.push(file);
                }
            }
            selected
        };
        Ok((!selected.is_empty()).then_some(selected))
    }

    async fn file_protocol<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &User,
        direction: Direction,
    ) -> Result<Option<i8>>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let upload = direction == Direction::Upload;
        let external: Vec<_> = self
            .system
            .preferences
            .protocols
            .iter()
            .enumerate()
            .filter(|(_, protocol)| protocol.io(upload).is_some())
            .filter_map(|(index, protocol)| {
                Some((i8::try_from(index).ok()?, protocol.name.as_str()))
            })
            .collect();
        let preferred = user.settings.default_protocol;
        if preferred < -1 || external.iter().any(|&(index, _)| index == preferred) {
            return Ok(Some(preferred));
        }
        let answer = if external.is_empty() {
            prompt_line(
                login,
                io,
                StringId::FileProtocolPrompt,
                &[],
                b"\r\nTransfer protocol [XMODEM/YMODEM/ZMODEM]: ",
            )
            .await?
        } else {
            let names = external
                .iter()
                .map(|(_, name)| *name)
                .collect::<Vec<_>>()
                .join("/");
            prompt_line(
                login,
                io,
                StringId::FileExternalProtocolPrompt,
                &[Param::Text(&names)],
                b"\r\nTransfer protocol [XMODEM/YMODEM/ZMODEM/%s]: ",
            )
            .await?
        };
        Ok(protocol_number(&answer).or_else(|| {
            external
                .iter()
                .find(|(_, name)| name.eq_ignore_ascii_case(answer.trim()))
                .map(|&(index, _)| index)
        }))
    }

    pub(super) fn allow_downloads(&self, user: &User, files: &[AvailableFile]) -> bool {
        let Some(class) = self.system.file_access_class(user) else {
            return false;
        };
        let allowed = download_limits_allow(class, user, files);
        if !allowed {
            self.record_caller_flag(CallerFlags::DL_LIMIT);
        }
        allowed
    }

    pub(super) async fn record_downloads(
        &mut self,
        login: &Login,
        user: &mut User,
        selected: &[AvailableFile],
        protocol: &str,
    ) -> Result<()> {
        let ids: Vec<_> = selected.iter().map(|file| file.id).collect();
        let file_count: u32 = ids.len().try_into()?;
        let kilobytes = u32::try_from(download_kilobytes(selected).min(u64::from(u32::MAX)))
            .unwrap_or(u32::MAX);
        let account_id = user.id;
        let updated = login
            .database
            .write_async(move |db| {
                let mut account = users::get_active(db, account_id)?;
                for id in &ids {
                    files::record_download(db, *id)?;
                }
                account.stats.kb_downloaded = account.stats.kb_downloaded.saturating_add(kilobytes);
                account.stats.kb_downloaded_today =
                    account.stats.kb_downloaded_today.saturating_add(kilobytes);
                account.stats.files_downloaded =
                    account.stats.files_downloaded.saturating_add(file_count);
                account.stats.files_downloaded_today = account
                    .stats
                    .files_downloaded_today
                    .saturating_add(file_count);
                users::update(db, &account)?;
                Ok(account)
            })
            .await?;
        *user = updated;
        self.downloads
            .retain(|tag| !selected.iter().any(|file| tag.id == file.id));
        let names = selected
            .iter()
            .map(|file| safe_line(&file.name))
            .collect::<Vec<_>>()
            .join(", ");
        login
            .log(
                StringId::LogFileDownload,
                &[
                    Param::Text(&names),
                    Param::UInt(u64::from(kilobytes)),
                    Param::Text(&user.name),
                ],
                b"+File download %s (%lu KB) by %s",
            )
            .await?;
        tracing::info!(
            user = user.id,
            files = selected.len(),
            kilobytes,
            protocol,
            "file download completed"
        );
        Ok(())
    }

    async fn raw_files<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &User,
        area: &FileArea,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let pattern = file_prompt(login, io, user, DisplayFileKeyword::FilenameFormat).await?;
        let pattern = if pattern.is_empty() {
            "*.*".into()
        } else {
            pattern
        };
        if !filename(&pattern) {
            return unavailable(login, io).await;
        }
        let Some(directory) = area.download.clone() else {
            return unavailable(login, io).await;
        };
        let paths = self.system.paths.clone();
        let entries = listing(&login.database, &area.name).await?;
        let denied: std::collections::HashSet<_> = entries
            .into_iter()
            .filter_map(|entry| {
                let file = entry.data.as_file()?;
                (!self.file_visible(user, file)).then(|| file.name.to_ascii_uppercase())
            })
            .collect();
        let rows =
            tokio::task::spawn_blocking(move || raw_rows(&paths, &directory, &pattern, &denied))
                .await??;
        let count = rows.len();
        if page(io, user, rows).await? == Flow::Continue {
            matches(login, io, count).await?;
        }
        Ok(())
    }

    async fn new_files<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &mut User,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let default = user.new_files_since;
        let label = default.map_or_else(|| "-".into(), |date| date.date().to_string());
        let input = prompt_line(
            login,
            io,
            StringId::FileSincePrompt,
            &[Param::Text(&label)],
            b"\r\nNew files since YYYY-MM-DD [%s] (Enter uses default): ",
        )
        .await?;
        let since = if input.is_empty() {
            default
        } else {
            let Ok(date) = input.parse::<Date>() else {
                return unavailable(login, io).await;
            };
            Some(date.at(0, 0, 0, 0))
        };
        let now = ZonedDateTime::now().datetime();
        if since.is_some_and(|date| date > now) {
            return unavailable(login, io).await;
        }
        let areas: Vec<_> = self
            .file_entries(user)
            .into_iter()
            .filter_map(area)
            .filter(|area| {
                ![
                    FileAreaFlag::NoNew,
                    FileAreaFlag::Hidden,
                    FileAreaFlag::NoIndex,
                ]
                .into_iter()
                .any(|flag| has_flag(area, flag))
            })
            .collect();
        let mut results = Vec::new();
        for area in areas {
            let mut entries = listing(&login.database, &area.name).await?;
            entries.retain(|entry| {
                entry.data.as_file().is_some_and(|file| {
                    file.upload_date
                        .or(file.file_date)
                        .is_some_and(|date| date <= now && since.is_none_or(|since| date >= since))
                })
            });
            let (count, rows) = self.file_rows(
                login,
                io,
                user,
                area,
                entries,
                Titles {
                    comments: false,
                    since,
                },
            )?;
            if count != 0 {
                results.push((safe_line(&area.name), rows));
            }
        }
        let count = results.iter().map(|(_, rows)| rows.len()).sum::<usize>();
        let rows = results
            .into_iter()
            .flat_map(|(tag, rows)| std::iter::once(format!("\n{tag}\n")).chain(rows))
            .collect();
        if page(io, user, rows).await? == Flow::Continue {
            matches(login, io, count).await?;
            let id = user.id;
            login
                .database
                .write_async(move |db| {
                    let mut account = users::get_active(db, id)?;
                    account.new_files_since = Some(
                        account
                            .new_files_since
                            .map_or(now, |previous| previous.max(now)),
                    );
                    users::update(db, &account)
                })
                .await?;
            user.new_files_since = Some(now);
        }
        Ok(())
    }

    fn file_visible(&self, user: &User, file: &FileData) -> bool {
        !file.flags.contains(FileFlags::DELETED)
            && allowed(
                &self.system.access,
                &access_context(user),
                file.access.as_deref(),
            )
    }

    fn file_rows<R, W>(
        &self,
        login: &Login,
        io: &LoginIo<R, W>,
        user: &User,
        area: &FileArea,
        entries: Vec<Entry>,
        options: Titles,
    ) -> Result<(usize, Vec<String>)> {
        let offline =
            login
                .displays
                .plain_text(StringId::FileOffline, &[], b"offline", io.language)?;
        let width = usize::from(screen_settings(user, io.caps.screen_size).width);
        let mut count = 0;
        let mut rows = Vec::new();
        for entry in entries {
            match entry.data {
                EntryData::Comment { text, .. } if options.comments => {
                    rows.push(format!("{}\n", safe_line(&text)));
                }
                EntryData::File(file) if self.file_visible(user, &file) => {
                    rows.push(title_row(
                        &self.system.file_dates,
                        area,
                        &file,
                        &offline,
                        width,
                        options.since,
                    ));
                    count += 1;
                }
                _ => {}
            }
        }
        Ok((count, rows))
    }

    pub(super) fn file_downloadable(&self, user: &User, file: &FileData) -> bool {
        self.file_visible(user, file)
            && !file.flags.contains(FileFlags::OFFLINE)
            && file.password.as_deref().is_none_or(str::is_empty)
    }

    pub(super) async fn available_file(
        &self,
        database: &Database,
        user: &User,
        area: &FileArea,
        name: &str,
    ) -> Result<Option<AvailableFile>> {
        if !filename(name) || name.contains(['*', '?']) {
            return Ok(None);
        }
        let tag = area.name.clone();
        let snapshot = user.clone();
        let name = name.to_owned();
        let file = database
            .read_async(move |db| {
                let current = users::get_active(db, snapshot.id)?;
                if !super::message_actions::same_access(&current, &snapshot)
                    || current.file_area != snapshot.file_area
                {
                    return Ok(None);
                }
                let Some(area) = files::area_by_tag(db, &tag)? else {
                    return Ok(None);
                };
                let entry = files::find(db, area.id, &name)?;
                Ok(entry.and_then(|entry| match entry.data {
                    EntryData::File(file) => Some((entry.id, file)),
                    EntryData::Comment { .. } => None,
                }))
            })
            .await?;
        let Some((id, file)) = file.filter(|(_, file)| self.file_downloadable(user, file)) else {
            return Ok(None);
        };
        let free_bytes =
            file.flags.contains(FileFlags::NOBYTES) || has_flag(area, FileAreaFlag::FreeBytes);
        let Some(directory) = file.path.as_deref().or(area.download.as_deref()) else {
            return Ok(None);
        };
        ensure!(
            filename(&file.name) && !file.name.contains(['*', '?']),
            "invalid indexed filename"
        );
        let paths = self.system.paths.clone();
        let path = format!(r"{}\{}", directory.trim_end_matches(['\\', '/']), file.name);
        let directory = directory.to_owned();
        tokio::task::spawn_blocking(move || match paths.resolve_existing(&path) {
            Ok(resolved) => {
                let directory = paths.resolve_existing(&directory)?;
                let metadata = fs::metadata(&resolved)?;
                Ok(
                    (resolved.parent() == Some(directory.as_path()) && metadata.is_file())
                        .then_some(AvailableFile {
                            id,
                            name: file.name,
                            path: resolved,
                            size: metadata.len(),
                            free_bytes,
                        }),
                )
            }
            Err(PathError::NotFound(_)) => Ok(None),
            Err(error) => Err(error.into()),
        })
        .await?
    }
}

impl super::Menus {
    pub(super) fn file_access_class(&self, user: &User) -> Option<&AccessClass> {
        self.access_classes
            .iter()
            .filter(|class| class.level <= user.priv_level)
            .max_by_key(|class| class.level)
    }
}

pub(super) fn entry_allowed(
    access: &imp_core::access::AccessEvaluator,
    caller: &AccessContext,
    entry: &AreaEntry<FileArea>,
) -> bool {
    let acs = match entry {
        AreaEntry::Area(area) if area.barricades.is_empty() => area.access.as_deref(),
        AreaEntry::Area(_) => return false,
        AreaEntry::Division(group) => Some(group.access.as_str()),
    };
    allowed(access, caller, acs)
}

fn allowed(
    access: &imp_core::access::AccessEvaluator,
    caller: &AccessContext,
    acs: Option<&str>,
) -> bool {
    access
        .evaluate(acs.unwrap_or_default(), caller)
        .unwrap_or_else(|error| {
            tracing::warn!(%error, "invalid file-area or file ACS");
            false
        })
}

fn area(entry: &AreaEntry<FileArea>) -> Option<&FileArea> {
    match entry {
        AreaEntry::Area(area) => Some(area),
        AreaEntry::Division(_) => None,
    }
}

fn tag(entry: &AreaEntry<FileArea>) -> &str {
    match entry {
        AreaEntry::Area(area) => &area.name,
        AreaEntry::Division(group) => &group.qualified_name,
    }
}

fn relative(entry: &AreaEntry<FileArea>) -> (&str, &str) {
    let tag = tag(entry);
    tag.rsplit_once('.').unwrap_or(("", tag))
}

fn area_rows(entries: &[AreaEntryRef<'_>]) -> Vec<String> {
    entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let label = match entry {
                AreaEntry::Area(area) => area.description.as_deref().unwrap_or_default(),
                AreaEntry::Division(group) => &group.description,
            };
            format!(
                "{:>3}  {:<12} {}\n",
                index + 1,
                safe_line(relative(entry).1),
                safe_line(label)
            )
        })
        .collect()
}

pub(super) fn area_format(settings: &MaxCtlSettings) -> Option<String> {
    settings.session.iter().rev().find_map(|setting| {
        if setting.keyword != SessionKeyword::Format
            || !setting
                .arguments
                .first()
                .is_some_and(|token| token.is_keyword("FileFormat"))
        {
            return None;
        }
        let tokens = &setting.arguments[1..];
        let mut format = String::new();
        for (index, token) in tokens.iter().enumerate() {
            if let Some(previous) = index.checked_sub(1).map(|index| &tokens[index]) {
                let end = previous.location.column
                    + previous.text.chars().count()
                    + usize::from(previous.quoted) * 2;
                format.push_str(&" ".repeat(token.location.column.saturating_sub(end).min(256)));
            }
            format.push_str(&token.text);
        }
        Some(format)
    })
}

fn formatted_area_rows(entries: &[AreaEntryRef<'_>], division: &str, format: &str) -> Vec<String> {
    entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let name = tag(entry);
            let description = match entry {
                AreaEntry::Area(area) => area.description.as_deref().unwrap_or_default(),
                AreaEntry::Division(group) => &group.description,
            };
            let path = area(entry)
                .and_then(|area| area.download.as_deref())
                .unwrap_or_default();
            let mut output = String::new();
            let mut chars = format.chars().peekable();
            let mut suppress = 0usize;
            while let Some(ch) = chars.next() {
                if ch != '%' {
                    output.push(ch);
                    continue;
                }
                let left = chars.next_if_eq(&'-').is_some();
                let mut width = String::new();
                while chars.peek().is_some_and(char::is_ascii_digit) {
                    width.push(chars.next().unwrap_or_default());
                }
                let width = width.parse::<usize>().unwrap_or(0).min(256);
                let precision = if chars.next_if_eq(&'.').is_some() {
                    let mut digits = String::new();
                    while chars.peek().is_some_and(char::is_ascii_digit) {
                        digits.push(chars.next().unwrap_or_default());
                    }
                    Some(digits.parse::<usize>().unwrap_or(0).min(256))
                } else {
                    None
                };
                let Some(code) = chars.next() else { break };
                if code == 'c' {
                    if width > 1 && (index + 1) % width != 0 {
                        suppress = precision.unwrap_or(1);
                    }
                    continue;
                }
                let value = match code {
                    '#' => safe_line(name),
                    'a' => safe_line(if division.is_empty() {
                        name
                    } else {
                        relative(entry).1
                    }),
                    'd' => safe_line(name.rsplit_once('.').map_or(name, |(parent, _)| parent)),
                    'n' => safe_line(description),
                    'l' | 'p' => safe_line(path),
                    'x' => {
                        let hex: String = chars.by_ref().take(2).collect();
                        u8::from_str_radix(&hex, 16)
                            .ok()
                            .map_or_else(String::new, |byte| {
                                if byte.is_ascii() {
                                    char::from(byte).to_string()
                                } else {
                                    char::from_u32(0xe000 + u32::from(byte))
                                        .unwrap_or_default()
                                        .to_string()
                                }
                            })
                    }
                    '%' => "%".into(),
                    _ => String::new(),
                };
                if suppress > 0 {
                    suppress -= 1;
                    continue;
                }
                let value: String = value
                    .chars()
                    .take(precision.unwrap_or(usize::MAX))
                    .collect();
                let padding = " ".repeat(width.saturating_sub(value.chars().count()));
                if left {
                    output.push_str(&value);
                    output.push_str(&padding);
                } else {
                    output.push_str(&padding);
                    output.push_str(&value);
                }
            }
            output
        })
        .collect()
}

fn adjacent<'a>(
    entries: &[AreaEntryRef<'a>],
    user: &User,
    backwards: bool,
) -> Option<&'a FileArea> {
    let mut areas: Vec<_> = entries.iter().copied().filter_map(area).collect();
    if backwards {
        areas.reverse();
    }
    let start = areas
        .iter()
        .position(|area| area.name.eq_ignore_ascii_case(&user.file_area))
        .map_or(0, |index| index + 1);
    areas[start..]
        .iter()
        .copied()
        .find(|area| !has_flag(area, FileAreaFlag::Hidden))
}

fn has_flag(area: &FileArea, flag: FileAreaFlag) -> bool {
    area.kind.flags.contains(&flag)
}

fn download_limits_allow(class: &AccessClass, user: &User, files: &[AvailableFile]) -> bool {
    if class.access_flags.contains(AccessFlag::NoFileLimit) {
        return true;
    }
    let file_total =
        u64::from(user.stats.files_downloaded_today).saturating_add(files.len() as u64);
    if class
        .file_count_limit
        .is_some_and(|limit| file_total > u64::from(limit))
    {
        return false;
    }
    let kilobytes = download_kilobytes(files);
    if kilobytes == 0 {
        return true;
    }
    let daily_total = u64::from(user.stats.kb_downloaded_today).saturating_add(kilobytes);
    if daily_total > u64::from(class.file_limit_kilobytes) {
        return false;
    }
    class.file_ratio == 0
        || u64::from(user.stats.kb_downloaded).saturating_add(kilobytes)
            <= u64::from(user.stats.kb_uploaded)
                .saturating_mul(u64::from(class.file_ratio))
                .max(u64::from(class.free_ratio_kilobytes))
}

fn download_kilobytes(files: &[AvailableFile]) -> u64 {
    files
        .iter()
        .filter(|file| !file.free_bytes)
        .fold(0, |total, file| {
            total.saturating_add(file.size.div_ceil(1024))
        })
}

fn transfer_protocol_name(protocol: i8) -> Option<&'static str> {
    match protocol {
        -2 | -4 => Some("xmodem"),
        -3 | -7 => Some("ymodem"),
        -6 => Some("zmodem"),
        _ => None,
    }
}

async fn transfer_files<R, W>(
    login: &Login,
    io: &mut LoginIo<R, W>,
    selected: &[AvailableFile],
    protocol: i8,
    protocol_name: &'static str,
) -> Result<Vec<bool>>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let files: Vec<_> = selected
        .iter()
        .map(|file| zmodem::SendFile {
            path: &file.path,
            name: &file.name,
        })
        .collect();
    let protocol_label = match protocol_name {
        "xmodem" => "Xmodem",
        "ymodem" => "Ymodem",
        _ => "Zmodem",
    };
    let mut transfer = io
        .begin_transfer(
            &login.displays,
            protocol_name,
            StringId::FileTransferStart,
            &[Param::Text(protocol_label)],
            b"\r\nStart a %s download now.\r\n",
        )
        .await?;
    let result = match protocol {
        -2 | -4 => {
            let mut source = tokio::fs::File::open(files[0].path).await?;
            let mode = if protocol == -4 {
                xmodem::Mode::OneK
            } else {
                xmodem::Mode::Checksum
            };
            xmodem::send(
                &mut transfer.input,
                &mut transfer.output,
                &mut source,
                mode,
                Duration::from_secs(120),
            )
            .await
            .map(|_| vec![true])
            .map_err(anyhow::Error::from)
        }
        -3 | -7 => ymodem::send(
            &mut transfer.input,
            &mut transfer.output,
            &files,
            Duration::from_secs(120),
        )
        .await
        .map(|()| vec![true; files.len()])
        .map_err(anyhow::Error::from),
        -6 => zmodem::send_with_receipts(
            &mut transfer.input,
            &mut transfer.output,
            &files,
            Duration::from_secs(120),
        )
        .await
        .map_err(anyhow::Error::from),
        _ => unreachable!("protocol was validated before transfer"),
    };
    transfer.finish(result)
}

fn protocol_number(protocol: &str) -> Option<i8> {
    match protocol.trim().to_ascii_lowercase().as_str() {
        "xmodem" => Some(-2),
        "ymodem" => Some(-3),
        "xmodem-1k" => Some(-4),
        "zmodem" => Some(-6),
        "ymodem-g" => Some(-7),
        _ => None,
    }
}

fn filename(name: &str) -> bool {
    !name.is_empty()
        && !name.ends_with(['.', ' '])
        && !name.contains(['\\', '/', ':'])
        && !name.chars().any(char::is_control)
}

fn matches_mask(name: &str, pattern: &str) -> bool {
    if pattern == "*.*" {
        return true;
    }
    let pattern: Vec<_> = pattern.chars().collect();
    let name: Vec<_> = name.chars().collect();
    let (mut n, mut p, mut retry) = (0, 0, None);
    while n < name.len() {
        match pattern.get(p) {
            Some('*') => {
                p += 1;
                retry = Some((p, n));
            }
            Some(ch) if *ch == '?' || ch.eq_ignore_ascii_case(&name[n]) => {
                p += 1;
                n += 1;
            }
            _ => {
                let Some((after, next)) = retry else {
                    return false;
                };
                n = next + 1;
                p = after;
                retry = Some((p, n));
            }
        }
    }
    pattern[p..].iter().all(|&ch| ch == '*')
}

async fn listing(database: &Database, tag: &str) -> Result<Vec<Entry>> {
    let tag = tag.to_owned();
    Ok(database
        .read_async(move |db| match files::area_by_tag(db, &tag)? {
            Some(area) => files::listing(db, area.id),
            None => Ok(Vec::new()),
        })
        .await?)
}

fn title_row(
    style: &FileDateStyle,
    area: &FileArea,
    file: &FileData,
    offline: &str,
    columns: usize,
    since: Option<DateTime>,
) -> String {
    let name = safe_line(&file.name);
    let mut prefix = format!("{name:<12} ");
    let is_offline = file.flags.contains(FileFlags::OFFLINE);
    let dated = (style.automatic && !has_flag(area, FileAreaFlag::DateManual))
        || [FileAreaFlag::DateAuto, FileAreaFlag::DateList]
            .into_iter()
            .any(|flag| has_flag(area, flag));
    if dated {
        if is_offline {
            let _ = write!(prefix, "{offline:<18} ");
        } else {
            let size = file
                .size
                .map_or_else(|| "-".into(), |size| size.to_string());
            let date = file
                .file_date
                .map_or_else(String::new, |date| date.strftime(style.format).to_string());
            let mark = if since.is_some_and(|since| {
                file.upload_date
                    .or(file.file_date)
                    .is_some_and(|date| date >= since)
            }) {
                '*'
            } else {
                ' '
            };
            let _ = write!(prefix, "{size:>7} {date:8} {mark} ");
        }
    } else if is_offline {
        prefix.push_str(offline);
        prefix.push(' ');
    }
    let mut desc = String::new();
    if file.download_count != 0 || file.flags.contains(FileFlags::DLCTR) {
        let _ = write!(desc, "[{:>4}] ", file.download_count);
    }
    let continuation = if dated { 32 } else { 13 };
    let indent = continuation.min(columns.saturating_sub(8));
    let mut column = prefix.chars().count() + desc.len();
    for (index, line) in file.description.iter().enumerate() {
        if index != 0 {
            desc.push('\n');
            desc.push_str(&" ".repeat(indent));
            column = indent;
        }
        for word in safe_line(line).split_whitespace() {
            let count = word.chars().count();
            let space = usize::from(!desc.is_empty() && !desc.ends_with(' '));
            if column + space + count > columns && column > indent {
                desc.push('\n');
                desc.push_str(&" ".repeat(indent));
                column = indent;
            } else if space != 0 {
                desc.push(' ');
                column += 1;
            }
            for ch in word.chars() {
                if column >= columns {
                    desc.push('\n');
                    desc.push_str(&" ".repeat(indent));
                    column = indent;
                }
                desc.push(ch);
                column += 1;
            }
        }
    }
    format!("{prefix}{}\n", desc.trim_end())
}

mod queue;
#[cfg(test)]
mod tests;
pub(super) use queue::DownloadTag;
mod view;

fn raw_rows(
    paths: &SysPath,
    directory: &str,
    mask: &str,
    denied: &std::collections::HashSet<String>,
) -> Result<Vec<String>> {
    let root = paths.resolve_existing(directory)?;
    let mut rows = Vec::new();
    for item in fs::read_dir(root)? {
        let item = item?;
        let name = item.file_name();
        let Some(name) = name
            .to_str()
            .filter(|name| filename(name) && matches_mask(name, mask))
        else {
            continue;
        };
        if denied.contains(&name.to_ascii_uppercase()) {
            continue;
        }
        let kind = item.file_type()?;
        if !kind.is_dir() && !kind.is_file() {
            continue;
        }
        let info = item.metadata()?;
        let date =
            Timestamp::try_from(info.modified()?)?.to_zoned_datetime(jiff::tz::TimeZone::system());
        let size = if kind.is_dir() {
            "<DIR>".into()
        } else {
            info.len().to_string()
        };
        rows.push(format!(
            "{:<12} {size:>7}     {}\n",
            safe_line(name),
            date.strftime("%b %e, %Y  %H:%M")
        ));
    }
    rows.sort_by_cached_key(|line| line.to_ascii_uppercase());
    Ok(rows)
}

async fn file_prompt<R, W>(
    login: &Login,
    io: &mut LoginIo<R, W>,
    user: &User,
    help: DisplayFileKeyword,
) -> Result<String>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    loop {
        let name = prompt_line(
            login,
            io,
            StringId::FileNamePrompt,
            &[],
            b"\r\nFilename or mask (? for help): ",
        )
        .await?;
        if name != "?" {
            return Ok(name);
        }
        let displays = &login.displays;
        let shown = displays.show(login, help, io, Some(user)).await?;
        if !shown && help != DisplayFileKeyword::FilenameFormat {
            displays
                .show(login, DisplayFileKeyword::FilenameFormat, io, Some(user))
                .await?;
        }
        io.write(b"").await?;
    }
}

async fn prompt_line<R, W>(
    login: &Login,
    io: &mut LoginIo<R, W>,
    id: StringId,
    params: &[Param<'_>],
    fallback: &[u8],
) -> Result<String>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    io.prompt(&login.displays, id, params, fallback).await?;
    Ok(io.line(Echo::Normal).await?.trim().to_owned())
}

async fn unavailable<R, W>(login: &Login, io: &mut LoginIo<R, W>) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    io.prompt(
        &login.displays,
        StringId::FileUnavailable,
        &[],
        b"\r\nThat file or file area is not available.\r\n",
    )
    .await
}

async fn matches<R, W>(login: &Login, io: &mut LoginIo<R, W>, count: usize) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    io.prompt(
        &login.displays,
        StringId::FileMatches,
        &[Param::Text(&count.to_string())],
        b"\r\n%s file(s) found.\r\n",
    )
    .await
}

async fn page_area_rows<R, W>(
    io: &mut LoginIo<R, W>,
    user: &User,
    rows: Vec<String>,
) -> Result<Flow>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let settings = screen_settings(user, io.caps.screen_size);
    let mut terminal = Terminal::new(&mut io.writer, io.caps.video_mode(), io.charset);
    let mut pager = PagedOutput::new(&mut terminal, &mut io.keys, settings);
    for row in rows {
        let mut chars = row.chars();
        let mut text = String::new();
        while let Some(ch) = chars.next() {
            if ch == '\x16' {
                if pager.write(&text).await? == Flow::Stop {
                    return Ok(Flow::Stop);
                }
                text.clear();
                if chars.next() == Some('\x01')
                    && let Some(attribute) = chars.next()
                    && let Ok(attribute) = u8::try_from(
                        u32::from(attribute)
                            .checked_sub(0xe000)
                            .unwrap_or(u32::from(attribute)),
                    )
                {
                    pager
                        .set_attribute(imp_term::Attribute::from_dos(attribute))
                        .await?;
                }
            } else if (0xe080..=0xe0ff).contains(&u32::from(ch)) {
                let byte = u8::try_from(u32::from(ch) - 0xe000).unwrap_or_default();
                text.push_str(&imp_legacy::text::cp437(&[byte]));
            } else if !ch.is_control() || matches!(ch, '\n' | '\r' | '\t') {
                text.push(ch);
            }
        }
        if pager.write(&text).await? == Flow::Stop {
            return Ok(Flow::Stop);
        }
    }
    Ok(Flow::Continue)
}

async fn page<R, W>(io: &mut LoginIo<R, W>, user: &User, rows: Vec<String>) -> Result<Flow>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let settings = screen_settings(user, io.caps.screen_size);
    let mut terminal = Terminal::new(&mut io.writer, io.caps.video_mode(), io.charset);
    let mut pager = PagedOutput::new(&mut terminal, &mut io.keys, settings);
    for row in rows {
        if pager.write(&row).await? == Flow::Stop {
            return Ok(Flow::Stop);
        }
    }
    Ok(Flow::Continue)
}
