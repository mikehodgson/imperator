use std::{fmt::Write as _, sync::Arc};

use anyhow::Result;
use imp_config::{
    AccessDefinitions, MailFlag, MailFlags, MatrixKeyword, MaxCtlSettings, MessageArea,
    MessageStyleFlag as Style, OriginAddress, SessionKeyword,
};
use imp_core::{access::AccessEvaluator, charset::Charset, ftn_address::FtnAddress};
use imp_display::language::{Param, StringId};
use imp_store::{
    Database, callers,
    ftn::{self, ExportKind},
    messages::{self, AreaId, Attachment, Attributes, Message, MessageData},
    rusqlite::Transaction,
    users::{self, User},
};
use imp_term::Echo;
use jiff::ZonedDateTime;
use tokio::io::{AsyncRead, AsyncWrite};

use crate::login::{Login, LoginIo};

use super::{
    Menus, Session,
    change::saved,
    message_actions::{Purpose, can_copy, editable, locked, same_access, same_source},
    message_reader::{safe_line, visible},
};

mod offline;

const NETWORK_FLAGS: &[(&str, Attributes)] = &[
    ("Private", Attributes::PRIVATE),
    ("Crash", Attributes::CRASH),
    ("FileAttach", Attributes::FILE_ATTACH),
    ("KillSent", Attributes::KILL_SENT),
    ("Hold", Attributes::HOLD),
    ("FileRequest", Attributes::FILE_REQUEST),
    ("UpdateRequest", Attributes::FILE_UPDATE_REQUEST),
];

#[derive(Clone, Default)]
struct Gate {
    ask: Option<u16>,
    assume: Option<u16>,
}

#[derive(Clone)]
pub(super) struct Settings {
    addresses: Vec<FtnAddress>,
    echo_toss_log: Option<String>,
    system_name: String,
    pub(super) editor_menu: String,
    pub(super) charset: Charset,
    pub(super) upload_limit: usize,
    local_attach: Option<u16>,
    mail_classes: Arc<[(u16, MailFlags)]>,
    attr_gates: Vec<Gate>,
    unlisted: Option<(Option<u16>, u32)>,
    show_private: Option<u16>,
}

/// Maximus `CanSeeMsg`/`CanKillMsg` override: `Message Show Private to <class>` or the
/// `ShowPvt` mail flag lets a caller see, kill, and hurl other users' private mail.
#[derive(Clone)]
pub(super) struct PrivateAccess {
    level: Option<u16>,
    mail_classes: Arc<[(u16, MailFlags)]>,
}

impl PrivateAccess {
    pub(super) fn allows(&self, user: &User) -> bool {
        permitted(user, self.level)
            || mail_flags(&self.mail_classes, user).contains(MailFlag::ShowPrivate)
    }
}

fn mail_flags(classes: &[(u16, MailFlags)], user: &User) -> MailFlags {
    classes
        .iter()
        .filter(|(level, _)| *level <= user.priv_level)
        .max_by_key(|(level, _)| *level)
        .map_or_else(MailFlags::default, |(_, mail)| *mail)
}

impl Settings {
    pub(super) fn load(
        ctl: &MaxCtlSettings,
        access: &AccessDefinitions,
        evaluator: &AccessEvaluator,
    ) -> Self {
        let mut settings = Self {
            addresses: Vec::new(),
            echo_toss_log: None,
            system_name: ctl
                .system
                .name
                .clone()
                .unwrap_or_else(|| "Imperator".into()),
            editor_menu: "EDIT".into(),
            charset: ctl.v4.charset_default,
            upload_limit: 8192,
            local_attach: Some(0),
            mail_classes: access
                .classes
                .iter()
                .map(|class| (class.level, class.mail_flags))
                .collect(),
            attr_gates: NETWORK_FLAGS.iter().map(|_| Gate::default()).collect(),
            unlisted: None,
            show_private: None,
        };
        let level = |class: &str| {
            if class.eq_ignore_ascii_case("hidden") {
                Ok(None)
            } else {
                evaluator.resolve_level(class).map(Some)
            }
        };
        for entry in &ctl.matrix {
            let args = &entry.arguments;
            match (&entry.keyword, args.as_slice()) {
                (MatrixKeyword::Address, [address, ..]) => settings.add_aka(&address.text),
                (MatrixKeyword::EchoMailLog, [path]) if !path.text.is_empty() => {
                    settings.echo_toss_log = Some(path.text.clone());
                }
                (MatrixKeyword::EchoMailLog, _) => {
                    tracing::warn!(location = %entry.location, "Log EchoMail requires one filename");
                }
                (MatrixKeyword::Message, [verb, name, class, cost, ..])
                    if verb.is_keyword("send") && name.is_keyword("unlisted") =>
                {
                    match (level(&class.text), cost.text.parse()) {
                        (Ok(level), Ok(cost)) => settings.unlisted = Some((level, cost)),
                        (class, cost) => {
                            tracing::warn!(?class, ?cost, "invalid Message Send Unlisted policy");
                            settings.unlisted = Some((None, 0));
                        }
                    }
                }
                (MatrixKeyword::Message, [verb, what, to, class, ..])
                    if verb.is_keyword("show")
                        && what.is_keyword("private")
                        && to.is_keyword("to") =>
                {
                    settings.show_private = level(&class.text).unwrap_or_else(|error| {
                        tracing::warn!(%error, "invalid Message Show Private class");
                        None
                    });
                }
                (MatrixKeyword::Message, [verb, mode, flag, class, ..])
                    if verb.is_keyword("edit") =>
                {
                    if flag.is_keyword("localattach") && mode.is_keyword("ask") {
                        settings.local_attach = level(&class.text).unwrap_or_else(|error| {
                            tracing::warn!(%error, "invalid Message Edit Ask LocalAttach class");
                            None
                        });
                    } else if let Some(index) = NETWORK_FLAGS
                        .iter()
                        .position(|(name, _)| flag.is_keyword(name))
                    {
                        let gate = &mut settings.attr_gates[index];
                        if mode.is_keyword("ask") {
                            gate.ask = level(&class.text).unwrap_or_else(|error| {
                                tracing::warn!(%error, "invalid Message Edit Ask class");
                                None
                            });
                        } else if mode.is_keyword("assume") {
                            gate.assume = level(&class.text).unwrap_or_else(|error| {
                                tracing::warn!(%error, "invalid Message Edit Assume class");
                                None
                            });
                        }
                    }
                }
                _ => {}
            }
        }
        settings.load_session(ctl);
        settings
    }

    fn load_session(&mut self, ctl: &MaxCtlSettings) {
        for entry in &ctl.session {
            if let (SessionKeyword::Edit, [kind, name, ..]) =
                (&entry.keyword, entry.arguments.as_slice())
                && kind.is_keyword("menu")
            {
                self.editor_menu.clone_from(&name.text);
            }
            if entry.keyword == SessionKeyword::MaxMessageSize {
                match entry
                    .arguments
                    .first()
                    .and_then(|token| token.text.parse::<usize>().ok())
                {
                    Some(limit) if limit > 0 => self.upload_limit = limit.min(MAX_DRAFT_BYTES),
                    _ => tracing::warn!("ignoring invalid MaxMsgSize"),
                }
            }
        }
    }

    pub(super) fn mail_flags(&self, user: &User) -> MailFlags {
        mail_flags(&self.mail_classes, user)
    }

    pub(super) fn private_access(&self) -> PrivateAccess {
        PrivateAccess {
            level: self.show_private,
            mail_classes: Arc::clone(&self.mail_classes),
        }
    }

    pub(super) fn may_write(&self, user: &User, area: &MessageArea) -> bool {
        !style(area, Style::ReadOnly) || self.mail_flags(user).contains(MailFlag::WriteReadOnly)
    }

    fn may_attach(&self, user: &User, area: &MessageArea) -> bool {
        style(area, Style::Attach)
            && !style(area, Style::Netmail)
            && !style(area, Style::EchoMail)
            && permitted(user, self.local_attach)
    }

    fn address(&self, origin: Option<&OriginAddress>) -> Result<Option<FtnAddress>> {
        match origin {
            Some(OriginAddress::Address(address)) => {
                Ok(Some(if let Some(primary) = self.addresses.first() {
                    FtnAddress::parse_relative(address, primary)?
                } else {
                    FtnAddress::parse(address)?
                }))
            }
            _ => Ok(self.addresses.first().cloned()),
        }
    }

    fn add_aka(&mut self, address: &str) {
        let parsed = match self.addresses.first() {
            Some(primary) => FtnAddress::parse_relative(
                address,
                &FtnAddress {
                    point: 0,
                    ..primary.clone()
                },
            ),
            None => FtnAddress::parse(address),
        };
        match parsed {
            Ok(address) => self.addresses.push(address),
            Err(error) => tracing::warn!(%error, "ignoring non-concrete Matrix Address"),
        }
    }

    fn is_local(&self, dest: &FtnAddress) -> bool {
        self.addresses.iter().any(|aka| aka.matches_aka(dest))
    }

    fn charge(&self, caller: &User, dest: &FtnAddress) -> Option<u32> {
        if self.is_local(dest) {
            return Some(0);
        }

        let cost = match self.unlisted {
            Some((level, cost)) if permitted(caller, level) => cost,
            Some(_) => return None,
            None => 0,
        };
        Some(if self.mail_flags(caller).contains(MailFlag::NetFree) {
            0
        } else {
            cost
        })
    }

    fn finish_header(
        &self,
        caller: &User,
        area: &MessageArea,
        data: &mut MessageData,
    ) -> Option<u32> {
        data.attributes |= Attributes::LOCAL;
        if !style(area, Style::Netmail) {
            privacy(area, &mut data.attributes);
            return Some(0);
        }
        for ((_, bit), gate) in NETWORK_FLAGS.iter().zip(&self.attr_gates) {
            if permitted(caller, gate.assume) {
                data.attributes |= *bit;
            } else if !permitted(caller, gate.ask) {
                data.attributes = data.attributes.without(*bit);
            }
        }
        privacy(area, &mut data.attributes);
        self.charge(caller, data.dest.as_ref()?)
    }

    fn export_target<'a>(
        &self,
        area: &'a MessageArea,
        data: &MessageData,
    ) -> Option<(&'a str, ExportKind)> {
        let kind = if style(area, Style::Netmail) {
            let dest = data.dest.as_ref()?;
            if self.is_local(dest) {
                return None;
            }
            ExportKind::Netmail
        } else if style(area, Style::EchoMail) {
            ExportKind::Echo
        } else {
            return None;
        };
        Some((
            area.tag
                .as_deref()
                .filter(|tag| !tag.is_empty())
                .unwrap_or(&area.name),
            kind,
        ))
    }
}

impl Menus {
    pub(crate) async fn flush_echo_toss(&self, database: &Database) {
        if let Some(path) = &self.writer.echo_toss_log
            && let Err(error) =
                imp_ftn::export::flush_legacy_log(database, self.paths.clone(), path.clone()).await
        {
            tracing::warn!(%error, %path, "cannot update echotoss log; local export remains queued");
        }
    }
}

fn permitted(user: &User, level: Option<u16>) -> bool {
    level.is_some_and(|level| user.priv_level >= level)
}

fn debit(user: &mut User, cost: u32) -> bool {
    if cost == 0 {
        return true;
    }
    let Some(amount) = user.stats.netmail_debit.checked_add(cost) else {
        return false;
    };
    if amount > user.stats.netmail_credit {
        return false;
    }
    user.stats.netmail_debit = amount;
    true
}

pub(super) fn style(area: &MessageArea, flag: Style) -> bool {
    area.style.flags.contains(&flag)
}

pub(super) fn privacy(area: &MessageArea, attributes: &mut Attributes) {
    match (style(area, Style::Public), style(area, Style::Private)) {
        (false, true) => *attributes |= Attributes::PRIVATE,
        (true, false) => *attributes = attributes.without(Attributes::PRIVATE),
        _ => {}
    }
}

fn default_sender(user: &User, area: &MessageArea, aliases: bool) -> String {
    if !style(area, Style::RealName)
        && (style(area, Style::Alias) || aliases)
        && let Some(alias) = &user.alias
    {
        return alias.clone();
    }
    user.name.clone()
}

#[derive(Default)]
pub(super) struct Draft {
    pub(super) data: MessageData,
    pub(super) lines: Vec<String>,
    pub(super) original: Option<Message>,
    pub(super) purpose: Purpose,
    pub(super) quoted: bool,
}

struct PreparedDraft {
    data: MessageData,
    cost: u32,
    source: Option<(String, Message)>,
}

pub(super) const MAX_DRAFT_LINES: usize = 1024;
pub(super) const MAX_DRAFT_BYTES: usize = 65_536;

impl Draft {
    pub(super) fn replace(&mut self, range: std::ops::Range<usize>, lines: Vec<String>) -> bool {
        let count = self.lines.len() - range.len() + lines.len();
        let bytes = self.lines[..range.start]
            .iter()
            .chain(&lines)
            .chain(&self.lines[range.end..])
            .map(|line| line.len() + 1)
            .sum::<usize>();
        if count > MAX_DRAFT_LINES || bytes > MAX_DRAFT_BYTES {
            return false;
        }
        self.lines.splice(range, lines);
        true
    }

    pub(super) fn append(&mut self, lines: Vec<String>) -> bool {
        self.replace(self.lines.len()..self.lines.len(), lines)
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) enum Notice {
    Invalid,
    Denied,
    TooLong,
    NoCredit,
    NoOrigin,
    FileError,
    Empty,
}

impl Notice {
    pub(super) async fn show<R, W>(self, login: &Login, io: &mut LoginIo<R, W>) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let (id, fallback) = match self {
            Self::Invalid => (
                StringId::WriteInvalid,
                b"\r\nThat value is not valid for this message.\r\n".as_slice(),
            ),
            Self::Denied => (
                StringId::WriteDenied,
                b"\r\nYou do not have access to that message operation.\r\n".as_slice(),
            ),
            Self::TooLong => (
                StringId::WriteTooLong,
                b"\r\nThat would exceed the message size limit.\r\n".as_slice(),
            ),
            Self::NoCredit => (
                StringId::WriteNoCredit,
                b"\r\nInsufficient netmail credit.\r\n".as_slice(),
            ),
            Self::NoOrigin => (
                StringId::WriteNoOrigin,
                b"\r\nThis network area needs an FTN origin address.\r\n".as_slice(),
            ),
            Self::FileError => (
                StringId::WriteFileError,
                b"\r\nThe text file could not be read.\r\n".as_slice(),
            ),
            Self::Empty => (
                StringId::WriteEmpty,
                b"\r\nEnter message text before saving.\r\n".as_slice(),
            ),
        };
        io.prompt(&login.displays, id, &[], fallback).await
    }
}

pub(super) async fn prompt<R, W>(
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
    io.line(Echo::Normal).await
}

pub(super) async fn field<R, W>(
    login: &Login,
    io: &mut LoginIo<R, W>,
    id: StringId,
    params: &[Param<'_>],
    fallback: &[u8],
    max: usize,
) -> Result<Option<String>>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let value = safe_line(prompt(login, io, id, params, fallback).await?.trim());
    if value.is_empty() {
        return Ok(None);
    }
    if value.chars().count() > max {
        Notice::Invalid.show(login, io).await?;
        return Ok(None);
    }
    Ok(Some(value))
}

impl Session<'_> {
    pub(super) async fn enter_message<R, W>(
        &mut self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &mut User,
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
        if !self.system.writer.may_write(&actor, area) {
            return Notice::Denied.show(login, io).await;
        }
        let Some(mut draft) = self
            .new_draft(login, io, &actor, area, MessageData::default())
            .await?
        else {
            return Ok(());
        };
        draft.original = self.selected_original(login, &actor, area).await?;
        self.edit_draft(login, io, user, area, draft).await
    }

    async fn selected_original(
        &self,
        login: &Login,
        actor: &User,
        area: &MessageArea,
    ) -> Result<Option<Message>> {
        let Some(uid) = self.reader.current(&area.name) else {
            return Ok(None);
        };
        let tag = area.name.clone();
        let actor = actor.clone();
        let may_see = self.moderate(&actor);
        Ok(login
            .database
            .read_async(move |db| {
                let Some(area) = messages::area_by_tag(db, &tag)? else {
                    return Ok(None);
                };
                Ok(messages::by_uid(db, area.id, uid)?
                    .filter(|message| visible(&actor, may_see, message)))
            })
            .await?)
    }

    pub(super) async fn new_draft<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &User,
        area: &MessageArea,
        data: MessageData,
    ) -> Result<Option<Draft>>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let mut draft = Draft {
            data,
            ..Draft::default()
        };
        draft.data.from_name = default_sender(user, area, login.aliases);
        draft.data.author_id = Some(user.id);
        if style(area, Style::Anonymous)
            && !style(area, Style::RealName)
            && !style(area, Style::Alias)
            && let Some(name) = field(
                login,
                io,
                StringId::WritePseudonym,
                &[Param::Text(&safe_line(&draft.data.from_name))],
                b"Pseudonym (Enter uses %s): ",
                35,
            )
            .await?
        {
            draft.data.from_name = name;
        }
        if draft.data.to_name.is_empty() {
            if !self.recipient(login, io, area, &mut draft.data).await? {
                return Ok(None);
            }
        } else if style(area, Style::Netmail) && draft.data.dest.is_none() {
            draft.data.dest = self.destination(login, io, area).await?;
            if draft.data.dest.is_none() {
                return Ok(None);
            }
        }
        if draft.data.subject.is_empty() {
            let Some(subject) = field(
                login,
                io,
                StringId::WriteSubject,
                &[],
                b"Subject (Enter cancels): ",
                72,
            )
            .await?
            else {
                return Ok(None);
            };
            draft.data.subject = subject;
        }
        if !draft.data.attributes.contains(Attributes::PRIVATE) {
            self.handling(login, io, user, area, &mut draft.data)
                .await?;
        }
        Ok(Some(draft))
    }

    pub(super) async fn recipient<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        area: &MessageArea,
        data: &mut MessageData,
    ) -> Result<bool>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let Some(name) = field(
            login,
            io,
            StringId::WriteName,
            &[Param::Text("To")],
            b"%s (Enter cancels): ",
            35,
        )
        .await?
        else {
            return Ok(false);
        };
        if style(area, Style::Netmail) {
            let Some(dest) = self.destination(login, io, area).await? else {
                return Ok(false);
            };
            data.dest = Some(dest);
        }
        data.to_name = name;
        Ok(true)
    }

    async fn destination<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        area: &MessageArea,
    ) -> Result<Option<FtnAddress>>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let Some(orig) = self
            .system
            .writer
            .address(area.origin.as_ref().map(|origin| &origin.primary))?
        else {
            Notice::NoOrigin.show(login, io).await?;
            return Ok(None);
        };
        let Some(address) = field(
            login,
            io,
            StringId::WriteAddress,
            &[],
            b"FTN destination (Enter cancels): ",
            80,
        )
        .await?
        else {
            return Ok(None);
        };
        let Some(dest) = parse_destination(&address, orig) else {
            Notice::Invalid.show(login, io).await?;
            return Ok(None);
        };
        Ok(Some(dest))
    }

    pub(super) async fn handling<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &User,
        area: &MessageArea,
        data: &mut MessageData,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let choose_private = style(area, Style::Public) == style(area, Style::Private);
        let netmail = style(area, Style::Netmail);
        if choose_private && !netmail {
            let yes = prompt(
                login,
                io,
                StringId::WritePrivacy,
                &[],
                b"Private message [y/N]: ",
            )
            .await?
            .trim()
            .eq_ignore_ascii_case("y");
            update_bit(&mut data.attributes, Attributes::PRIVATE, yes);
        }
        if netmail {
            for ((name, bit), gate) in NETWORK_FLAGS.iter().zip(&self.system.writer.attr_gates) {
                if permitted(user, gate.assume) {
                    data.attributes |= *bit;
                } else if permitted(user, gate.ask)
                    && (*bit != Attributes::PRIVATE || choose_private)
                {
                    let yes = prompt(
                        login,
                        io,
                        StringId::WriteAttribute,
                        &[Param::Text(name)],
                        b"Set %s [y/N]: ",
                    )
                    .await?
                    .trim()
                    .eq_ignore_ascii_case("y");
                    update_bit(&mut data.attributes, *bit, yes);
                }
            }
        }
        privacy(area, &mut data.attributes);
        Ok(())
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one atomic permission check and save"
    )]
    pub(super) async fn save_draft<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &mut User,
        area: &MessageArea,
        draft: &Draft,
    ) -> Result<bool>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let id = user.id;
        let caller = login
            .database
            .read_async(move |db| users::get_active(db, id))
            .await?;
        let PreparedDraft {
            mut data,
            cost,
            source,
        } = match self.prepare_draft(&caller, area, draft)? {
            Ok(post) => post,
            Err(notice) => {
                notice.show(login, io).await?;
                return Ok(false);
            }
        };
        let may_see = self.moderate(&caller);
        let any = self.change_any(&caller);
        let purpose = draft.purpose;
        let editing = matches!(purpose, Purpose::Change { .. });
        let attachment = if !editing && self.system.writer.may_attach(&caller, area) {
            match super::message_files::ask_attachment(login, io).await? {
                Ok(attachment) => attachment,
                Err(()) => return Ok(false),
            }
        } else {
            None
        };
        if attachment.is_some() {
            data.attributes |= Attributes::FILE_ATTACH;
        }
        let tag = area.name.clone();
        let export = self
            .system
            .writer
            .export_target(area, &data)
            .map(|(tag, kind)| (tag.to_owned(), kind));
        let node = self.node;
        let result = login
            .database
            .write_async(move |db| {
                let mut current = users::get_active(db, id)?;
                if !same_access(&current, &caller) {
                    return Ok(Err(Notice::Denied));
                }
                let mut parent = None;
                if let Some((source_tag, original)) = &source {
                    if messages::area_by_tag(db, source_tag)?
                        .is_none_or(|area| area.id != original.area_id)
                    {
                        return Ok(Err(Notice::Denied));
                    }
                    let Some(live) = messages::by_uid(db, original.area_id, original.uid)? else {
                        return Ok(Err(Notice::Denied));
                    };
                    if !same_source(original, &live) || !visible(&current, may_see, &live) {
                        return Ok(Err(Notice::Denied));
                    }
                    if let Purpose::Change { confirmed } = purpose {
                        if source_tag != &tag
                            || !editable(&current, any, &live)
                            || live.data != original.data
                            || (locked(&live, messages::high_water(db, live.area_id)?)
                                && !(any && confirmed))
                        {
                            return Ok(Err(Notice::Denied));
                        }
                    } else if !can_copy(&current, any, &live, purpose, &data) {
                        return Ok(Err(Notice::Denied));
                    }
                    parent = Some(live);
                }
                if !debit(&mut current, cost) {
                    return Ok(Err(Notice::NoCredit));
                }
                if editing {
                    let Some(target) = parent else {
                        return Ok(Err(Notice::Denied));
                    };
                    messages::update(db, target.area_id, target.uid, &data)?;
                } else {
                    let area = messages::ensure_area(db, &tag)?;
                    if purpose == Purpose::Reply
                        && let Some(parent) = parent.filter(|parent| parent.area_id == area)
                    {
                        data.reply_to_uid = Some(parent.uid);
                    }
                    let export = export.as_ref().map(|(tag, kind)| (tag.as_str(), *kind));
                    append_post(db, area, &mut data, attachment.as_ref(), export)?;
                    current.stats.msgs_posted = current.stats.msgs_posted.saturating_add(1);
                    callers::add_activity(db, node, 1, 0, 0)?;
                }
                users::update(db, &current)?;
                Ok(Ok(current.stats))
            })
            .await?;
        user.stats = match result {
            Ok(stats) => stats,
            Err(notice) => {
                notice.show(login, io).await?;
                return Ok(false);
            }
        };
        self.system.flush_echo_toss(&login.database).await;
        saved(&login.displays, io).await?;
        Ok(true)
    }

    fn prepare_draft(
        &self,
        caller: &User,
        area: &MessageArea,
        draft: &Draft,
    ) -> Result<std::result::Result<PreparedDraft, Notice>> {
        if draft.lines.iter().all(|line| line.trim().is_empty()) {
            return Ok(Err(Notice::Empty));
        }
        if !self
            .admissible_areas(caller)
            .iter()
            .any(|entry| entry.name == area.name)
            || !self.system.writer.may_write(caller, area)
        {
            return Ok(Err(Notice::Denied));
        }
        let mut data = draft.data.clone();
        let explicit_privacy = draft.purpose != Purpose::New
            && draft.data.attributes.contains(Attributes::PRIVATE)
            && (!style(area, Style::Public) || style(area, Style::Private));
        let Some(mut cost) = self.system.writer.finish_header(caller, area, &mut data) else {
            return Ok(Err(Notice::Denied));
        };
        if explicit_privacy {
            data.attributes |= Attributes::PRIVATE;
        }
        let mut source = None;
        let editing = matches!(draft.purpose, Purpose::Change { .. });
        if draft.purpose != Purpose::New || draft.quoted {
            let (Some(original), Some(source_area)) =
                (&draft.original, self.accessible_area(caller))
            else {
                return Ok(Err(Notice::Denied));
            };
            if editing && data.dest == original.data.dest {
                cost = 0;
            }
            source = Some((source_area.name.clone(), original.clone()));
        }
        data.body = draft.lines.join("\r");
        let arrived = data.arrived_at;
        if editing {
            data.seen_by.clear();
            data.fts_date = None;
        }
        if !self.system.writer.decorate(area, &mut data)? {
            return Ok(Err(Notice::NoOrigin));
        }
        if editing {
            data.arrived_at = arrived;
        }
        Ok(Ok(PreparedDraft { data, cost, source }))
    }
}

impl Settings {
    fn decorate(&self, area: &MessageArea, data: &mut MessageData) -> Result<bool> {
        let now = ZonedDateTime::now().datetime();
        data.written_at = Some(now);
        data.arrived_at = Some(now);
        data.charset = Some("UTF-8".into());
        if !style(area, Style::Netmail) && !style(area, Style::EchoMail) {
            return Ok(true);
        }
        let address = match &data.orig {
            Some(address) => Some(address.clone()),
            None => self.address(area.origin.as_ref().map(|origin| &origin.primary))?,
        };
        let Some(address) = address else {
            return Ok(false);
        };
        let text = area
            .origin
            .as_ref()
            .map(|origin| origin.text.as_str())
            .filter(|text| !text.is_empty())
            .unwrap_or(&self.system_name);
        write!(
            data.body,
            "\r--- Imperator\r * Origin: {} ({})",
            safe_line(text),
            address.display_v3()
        )?;
        if style(area, Style::EchoMail) {
            let seen_by = self.address(area.origin.as_ref().map(|origin| &origin.seen_by))?;
            if let Some(seen_by) = seen_by {
                data.seen_by
                    .push(format!("{}/{}", seen_by.net, seen_by.node));
            }
        }
        data.orig = Some(address);
        Ok(true)
    }
}

fn parse_destination(address: &str, mut baseline: FtnAddress) -> Option<FtnAddress> {
    if !address.starts_with('.') {
        baseline.point = 0;
    }
    let dest = FtnAddress::parse_relative(address, &baseline).ok()?;
    dest.domain
        .as_ref()
        .is_none_or(|domain| {
            domain
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
        })
        .then_some(dest)
}

fn append_post(
    db: &Transaction<'_>,
    area: AreaId,
    data: &mut MessageData,
    attachment: Option<&Attachment>,
    export: Option<(&str, ExportKind)>,
) -> imp_store::Result<()> {
    if let Some(orig) = &data.orig {
        let serial = messages::next_msgid_serial(db)?;
        data.kludges.push(format!("MSGID: {orig} {serial:08x}"));
    }
    let new = messages::append(db, area, data)?;
    if let Some(attachment) = attachment {
        messages::add_attachment(db, new.id, attachment)?;
    }
    if let Some(parent_uid) = data.reply_to_uid {
        messages::add_reply(db, area, parent_uid, new.uid)?;
    }
    if let Some((tag, kind)) = export {
        ftn::queue_local_export(db, new.id, tag, kind)?;
    }
    Ok(())
}

fn update_bit(attributes: &mut Attributes, bit: Attributes, set: bool) {
    if set {
        *attributes |= bit;
    } else {
        *attributes = attributes.without(bit);
    }
}
