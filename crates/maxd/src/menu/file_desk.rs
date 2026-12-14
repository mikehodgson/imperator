use std::{fmt::Write as _, fs, path::PathBuf};

use anyhow::{Context as _, Result, bail, ensure};
use jiff::{
    Timestamp, ZonedDateTime,
    civil::{Date, DateTime},
};
use max_config::{
    AreaEntry, DisplayFileKeyword, FileArea, FileAreaFlag, MaxCtlSettings, MenuCommand, MenuHotkey,
    SessionKeyword,
};
use max_core::access::AccessContext;
use max_display::language::{Param, StringId};
use max_paths::{PathError, SysPath};
use max_store::{
    Database,
    files::{self, Entry, EntryData, FileData, FileFlags},
    users::{self, User},
};
use max_term::{Echo, Flow, PagedOutput, Terminal};
use tokio::io::{AsyncRead, AsyncWrite};

use crate::login::{Login, LoginIo};

use super::{
    Session, access_context,
    change::saved,
    message_reader::{safe_line, screen_settings},
};

type AreaEntryRef<'a> = &'a AreaEntry<FileArea>;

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

impl Session<'_> {
    pub(super) async fn file_desk<R, W>(
        &mut self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &mut User,
        command: MenuCommand,
        hotkey: Option<MenuHotkey>,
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
            _ => self.current_file_command(login, io, &active, command).await,
        };
        user.file_area = active.file_area;
        user.new_files_since = active.new_files_since;
        if let Err(error) = result {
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

    fn file_entries(&self, user: &User) -> Vec<AreaEntryRef<'_>> {
        fn collect<'a>(
            entries: &'a [AreaEntry<FileArea>],
            access: &max_core::access::AccessEvaluator,
            user: &AccessContext,
            out: &mut Vec<AreaEntryRef<'a>>,
        ) {
            for entry in entries {
                let acs = match entry {
                    AreaEntry::Area(area) if area.barricades.is_empty() => area.access.as_deref(),
                    AreaEntry::Area(_) => continue,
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

    fn current_file_area(&self, user: &User) -> Option<&FileArea> {
        let mut areas = self.file_entries(user).into_iter().filter_map(area);
        if user.file_area.is_empty() {
            areas.find(|area| !has_flag(area, FileAreaFlag::Hidden))
        } else {
            areas.find(|area| area.name.eq_ignore_ascii_case(&user.file_area))
        }
    }

    async fn select_file_area<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &mut User,
        hotkey: Option<MenuHotkey>,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let available = self.file_entries(user);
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
                if page(io, user, area_rows(&rows)).await? == Flow::Stop {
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
                    break adjacent(&available, user, matches!(input.as_str(), "-" | "["));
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
                            super::show_file(&login.displays, io, user, &group.display_file)
                                .await?;
                        }
                    } else {
                        break found.and_then(area);
                    }
                }
            }
            input.clear();
        };
        let Some(selected) = selected else {
            return unavailable(login, io).await;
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
        saved(&login.displays, io).await
    }

    async fn current_file_command<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &User,
        command: MenuCommand,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let Some(area) = self.current_file_area(user) else {
            return unavailable(login, io).await;
        };
        match command {
            MenuCommand::FileTitles => {
                let entries = listing(&login.database, &area.name).await?;
                let (_, rows) = self.file_rows(
                    login,
                    io,
                    user,
                    area,
                    entries,
                    Titles {
                        comments: true,
                        since: user.last_call_at,
                    },
                )?;
                page(io, user, rows).await?;
            }
            MenuCommand::FileRaw => self.raw_files(login, io, user, area).await?,
            MenuCommand::FileContents => {
                let name = file_prompt(login, io, user, DisplayFileKeyword::ContentsHelp).await?;
                if !name.is_empty() {
                    self.show_archive(login, io, user, area, &name).await?;
                }
            }
            _ => bail!("not a current-file-area command"),
        }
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

    async fn catalogued_path(
        &self,
        database: &Database,
        user: &User,
        area: &FileArea,
        name: &str,
    ) -> Result<Option<PathBuf>> {
        if !filename(name) || name.contains(['*', '?']) {
            return Ok(None);
        }
        let tag = area.name.clone();
        let name = name.to_owned();
        let file = database
            .read_async(move |db| {
                let Some(area) = files::area_by_tag(db, &tag)? else {
                    return Ok(None);
                };
                let entry = files::find(db, area.id, &name)?;
                Ok(entry.and_then(|entry| match entry.data {
                    EntryData::File(file) => Some(file),
                    EntryData::Comment { .. } => None,
                }))
            })
            .await?;
        let Some(file) = file.filter(|file| {
            self.file_visible(user, file)
                && !file.flags.contains(FileFlags::OFFLINE)
                && file.password.as_deref().is_none_or(str::is_empty)
        }) else {
            return Ok(None);
        };
        let Some(directory) = file.path.as_deref().or(area.download.as_deref()) else {
            return Ok(None);
        };
        ensure!(filename(&file.name), "invalid indexed filename");
        let paths = self.system.paths.clone();
        let path = format!(r"{}\{}", directory.trim_end_matches(['\\', '/']), file.name);
        tokio::task::spawn_blocking(move || match paths.resolve_existing(&path) {
            Ok(resolved) if fs::metadata(&resolved)?.is_file() => Ok(Some(resolved)),
            Ok(_) | Err(PathError::NotFound(_)) => Ok(None),
            Err(error) => Err(error.into()),
        })
        .await?
    }

    async fn show_archive<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &User,
        area: &FileArea,
        name: &str,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let Some(path) = self
            .catalogued_path(&login.database, user, area, name)
            .await?
        else {
            return unavailable(login, io).await;
        };
        let rows = tokio::task::spawn_blocking(move || zip_rows(&path)).await??;
        let count = rows.len();
        if page(io, user, rows).await? == Flow::Continue {
            matches(login, io, count).await?;
        }
        Ok(())
    }
}

fn allowed(
    access: &max_core::access::AccessEvaluator,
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

#[cfg(test)]
mod tests;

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

fn zip_rows(path: &std::path::Path) -> Result<Vec<String>> {
    let file = fs::File::open(path)?;
    ensure!(
        file.metadata()?.len() <= 64 * 1024 * 1024,
        "archive exceeds the listing size limit"
    );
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
        let shown = displays
            .show(
                help,
                &mut io.keys,
                &mut io.writer,
                &io.caps,
                io.charset,
                Some(user),
            )
            .await?;
        if !shown && help != DisplayFileKeyword::FilenameFormat {
            displays
                .show(
                    DisplayFileKeyword::FilenameFormat,
                    &mut io.keys,
                    &mut io.writer,
                    &io.caps,
                    io.charset,
                    Some(user),
                )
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
