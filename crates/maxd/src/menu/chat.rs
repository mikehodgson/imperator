use anyhow::Result;
use max_config::MenuCommand;
use max_display::language::{Param, StringId};
use max_store::users::{self, User};
use max_term::{Echo, Key, LineEditor, LineOptions, LineOutcome};
use tokio::io::{AsyncRead, AsyncWrite};

use super::{
    cp437_text, echo_input, message_reader::safe_line, show_broadcast, write_terminal_text,
};
use crate::{
    chat::{Activity, Caller, Chat, Line, Update},
    login::{Login, LoginIo},
};

const CHAT_LINE_LENGTH: usize = 256;

pub(super) async fn who_is_on<R, W>(login: &Login, io: &mut LoginIo<R, W>) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let displays = &login.displays;
    io.prompt(displays, StringId::WhoHeading, &[], b"\r\nWho's on\r\n")
        .await?;
    for caller in login.chat.visible() {
        let (id, fallback) = match caller.activity {
            Activity::Menu => (StringId::ChatActivityMenu, b"At a menu".as_slice()),
            Activity::Messages => (StringId::ChatActivityMessages, b"Message area".as_slice()),
            Activity::Files => (StringId::ChatActivityFiles, b"File area".as_slice()),
            Activity::Chat => (StringId::ChatActivityChat, b"In chat".as_slice()),
            Activity::Transfer => (
                StringId::ChatActivityTransfer,
                b"SSH file transfer".as_slice(),
            ),
        };
        let activity = displays.plain_text(id, &[], fallback, io.language)?;
        let (id, fallback) = if caller.available {
            (StringId::ChatAvailable, b"Available".as_slice())
        } else {
            (StringId::ChatUnavailable, b"Unavailable".as_slice())
        };
        let availability = displays.plain_text(id, &[], fallback, io.language)?;
        io.prompt(
            displays,
            StringId::WhoRow,
            &[
                Param::UInt(u64::from(caller.node)),
                Param::Text(&cp437_text(&safe_line(&caller.name))),
                Param::Text(&activity),
                Param::Text(&availability),
            ],
            b"Node %lu: %s | %s | %s\r\n",
        )
        .await?;
    }
    Ok(())
}

pub(crate) async fn page_notice<R, W>(
    login: &Login,
    io: &mut LoginIo<R, W>,
    caller: &Caller,
) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    io.prompt(
        &login.displays,
        StringId::ChatPageNotice,
        &[
            Param::UInt(u64::from(caller.node)),
            Param::Text(&cp437_text(&safe_line(&caller.name))),
        ],
        b"\r\nChat page from node %lu (%s). Use private chat to answer.\r\n",
    )
    .await
}

impl super::Session<'_> {
    pub(super) async fn chat<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &mut User,
        command: MenuCommand,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        match command {
            MenuCommand::ChatPage => page(login, io, self.node).await,
            MenuCommand::ChatPvt => match login.chat.accept(self.node) {
                Some(chat) => dialogue(login, io, &chat, false).await,
                None => {
                    io.prompt(
                        &login.displays,
                        StringId::ChatNoPage,
                        &[],
                        b"\r\nThere is no pending chat page.\r\n",
                    )
                    .await
                }
            },
            MenuCommand::ChatToggle => toggle(login, io, user).await,
            MenuCommand::ChatCb => channel(login, io, self.node).await,
            _ => unreachable!("not a chat command: {command:?}"),
        }
    }
}

async fn page<R, W>(login: &Login, io: &mut LoginIo<R, W>, node: u16) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    loop {
        io.prompt(
            &login.displays,
            StringId::ChatPageNode,
            &[],
            b"\r\nNode to page (? lists callers, Enter cancels): ",
        )
        .await?;
        let input = io.line(Echo::Normal).await?;
        match input.trim() {
            "" => return Ok(()),
            "?" => who_is_on(login, io).await?,
            target => {
                let Some(chat) = target
                    .parse()
                    .ok()
                    .and_then(|target| login.chat.page(node, target))
                else {
                    return io
                        .prompt(
                            &login.displays,
                            StringId::ChatPageFailed,
                            &[],
                            b"\r\nThat node cannot be paged.\r\n",
                        )
                        .await;
                };
                io.prompt(
                    &login.displays,
                    StringId::ChatPageWaiting,
                    &[],
                    b"\r\nPage sent. Waiting for an answer; /q or Escape cancels.\r\n",
                )
                .await?;
                return dialogue(login, io, &chat, false).await;
            }
        }
    }
}

async fn channel<R, W>(login: &Login, io: &mut LoginIo<R, W>, node: u16) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let displays = &login.displays;
    io.prompt(
        displays,
        StringId::ChatChannelPrompt,
        &[],
        b"\r\nCB channel (1-255, Enter cancels): ",
    )
    .await?;
    let input = io.line(Echo::Normal).await?;
    let input = input.trim();
    if input.is_empty() {
        return Ok(());
    }
    let Some(channel) = input.parse::<u8>().ok().filter(|&channel| channel > 0) else {
        return io
            .prompt(
                displays,
                StringId::ChatChannelInvalid,
                &[],
                b"\r\nChoose a channel from 1 through 255.\r\n",
            )
            .await;
    };
    let Some(chat) = login.chat.channel(node, channel) else {
        return io
            .prompt(
                displays,
                StringId::ChatChannelUnavailable,
                &[],
                b"\r\nYou cannot join a CB channel right now.\r\n",
            )
            .await;
    };
    io.prompt(
        displays,
        StringId::ChatChannelJoined,
        &[Param::UInt(u64::from(channel))],
        b"\r\nJoined CB channel %lu. /? for help.\r\n",
    )
    .await?;
    dialogue(login, io, &chat, true).await
}

async fn toggle<R, W>(login: &Login, io: &mut LoginIo<R, W>, user: &mut User) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let id = user.id;
    let unavailable = login
        .database
        .write_async(move |db| {
            let mut current = users::get(db, id)?
                .filter(|account| !account.is_deleted())
                .ok_or(max_store::Error::NotFound("active BBS account"))?;
            current.flags.chat_unavailable = !current.flags.chat_unavailable;
            users::update(db, &current)?;
            Ok(current.flags.chat_unavailable)
        })
        .await?;
    user.flags.chat_unavailable = unavailable;
    let (id, fallback) = if unavailable {
        (
            StringId::ChatToggleOff,
            b"\r\nYou are no longer accepting chat pages.\r\n".as_slice(),
        )
    } else {
        (
            StringId::ChatToggleOn,
            b"\r\nYou are now accepting chat pages.\r\n".as_slice(),
        )
    };
    io.prompt(&login.displays, id, &[], fallback).await
}

async fn dialogue<R, W>(
    login: &Login,
    io: &mut LoginIo<R, W>,
    chat: &Chat<'_>,
    mut joined: bool,
) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let mut line = LineEditor::new(LineOptions::new(CHAT_LINE_LENGTH));
    redraw(login, io, &line).await?;
    loop {
        tokio::select! {
            biased;
            update = chat.next(joined) => match update {
                Update::Joined => {
                    joined = true;
                    io.prompt(&login.displays, StringId::ChatJoined, &[],
                        b"\r\nChat connected. /? for help.\r\n").await?;
                    redraw(login, io, &line).await?;
                }
                Update::Line(message) => {
                    deliver_line(io, &message).await?;
                    redraw(login, io, &line).await?;
                }
                Update::Ended => break,
            },
            Some(message) = io.broadcasts.recv() => {
                show_broadcast(io, &message).await?;
                redraw(login, io, &line).await?;
            }
            key = io.keys.read_key() => {
                let key = key?;
                io.snoop.key(key);
                if key == Key::Escape {
                    break;
                }
                let mut echo = String::new();
                let outcome = line.handle(key, &mut echo);
                echo_input(io, &echo).await?;
                if let LineOutcome::Done(text) = outcome {
                    let text = text.trim();
                    if text.eq_ignore_ascii_case("/q") {
                        break;
                    }
                    chat_input(login, io, chat, text).await?;
                    line = LineEditor::new(LineOptions::new(CHAT_LINE_LENGTH));
                    redraw(login, io, &line).await?;
                }
            }
        }
    }
    io.prompt(
        &login.displays,
        StringId::ChatEnded,
        &[],
        b"\r\nChat ended.\r\n",
    )
    .await
}

pub(crate) async fn operator_chat<R, W>(
    login: &Login,
    io: &mut LoginIo<R, W>,
    mut peer: crate::operator::Peer,
) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    io.prompt(
        &login.displays,
        StringId::OperatorChat,
        &[],
        b"\r\nThe operator has joined. /q or Escape ends chat.\r\n",
    )
    .await?;
    let mut line = LineEditor::new(LineOptions::new(CHAT_LINE_LENGTH));
    redraw(login, io, &line).await?;
    loop {
        tokio::select! {
            text = peer.receive.recv() => {
                let Some(text) = text else { break };
                deliver_line(io, &Line { name: "SysOp".into(), text }).await?;
                redraw(login, io, &line).await?;
            }
            Some(message) = io.broadcasts.recv() => {
                show_broadcast(io, &message).await?;
                redraw(login, io, &line).await?;
            }
            key = io.keys.read_key() => {
                let key = key?;
                io.snoop.key(key);
                if key == Key::Escape { break; }
                let mut echo = String::new();
                let outcome = line.handle(key, &mut echo);
                echo_input(io, &echo).await?;
                if let LineOutcome::Done(text) = outcome {
                    if text.trim().eq_ignore_ascii_case("/q") { break; }
                    if !text.trim().is_empty() && peer.send.try_send(safe_line(&text)).is_err() {
                        io.prompt(&login.displays, StringId::ChatNotDelivered, &[],
                            b"Chat line could not reach everyone.\r\n").await?;
                    }
                    line = LineEditor::new(LineOptions::new(CHAT_LINE_LENGTH));
                    redraw(login, io, &line).await?;
                }
            }
        }
    }
    io.prompt(
        &login.displays,
        StringId::ChatEnded,
        &[],
        b"\r\nChat ended.\r\n",
    )
    .await
}

async fn chat_input<R, W>(
    login: &Login,
    io: &mut LoginIo<R, W>,
    chat: &Chat<'_>,
    text: &str,
) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let displays = &login.displays;
    if text.eq_ignore_ascii_case("/s") {
        who_is_on(login, io).await?;
    } else if text.eq_ignore_ascii_case("/w") {
        for caller in chat.participants() {
            io.prompt(
                displays,
                StringId::ChatParticipant,
                &[
                    Param::UInt(u64::from(caller.node)),
                    Param::Text(&cp437_text(&safe_line(&caller.name))),
                ],
                b"Node %lu: %s\r\n",
            )
            .await?;
        }
    } else if matches!(text, "/?" | "?") {
        io.prompt(
            displays,
            StringId::ChatHelp,
            &[],
            b"/w Participants, /s Online callers, /q Leave chat, /? Help\r\n",
        )
        .await?;
    } else if !text.is_empty() && !chat.send(text.to_owned()) {
        io.prompt(
            displays,
            StringId::ChatNotDelivered,
            &[],
            b"Chat line could not reach everyone.\r\n",
        )
        .await?;
    }
    Ok(())
}

async fn deliver_line<R, W>(io: &mut LoginIo<R, W>, message: &Line) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let text = format!(
        "\r\n{}: {}\r\n",
        safe_line(&message.name),
        safe_line(&message.text)
    );
    write_terminal_text(io, &text).await
}

async fn redraw<R, W>(login: &Login, io: &mut LoginIo<R, W>, line: &LineEditor) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    io.prompt(&login.displays, StringId::ChatPrompt, &[], b"> ")
        .await?;
    let text = line.text();
    echo_input(io, &text).await?;
    io.write(&vec![b'\x08'; text.chars().count() - line.cursor()])
        .await?;
    Ok(())
}
