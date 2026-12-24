use std::{io::Write as _, path::Path, time::Duration};

use anyhow::Result;
use imp_config::{MenuCommand as C, MessageArea};
use imp_core::charset::ControlMode;
use imp_display::language::StringId;
use imp_paths::SysPath;
use imp_store::{
    messages::{self, Attachment, Message, MessageData},
    users::{self, User},
};
use imp_xfer::zmodem;
use tokio::io::{AsyncRead, AsyncWrite};

use crate::login::{Login, LoginIo};

use super::{
    Session,
    change::saved,
    message_actions::{confirm, same_access},
    message_editor::text_lines,
    message_reader::{is_author, matches_name, safe_line, visible},
    message_write::{Notice, prompt},
};

const TRANSFER_LIMIT: Duration = Duration::from_mins(2);

impl Session<'_> {
    pub(super) async fn message_file<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &mut User,
        command: C,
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
        if command == C::MsgUpload {
            return self.upload_message(login, io, user, &actor, area).await;
        }
        if command == C::MsgXport && !self.sysop(&actor) {
            return Notice::Denied.show(login, io).await;
        }
        let Some(source) = self.action_source(login, io, &actor, area).await? else {
            return Ok(());
        };
        match command {
            C::MsgXport => self.export_message(login, io, &actor, area, &source).await,
            C::MsgDownloadAttach => self.download_attachment(login, io, actor, source).await,
            _ => anyhow::bail!("unexpected message file command {command:?}"),
        }
    }

    async fn upload_message<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &mut User,
        actor: &User,
        area: &MessageArea,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        if !self.system.writer.may_write(actor, area) {
            return Notice::Denied.show(login, io).await;
        }
        let Some(mut draft) = self
            .new_draft(login, io, actor, area, MessageData::default())
            .await?
        else {
            return Ok(());
        };
        let Some(file) = receive(login, io, self.system.writer.upload_limit).await? else {
            return Ok(());
        };
        let bytes = file.bytes.strip_suffix(b"\x1a").unwrap_or(&file.bytes);
        let text = self.system.writer.charset.decode(bytes, ControlMode::Text);
        let Ok(text) = text else {
            return Notice::Invalid.show(login, io).await;
        };
        if text
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\t' | '\r' | '\n'))
        {
            return Notice::Invalid.show(login, io).await;
        }
        if !draft.append(text_lines(&text.replace('\t', " "))) {
            return Notice::TooLong.show(login, io).await;
        }
        self.save_draft(login, io, user, area, &draft).await?;
        Ok(())
    }

    async fn export_message<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        actor: &User,
        area: &MessageArea,
        source: &Message,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let name = prompt(
            login,
            io,
            StringId::WriteExportPath,
            &[],
            b"Export filename in MsgText (Enter cancels): ",
        )
        .await?;
        let name = name.trim();
        if name.is_empty() {
            return Ok(());
        }
        if !zmodem::safe_name(name)
            || !Path::new(name)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("txt"))
        {
            return Notice::Invalid.show(login, io).await;
        }
        let (actor_id, area_id, uid) = (actor.id, source.area_id, source.uid);
        let (current, message) = login
            .database
            .read_async(move |db| {
                Ok((
                    users::get_active(db, actor_id)?,
                    messages::by_uid(db, area_id, uid)?,
                ))
            })
            .await?;
        let Some(message) = message else {
            return Notice::Denied.show(login, io).await;
        };
        if !self.sysop(&current)
            || self
                .accessible_area(&current)
                .is_none_or(|live| live.name != area.name)
        {
            return Notice::Denied.show(login, io).await;
        }
        let text = export_text(&area.name, &message);
        let paths = self.system.paths.clone();
        let name = name.to_owned();
        let result = tokio::task::spawn_blocking(move || -> Result<()> {
            let directory = SysPath::new(paths.resolve_existing("MsgText")?)?;
            let path = directory.resolve(&name)?;
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)?;
            file.write_all(text.as_bytes())?;
            file.sync_data()?;
            Ok(())
        })
        .await?;
        if let Err(error) = result {
            tracing::warn!(actor = actor.id, %error, "could not append message export");
            return io
                .prompt(
                    &login.displays,
                    StringId::WriteExportError,
                    &[],
                    b"\r\nThe message could not be exported.\r\n",
                )
                .await;
        }
        saved(&login.displays, io).await
    }

    async fn download_attachment<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        actor: User,
        source: Message,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let may_see = self.moderate(&actor);
        let (allowed, attachment) = login
            .database
            .read_async(move |db| {
                let current = users::get_active(db, actor.id)?;
                let Some(live) = messages::by_uid(db, source.area_id, source.uid)? else {
                    return Ok((false, None));
                };
                if !same_access(&current, &actor)
                    || !visible(&current, may_see, &live)
                    || !(may_see
                        || is_author(&current, &live)
                        || matches_name(&current, &live.data.to_name))
                {
                    return Ok((false, None));
                }
                Ok((true, messages::attachment(db, live.id)?))
            })
            .await?;
        if !allowed {
            return Notice::Denied.show(login, io).await;
        }
        let Some(file) = attachment else {
            return io
                .prompt(
                    &login.displays,
                    StringId::WriteNoAttachment,
                    &[],
                    b"\r\nThis message has no downloadable attachment.\r\n",
                )
                .await;
        };
        let result = {
            let mut transfer = io
                .begin_transfer(
                    &login.displays,
                    "zmodem",
                    StringId::WriteSend,
                    &[],
                    b"\r\nStart a Zmodem download now.\r\n",
                )
                .await?;
            let result = zmodem::send_bytes(
                &mut transfer.input,
                &mut transfer.output,
                &file.filename,
                &file.content,
                file.modified,
                TRANSFER_LIMIT,
            )
            .await;
            transfer.finish(result)
        };
        if let Err(error) = result {
            transfer_error(login, io, &error).await?;
        }
        Ok(())
    }
}

fn export_text(tag: &str, message: &Message) -> String {
    let data = &message.data;
    let written = data
        .written_at
        .map(|date| date.to_string())
        .or_else(|| data.fts_date.as_deref().map(safe_line))
        .unwrap_or_default();
    let with_address = |name: &str, addr: Option<&imp_core::ftn_address::FtnAddress>| {
        let name = safe_line(name);
        addr.map_or_else(|| name.clone(), |addr| format!("{name} ({addr})"))
    };
    format!(
        "Area: {}  Message: {}  Date: {written}\r\nFrom: {}\r\nTo: {}\r\nSubject: {}\r\n\r\n{}\r\n{}\r\n\r\n",
        safe_line(tag),
        message.number,
        with_address(&data.from_name, data.orig.as_ref()),
        with_address(&data.to_name, data.dest.as_ref()),
        safe_line(&data.subject),
        text_lines(&data.body).join("\r\n"),
        "-".repeat(78),
    )
}

pub(super) async fn ask_attachment<R, W>(
    login: &Login,
    io: &mut LoginIo<R, W>,
) -> Result<std::result::Result<Option<Attachment>, ()>>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    if !confirm(login, io, StringId::WriteAttach, b"Attach a file [y/N]: ").await? {
        return Ok(Ok(None));
    }
    Ok(receive(login, io, messages::MAX_ATTACHMENT_BYTES)
        .await?
        .map(|file| {
            Some(Attachment {
                filename: file.name,
                content: file.bytes,
                modified: file.modified,
            })
        })
        .ok_or(()))
}

pub(super) async fn receive<R, W>(
    login: &Login,
    io: &mut LoginIo<R, W>,
    limit: usize,
) -> Result<Option<zmodem::ReceivedFile>>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let result = {
        let mut transfer = io
            .begin_transfer(
                &login.displays,
                "zmodem",
                StringId::WriteReceive,
                &[],
                b"\r\nStart a Zmodem upload now.\r\n",
            )
            .await?;
        let result = zmodem::receive(
            &mut transfer.input,
            &mut transfer.output,
            limit,
            TRANSFER_LIMIT,
            None,
        )
        .await;
        transfer.finish(result)
    };
    match result {
        Ok(file) => Ok(Some(file)),
        Err(error) => {
            transfer_error(login, io, &error).await?;
            Ok(None)
        }
    }
}

pub(super) async fn transfer_error<R, W>(
    login: &Login,
    io: &mut LoginIo<R, W>,
    error: &zmodem::Error,
) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    tracing::warn!(%error, "message file transfer did not complete");
    io.prompt(
        &login.displays,
        StringId::WriteTransferError,
        &[],
        b"\r\nThe file transfer did not complete.\r\n",
    )
    .await
}
