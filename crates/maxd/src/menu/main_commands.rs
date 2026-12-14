use anyhow::Result;
use jiff::ZonedDateTime;
use max_config::{MaxCtlSettings, MenuCommand, MessageStyleFlag, SessionKeyword};
use max_display::language::{Param, StringId};
use max_store::{
    callers,
    messages::{self, Attributes, MessageData},
    users::{self, ListOptions, User},
};
use max_term::{Echo, Key};
use tokio::io::{AsyncRead, AsyncWrite};

use crate::login::{Login, LoginIo};

use super::{
    Session,
    change::{ask, rejected, saved},
    encoder, find_area,
};

pub(super) struct Settings {
    comment_area: Option<String>,
    sysop: String,
}

impl Settings {
    pub(super) fn new(settings: &MaxCtlSettings) -> Self {
        Self {
            comment_area: settings
                .session
                .iter()
                .rev()
                .find(|entry| {
                    entry.keyword == SessionKeyword::Comment
                        && entry
                            .arguments
                            .first()
                            .is_some_and(|token| token.is_keyword("area"))
                })
                .and_then(|entry| entry.arguments.get(1))
                .map(|token| token.text.clone()),
            sysop: settings
                .system
                .sysop
                .clone()
                .unwrap_or_else(|| "Sysop".to_owned()),
        }
    }
}

impl Session<'_> {
    pub(super) async fn main_command<R, W>(
        &mut self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &mut User,
        command: MenuCommand,
    ) -> Result<bool>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let displays = &login.displays;
        match command {
            MenuCommand::Goodbye => {
                io.prompt(
                    displays,
                    StringId::ConfirmLogoff,
                    &[],
                    b"\r\nLog off now? [y/N] ",
                )
                .await?;
                loop {
                    let key = match self.stacked.next() {
                        Some(key) => key,
                        None => io.keys.read_key().await?,
                    };
                    match key {
                        Key::Char('y' | 'Y') => return Ok(true),
                        Key::Char('n' | 'N') | Key::Escape | Key::Enter => break,
                        _ => {}
                    }
                }
            }
            MenuCommand::Userlist => userlist(login, io).await?,
            MenuCommand::Version => {
                io.prompt(
                    displays,
                    StringId::SystemVersion,
                    &[Param::Text(env!("CARGO_PKG_VERSION"))],
                    b"\r\nMaximus v%s\r\n",
                )
                .await?;
            }
            MenuCommand::Yell => {
                tracing::info!(user_id = user.id, node = self.node, "sysop page requested");
                io.prompt(
                    displays,
                    StringId::SysopPage,
                    &[],
                    b"\r\nYour page request was logged.\r\n",
                )
                .await?;
            }
            MenuCommand::LeaveComment => self.comment(login, io, user).await?,
            MenuCommand::Statistics => {
                let stats = login
                    .database
                    .read_async(|db| callers::system_stats(db, ZonedDateTime::now().date()))
                    .await?;
                let params = [
                    stats.num_callers,
                    stats.today_callers,
                    stats.msgs_written,
                    stats.total_dl,
                    stats.total_ul,
                ]
                .map(|n| Param::UInt(u64::from(n)));
                io.prompt(
                    displays,
                    StringId::SystemStats,
                    &params,
                    b"\r\nCalls: %u (today: %u); messages: %u; downloads: %u; uploads: %u\r\n",
                )
                .await?;
            }
            _ => unreachable!("dispatcher only sends main commands"),
        }
        Ok(false)
    }

    async fn comment<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &mut User,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let displays = &login.displays;
        let Some(tag) = self.system.main.comment_area.as_deref() else {
            return rejected(displays, io, "no comment area is configured").await;
        };
        let Some(area) = find_area(&self.system.areas, tag) else {
            tracing::warn!(%tag, "configured comment area is missing");
            return rejected(displays, io, "comment area is not available").await;
        };
        if [
            MessageStyleFlag::Netmail,
            MessageStyleFlag::EchoMail,
            MessageStyleFlag::Conference,
        ]
        .iter()
        .any(|flag| area.style.flags.contains(flag))
        {
            tracing::warn!(%tag, "comment area must be local");
            return rejected(displays, io, "comment area is not local").await;
        }
        let subject = ask(displays, io, "Comment subject (empty cancels)").await?;
        if subject.is_empty() {
            return Ok(());
        }
        if subject.chars().count() > 72 {
            return rejected(displays, io, "subject is too long").await;
        }
        io.prompt(displays, StringId::CommentInstructions, &[], b"Enter your private comment. Use a single dot to finish, or Enter on the first line to cancel.\r\n").await?;
        let mut lines = Vec::new();
        let mut size = 0;
        loop {
            let line = io.line(Echo::Normal).await?;
            if line == "." || line.is_empty() && lines.is_empty() {
                break;
            }
            size += line.len() + 1;
            if size > 16_384 {
                return rejected(displays, io, "comment is too long").await;
            }
            lines.push(line);
        }
        if lines.is_empty() {
            return Ok(());
        }
        let now = ZonedDateTime::now().datetime();
        let data = MessageData {
            from_name: if login.aliases {
                user.alias.as_ref().unwrap_or(&user.name)
            } else {
                &user.name
            }
            .clone(),
            author_id: Some(user.id),
            to_name: self.system.main.sysop.clone(),
            subject,
            body: lines.join("\r"),
            written_at: Some(now),
            arrived_at: Some(now),
            attributes: Attributes::PRIVATE | Attributes::LOCAL,
            ..MessageData::default()
        };
        let tag = area.name.clone();
        let id = user.id;
        let node = self.node;
        user.stats.msgs_posted = login
            .database
            .write_async(move |db| {
                let mut caller = users::get(db, id)?
                    .filter(|user| !user.is_deleted())
                    .ok_or(max_store::Error::NotFound("active BBS account"))?;
                let area = messages::ensure_area(db, &tag)?;
                messages::append(db, area, &data)?;
                caller.stats.msgs_posted = caller.stats.msgs_posted.saturating_add(1);
                users::update(db, &caller)?;
                callers::add_activity(db, node, 1, 0, 0)?;
                Ok(caller.stats.msgs_posted)
            })
            .await?;
        saved(displays, io).await
    }
}

async fn userlist<R, W>(login: &Login, io: &mut LoginIo<R, W>) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    const PAGE: u32 = 50;
    let mut offset = 0;
    loop {
        let page = login
            .database
            .read_async(move |db| {
                users::list(
                    db,
                    ListOptions {
                        include_deleted: false,
                        offset,
                        limit: Some(PAGE),
                    },
                )
            })
            .await?;
        let count = u32::try_from(page.len())?;
        let terminal = encoder(io);
        for user in page.into_iter().filter(|user| !user.flags.hidden) {
            let name = if login.aliases {
                user.alias.as_deref().unwrap_or(&user.name)
            } else {
                &user.name
            };
            let label: String = name.chars().filter(|ch| !ch.is_control()).collect();
            let bytes = terminal.encode_text(&label).or_else(|_| {
                terminal.encode_text(
                    &label
                        .chars()
                        .map(|ch| if ch.is_ascii() { ch } else { '?' })
                        .collect::<String>(),
                )
            })?;
            io.write(&bytes).await?;
            io.write(b"\r\n").await?;
        }
        if count < PAGE {
            break;
        }
        offset += count;
    }
    Ok(())
}
