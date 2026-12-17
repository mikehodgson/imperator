use anyhow::Result;
use imp_config::{MailFlag, MenuCommand, MessageArea, MessageStyleFlag as Style};
use imp_core::ftn_address::FtnAddress;
use imp_display::language::{Param, StringId};
use imp_store::{
    messages::{self, Attributes, Message, MessageData},
    users::{self, User},
};
use tokio::io::{AsyncRead, AsyncWrite};

use crate::login::{Login, LoginIo};

use super::{
    Session,
    change::saved,
    message_editor::text_lines,
    message_reader::{is_author, matches_name, safe_line, visible},
    message_write::{Draft, Notice, privacy, prompt, style},
};

use MenuCommand as C;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Purpose {
    #[default]
    New,
    Reply,
    Forward,
    Change {
        confirmed: bool,
    },
}

pub(super) fn same_access(current: &User, earlier: &User) -> bool {
    (
        current.priv_level,
        current.keys,
        &current.name,
        &current.alias,
        &current.msg_area,
    ) == (
        earlier.priv_level,
        earlier.keys,
        &earlier.name,
        &earlier.alias,
        &earlier.msg_area,
    )
}

pub(super) fn same_source(original: &Message, live: &Message) -> bool {
    let a = &original.data;
    let b = &live.data;
    original.id == live.id
        && (
            a.from_name.as_str(),
            a.to_name.as_str(),
            a.subject.as_str(),
            a.body.as_str(),
            a.author_id,
        ) == (
            b.from_name.as_str(),
            b.to_name.as_str(),
            b.subject.as_str(),
            b.body.as_str(),
            b.author_id,
        )
        && (a.orig.as_ref(), a.dest.as_ref(), &a.kludges)
            == (b.orig.as_ref(), b.dest.as_ref(), &b.kludges)
}

pub(super) fn editable(user: &User, any: bool, source: &Message) -> bool {
    any || is_author(user, source)
}

pub(super) fn locked(source: &Message, high_water: u32) -> bool {
    source.uid <= high_water
        || source
            .data
            .attributes
            .intersects(Attributes::RECEIVED | Attributes::SENT | Attributes::SCANNED)
}

pub(super) fn can_copy(
    user: &User,
    moderator: bool,
    source: &Message,
    purpose: Purpose,
    data: &MessageData,
) -> bool {
    !source.data.attributes.contains(Attributes::PRIVATE)
        || (data.attributes.contains(Attributes::PRIVATE)
            && (editable(user, moderator, source)
                || (purpose != Purpose::Forward
                    && data.to_name.eq_ignore_ascii_case(&source.data.from_name)
                    && (data.dest.is_none() || data.dest == origin_of(source)))))
}

impl Session<'_> {
    pub(super) fn moderate(&self, user: &User) -> bool {
        self.sysop(user)
            || self
                .system
                .writer
                .mail_flags(user)
                .contains(MailFlag::ShowPrivate)
    }

    pub(super) fn change_any(&self, user: &User) -> bool {
        self.sysop(user)
            || self
                .system
                .writer
                .mail_flags(user)
                .contains(MailFlag::MessageAttributeAny)
    }

    pub(super) async fn current_quote(
        &self,
        login: &Login,
        actor: &User,
        area: &MessageArea,
        draft: &Draft,
    ) -> Result<Option<Message>> {
        if matches!(draft.purpose, Purpose::Change { .. }) {
            return Ok(None);
        }
        let (Some(source), Some(source_area)) = (&draft.original, self.accessible_area(actor))
        else {
            return Ok(None);
        };
        let (area_id, uid) = (source.area_id, source.uid);
        let tag = source_area.name.clone();
        let source_live = login
            .database
            .read_async(move |db| {
                if messages::area_by_tag(db, &tag)?.is_none_or(|area| area.id != area_id) {
                    return Ok(None);
                }
                messages::by_uid(db, area_id, uid)
            })
            .await?;
        let Some(live) = source_live
            .filter(|live| same_source(source, live) && visible(actor, self.moderate(actor), live))
        else {
            return Ok(None);
        };
        let mut to = draft.data.clone();
        privacy(area, &mut to.attributes);
        Ok(can_copy(actor, self.change_any(actor), &live, draft.purpose, &to).then_some(live))
    }

    pub(super) async fn message_action<R, W>(
        &mut self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &mut User,
        cmd: C,
        arg: &str,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let id = user.id;
        let actor = login
            .database
            .read_async(move |db| users::get_active(db, id))
            .await?;
        let Some(area) = self.accessible_area(&actor) else {
            return Notice::Denied.show(login, io).await;
        };
        let Some(source) = self.action_source(login, io, &actor, area).await? else {
            return Ok(());
        };
        let destination = match cmd {
            C::MsgReplyArea | C::MsgHurl => {
                let name = if arg.is_empty() {
                    prompt(
                        login,
                        io,
                        StringId::WriteArea,
                        &[],
                        b"Destination area (Enter cancels): ",
                    )
                    .await?
                } else {
                    arg.to_owned()
                };
                if name.trim().is_empty() {
                    return Ok(());
                }
                let Some(target) = self
                    .admissible_areas(&actor)
                    .into_iter()
                    .find(|candidate| candidate.name.eq_ignore_ascii_case(name.trim()))
                else {
                    return Notice::Denied.show(login, io).await;
                };
                target
            }
            _ => area,
        };
        if !self.system.writer.may_write(&actor, destination)
            || (matches!(cmd, C::MsgKill | C::MsgHurl | C::MsgUnreceive)
                && !self.system.writer.may_write(&actor, area))
        {
            return Notice::Denied.show(login, io).await;
        }
        if matches!(cmd, C::MsgKill | C::MsgHurl | C::MsgUnreceive) {
            if self
                .mutate_message(login, io, &actor, area, destination, &source, cmd)
                .await?
                && cmd != C::MsgUnreceive
            {
                self.reader.clear_selection();
            }
            return Ok(());
        }
        let draft = if cmd == C::MsgChange {
            self.change_draft(login, io, &actor, source).await?
        } else {
            self.response_draft(login, io, &actor, destination, source, cmd == C::MsgForward)
                .await?
        };
        if let Some(draft) = draft {
            io.prompt(
                &login.displays,
                StringId::BoredHeader,
                &[
                    Param::Text(&safe_line(&draft.data.from_name)),
                    Param::Text(&safe_line(&draft.data.to_name)),
                    Param::Text(&safe_line(&draft.data.subject)),
                ],
                b"\r\nFrom: %s\r\nTo: %s\r\nSubject: %s\r\n",
            )
            .await?;
            self.edit_draft(login, io, user, destination, draft).await?;
        }
        Ok(())
    }

    pub(super) async fn action_source<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        actor: &User,
        area: &MessageArea,
    ) -> Result<Option<Message>>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let uid = self.reader.current(&area.name);
        let number = if uid.is_none() {
            let answer = prompt(
                login,
                io,
                StringId::MessageNumber,
                &[],
                b"Message number (Enter cancels): ",
            )
            .await?;
            if answer.trim().is_empty() {
                return Ok(None);
            }
            let Ok(number @ 1..) = answer.trim().parse::<u32>() else {
                Notice::Invalid.show(login, io).await?;
                return Ok(None);
            };
            number
        } else {
            0
        };
        let tag = area.name.clone();
        let source = login
            .database
            .read_async(move |db| {
                let Some(area) = messages::area_by_tag(db, &tag)? else {
                    return Ok(None);
                };
                match uid {
                    Some(uid) => messages::by_uid(db, area.id, uid),
                    None => messages::by_number(db, area.id, number),
                }
            })
            .await?
            .filter(|source| visible(actor, self.moderate(actor), source));
        if source.is_none() {
            Notice::Denied.show(login, io).await?;
        }
        Ok(source)
    }

    async fn change_draft<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        actor: &User,
        source: Message,
    ) -> Result<Option<Draft>>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let any = self.change_any(actor);
        let area = source.area_id;
        let high = login
            .database
            .read_async(move |db| messages::high_water(db, area))
            .await?;
        let confirmed = locked(&source, high);
        if !editable(actor, any, &source) || (confirmed && !any) {
            Notice::Denied.show(login, io).await?;
            return Ok(None);
        }
        if confirmed
            && !confirm(
                login,
                io,
                StringId::WriteChangeLocked,
                b"Change this received or exported message [y/N]: ",
            )
            .await?
        {
            return Ok(None);
        }
        let lines = content_lines(&source);
        let mut draft = Draft {
            data: source.data.clone(),
            original: Some(source),
            purpose: Purpose::Change { confirmed },
            ..Draft::default()
        };
        if !draft.append(lines) {
            Notice::TooLong.show(login, io).await?;
            return Ok(None);
        }
        Ok(Some(draft))
    }

    async fn response_draft<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        actor: &User,
        area: &MessageArea,
        source: Message,
        forward: bool,
    ) -> Result<Option<Draft>>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let private = source.data.attributes.contains(Attributes::PRIVATE);
        if private
            && ((style(area, Style::Public) && !style(area, Style::Private))
                || (forward && !editable(actor, self.change_any(actor), &source)))
        {
            Notice::Denied.show(login, io).await?;
            return Ok(None);
        }
        let mut data = MessageData {
            subject: safe_line(&source.data.subject),
            ..MessageData::default()
        };
        if private {
            data.attributes |= Attributes::PRIVATE;
        }
        if !forward {
            data.to_name = safe_line(&source.data.from_name);
            if style(area, Style::Netmail) {
                data.dest = origin_of(&source);
            }
        }
        if (style(area, Style::Netmail) || style(area, Style::EchoMail))
            && let Some(id) = original_msgid(&source)
            && !forward
        {
            data.kludges.push(format!("REPLY: {id}"));
        }
        let Some(mut draft) = self.new_draft(login, io, actor, area, data).await? else {
            return Ok(None);
        };
        draft.purpose = if forward {
            Purpose::Forward
        } else {
            Purpose::Reply
        };
        if forward {
            let headers = login.displays.plain_text(
                StringId::WriteForwardHeader,
                &[
                    Param::Text(&safe_line(&source.data.from_name)),
                    Param::Text(&safe_line(&source.data.to_name)),
                    Param::Text(&safe_line(&source.data.subject)),
                ],
                b"Forwarded message\r\nFrom: %s\r\nTo: %s\r\nSubject: %s\r\n",
                io.language,
            )?;
            let mut lines = text_lines(&headers);
            lines.push(String::new());
            lines.extend(content_lines(&source));
            if !draft.append(lines) {
                Notice::TooLong.show(login, io).await?;
                return Ok(None);
            }
        }
        draft.original = Some(source);
        Ok(Some(draft))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "transaction uses both admitted areas and the selected message"
    )]
    async fn mutate_message<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        actor: &User,
        area: &MessageArea,
        dest: &MessageArea,
        source: &Message,
        cmd: C,
    ) -> Result<bool>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let moderator = self.moderate(actor);
        let allowed = |message: &Message| {
            visible(actor, moderator, message)
                && (moderator
                    || matches_name(actor, &message.data.to_name)
                    || (cmd != C::MsgUnreceive && is_author(actor, message)))
        };
        let hurl = cmd == C::MsgHurl;
        if !allowed(source)
            || (hurl
                && (area.name == dest.name
                    || [Style::Netmail, Style::EchoMail]
                        .iter()
                        .any(|flag| style(area, *flag) != style(dest, *flag))))
        {
            Notice::Denied.show(login, io).await?;
            return Ok(false);
        }
        if cmd == C::MsgKill
            && !confirm(
                login,
                io,
                StringId::WriteKill,
                b"Delete this message [y/N]: ",
            )
            .await?
        {
            return Ok(false);
        }
        let (area, uid) = (source.area_id, source.uid);
        let tag = dest.name.clone();
        let public_only = style(dest, Style::Public) && !style(dest, Style::Private);
        let private_only = style(dest, Style::Private) && !style(dest, Style::Public);
        let original = source.clone();
        let actor = actor.clone();
        let success = login
            .database
            .write_async(move |db| {
                let current = users::get_active(db, actor.id)?;
                let Some(mut source) = messages::by_uid(db, area, uid)? else {
                    return Ok(false);
                };
                if !same_access(&current, &actor)
                    || !same_source(&original, &source)
                    || !visible(&current, moderator, &source)
                    || !(moderator
                        || matches_name(&current, &source.data.to_name)
                        || (cmd != C::MsgUnreceive && is_author(&current, &source)))
                {
                    return Ok(false);
                }
                if cmd == C::MsgUnreceive {
                    messages::set_attributes(
                        db,
                        area,
                        uid,
                        source.data.attributes.without(Attributes::RECEIVED),
                    )?;
                    return Ok(true);
                }
                if hurl {
                    let private = source.data.attributes.contains(Attributes::PRIVATE);
                    if private && public_only {
                        return Ok(false);
                    }
                    if private_only {
                        source.data.attributes |= Attributes::PRIVATE;
                    }
                    source.data.reply_to_uid = None;
                    source.data.replies.clear();
                    let target = messages::ensure_area(db, &tag)?;
                    let moved = messages::append(db, target, &source.data)?;
                    messages::move_attachment(db, source.id, moved.id)?;
                    if !messages::kill(db, area, source.number)? {
                        return Err(imp_store::Error::NotFound("message to move"));
                    }
                    return Ok(true);
                }
                messages::kill(db, area, source.number)
            })
            .await?;
        if success {
            saved(&login.displays, io).await?;
        } else {
            Notice::Denied.show(login, io).await?;
        }
        Ok(success)
    }
}

pub(super) fn original_msgid(source: &Message) -> Option<String> {
    source.data.kludges.iter().find_map(|line| {
        line.strip_prefix("MSGID: ")
            .filter(|id| !id.is_empty())
            .map(safe_line)
    })
}

fn origin_of(source: &Message) -> Option<FtnAddress> {
    source.data.orig.clone().or_else(|| {
        let msgid = original_msgid(source)?;
        FtnAddress::parse(msgid.split_whitespace().next()?).ok()
    })
}

pub(super) fn content_lines(source: &Message) -> Vec<String> {
    source
        .data
        .body
        .replace("\r\n", "\n")
        .split_terminator(['\r', '\n'])
        .take_while(|line| {
            !(source.data.orig.is_some()
                && (line.starts_with("--- ") || line.starts_with(" * Origin:")))
        })
        .filter(|line| !line.starts_with('\x01') && !line.starts_with("SEEN-BY: "))
        .map(safe_line)
        .collect()
}

pub(super) async fn confirm<R, W>(
    login: &Login,
    io: &mut LoginIo<R, W>,
    id: StringId,
    fallback: &[u8],
) -> Result<bool>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    Ok(prompt(login, io, id, &[], fallback)
        .await?
        .trim()
        .eq_ignore_ascii_case("y"))
}
