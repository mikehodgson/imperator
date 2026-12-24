use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use anyhow::Result;
use imp_config::{MenuCommand, MessageStyleFlag};
use imp_display::language::{Param, StringId};
use imp_store::{
    messages::{self, AreaId, Attributes, Message},
    users::{self, User, UserId},
};
use imp_term::{
    Echo, Terminal,
    pager::{Flow, PagedOutput},
};
use jiff::civil::Date;
use tokio::io::{AsyncRead, AsyncWrite};

use crate::login::{Login, LoginIo};

use super::{
    Session,
    change::saved,
    message_areas::hidden,
    message_reader::{ReadKind, View, matches_name, safe_line, screen_settings, visible},
    message_write::PrivateAccess,
};

mod offline;
pub(super) use offline::Packet as QwkPacket;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Current,
    Tagged,
    All,
}

#[derive(Clone, Copy)]
enum Field {
    All,
    From,
    To,
    Subject,
    Body,
}

#[derive(Clone)]
enum Match {
    All,
    New,
    Your,
    From(u32),
    Search(Field, String),
}

impl Match {
    fn new_only(&self) -> bool {
        matches!(self, Self::New | Self::Your)
    }

    fn matches(&self, user: &User, message: &Message) -> bool {
        let data = &message.data;
        match self {
            Self::Your => {
                !data.attributes.contains(Attributes::RECEIVED) && matches_name(user, &data.to_name)
            }
            Self::Search(field, needle) => {
                let contains = |text: &str| text.to_lowercase().contains(needle);
                (matches!(field, Field::All | Field::From) && contains(&data.from_name))
                    || (matches!(field, Field::All | Field::To) && contains(&data.to_name))
                    || (matches!(field, Field::All | Field::Subject) && contains(&data.subject))
                    || (matches!(field, Field::All | Field::Body)
                        && data
                            .body
                            .split(['\r', '\n'])
                            .any(|line| !line.starts_with('\x01') && contains(line)))
            }
            _ => true,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Output {
    List,
    Read,
    Qwk,
}

struct Request {
    scope: Scope,
    criteria: Match,
    output: Output,
}

struct ScanArea {
    id: AreaId,
    tag: String,
    netmail: bool,
    after_uid: u32,
}

#[derive(Clone, Copy, Default)]
struct Position {
    area: usize,
    number: u32,
}

struct Scan {
    areas: Arc<[ScanArea]>,
    position: Position,
    criteria: Match,
    caller: UserId,
    sysop_level: Option<u16>,
    private: PrivateAccess,
    since: Option<Date>,
}

impl Scan {
    async fn batch(&mut self, login: &Login) -> Result<Option<(Vec<(usize, Message)>, bool)>> {
        const PAGE: u32 = 64;
        if self.position.area >= self.areas.len() {
            return Ok(None);
        }
        let mut position = self.position;
        let areas = Arc::clone(&self.areas);
        let criteria = self.criteria.clone();
        let id = self.caller;
        let sysop_level = self.sysop_level;
        let private = self.private.clone();
        let since = self.since;
        let (position, hits, sysop) = login
            .database
            .read_async(move |db| {
                let viewer = users::get_active(db, id)?;
                let sysop = sysop_level.is_some_and(|level| viewer.priv_level >= level);
                let may_see = private.allows(&viewer);
                let mut remaining = PAGE;
                let mut hits = Vec::new();
                while remaining > 0
                    && let Some(area) = areas.get(position.area)
                {
                    let after_number = match criteria {
                        Match::From(number) => position.number.max(number - 1),
                        _ => position.number,
                    };
                    let mut full = false;
                    for message in
                        messages::browse_page(db, area.id, after_number, area.after_uid, remaining)?
                    {
                        remaining -= 1;
                        full = remaining == 0;
                        position.number = message.number;
                        let dated = since.is_none_or(|since| {
                            message
                                .data
                                .arrived_at
                                .or(message.data.written_at)
                                .is_some_and(|stamp| stamp.date() >= since)
                        });
                        if dated
                            && visible(&viewer, may_see, &message)
                            && criteria.matches(&viewer, &message)
                        {
                            hits.push((position.area, message));
                        }
                    }
                    if !full {
                        position.area += 1;
                        position.number = 0;
                    }
                }
                Ok((position, hits, sysop))
            })
            .await?;
        self.position = position;
        Ok(Some((hits, sysop)))
    }

    async fn list<R, W>(
        &mut self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &User,
    ) -> Result<usize>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let settings = screen_settings(user, io.caps.screen_size);
        let mut terminal = Terminal::new(&mut io.writer, io.caps.video_mode(), io.charset);
        let mut pager = PagedOutput::new(&mut terminal, &mut io.keys, settings);
        let mut count = 0;
        while let Some((batch, _)) = self.batch(login).await? {
            for (index, message) in batch {
                let data = &message.data;
                let row = login.displays.plain_text(
                    StringId::BrowseRow,
                    &[
                        Param::Text(&safe_line(&self.areas[index].tag)),
                        Param::Text(&message.number.to_string()),
                        Param::Text(&safe_line(&data.from_name)),
                        Param::Text(&safe_line(&data.to_name)),
                        Param::Text(&safe_line(&data.subject)),
                    ],
                    b"%s #%s  %s -> %s  %s\r\n",
                    io.language,
                )?;
                count += 1;
                if pager.write(&row.replace("\r\n", "\n")).await? == Flow::Stop {
                    return Ok(count);
                }
            }
        }
        Ok(count)
    }
}

impl Session<'_> {
    pub(super) async fn browse_messages<R, W>(
        &mut self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &mut User,
        command: MenuCommand,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let Some(request) = request(login, io, command).await? else {
            return Ok(());
        };
        let id = user.id;
        let active = login
            .database
            .read_async(move |db| users::get_active(db, id))
            .await?;
        let Some(mut scan) = self
            .scan(login, &active, request.scope, request.criteria)
            .await?
        else {
            return no_area(login, io).await;
        };
        let count = match request.output {
            Output::List => scan.list(login, io, user).await?,
            Output::Read => self.read_browse(login, io, user, &mut scan).await?,
            Output::Qwk => return self.download_qwk(login, io, &active, &mut scan).await,
        };
        if count == 0 {
            io.prompt(
                &login.displays,
                StringId::MessageNotFound,
                &[],
                b"\r\nNo matching message.\r\n",
            )
            .await?;
        }
        Ok(())
    }

    async fn scan(
        &self,
        login: &Login,
        caller: &User,
        scope: Scope,
        criteria: Match,
    ) -> Result<Option<Scan>> {
        let id = caller.id;
        let areas = if scope == Scope::Current {
            let Some(area) = self.accessible_area(caller) else {
                return Ok(None);
            };
            vec![area]
        } else {
            self.admissible_areas(caller)
                .into_iter()
                .filter(|area| {
                    !(hidden(area)
                        || matches!(criteria, Match::Your)
                            && area.style.flags.contains(&MessageStyleFlag::NoMailCheck))
                })
                .collect()
        };
        let configured: Vec<_> = areas
            .into_iter()
            .map(|area| {
                (
                    area.name.clone(),
                    area.style.flags.contains(&MessageStyleFlag::Netmail),
                )
            })
            .collect();
        let tagged_only = scope == Scope::Tagged;
        let new_only = criteria.new_only();
        let areas = login
            .database
            .read_async(move |db| {
                let tagged: HashSet<_> = if tagged_only {
                    messages::tagged_areas(db, id)?
                        .into_iter()
                        .map(|area| area.id)
                        .collect()
                } else {
                    HashSet::new()
                };
                let mut areas = Vec::new();
                for (tag, netmail) in configured {
                    if let Some(area) = messages::area_by_tag(db, &tag)?
                        && (!tagged_only || tagged.contains(&area.id))
                    {
                        let after_uid = if new_only {
                            messages::last_read(db, id, area.id)?.last_read_uid
                        } else {
                            0
                        };
                        areas.push(ScanArea {
                            id: area.id,
                            tag,
                            netmail,
                            after_uid,
                        });
                    }
                }
                Ok(areas)
            })
            .await?;

        Ok(Some(Scan {
            areas: areas.into(),
            position: Position::default(),
            criteria,
            caller: id,
            sysop_level: self.system.sysop_level,
            private: self.system.writer.private_access(),
            since: self.browse_since,
        }))
    }

    async fn read_browse<R, W>(
        &mut self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &mut User,
        scan: &mut Scan,
    ) -> Result<usize>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let mut count = 0;
        let advance = scan.since.is_none()
            && matches!(scan.criteria, Match::All | Match::New | Match::From(_));
        let mut pointers = HashMap::<AreaId, u32>::new();
        'reading: while let Some((batch, sysop)) = scan.batch(login).await? {
            for (index, message) in batch {
                let area = &scan.areas[index];
                let flow = self
                    .present_message(
                        login,
                        io,
                        user,
                        &area.tag,
                        &message,
                        View {
                            netmail: area.netmail,
                            sysop,
                            kind: ReadKind::Browse,
                        },
                    )
                    .await?;
                count += 1;
                if advance {
                    let uid = pointers.entry(area.id).or_default();
                    *uid = (*uid).max(message.uid);
                }
                if flow == Flow::Stop {
                    break 'reading;
                }
            }
        }
        if !pointers.is_empty() {
            let selected_area = scan
                .areas
                .iter()
                .find(|area| self.reader.current(&area.tag).is_some())
                .map(|area| area.id);
            let id = user.id;
            let selection_advanced = login
                .database
                .write_async(move |db| {
                    users::get_active(db, id)?;
                    let mut selection_advanced = false;
                    for (area, uid) in pointers {
                        if uid > messages::last_read(db, id, area)?.last_read_uid {
                            messages::mark_read(db, id, area, uid)?;
                            selection_advanced |= selected_area == Some(area);
                        }
                    }
                    Ok(selection_advanced)
                })
                .await?;
            if selection_advanced {
                self.reader.clear_selection();
            }
        }
        Ok(count)
    }

    pub(super) async fn restrict_browse<R, W>(
        &mut self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &User,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let value = input(
            login,
            io,
            StringId::BrowseDatePrompt,
            b"\r\nEarliest browse date (YYYY-MM-DD; L = last call, - = clear, Enter = cancel): ",
        )
        .await?;
        self.browse_since = match value.to_ascii_lowercase().as_str() {
            "" | "q" => return Ok(()),
            "-" => None,
            "l" => {
                let Some(last_call) = user.last_call_at else {
                    return io
                        .prompt(
                            &login.displays,
                            StringId::BrowseNoCallDate,
                            &[],
                            b"\r\nThere is no previous call date.\r\n",
                        )
                        .await;
                };
                Some(last_call.date())
            }
            date => {
                let Ok(parsed) = date.parse::<Date>() else {
                    return io
                        .prompt(
                            &login.displays,
                            StringId::BrowseDateInvalid,
                            &[],
                            b"\r\nEnter a valid date in YYYY-MM-DD format.\r\n",
                        )
                        .await;
                };
                Some(parsed)
            }
        };
        saved(&login.displays, io).await
    }

    pub(super) async fn tag_message_areas<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &User,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let id = user.id;
        loop {
            let input = input(
                login,
                io,
                StringId::TagPrompt,
                b"\r\nToggle area tag by name (. current, ? list, - clear all, Enter exits): ",
            )
            .await?;
            if input.is_empty() {
                return Ok(());
            }
            let active = login
                .database
                .read_async(move |db| users::get_active(db, id))
                .await?;
            if input == "-" {
                login
                    .database
                    .write_async(move |db| messages::clear_tags(db, id))
                    .await?;
                saved(&login.displays, io).await?;
            } else if matches!(input.as_str(), "?" | "/") {
                self.list_tags(login, io, &active).await?;
            } else {
                let area = if input == "." {
                    self.accessible_area(&active)
                } else {
                    self.admissible_areas(&active)
                        .into_iter()
                        .find(|area| area.name.eq_ignore_ascii_case(&input))
                };
                let Some(area) = area else {
                    no_area(login, io).await?;
                    continue;
                };
                let tag = area.name.clone();
                let stored = tag.clone();
                let added = login
                    .database
                    .write_async(move |db| {
                        let area = messages::ensure_area(db, &stored)?;
                        if messages::untag_area(db, id, area)? {
                            return Ok(false);
                        }
                        messages::tag_area(db, id, area)?;
                        Ok(true)
                    })
                    .await?;
                let (id, fallback) = if added {
                    (StringId::TagAdded, b"\r\nTagged %s.\r\n".as_slice())
                } else {
                    (StringId::TagRemoved, b"\r\nUntagged %s.\r\n".as_slice())
                };
                io.prompt(
                    &login.displays,
                    id,
                    &[Param::Text(&safe_line(&tag))],
                    fallback,
                )
                .await?;
            }
        }
    }

    async fn list_tags<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &User,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let id = user.id;
        let tagged: HashSet<_> = login
            .database
            .read_async(move |db| {
                Ok(messages::tagged_areas(db, id)?
                    .into_iter()
                    .map(|area| area.tag.to_ascii_lowercase())
                    .collect())
            })
            .await?;
        let mut terminal = Terminal::new(&mut io.writer, io.caps.video_mode(), io.charset);
        let mut pager = PagedOutput::new(
            &mut terminal,
            &mut io.keys,
            screen_settings(user, io.caps.screen_size),
        );
        for area in self
            .admissible_areas(user)
            .into_iter()
            .filter(|area| !hidden(area))
        {
            let marker = if tagged.contains(&area.name.to_ascii_lowercase()) {
                '*'
            } else {
                ' '
            };
            if pager
                .write(&format!("{marker} {}\n", safe_line(&area.name)))
                .await?
                == Flow::Stop
            {
                break;
            }
        }
        Ok(())
    }
}

async fn request<R, W>(
    login: &Login,
    io: &mut LoginIo<R, W>,
    command: MenuCommand,
) -> Result<Option<Request>>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    use MenuCommand as C;
    let scope = match command {
        C::MsgList | C::MsgInquire => Scope::Current,
        C::MsgScan | C::MsgCheckmail => Scope::All,
        C::MsgBrowse => match input(
            login,
            io,
            StringId::BrowseAreas,
            b"\r\nBrowse areas [C]urrent/[T]agged/[A]ll (Enter exits): ",
        )
        .await?
        .to_ascii_lowercase()
        .as_str()
        {
            "c" => Scope::Current,
            "t" => Scope::Tagged,
            "a" => Scope::All,
            "" | "q" => return Ok(None),
            _ => return invalid(login, io).await,
        },
        _ => unreachable!("not a browse command"),
    };
    let criteria = match command {
        C::MsgList => from_number(login, io).await?,
        C::MsgInquire => search(login, io).await?,
        C::MsgScan | C::MsgCheckmail => Some(Match::Your),
        C::MsgBrowse => match input(
            login,
            io,
            StringId::BrowseCriteria,
            b"\r\nMessages [N]ew/[Y]our/[F]rom number/[S]earch/[A]ll (Enter for new, Q quits): ",
        )
        .await?
        .to_ascii_lowercase()
        .as_str()
        {
            "" | "n" => Some(Match::New),
            "y" => Some(Match::Your),
            "f" => from_number(login, io).await?,
            "s" => search(login, io).await?,
            "a" => Some(Match::All),
            "q" => return Ok(None),
            _ => return invalid(login, io).await,
        },
        _ => unreachable!("not a browse command"),
    };
    let Some(criteria) = criteria else {
        return Ok(None);
    };
    let output = match command {
        C::MsgCheckmail => Output::Read,
        C::MsgBrowse => match input(
            login,
            io,
            StringId::BrowseOutput,
            b"\r\nOutput [L]ist/[R]ead/[Q]WK (Enter exits): ",
        )
        .await?
        .to_ascii_lowercase()
        .as_str()
        {
            "l" => Output::List,
            "r" => Output::Read,
            "q" => Output::Qwk,
            "" => return Ok(None),
            _ => return invalid(login, io).await,
        },
        _ => Output::List,
    };
    Ok(Some(Request {
        scope,
        criteria,
        output,
    }))
}

async fn from_number<R, W>(login: &Login, io: &mut LoginIo<R, W>) -> Result<Option<Match>>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let value = input(
        login,
        io,
        StringId::BrowseFrom,
        b"\r\nStart at message number (= for new, Enter exits): ",
    )
    .await?;
    match value.as_str() {
        "" => Ok(None),
        "=" => Ok(Some(Match::New)),
        _ => match value.parse() {
            Ok(n @ 1..) => Ok(Some(Match::From(n))),
            _ => invalid(login, io).await,
        },
    }
}

async fn search<R, W>(login: &Login, io: &mut LoginIo<R, W>) -> Result<Option<Match>>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let field = match input(
        login,
        io,
        StringId::BrowseField,
        b"\r\nSearch in [F]rom/[T]o/[S]ubject/[B]ody (Enter for all): ",
    )
    .await?
    .to_ascii_lowercase()
    .as_str()
    {
        "" | "a" => Field::All,
        "f" => Field::From,
        "t" => Field::To,
        "s" => Field::Subject,
        "b" => Field::Body,
        "q" => return Ok(None),
        _ => return invalid(login, io).await,
    };
    let pattern = input(
        login,
        io,
        StringId::BrowseText,
        b"\r\nSearch text (Enter exits): ",
    )
    .await?;
    Ok((!pattern.is_empty()).then(|| Match::Search(field, pattern.to_lowercase())))
}

async fn input<R, W>(
    login: &Login,
    io: &mut LoginIo<R, W>,
    id: StringId,
    fallback: &[u8],
) -> Result<String>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    io.prompt(&login.displays, id, &[], fallback).await?;
    Ok(io.line(Echo::Normal).await?.trim().to_owned())
}

async fn invalid<R, W, T>(login: &Login, io: &mut LoginIo<R, W>) -> Result<Option<T>>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    io.prompt(
        &login.displays,
        StringId::InvalidChoice,
        &[],
        b"\r\nInvalid choice.\r\n",
    )
    .await?;
    Ok(None)
}

async fn no_area<R, W>(login: &Login, io: &mut LoginIo<R, W>) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    io.prompt(
        &login.displays,
        StringId::MessageAreaRequired,
        &[],
        b"\r\nChoose an accessible message area first.\r\n",
    )
    .await
}
