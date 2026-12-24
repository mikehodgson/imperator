use anyhow::Result;
use imp_config::{MenuCommand, MessageStyleFlag};
use imp_display::language::{Param, StringId};
use imp_store::{
    messages::{self, Attributes, Message},
    users::{self, User},
};
use imp_term::{
    Attribute, Echo, Terminal,
    pager::{Flow, PagedOutput, ScreenSettings},
};
use tokio::io::{AsyncRead, AsyncWrite};

use crate::{
    login::{Login, LoginIo},
    login_display::LoginDisplays,
};

use super::{Session, change::saved};

#[derive(Default)]
pub(super) struct Reader {
    selection: Option<(String, u32)>,
    previous: bool,
    kludges: bool,
}

impl Reader {
    pub(super) fn mex_state(&self, tag: &str) -> (Option<u32>, bool) {
        (self.current(tag), !self.previous)
    }

    pub(super) fn mex_select(&mut self, tag: &str, uid: u32, forward: bool) {
        self.selection = (uid != 0).then(|| (tag.to_owned(), uid));
        self.previous = !forward;
    }

    pub(super) fn current(&self, tag: &str) -> Option<u32> {
        self.selection
            .as_ref()
            .filter(|(area, _)| area == tag)
            .map(|(_, uid)| *uid)
    }

    pub(super) fn clear_selection(&mut self) {
        self.selection = None;
    }
}

#[derive(Clone, Copy)]
enum Target {
    Step(bool),
    Number(u32),
    Current,
    Original,
    Reply,
}

pub(super) struct View {
    pub(super) netmail: bool,
    pub(super) sysop: bool,
    pub(super) kind: ReadKind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadKind {
    Direct,
    Nonstop,
    Browse,
}

impl Session<'_> {
    pub(super) fn sysop(&self, user: &User) -> bool {
        self.system
            .sysop_level
            .is_some_and(|level| user.priv_level >= level)
            && !user.is_deleted()
    }

    pub(super) async fn read_message<R, W>(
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
        use MenuCommand as C;

        let id = user.id;
        let active = login
            .database
            .read_async(move |db| users::get_active(db, id))
            .await?;
        if command == C::MsgKludges {
            if !self.sysop(&active) {
                return io
                    .prompt(
                        &login.displays,
                        StringId::MessageSysopRequired,
                        &[],
                        b"\r\nSysop access is required.\r\n",
                    )
                    .await;
            }
            self.reader.kludges = !self.reader.kludges;
            return saved(&login.displays, io).await;
        }
        let Some(area) = self.accessible_area(&active) else {
            return io
                .prompt(
                    &login.displays,
                    StringId::MessageAreaRequired,
                    &[],
                    b"\r\nChoose an accessible message area first.\r\n",
                )
                .await;
        };
        let tag = area.name.clone();
        let netmail = area.style.flags.contains(&MessageStyleFlag::Netmail);
        let target = match command {
            C::ReadNext | C::ReadPrevious => {
                self.reader.previous = command == C::ReadPrevious;
                Target::Step(self.reader.previous)
            }
            C::SameDirection | C::ReadNonstop => Target::Step(self.reader.previous),
            C::ReadOriginal => Target::Original,
            C::ReadReply => Target::Reply,
            C::ReadIndividual => {
                let Some(number) = Self::input_number(&login.displays, io).await? else {
                    return Ok(());
                };
                Target::Number(number)
            }
            C::MsgCurrent => Target::Current,
            _ => unreachable!("not a reader command"),
        };
        let mut displayed = false;
        loop {
            let Some((message, sysop)) = self.find_message(login, id, &tag, target).await? else {
                if displayed {
                    return Ok(());
                }
                return io
                    .prompt(
                        &login.displays,
                        StringId::MessageNotFound,
                        &[],
                        b"\r\nNo matching message.\r\n",
                    )
                    .await;
            };
            let flow = self
                .present_message(
                    login,
                    io,
                    user,
                    &tag,
                    &message,
                    View {
                        netmail,
                        sysop,
                        kind: if command == C::ReadNonstop {
                            ReadKind::Nonstop
                        } else {
                            ReadKind::Direct
                        },
                    },
                )
                .await?;
            self.reader.selection = Some((tag.clone(), message.uid));
            displayed = true;
            if command != C::ReadNonstop || flow == Flow::Stop {
                return Ok(());
            }
        }
    }

    pub(super) async fn input_number<R, W>(
        displays: &LoginDisplays,
        io: &mut LoginIo<R, W>,
    ) -> Result<Option<u32>>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        io.prompt(
            displays,
            StringId::MessageNumber,
            &[],
            b"\r\nMessage number (Enter exits): ",
        )
        .await?;
        let input = io.line(Echo::Normal).await?;
        let input = input.trim();
        if input.is_empty() {
            return Ok(None);
        }
        if let Ok(number @ 1..) = input.parse() {
            return Ok(Some(number));
        }
        io.prompt(
            displays,
            StringId::MessageInvalidNumber,
            &[],
            b"\r\nInvalid message number.\r\n",
        )
        .await?;
        Ok(None)
    }

    async fn find_message(
        &self,
        login: &Login,
        id: users::UserId,
        tag: &str,
        target: Target,
    ) -> Result<Option<(Message, bool)>> {
        let current = self.reader.current(tag);
        let area_tag = tag.to_owned();
        let sysop_level = self.system.sysop_level;
        let private = self.system.writer.private_access();
        Ok(login
            .database
            .read_async(move |db| {
                let Some(area) = messages::area_by_tag(db, &area_tag)? else {
                    return Ok(None);
                };
                let viewer = users::get_active(db, id)?;
                let sysop = sysop_level.is_some_and(|level| viewer.priv_level >= level);
                let may_see = private.allows(&viewer);
                let selected = if matches!(target, Target::Number(_)) {
                    None
                } else {
                    let uid = match current {
                        Some(uid) => uid,
                        None => messages::last_read(db, id, area.id)?.last_read_uid,
                    };
                    messages::at_or_before_uid(db, area.id, uid)?
                };
                let message = match target {
                    Target::Number(n) => messages::by_number(db, area.id, n)?,
                    Target::Current => selected,
                    Target::Original | Target::Reply => {
                        let link = selected
                            .filter(|message| visible(&viewer, may_see, message))
                            .and_then(|message| match target {
                                Target::Original => message.data.reply_to_uid,
                                _ => message.data.replies.first().copied(),
                            });
                        link.map(|uid| messages::by_uid(db, area.id, uid))
                            .transpose()?
                            .flatten()
                    }
                    Target::Step(previous) => {
                        let mut number =
                            selected.map_or(if previous { u32::MAX } else { 0 }, |msg| msg.number);
                        let filter = messages::Filter::default();
                        loop {
                            let candidate = if previous {
                                messages::prev(db, area.id, number, &filter)?
                            } else {
                                messages::next(db, area.id, number, &filter)?
                            };
                            let Some(candidate) = candidate else {
                                break None;
                            };
                            if visible(&viewer, may_see, &candidate) {
                                break Some(candidate);
                            }
                            number = candidate.number;
                        }
                    }
                };
                Ok(message
                    .filter(|message| visible(&viewer, may_see, message))
                    .map(|message| (message, sysop)))
            })
            .await?)
    }

    pub(super) async fn present_message<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &mut User,
        tag: &str,
        message: &Message,
        view: View,
    ) -> Result<Flow>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let text = render(
            &login.displays,
            io.language,
            tag,
            message,
            view.netmail,
            self.reader.kludges && view.sysop,
        )?;
        let mut settings = screen_settings(user, io.caps.screen_size);
        settings.more &= view.kind != ReadKind::Nonstop;
        let mut terminal = Terminal::new(&mut io.writer, io.caps.video_mode(), io.charset);
        terminal.set_attribute(Attribute::from_dos(11)).await?;
        let mut output = PagedOutput::new(&mut terminal, &mut io.keys, settings);
        let flow = if output.write(&text).await? == Flow::Stop {
            Flow::Stop
        } else {
            output.finish().await?
        };
        terminal.set_attribute(Attribute::default()).await?;
        terminal.flush().await?;
        let uid = message.uid;
        let area_id = message.area_id;
        let id = user.id;
        user.stats.msgs_read = login
            .database
            .write_async(move |db| {
                let mut caller = users::get_active(db, id)?;
                if let Some(current) = messages::by_uid(db, area_id, uid)?
                    && matches_name(&caller, &current.data.to_name)
                    && !current.data.attributes.contains(Attributes::RECEIVED)
                {
                    messages::set_attributes(
                        db,
                        area_id,
                        uid,
                        current.data.attributes | Attributes::RECEIVED,
                    )?;
                }
                caller.stats.msgs_read = caller.stats.msgs_read.saturating_add(1);
                users::update(db, &caller)?;
                if view.kind != ReadKind::Browse {
                    messages::mark_read(db, id, area_id, uid)?;
                }
                Ok(caller.stats.msgs_read)
            })
            .await?;
        Ok(flow)
    }
}

pub(super) fn screen_settings(user: &User, detected: Option<(u16, u16)>) -> ScreenSettings {
    let (height, width) = if user.flags.configured {
        (
            u16::from(user.settings.screen_height),
            u16::from(user.settings.screen_width),
        )
    } else {
        detected.unwrap_or((24, 80))
    };
    ScreenSettings {
        length: height.max(1),
        width: width.max(1),
        more: user.flags.more_prompt,
        tabs: user.flags.raw_tabs,
        hotkeys: user.flags.hotkeys,
        ..ScreenSettings::default()
    }
}

pub(super) fn matches_name(user: &User, name: &str) -> bool {
    !name.is_empty()
        && (user.name.eq_ignore_ascii_case(name)
            || user
                .alias
                .as_ref()
                .is_some_and(|alias| alias.eq_ignore_ascii_case(name)))
}

pub(super) fn visible(user: &User, sysop: bool, message: &Message) -> bool {
    !message.data.attributes.contains(Attributes::PRIVATE)
        || sysop
        || matches_name(user, &message.data.to_name)
        || is_author(user, message)
}

pub(super) fn is_author(user: &User, message: &Message) -> bool {
    message.data.author_id.map_or_else(
        || matches_name(user, &message.data.from_name),
        |id| user.id == id,
    )
}

pub(super) fn safe_line(value: &str) -> String {
    value
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .replace("!|", "! |")
}

fn render(
    displays: &LoginDisplays,
    language: u8,
    tag: &str,
    message: &Message,
    netmail: bool,
    kludges: bool,
) -> Result<String> {
    let data = &message.data;
    let from = safe_line(&data.from_name);
    let to = safe_line(&data.to_name);
    let subject = safe_line(&data.subject);
    let mut text = displays.plain_text(
        StringId::MessageHeader,
        &[
            Param::Text(&safe_line(tag)),
            Param::Text(&message.number.to_string()),
            Param::Text(&from),
            Param::Text(&to),
            Param::Text(&subject),
        ],
        b"\r\n%s #%s\r\nFrom: %s\r\nTo: %s\r\nSubject: %s\r\n",
        language,
    )?;
    let mut line = |id, value: &str, fallback: &[u8]| -> Result<()> {
        text.push_str(&displays.plain_text(id, &[Param::Text(value)], fallback, language)?);
        Ok(())
    };
    if let Some(date) = data.written_at.or(data.arrived_at) {
        line(StringId::MessageDate, &date.to_string(), b"Date: %s\r\n")?;
    }
    if data.attributes != Attributes::NONE {
        let labels = [
            (Attributes::PRIVATE, "PVT"),
            (Attributes::RECEIVED, "RCV"),
            (Attributes::LOCAL, "LOC"),
            (Attributes::SENT, "SNT"),
            (Attributes::CRASH, "CRA"),
            (Attributes::HOLD, "HLD"),
            (Attributes::FILE_ATTACH, "ATT"),
            (Attributes::FILE_REQUEST, "REQ"),
        ];
        let labels = labels
            .into_iter()
            .filter_map(|(bit, label)| data.attributes.contains(bit).then_some(label))
            .collect::<Vec<_>>()
            .join(", ");
        line(
            StringId::MessageAttributes,
            &format!("{labels} [{:#06x}]", data.attributes.bits()),
            b"Attributes: %s\r\n",
        )?;
    }
    if netmail {
        if let Some(address) = &data.orig {
            line(
                StringId::MessageOrigin,
                &address.to_string(),
                b"Origin: %s\r\n",
            )?;
        }
        if let Some(address) = &data.dest {
            line(
                StringId::MessageDestination,
                &address.to_string(),
                b"Destination: %s\r\n",
            )?;
        }
    }
    if kludges {
        for control in &data.kludges {
            line(
                StringId::MessageKludge,
                &safe_line(control),
                b"Kludge: %s\r\n",
            )?;
        }
    }
    text = text.replace("\r\n", "\n");
    text.push('\n');
    for line in data
        .body
        .replace("\r\n", "\n")
        .split_terminator(['\r', '\n'])
    {
        if !line.starts_with('\x01') {
            text.push_str(&safe_line(line));
            text.push('\n');
        }
    }
    Ok(text)
}
